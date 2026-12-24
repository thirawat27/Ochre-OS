//! The thread that plays. It sleeps while nothing is to be heard.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use alovira::waker;

use crate::synth::{Event, Playing, RATE, Sound, Synth};

/// Samples of one step, 5 ms.
const PART: usize = RATE as usize / 200;
/// Sound that is ready before it is heard. Less would break off, more would come late after a key.
const AHEAD: Duration = Duration::from_millis(40);

pub enum Order {
    Press(u8),
    Release(u8),
    ReleaseAll,
    Sound(Sound),
    Play(Arc<[Event]>),
    Stop,
}

#[derive(Default)]
struct Shared {
    /// The keys that a recording holds down, as in [`Synth::held`].
    held: AtomicU64,
    playing: AtomicBool,
    volume: AtomicU32,
    silent: AtomicBool,
}

pub struct Player {
    orders: Sender<Order>,
    shared: Arc<Shared>,
}

impl Player {
    pub fn new(volume: f32) -> Self {
        let (orders, get) = channel();
        let shared = Arc::new(Shared::default());
        let s = shared.clone();
        std::thread::spawn(move || run(&get, &s));
        let p = Self { orders, shared };
        p.volume(volume);
        p
    }

    pub fn order(&self, o: Order) {
        if let Order::Play(_) = o {
            self.shared.playing.store(true, Relaxed);
        }
        _ = self.orders.send(o);
    }

    pub fn volume(&self, v: f32) {
        self.shared.volume.store(v.to_bits(), Relaxed);
    }

    /// The keys that the recording holds, or nothing when none is played.
    pub fn playing(&self) -> Option<u64> {
        self.shared.playing.load(Relaxed).then(|| self.shared.held.load(Relaxed))
    }

    /// The sound card does not take anything.
    pub fn is_silent(&self) -> bool {
        self.shared.silent.load(Relaxed)
    }
}

fn run(orders: &Receiver<Order>, s: &Shared) {
    let (mut synth, mut playing) = (Synth::default(), None::<Playing>);
    let mut out = None;
    let (mut start, mut written) = (Instant::now(), Duration::ZERO);
    let mut part = [0; PART];
    loop {
        let idle = synth.is_silent() && playing.is_none();
        // Without anything to play it waits here, until the program ends.
        let mut next = if idle { orders.recv().ok() } else { orders.try_recv().ok() };
        if idle && next.is_none() {
            return;
        }
        while let Some(o) = next {
            match o {
                Order::Press(n) => synth.press(n),
                Order::Release(n) => synth.release(n),
                Order::ReleaseAll => synth.release_all(),
                Order::Sound(new) => synth.sound = new,
                Order::Play(events) => playing = Some(Playing::new(events)),
                Order::Stop => {
                    playing = None;
                    synth.release_all();
                }
            }
            next = orders.try_recv().ok();
        }
        if let Some(p) = &mut playing
            && !p.step(&mut synth, PART)
        {
            playing = None;
            synth.release_all();
        }
        let held = if playing.is_some() { synth.held() } else { 0 };
        let changed = s.held.swap(held, Relaxed) != held;
        if s.playing.swap(playing.is_some(), Relaxed) != playing.is_some() || changed {
            waker().wake();
        }
        // Louder is not twice as loud when the number is.
        synth.play(&mut part, f32::from_bits(s.volume.load(Relaxed)).powi(2));
        if out.is_none() {
            out = rt::audio::Stream::open(RATE, 1).ok();
        }
        let good = out.as_ref().is_some_and(|o| o.write_all(&part).is_ok());
        if !good {
            out = None;
        }
        if s.silent.swap(!good, Relaxed) == good {
            waker().wake();
        }
        // Time goes on without a sound card too, so that a recording still moves the keys.
        let now = start.elapsed();
        if now > written {
            (start, written) = (Instant::now(), Duration::ZERO);
        }
        written += Duration::from_secs_f64(PART as f64 / f64::from(RATE));
        if let Some(wait) = written.checked_sub(start.elapsed() + AHEAD) {
            std::thread::sleep(wait);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Waits until the player says so. How long a thread takes depends on what else the computer does.
    fn wait(p: &Player, wanted: Option<u64>) {
        let start = Instant::now();
        while p.playing() != wanted && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(p.playing(), wanted);
    }

    #[test]
    fn a_recording_moves_the_keys_and_ends() {
        let p = Player::new(0.5);
        let events = [Event { at: 0, note: 60, down: true }, Event { at: 400, note: 60, down: false }];
        p.order(Order::Play(events.into()));
        wait(&p, Some(1 << 24));
        wait(&p, None);
        // Stopping in the middle, and stopping when nothing is played.
        let long = [Event { at: 0, note: 60, down: true }, Event { at: 3_600_000, note: 60, down: false }];
        p.order(Order::Play(long.into()));
        p.order(Order::Stop);
        p.order(Order::Stop);
        wait(&p, None);
    }
}
