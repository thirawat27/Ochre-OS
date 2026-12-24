//! Sound Blaster 16 (ISA): one output stream, 44.1 kHz, 16-bit, stereo.
//!
//! Written from Creative's "Sound Blaster Series Hardware Programming Guide"
//! and the 8237A datasheet. The card reads a ring of periods through the ISA
//! DMA controller (channel 5), again and again; how far it is comes from the
//! controller's count register, so no interrupt is needed. ISA has no way to
//! list its devices: the card is looked for at its usual address, and only on
//! machines with no other sound device.

use alloc::boxed::Box;

use crate::arch::port::{inb, outb};
use crate::audio::{Driver, Format};
use crate::drivers::virtio::{DmaBuf, dma_barrier};

const BASE: u16 = 0x220;
const MIXER_INDEX: u16 = BASE + 0x4;
const MIXER_DATA: u16 = BASE + 0x5;
const DSP_RESET: u16 = BASE + 0x6;
const DSP_READ: u16 = BASE + 0xa;
/// Write: a command. Read: bit 7 is set while it is busy.
const DSP_WRITE: u16 = BASE + 0xc;
/// Bit 7: there is something to read.
const DSP_STATUS: u16 = BASE + 0xe;
const ACK_16: u16 = BASE + 0xf;

const MIXER_IRQ: u8 = 0x80;
const MIXER_DMA: u8 = 0x81;

const CMD_RATE: u8 = 0x41;
/// 16-bit output, the buffer again and again, through the FIFO.
const CMD_PLAY: u8 = 0xb6;
const MODE_SIGNED_STEREO: u8 = 0x30;
const CMD_PAUSE: u8 = 0xd5;
const CMD_VERSION: u8 = 0xe1;

// ---- the second 8237A: channels 4 to 7, which move words
const DMA_ADDRESS_5: u16 = 0xc4;
const DMA_COUNT_5: u16 = 0xc6;
const DMA_PAGE_5: u16 = 0x8b;
const DMA_MASK: u16 = 0xd4;
const DMA_MODE: u16 = 0xd6;
const DMA_CLEAR_FLIPFLOP: u16 = 0xd8;
/// Channel 5 (1 there), from memory, again and again, one word at a time.
const DMA_MODE_PLAY: u8 = 0x59;

const RATE: u32 = 44_100;
const PERIOD_FRAMES: usize = 512;
const PERIOD_BYTES: usize = PERIOD_FRAMES * 4;
const PERIODS: usize = 16;
const RING_BYTES: usize = PERIODS * PERIOD_BYTES;
/// Periods kept filled (~90 ms).
const QUEUE: usize = 8;

fn wait(mut ready: impl FnMut() -> bool) -> Option<()> {
    for _ in 0..10_000 {
        if ready() {
            return Some(());
        }
        crate::hal::udelay(10);
    }
    None
}

fn command(byte: u8) -> Option<()> {
    unsafe {
        wait(|| inb(DSP_WRITE) & 0x80 == 0)?;
        outb(DSP_WRITE, byte);
    }
    Some(())
}

fn answer() -> Option<u8> {
    unsafe {
        wait(|| inb(DSP_STATUS) & 0x80 != 0)?;
        Some(inb(DSP_READ))
    }
}

fn reset() -> Option<()> {
    unsafe {
        outb(DSP_RESET, 1);
        crate::hal::udelay(10);
        outb(DSP_RESET, 0);
    }
    (answer()? == 0xaa).then_some(())
}

struct Sb16 {
    ring: DmaBuf,
    /// Periods since the start: filled, and played.
    filled: usize,
    played: usize,
    running: bool,
}

impl Sb16 {
    /// The period that the card reads now.
    fn position(&self) -> usize {
        let count = || unsafe {
            outb(DMA_CLEAR_FLIPFLOP, 0);
            u16::from_le_bytes([inb(DMA_COUNT_5), inb(DMA_COUNT_5)])
        };
        // It goes on between the two halves: the same high byte twice is a good reading.
        let mut left = count();
        for _ in 0..4 {
            let again = count();
            if again >> 8 == left >> 8 {
                break;
            }
            left = again;
        }
        // Words left, less one; it is 0xffff for a moment at the end.
        let words = RING_BYTES / 2;
        (words - 1 - (left as usize).min(words - 1)) * 2 / PERIOD_BYTES
    }

