//! The PC speaker: one tone at a time, made by channel 2 of the timer (8254).

use core::ops::RangeInclusive;
use core::sync::atomic::{AtomicBool, Ordering};

use crate::arch::port::{inb, outb};
use abi::err;

const TIMER_HZ: u32 = 1_193_182;
const TIMER_2: u16 = 0x42;
const TIMER_MODE: u16 = 0x43;
/// Channel 2, both bytes, a square wave.
const SQUARE_WAVE_2: u8 = 0xb6;
const CONTROL: u16 = 0x61;
/// The timer runs, and the speaker follows it.
const ON: u8 = 3;

const HZ: RangeInclusive<u32> = 20..=20_000;
const MS: RangeInclusive<u32> = 1..=5_000;

static BUSY: AtomicBool = AtomicBool::new(false);

/// Sound for so long, and return after it. `EBUSY` while another tone is heard.
pub fn beep(hz: u32, ms: u32) -> Result<(), isize> {
    if !HZ.contains(&hz) || !MS.contains(&ms) {
        return Err(-err::EINVAL);
    }
    if BUSY.swap(true, Ordering::Acquire) {
        return Err(-err::EBUSY);
    }
    let [low, high] = ((TIMER_HZ / hz) as u16).to_le_bytes();
    unsafe {
        outb(TIMER_MODE, SQUARE_WAVE_2);
        outb(TIMER_2, low);
        outb(TIMER_2, high);
        outb(CONTROL, inb(CONTROL) | ON);
    }
    crate::sched::sleep_ms(ms as u64);
    unsafe { outb(CONTROL, inb(CONTROL) & !ON) };
    BUSY.store(false, Ordering::Release);
    Ok(())
}

/// What is written to `/dev/speaker`: the frequency and the milliseconds, as text.
pub fn write(text: &[u8]) -> Result<(), isize> {
    let text = core::str::from_utf8(text).map_err(|_| -err::EINVAL)?;
    let mut numbers = text.split_whitespace().map(|n| n.parse().map_err(|_| -err::EINVAL));
    match (numbers.next(), numbers.next(), numbers.next()) {
        (Some(hz), Some(ms), None) => beep(hz?, ms?),
        _ => Err(-err::EINVAL),
    }
}
