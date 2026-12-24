//! The thread that plays: it opens files, hands the sound to the system and hears what to do.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::time::Duration;

use alovira::waker;
use rt::audio::Stream;

use crate::song::{self, About, Source};

enum Order {
    /// A file and its number.
    Open(usize, String),
    Play(bool),
    Seek(f64),
    Close,
}

pub enum News {
    Opened(usize, About),
    /// It cannot be played, or not any further.
    Failed(usize, String),
    /// It came to its end by itself.
    Ended(usize),
    NoSound,
}

#[derive(Default)]
struct Shared {
    /// In milliseconds.
    at: AtomicU64,
    playing: AtomicBool,
    /// From 0 to 100.
    volume: AtomicU32,
    /// The thread hears no more orders.
    stopped: AtomicBool,
}

thread_local! {
    static LAST_WORDS: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

/// Decoders may panic at a damaged file, and a panic ends the whole program. A thread that called
/// [`at_panic`] says its last words instead, and stops for ever.
pub fn survive_panics() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        usual(info);
        while last_words() {
            std::thread::park();
        }
    }));
}

/// Says them once. Returns whether this thread had any.
fn last_words() -> bool {
    LAST_WORDS.with(|l| match &mut *l.borrow_mut() {
        Some(say) => {
            std::mem::replace(say, Box::new(|| {}))();
            true
        }
        None => false,
    })
}

pub fn at_panic(say: impl FnOnce() + 'static) {
    LAST_WORDS.with(|l| *l.borrow_mut() = Some(Box::new(say)));
}

pub struct Deck {
    shared: Arc<Shared>,
    orders: Sender<Order>,
    tell: Sender<News>,
    pub news: Receiver<News>,
    /// Of the file that was opened last.
    pub number: usize,
}

impl Deck {
    pub fn new() -> Self {
        let (tell, news) = channel();
        let (shared, orders) = Self::start(100, &tell);
        Self { shared, orders, tell, news, number: 0 }
    }

    fn start(volume: u32, tell: &Sender<News>) -> (Arc<Shared>, Sender<Order>) {
        let shared = Arc::new(Shared { volume: AtomicU32::new(volume), ..Shared::default() });
        let (orders, hears) = channel();
        let (own, tell) = (shared.clone(), tell.clone());
        // Decoders keep tables on the stack.
        let started = std::thread::Builder::new().stack_size(4 << 20).spawn(move || run(&own, &hears, &tell));
        if let Err(e) = started {
            eprintln!("player: {e}");
        }
        (shared, orders)
    }

    /// Plays a file from its start.
    pub fn open(&mut self, path: &str) {
        self.number += 1;
        if self.shared.stopped.load(Relaxed) {
            (self.shared, self.orders) = Self::start(self.shared.volume.load(Relaxed), &self.tell);
        }
        self.shared.at.store(0, Relaxed);
        self.shared.playing.store(true, Relaxed);
        _ = self.orders.send(Order::Open(self.number, path.to_owned()));
    }

    pub fn play(&self, on: bool) {
        self.shared.playing.store(on, Relaxed);
        _ = self.orders.send(Order::Play(on));
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Relaxed)
    }

    pub fn seek(&self, seconds: f64) {
        let seconds = seconds.max(0.0);
        self.shared.at.store((seconds * 1000.0) as u64, Relaxed);
        _ = self.orders.send(Order::Seek(seconds));
    }

    /// In seconds.
    pub fn at(&self) -> f64 {
        self.shared.at.load(Relaxed) as f64 / 1000.0
    }

    pub fn volume(&self, percent: u32) {
        self.shared.volume.store(percent.min(100), Relaxed);
    }
}

impl Drop for Deck {
    fn drop(&mut self) {
        _ = self.orders.send(Order::Close);
    }
}

