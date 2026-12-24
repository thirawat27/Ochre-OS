//! The thread that hands the sound to the system, and what comes after a file.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use alovira::waker;

use crate::song::Song;

/// There is no place to go to.
const NOWHERE: u64 = u64::MAX;

#[derive(Default)]
struct Shared {
    /// What to play from now on, until the thread has taken it.
    next: Mutex<Option<Option<Song>>>,
    /// The next frame to play.
    at: AtomicU64,
    /// The frame to go to, or [`NOWHERE`].
    wish: AtomicU64,
    playing: AtomicBool,
    /// From 0 to 100.
    volume: AtomicU32,
    /// The file came to its end.
    ended: AtomicBool,
    failed: AtomicBool,
    quit: AtomicBool,
}

pub struct Player(Arc<Shared>);

impl Player {
    pub fn new() -> Self {
        let s = Arc::new(Shared { volume: AtomicU32::new(100), wish: AtomicU64::new(NOWHERE), ..Shared::default() });
        let own = s.clone();
        thread::spawn(move || run(&own));
        Self(s)
    }

    pub fn load(&self, song: Option<Song>) {
        self.0.playing.store(false, Relaxed);
        let mut next = self.0.next.lock().unwrap_or_else(PoisonError::into_inner);
        *next = Some(song);
        self.0.at.store(0, Relaxed);
        self.0.wish.store(NOWHERE, Relaxed);
        self.0.ended.store(false, Relaxed);
    }

    pub fn at(&self) -> u64 {
        let wish = self.0.wish.load(Relaxed);
        if wish == NOWHERE { self.0.at.load(Relaxed) } else { wish }
    }

    pub fn seek(&self, frame: u64) {
        self.0.wish.store(frame, Relaxed);
    }

    pub fn is_playing(&self) -> bool {
        self.0.playing.load(Relaxed)
    }

    pub fn play(&self, on: bool) {
        self.0.failed.store(false, Relaxed);
        self.0.playing.store(on, Relaxed);
    }

    pub fn volume(&self, percent: u32) {
        self.0.volume.store(percent.min(100), Relaxed);
    }

    /// Whether the file came to its end since the last question.
    pub fn take_end(&self) -> bool {
        self.0.ended.swap(false, Relaxed)
    }

    pub fn has_failed(&self) -> bool {
        self.0.failed.load(Relaxed)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.0.quit.store(true, Relaxed);
    }
}

fn run(s: &Shared) {
    let mut out: Option<(u32, usize, rt::audio::Stream)> = None;
    let mut song: Option<Song> = None;
    // Samples that are decoded already.
    let mut some: Vec<i16> = Vec::new();
    while !s.quit.load(Relaxed) {
        {
            let mut next = s.next.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(n) = next.take() {
                song = n;
                some.clear();
            }
        }
        let Some(now) = song.as_mut().filter(|_| s.playing.load(Relaxed)) else {
            thread::sleep(Duration::from_millis(30));
            continue;
        };
        let wish = s.wish.load(Relaxed);
        if wish != NOWHERE {
            some.clear();
            // A file that is gone ends below.
            now.seek(wish);
            s.at.store(wish, Relaxed);
            // Unless the user went elsewhere meanwhile.
            if s.wish.compare_exchange(wish, NOWHERE, Relaxed, Relaxed).is_err() {
                continue;
            }
        }
        if out.as_ref().is_none_or(|o| (o.0, o.1) != (now.rate, now.channels)) {
            out = rt::audio::Stream::open(now.rate, now.channels as u32).ok().map(|o| (now.rate, now.channels, o));
        }
        // About 20 ms at once.
        let part = (now.rate as usize / 50).max(1) * now.channels;
        while some.len() < part && now.more(&mut some) {}
        if some.is_empty() {
            now.seek(0);
            s.playing.store(false, Relaxed);
            s.at.store(0, Relaxed);
            s.ended.store(true, Relaxed);
            waker().wake();
            continue;
        }
        // Louder is not twice as loud when the number is.
        let gain = (s.volume.load(Relaxed) as f32 / 100.0).powi(2);
        let part: Vec<i16> = some.drain(..part.min(some.len())).map(|v| (f32::from(v) * gain) as i16).collect();
        if out.as_ref().is_some_and(|o| o.2.write_all(&part).is_ok()) {
            s.at.fetch_add((part.len() / now.channels) as u64, Relaxed);
        } else {
            out = None;
            s.failed.store(true, Relaxed);
            s.playing.store(false, Relaxed);
            waker().wake();
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

impl Repeat {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

/// What comes `by` places after `now`, in an order of `len` files. `ended`: nobody asked for it,
/// the file came to its end.
pub fn following(now: usize, by: isize, len: usize, repeat: Repeat, ended: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    if ended && repeat == Repeat::One {
        return Some(now);
    }
    let next = now as isize + by;
    let is_there = (0..len as isize).contains(&next);
    (is_there || !ended || repeat == Repeat::All).then(|| next.rem_euclid(len as isize) as usize)
}

/// The numbers below `len`, mixed, with `first` in front.
pub fn mixed(len: usize, first: usize, mut seed: u64) -> Vec<usize> {
    let mut all: Vec<usize> = (0..len).filter(|i| *i != first).collect();
    seed |= 1;
    for i in (1..all.len()).rev() {
        // Xorshift is random enough for music.
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        all.swap(i, (seed % (i as u64 + 1)) as usize);
    }
    if first < len {
        all.insert(0, first);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_ends_unless_it_repeats() {
        assert_eq!(following(1, 1, 3, Repeat::Off, true), Some(2));
        assert_eq!(following(2, 1, 3, Repeat::Off, true), None);
        assert_eq!(following(2, 1, 3, Repeat::All, true), Some(0));
        assert_eq!(following(2, 1, 3, Repeat::One, true), Some(2));
        assert_eq!(
            [following(2, 1, 3, Repeat::Off, false), following(0, -1, 3, Repeat::One, false), following(0, 1, 0, Repeat::All, true)],
            [Some(0), Some(2), None]
        );
    }

    #[test]
    fn mixing_loses_nothing() {
        let m = mixed(20, 7, 12345);
        assert_eq!(m[0], 7);
        assert_ne!(m, (0..20).collect::<Vec<_>>());
        let mut s = m;
        s.sort_unstable();
        assert_eq!(s, (0..20).collect::<Vec<_>>());
        assert!(mixed(0, 0, 0).is_empty());
    }
}
