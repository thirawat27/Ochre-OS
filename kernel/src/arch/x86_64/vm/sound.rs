//! The sound card that the machine drives, as one of Ochre. Samples go over a line of their own, a
//! period in a frame; the program in the machine (`guest/init/src/sound.rs`) says when it can take
//! more.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use super::linux;
use crate::audio::{self, Driver, Format};
use crate::hal;
use crate::sched::WaitQueue;
use crate::sync::SpinLock;

/// A frame is for everyone on the line, of a kind for experiments at home, and then says what it is.
const HEADER: [u8; 14] = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 2, 0x0c, 0x4e, 0, 0, 3, 0x88, 0xb5];
// To the machine:
const START: u8 = 1;
const SAMPLES: u8 = 2;
const STOP: u8 = 3;
// From it: there is a sound card, and it can take one more period.
const THERE: u8 = 1;
const MORE: u8 = 2;

const RATE: u32 = 48_000;
const CHANNELS: u32 = 2;
const PERIOD: usize = 256;
/// No machine is asked for more ahead than this.
const MOST: usize = 16;

struct Line {
    to: VecDeque<Vec<u8>>,
    there: bool,
    room: usize,
}

static LINE: SpinLock<Line> = SpinLock::named("linux-sound", Line { to: VecDeque::new(), there: false, room: 0 });
static USED: AtomicBool = AtomicBool::new(false);
static ROOM: WaitQueue = WaitQueue::new();

/// The next frame for the machine.
pub fn next() -> Option<Vec<u8>> {
    LINE.lock().to.pop_front()
}

/// What the machine says.
pub fn came(frame: &[u8]) {
    let Some(&what) = frame.strip_prefix(&HEADER[..6]).and_then(|f| f.get(8)) else { return };
    match what {
        THERE => {
            let was = core::mem::replace(&mut LINE.lock().there, true);
            if !was && !audio::present() {
                USED.store(audio::register(Box::new(Sound)), Ordering::Relaxed);
            }
        }
        MORE => {
            let mut l = LINE.lock();
            l.room = (l.room + 1).min(MOST);
            drop(l);
            ROOM.wake_all();
        }
        _ => {}
    }
}

/// Ochre plays through a machine.
pub fn is_used() -> bool {
    USED.load(Ordering::Relaxed)
}

/// The machine is gone.
pub fn gone() {
    *LINE.lock() = Line { to: VecDeque::new(), there: false, room: 0 };
}

fn send(what: u8, data: impl Iterator<Item = u8>) {
    let frame = HEADER.into_iter().chain([what]).chain(data).collect();
    LINE.lock().to.push_back(frame);
    linux::kick();
}

struct Sound;

impl Driver for Sound {
    fn name(&self) -> &'static str {
        "linux"
    }
    fn format(&self) -> Format {
        Format { rate: RATE, channels: CHANNELS }
    }
    fn period_frames(&self) -> usize {
        PERIOD
    }
    fn start(&mut self) -> Result<(), ()> {
        {
            let mut l = LINE.lock();
            if !l.there {
                return Err(());
            }
            l.room = 0;
        }
        send(START, core::iter::empty());
        Ok(())
    }
    fn stop(&mut self) {
        send(STOP, core::iter::empty());
    }
    fn wait_ready(&mut self, timeout_ms: u64) -> usize {
        ROOM.wait_until_timeout(Some(hal::now_ns() + timeout_ms * 1_000_000), || LINE.lock().room > 0);
        LINE.lock().room
    }
    fn submit(&mut self, samples: &[i16]) -> Result<(), ()> {
        {
            let mut l = LINE.lock();
            if !l.there || l.room == 0 {
                return Err(());
            }
            l.room -= 1;
        }
        send(SAMPLES, samples.iter().flat_map(|s| s.to_le_bytes()));
        Ok(())
    }
}