fn run(s: &Arc<Shared>, orders: &Receiver<Order>, tell: &Sender<News>) {
    let say = |n: News| {
        _ = tell.send(n);
        waker().wake();
    };
    let mut next = None;
    loop {
        let (number, path) = match next.take().map_or_else(|| orders.recv(), Ok) {
            Ok(Order::Open(number, path)) => (number, path),
            Ok(Order::Close) | Err(_) => return,
            Ok(_) => continue,
        };
        let (own, news) = (s.clone(), tell.clone());
        at_panic(move || {
            own.stopped.store(true, Relaxed);
            own.playing.store(false, Relaxed);
            _ = news.send(News::Failed(number, song::damaged().into()));
            waker().wake();
        });
        let done = song::open(&path, |about, source| {
            say(News::Opened(number, about.clone()));
            play(s, orders, &about, source, &say)
        });
        match done.and_then(|d| d) {
            // Something else to do.
            Ok(Some(order)) => next = Some(order),
            Ok(None) => {
                s.playing.store(false, Relaxed);
                say(News::Ended(number));
            }
            Err(e) => {
                s.playing.store(false, Relaxed);
                say(News::Failed(number, e));
            }
        }
    }
}

/// Plays until the end (`None`), or until there is an order that is not for this song.
fn play(s: &Shared, orders: &Receiver<Order>, about: &About, source: &mut dyn Source, say: &dyn Fn(News)) -> Result<Option<Order>, String> {
    let (mut on, mut out, mut some) = (true, None, Vec::new());
    // Seconds of the last jump, and the frames since.
    let (mut from, mut frames) = (0.0, 0u64);
    let now = |from: f64, frames: u64| ((from + frames as f64 / f64::from(about.rate)) * 1000.0) as u64;
    // At most this many samples between two looks at the orders.
    let step = (about.rate as usize / 25).max(1) * about.channels;
    loop {
        let order = if on {
            match orders.try_recv() {
                Ok(o) => Some(o),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Order::Close),
            }
        } else {
            // Gives the sound back to the system after a while.
            match orders.recv_timeout(Duration::from_secs(2)) {
                Ok(o) => Some(o),
                Err(RecvTimeoutError::Timeout) => {
                    out = None;
                    orders.recv().ok().or(Some(Order::Close))
                }
                Err(RecvTimeoutError::Disconnected) => Some(Order::Close),
            }
        };
        match order {
            Some(Order::Play(wanted)) => on = wanted,
            Some(Order::Seek(to)) => {
                // What cannot be moved plays on.
                if let Ok(went) = source.seek(to) {
                    (from, frames) = (went, 0);
                    some.clear();
                }
                s.at.store(now(from, frames), Relaxed);
            }
            Some(other) => return Ok(Some(other)),
            None => {}
        }
        if !on {
            continue;
        }
        if out.is_none() {
            out = Stream::open(about.rate, about.channels as u32).ok();
        }
        if some.is_empty() {
            source.more(&mut some)?;
            if some.is_empty() {
                return Ok(None);
            }
        }
        let rest = some.split_off(step.min(some.len()));
        // Louder is not twice as loud when the number is.
        let gain = (s.volume.load(Relaxed) as f32 / 100.0).powi(2);
        if gain < 1.0 {
            some.iter_mut().for_each(|v| *v = (f32::from(*v) * gain) as i16);
        }
        if out.as_ref().is_none_or(|o| o.write_all(&some).is_err()) {
            (on, out) = (false, None);
            s.playing.store(false, Relaxed);
            say(News::NoSound);
            continue;
        }
        frames += (some.len() / about.channels) as u64;
        some = rest;
        s.at.store(now(from, frames), Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_words_are_said_once() {
        let (tell, hears) = channel();
        std::thread::spawn(move || {
            assert!(!last_words());
            at_panic(move || tell.send(1).unwrap());
            assert!(last_words() && last_words());
        })
        .join()
        .unwrap();
        assert_eq!(hears.iter().collect::<Vec<_>>(), [1]);
    }
}
