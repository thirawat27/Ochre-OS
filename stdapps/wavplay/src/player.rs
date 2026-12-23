//! The thread that hands the sound to the system, and what comes after a file.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use alovira::waker;

use crate::wav::Wav;

#[derive(Default)]
struct Shared {
    wav: Mutex<Option<Arc<Wav>>>,
    /// The next frame to play.
    at: AtomicUsize,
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
        let s = Arc::new(Shared { volume: AtomicU32::new(100), ..Shared::default() });
        let own = s.clone();
        thread::spawn(move || run(&own));
        Self(s)
    }

    pub fn load(&self, wav: Option<Arc<Wav>>) {
        self.0.playing.store(false, Relaxed);
        let mut now = self.0.wav.lock().unwrap_or_else(PoisonError::into_inner);
        *now = wav;
        self.0.at.store(0, Relaxed);
        self.0.ended.store(false, Relaxed);
    }

    pub fn at(&self) -> usize {
        self.0.at.load(Relaxed)
    }

    pub fn seek(&self, frame: usize) {
        self.0.at.store(frame, Relaxed);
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
    while !s.quit.load(Relaxed) {
        let wav = s.wav.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let Some(wav) = wav.filter(|_| s.playing.load(Relaxed)) else {
            thread::sleep(Duration::from_millis(30));
            continue;
        };
        if out.as_ref().is_none_or(|o| (o.0, o.1) != (wav.rate, wav.channels)) {
            out = rt::audio::Stream::open(wav.rate, wav.channels as u32).ok().map(|o| (wav.rate, wav.channels, o));
        }
        let from = s.at.load(Relaxed);
        if from >= wav.frames() {
            s.playing.store(false, Relaxed);
            s.at.store(0, Relaxed);
            s.ended.store(true, Relaxed);
            waker().wake();
            continue;
        }
        // About 20 ms at once. Louder is not twice as loud when the number is.
        let to = (from + (wav.rate as usize / 50).max(1)).min(wav.frames());
        let gain = (s.volume.load(Relaxed) as f32 / 100.0).powi(2);
        let done = out.as_ref().is_some_and(|o| o.2.write_all(&wav.samples(from..to, gain)).is_ok());
        if done {
            // Unless the user went elsewhere meanwhile.
            _ = s.at.compare_exchange(from, to, Relaxed, Relaxed);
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
