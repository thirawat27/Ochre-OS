//! The sounds of the system (`/sys/sounds`, made by `tools/sounds/gen.py`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

use abi::config;
use rt::audio::Stream;

const RATE: u32 = 48_000;
/// Samples that are handed over at once, a tenth of a second.
const STEP: usize = RATE as usize / 10 * 2;

/// Names of the sounds for notifications, by the number that the settings keep.
pub const NOTIFY: [&str; 4] = ["notify", "notify-drop", "notify-bell", "notify-wood"];

/// Plays one of the system's sounds once: `notify`, `error`, `done`, `trash`, … Silent when the
/// user has turned the sounds of the system off, or this one.
pub fn play(name: &str) {
    if rt::config_get(config::SOUNDS) != 0 && rt::config_get(config::SOUND_EVENTS) & event_of(name) == event_of(name) {
        let chosen = NOTIFY.get(rt::config_get(config::NOTIFY_SOUND) as usize).filter(|_| name == "notify");
        listen(chosen.unwrap_or(&name));
    }
}

/// The same for somebody who wants to know what it sounds like, whatever the settings say.
pub fn listen(name: &str) {
    let name = name.to_owned();
    _ = thread::Builder::new().spawn(move || sound(&name, &AtomicBool::new(false)));
}

/// The bit of [`config::SOUND_EVENTS`] for a sound, or 0 for one that has none.
fn event_of(name: &str) -> i64 {
    match name {
        "notify" => config::heard::NOTIFICATION,
        "lock" | "unlock" => config::heard::LOCK,
        "error" => config::heard::ERROR,
        "volume" => config::heard::VOLUME,
        "camera" => config::heard::CAMERA,
        "trash" => config::heard::TRASH,
        _ => 0,
    }
}

/// The same, and waits until it is over, for the end of a session.
pub fn play_to_end(name: &str) {
    if rt::config_get(config::SOUNDS) != 0 && rt::audio::info().present != 0 {
        let long = sound(name, &AtomicBool::new(false));
        // What the system still holds.
        thread::sleep(std::time::Duration::from_millis(long.min(300)));
    }
}

/// A sound that repeats until this is dropped, for an alarm the user has set. It also sounds when
/// the sounds of the system are off.
#[derive(Debug)]
#[must_use = "it is silent as soon as this is dropped"]
pub struct Ringing(Arc<AtomicBool>, Option<JoinHandle<()>>);

impl Ringing {
    pub fn start(name: &str) -> Self {
        let (name, quiet) = (name.to_owned(), Arc::new(AtomicBool::new(false)));
        let heard = quiet.clone();
        let player = thread::Builder::new().spawn(move || while !heard.load(Ordering::Relaxed) && sound(&name, &heard) > 0 {});
        Self(quiet, player.ok())
    }
}

impl Drop for Ringing {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
        if let Some(p) = self.1.take() {
            _ = p.join();
        }
    }
}

/// Plays a file until `quiet` is set. Returns how long it is, in milliseconds, or 0 when it cannot
/// be heard.
fn sound(name: &str, quiet: &AtomicBool) -> u64 {
    let Some(samples) = std::fs::read(format!("/sys/sounds/{name}.wav")).ok().and_then(|f| samples(&f)) else {
        rt::println!("sound: cannot read {name}");
        return 0;
    };
    let Ok(out) = Stream::open(RATE, 2) else { return 0 };
    for part in samples.chunks(STEP) {
        if quiet.load(Ordering::Relaxed) || out.write_all(part).is_err() {
            return 0;
        }
    }
    samples.len() as u64 / 2 * 1000 / u64::from(RATE)
}

/// What a file of `gen.py` holds: two channels of 16 bits.
fn samples(file: &[u8]) -> Option<Vec<i16>> {
    let mut rest = file.get(12..)?;
    while let Some((head, body)) = rest.split_at_checked(8) {
        let len = u32::from_le_bytes(head[4..].try_into().ok()?) as usize;
        if &head[..4] == b"data" {
            let data = &body[..len.min(body.len())];
            return Some(data.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect());
        }
        rest = body.get(len.next_multiple_of(2)..)?;
    }
    None
}
