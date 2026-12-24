//! The text mode: Ochre without its window server and desktop.
//!
//! The kernel then draws nothing itself. The screen, the keyboard and the serial port belong to
//! root's programs, as the files `/dev/screen`, `/dev/keys` and `/dev/serial`, and init starts
//! `console` (see `userland/shell/terminal`) in place of the desktop.
//!
//! The mode is chosen with `mode=text` or `mode=desktop` on the kernel's command line, else by
//! the file that `mode` writes. A computer without a screen has only the text mode, and so has a
//! system that was installed without the desktop. `serial` on the command line adds a login on the
//! serial port.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use abi::{Rect, err, ev};
use gfx::Px;

use crate::fs::FsResult;
use crate::input::{self, InputEvent};
use crate::sched::{self, Mutex, WaitQueue};
use crate::wm::display::Display;

/// Written by `mode`, in the system folder ([`crate::fs::private`]).
const FILE: &str = "mode";
const EVENT: usize = size_of::<abi::Event>();

/// So many times in a row a console may end right after its start.
const MOST_FAILED: u32 = 5;

static ON: AtomicBool = AtomicBool::new(false);
static SERIAL: AtomicBool = AtomicBool::new(false);
static SCREEN: Mutex<Option<Screen>> = Mutex::new(None);
static KEYS: WaitQueue = WaitQueue::new();
/// Somebody types on the serial port: the log stays away from it.
static SERIAL_TAKEN: AtomicBool = AtomicBool::new(false);

struct Screen {
    display: Box<dyn Display>,
    /// The first one that has a screen.
    output: u32,
    /// All of what is shown, in the colors that displays take.
    picture: Vec<Px>,
}

/// Chooses the mode. Files can be read by now.
pub fn configure(cmdline: &str) {
    let word = |w: &str| cmdline.split_whitespace().any(|c| c == w);
    let saved = || crate::fs::private::read(FILE).is_ok_and(|b| b.trim_ascii() == b"text");
    // Repairing and installing are done in windows.
    let windows = word("mode=desktop") || word("recovery") || word("install");
    ON.store(!has_desktop() || !windows && (word("mode=text") || saved()), Ordering::Relaxed);
    SERIAL.store(word("serial"), Ordering::Relaxed);
}

/// Whether the desktop is in this system.
fn has_desktop() -> bool {
    crate::fs::stat("/sys/system").is_ok()
}

pub fn active() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Keeps the screen for programs. `None`: this computer has none.
pub fn start(screen: Option<Box<dyn Display>>) {
    ON.store(true, Ordering::Relaxed);
    if screen.is_none() {
        SERIAL.store(true, Ordering::Relaxed);
    }
    crate::log::CONSOLE_ECHO.store(false, Ordering::Relaxed);
    klog!("text mode: screen {}, serial {}", screen.as_ref().map_or("none", |s| s.name()), if SERIAL.load(Ordering::Relaxed) { "on" } else { "off" });
    *SCREEN.lock() = screen.map(|display| {
        let (w, h) = display.size();
        Screen { output: display.outputs().first().map_or(0, |o| o.0), display, picture: alloc::vec![0; w as usize * h as usize] }
    });
}

/// Runs the logins, until the one of the screen says that the desktop shall start.
pub fn run() {
    if SERIAL.load(Ordering::Relaxed) {
        sched::spawn_kernel("serial", || {
            keep("--serial");
        });
    }
    if SCREEN.lock().is_none() {
        // Nothing is left to do: the serial port has its own thread.
        return;
    }
    keep("--screen");
    while !has_desktop() {
        // There is nothing else to go on with.
        keep("--screen");
    }
    ON.store(false, Ordering::Relaxed);
    if let Some(screen) = SCREEN.lock().take() {
        klog!("text mode: the desktop takes the screen");
        while input::pop().is_some() {}
        crate::wm::init(screen.display);
    }
}

/// Runs a console, again and again if it crashes, until it ends well or does not even start.
fn keep(which: &str) {
    let mut failed = 0;
    while failed < MOST_FAILED {
        let began = crate::hal::now_ns();
        let opts = crate::proc::SpawnOpts { cred: Some(crate::users::Cred::ROOT), ..Default::default() };
        match crate::proc::spawn_ex("/sys/apps/console", &[which.into()], 0, opts) {
            Ok(pid) => {
                let code = crate::proc::wait(pid, None);
                klog!("init: console {which} exited ({code:?})");
                if code == Ok(0) {
                    return;
                }
            }
            Err(e) => klog!("init: cannot start the console: {}", err::name(e)),
        }
        failed = if crate::hal::now_ns() - began < 5_000_000_000 { failed + 1 } else { 0 };
        sched::sleep_ms(500);
    }
    klog!("init: console {which} does not work");
}

