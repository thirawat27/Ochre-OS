//! Kernel log: serial port + ring buffer (read by `dmesg`) + early screen console.

use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::sync::SpinLock;

const RING_SIZE: usize = 128 * 1024;

struct Ring {
    buf: [u8; RING_SIZE],
    /// Total bytes ever written (write position = head % RING_SIZE).
    head: usize,
}

/// How long a panic waits for the line of another CPU.
const LAST_LINE_NS: u64 = 200_000_000;

static RING: SpinLock<Ring> = SpinLock::named("log", Ring { buf: [0; RING_SIZE], head: 0 });

/// When true, log output is also drawn on the framebuffer console.
pub static CONSOLE_ECHO: AtomicBool = AtomicBool::new(true);

struct Writer<'a> {
    ring: &'a mut Ring,
}

impl Write for Writer<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let bytes = s.as_bytes();
        if crate::textmode::serial_logs() {
            // Serial needs CRLF.
            let mut start = 0;
            for (i, &b) in bytes.iter().enumerate() {
                if b == b'\n' {
                    crate::hal::serial_write(&bytes[start..i]);
                    crate::hal::serial_write(b"\r\n");
                    start = i + 1;
                }
            }
            crate::hal::serial_write(&bytes[start..]);
        }
        for &b in bytes {
            let h = self.ring.head % RING_SIZE;
            self.ring.buf[h] = b;
            self.ring.head += 1;
        }
        if CONSOLE_ECHO.load(Ordering::Relaxed) {
            crate::console::write_str(s);
        }
        Ok(())
    }
}

pub fn write_fmt(args: fmt::Arguments) {
    let mut ring = RING.lock();
    if silent() {
        return;
    }
    let mut w = Writer { ring: &mut ring };
    let _ = w.write_fmt(args);
}

/// Prefix with uptime: `[    1.234567]`.
pub fn log_fmt(args: fmt::Arguments) {
    let ns = if crate::time::ready() { crate::hal::now_ns() } else { 0 };
    let mut ring = RING.lock();
    if silent() {
        return;
    }
    let mut w = Writer { ring: &mut ring };
    let _ = write!(w, "[{:5}.{:06}] ", ns / 1_000_000_000, (ns / 1000) % 1_000_000);
    let _ = w.write_fmt(args);
    let _ = w.write_str("\n");
}

/// Copy the log into `out`, returning number of bytes. Oldest data first.
pub fn read(out: &mut [u8]) -> usize {
    let ring = RING.lock();
    let total = ring.head.min(RING_SIZE);
    let n = total.min(out.len());
    // Take the newest `n` bytes.
    let start = ring.head - n;
    for i in 0..n {
        out[i] = ring.buf[(start + i) % RING_SIZE];
    }
    n
}

pub unsafe fn force_unlock() {
    unsafe { RING.force_unlock() };
}

/// CPU id + 1 of the one that writes alone (0 = all do).
static ALONE: AtomicUsize = AtomicUsize::new(0);

/// Whether this CPU has to be silent, because another one reports a panic.
fn silent() -> bool {
    let one = ALONE.load(Ordering::SeqCst);
    one != 0 && one != crate::hal::cpu_id() + 1
}

/// For the panic handler: from now on only this CPU writes. One that is in the middle of a line
/// gets the time to end it, since two that write at once mix up their words, and the report of the
/// panic with them. It may also have been stopped there, or this CPU itself: then the lock is
/// taken away.
///
/// # Safety
/// The other CPUs must have been told to stop.
pub unsafe fn take_over() {
    ALONE.store(crate::hal::cpu_id() + 1, Ordering::SeqCst);
    let clock = crate::time::ready();
    let start = crate::hal::now_ns();
    let mut spins = 0u32;
    while RING.try_lock().is_none() {
        core::hint::spin_loop();
        spins += 1;
        let late = if clock { crate::hal::now_ns() - start > LAST_LINE_NS } else { spins > 10_000_000 };
        if late {
            unsafe { force_unlock() };
            break;
        }
    }
}

#[macro_export]
macro_rules! kprint {
    ($($arg:tt)*) => { $crate::log::write_fmt(format_args!($($arg)*)) };
}

#[macro_export]
macro_rules! kprintln {
    () => { $crate::log::write_fmt(format_args!("\n")) };
    ($($arg:tt)*) => { $crate::log::write_fmt(format_args!("{}\n", format_args!($($arg)*))) };
}

/// Log with a timestamp prefix.
#[macro_export]
macro_rules! klog {
    ($($arg:tt)*) => { $crate::log::log_fmt(format_args!($($arg)*)) };
}