    fn period(&self, i: usize) -> &mut [u8] {
        let at = i % PERIODS * PERIOD_BYTES;
        &mut self.ring.as_mut_slice()[at..at + PERIOD_BYTES]
    }

    /// Takes note of what was played, and leaves silence there.
    fn look(&mut self) {
        unsafe { inb(ACK_16) };
        let new = (self.position() + PERIODS - self.played % PERIODS) % PERIODS;
        for i in self.played..self.played + new {
            self.period(i).fill(0);
        }
        self.played += new;
        // The mixer was late: go on after the one that is being played.
        self.filled = self.filled.max(self.played + 1);
    }

    fn play(&self) -> Option<()> {
        // The controller counts in words, and an address has 7 bits of page and 16 of the rest.
        let address = (self.ring.pa >> 1) as u16;
        let count = (RING_BYTES / 2 - 1) as u16;
        unsafe {
            outb(DMA_MASK, 0x05);
            outb(DMA_CLEAR_FLIPFLOP, 0);
            outb(DMA_MODE, DMA_MODE_PLAY);
            for b in address.to_le_bytes() {
                outb(DMA_ADDRESS_5, b);
            }
            for b in count.to_le_bytes() {
                outb(DMA_COUNT_5, b);
            }
            outb(DMA_PAGE_5, (self.ring.pa >> 16) as u8 & 0xfe);
            outb(DMA_MASK, 0x01);
        }
        let [low, high] = count.to_le_bytes();
        let [rate_low, rate_high] = (RATE as u16).to_le_bytes();
        [CMD_RATE, rate_high, rate_low, CMD_PLAY, MODE_SIGNED_STEREO, low, high].into_iter().try_for_each(command)
    }
}

impl Driver for Sb16 {
    fn name(&self) -> &'static str {
        "sb16"
    }
    fn format(&self) -> Format {
        Format { rate: RATE, channels: 2 }
    }
    fn period_frames(&self) -> usize {
        PERIOD_FRAMES
    }

    fn start(&mut self) -> Result<(), ()> {
        self.ring.as_mut_slice().fill(0);
        (self.filled, self.played, self.running) = (0, 0, false);
        reset().ok_or(())
    }

    fn stop(&mut self) {
        let _ = command(CMD_PAUSE);
        unsafe { outb(DMA_MASK, 0x05) };
        self.running = false;
    }

    fn wait_ready(&mut self, timeout_ms: u64) -> usize {
        let deadline = crate::hal::now_ns() + timeout_ms * 1_000_000;
        loop {
            if self.running {
                self.look();
            }
            let free = QUEUE.saturating_sub(self.filled - self.played);
            if free > 0 || crate::hal::now_ns() >= deadline {
                return free;
            }
            crate::sched::sleep_ms(2);
        }
    }

    fn submit(&mut self, samples: &[i16]) -> Result<(), ()> {
        let to = self.period(self.filled);
        to.fill(0);
        for (to, s) in to.as_chunks_mut().0.iter_mut().zip(samples) {
            *to = s.to_le_bytes();
        }
        self.filled += 1;
        dma_barrier();
        if !self.running && self.filled >= 2 {
            self.play().ok_or(())?;
            self.running = true;
        }
        Ok(())
    }
}

/// Look for the card, if there is no sound device yet.
pub fn probe() {
    if crate::audio::present() || reset().is_none() || command(CMD_VERSION).is_none() {
        return;
    }
    let (Some(major), Some(minor)) = (answer(), answer()) else { return };
    if major != 4 {
        klog!("sb16: a Sound Blaster with DSP {}.{:02}, which cannot play 16 bits", major, minor);
        return;
    }
    unsafe {
        // Interrupt 5 and DMA channel 5 (and 1, for 8 bits, which is not used).
        outb(MIXER_INDEX, MIXER_IRQ);
        outb(MIXER_DATA, 0x02);
        outb(MIXER_INDEX, MIXER_DMA);
        outb(MIXER_DATA, 0x22);
    }
    // ISA reaches the first 16 MiB, and a transfer stays within 128 KiB.
    let Some(ring) = DmaBuf::aligned(RING_BYTES, RING_BYTES).filter(|r| r.pa + RING_BYTES <= 16 << 20) else {
        klog!("sb16: no memory that the card reaches");
        return;
    };
    klog!("sb16: DSP {}.{:02} at {:#x}", major, minor, BASE);
    crate::audio::register(Box::new(Sb16 { ring, filled: 0, played: 0, running: false }));
}