// ---- /dev/screen ----

/// What reading the file gives: `WIDTH HEIGHT`.
pub fn screen_size() -> FsResult<Vec<u8>> {
    let (w, h) = SCREEN.lock().as_ref().ok_or(-err::ENODEV)?.display.size();
    Ok(alloc::format!("{w} {h}\n").into_bytes())
}

/// Pixels (`0xRRGGBB`, 4 bytes each) from the byte `off` on, row after row.
pub fn draw(off: u64, data: &[u8]) -> FsResult<usize> {
    if !off.is_multiple_of(4) || !data.len().is_multiple_of(4) {
        return Err(-err::EINVAL);
    }
    let mut g = SCREEN.lock();
    let Screen { display, output, picture } = g.as_mut().ok_or(-err::ENODEV)?;
    let (pixels, w) = (data.as_chunks::<4>().0, display.size().0 as usize);
    let first = usize::try_from(off / 4).map_err(|_| -err::ENOSPC)?;
    let end = first.checked_add(pixels.len()).ok_or(-err::ENOSPC)?;
    let Some(part) = picture.get_mut(first..end).filter(|p| !p.is_empty()) else {
        return if pixels.is_empty() { Ok(0) } else { Err(-err::ENOSPC) };
    };
    for (to, p) in part.iter_mut().zip(pixels) {
        *to = gfx::color::hex(u32::from_le_bytes(*p) & 0xff_ffff);
    }
    let (y, last) = (first / w, (end - 1) / w);
    // Several rows are shown whole: the rest of them is as it was.
    let (x, wide) = if y == last { (first % w, end - first) } else { (0, w) };
    display.present(*output, picture, w, Rect::new(x as i32, y as i32, wide as i32, (last + 1 - y) as i32));
    display.flush();
    Ok(data.len())
}

// ---- /dev/keys ----

/// Input arrived.
pub fn input_ready() {
    KEYS.wake_all();
}

/// Waits for keys: whole `Event`s, as windows get them.
pub fn read_keys(buf: &mut [u8]) -> FsResult<usize> {
    if buf.len() < EVENT {
        return Err(-err::EINVAL);
    }
    let mut n = 0;
    let take = || {
        while n + EVENT <= buf.len()
            && let Some(e) = input::pop()
        {
            if let InputEvent::Key { code, pressed, mods, ch } = e {
                let kind = if pressed { ev::KEY_DOWN } else { ev::KEY_UP };
                let e = abi::Event { kind, mods, code, ch, ..Default::default() };
                buf[n..n + EVENT].copy_from_slice(unsafe { core::slice::from_raw_parts((&raw const e).cast(), EVENT) });
                n += EVENT;
            }
        }
        n > 0
    };
    wait(take)?;
    Ok(n)
}

fn wait(mut ready: impl FnMut() -> bool) -> FsResult<()> {
    let mut got = false;
    KEYS.wait_until_timeout(None, || {
        got = ready();
        got || crate::signal::deliverable()
    });
    if got { Ok(()) } else { Err(-err::EINTR) }
}

// ---- /dev/serial ----

/// Whether the log may be written to the serial port.
pub fn serial_logs() -> bool {
    !SERIAL_TAKEN.load(Ordering::Relaxed)
}

/// Something is so wrong that everybody has to hear it.
pub fn free_serial() {
    SERIAL_TAKEN.store(false, Ordering::Relaxed);
}

/// Waits for bytes. The port is asked, often while somebody types and seldom when not.
pub fn read_serial(buf: &mut [u8]) -> FsResult<usize> {
    SERIAL_TAKEN.store(true, Ordering::Relaxed);
    if buf.is_empty() {
        return Ok(0);
    }
    let mut quiet = 0u32;
    loop {
        let mut n = 0;
        while n < buf.len()
            && let Some(b) = crate::hal::serial_read()
        {
            buf[n] = b;
            n += 1;
        }
        if n > 0 {
            return Ok(n);
        }
        if crate::signal::deliverable() {
            return Err(-err::EINTR);
        }
        quiet = quiet.saturating_add(1);
        sched::sleep_ms(if quiet < 500 { 1 } else { 10 });
    }
}
