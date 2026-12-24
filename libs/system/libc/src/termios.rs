//! `termios.h` (POSIX) on the modes that Ochre's terminals have: `ICANON`, `ECHO`, `ISIG`,
//! `ICRNL` and `ONLCR` do something. The other flags read as what the terminal does and setting
//! them changes nothing, and the control characters are fixed.
//!
//! `VMIN` 0 with `VTIME`, which editors use to wait for a key only for a while, is done here in
//! `read`, for this program alone: the kernel's terminal waits for a byte.

use core::ffi::{c_int, c_uint};
use core::sync::atomic::{AtomicI32, Ordering};

use crate::{EBADF, EINVAL, set_errno, sysret};
use rt::pty;
use rt::sys::{self, call3};

type Bits = u32;

const ICRNL: Bits = 0o400;
const OPOST: Bits = 0o1;
const ONLCR: Bits = 0o4;
const CS8: Bits = 0o60;
const CREAD: Bits = 0o200;
const CLOCAL: Bits = 0o4000;
const ISIG: Bits = 0o1;
const ICANON: Bits = 0o2;
const ECHO: Bits = 0o10;
const ECHOE: Bits = 0o20;
const ECHOK: Bits = 0o40;

const VINTR: usize = 0;
const VQUIT: usize = 1;
const VERASE: usize = 2;
const VKILL: usize = 3;
const VEOF: usize = 4;
const VTIME: usize = 5;
const VMIN: usize = 6;
const NCCS: usize = 32;

const B38400: c_uint = 0o17;

#[repr(C)]
pub struct termios {
    iflag: Bits,
    oflag: Bits,
    cflag: Bits,
    lflag: Bits,
    cc: [u8; NCCS],
    ispeed: c_uint,
    ospeed: c_uint,
}

/// Tenths of a second that `read` waits for a key, -1 for as long as it takes.
static KEY_WAIT: AtomicI32 = AtomicI32::new(-1);

/// Waits as long as `VTIME` says; false: nothing came, and `read` gives 0.
pub(crate) fn has_input(fd: c_int) -> bool {
    let wait = KEY_WAIT.load(Ordering::Relaxed);
    wait < 0 || !pty::is_terminal(fd as usize) || readable(fd, wait as usize * 100)
}

fn readable(fd: c_int, ms: usize) -> bool {
    let mut p = abi::PollFd { fd, events: abi::poll::IN, revents: 0 };
    // A signal: `read` finds out.
    call3(sys::POLL, &mut p as *mut _ as usize, 1, ms) != 0
}

/// The kernel's mode bits of terminal `fd`, or -1 with `ENOTTY` or `EBADF`.
fn mode(fd: c_int) -> Option<usize> {
    if fd < 0 {
        set_errno(EBADF);
        return None;
    }
    pty::mode(fd as usize).map_err(sysret).ok()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcgetattr(fd: c_int, out: *mut termios) -> c_int {
    let Some(m) = mode(fd) else { return -1 };
    let on = |bit: usize, flags: Bits| if m & bit != 0 { flags } else { 0 };
    let mut cc = [0; NCCS];
    (cc[VINTR], cc[VQUIT], cc[VERASE], cc[VKILL], cc[VEOF]) = (3, 28, 127, 21, 4);
    let wait = KEY_WAIT.load(Ordering::Relaxed);
    (cc[VMIN], cc[VTIME]) = if wait < 0 { (1, 0) } else { (0, wait as u8) };
    let t = termios {
        iflag: on(pty::ICRNL, ICRNL),
        oflag: on(pty::ONLCR, OPOST | ONLCR),
        cflag: CS8 | CREAD | CLOCAL,
        lflag: on(pty::ISIG, ISIG) | on(pty::ICANON, ICANON) | on(pty::ECHO, ECHO) | if m & pty::ICANON != 0 { on(pty::ECHO, ECHOE | ECHOK) } else { 0 },
        cc,
        ispeed: B38400,
        ospeed: B38400,
    };
    unsafe { out.write(t) };
    0
}

const TCSANOW: c_int = 0;
const TCSAFLUSH: c_int = 2;

/// What is written is with the terminal at once, so `TCSADRAIN` is `TCSANOW`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcsetattr(fd: c_int, when: c_int, t: *const termios) -> c_int {
    if !(TCSANOW..=TCSAFLUSH).contains(&when) {
        set_errno(EINVAL);
        return -1;
    }
    let Some(old) = mode(fd) else { return -1 };
    let t = unsafe { &*t };
    let of = |set: bool, bit: usize| if set { bit } else { 0 };
    let known = pty::ICRNL | pty::ONLCR | pty::ISIG | pty::ICANON | pty::ECHO;
    let new = (old & !known)
        | of(t.iflag & ICRNL != 0, pty::ICRNL)
        | of(t.oflag & (OPOST | ONLCR) == OPOST | ONLCR, pty::ONLCR)
        | of(t.lflag & ISIG != 0, pty::ISIG)
        | of(t.lflag & ICANON != 0, pty::ICANON)
        | of(t.lflag & ECHO != 0, pty::ECHO);
    if when == TCSAFLUSH {
        discard(fd);
    }
    if let Err(e) = pty::set_mode(fd as usize, new) {
        return sysret(e) as c_int;
    }
    let waits = t.lflag & ICANON != 0 || t.cc[VMIN] != 0;
    KEY_WAIT.store(if waits { -1 } else { t.cc[VTIME] as i32 }, Ordering::Relaxed);
    0
}

/// Throws away what was typed and not read, as far as `read` would give it now.
fn discard(fd: c_int) {
    let mut b = [0u8; 256];
    while readable(fd, 0) && call3(sys::READ, fd as usize, b.as_mut_ptr() as usize, b.len()) > 0 {}
}

const TCIFLUSH: c_int = 0;
const TCIOFLUSH: c_int = 2;

#[unsafe(no_mangle)]
pub extern "C" fn tcflush(fd: c_int, what: c_int) -> c_int {
    if !(TCIFLUSH..=TCIOFLUSH).contains(&what) {
        set_errno(EINVAL);
        return -1;
    }
    if mode(fd).is_none() {
        return -1;
    }
    // What was written is not here any more.
    if what == TCIFLUSH || what == TCIOFLUSH {
        discard(fd);
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn tcdrain(fd: c_int) -> c_int {
    if mode(fd).is_some() { 0 } else { -1 }
}

/// A break is for serial lines; elsewhere it does nothing.
#[unsafe(no_mangle)]
pub extern "C" fn tcsendbreak(fd: c_int, _duration: c_int) -> c_int {
    tcdrain(fd)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cfmakeraw(t: *mut termios) {
    let t = unsafe { &mut *t };
    t.iflag = 0;
    t.oflag &= !OPOST;
    t.lflag &= !(ISIG | ICANON | ECHO | ECHOE | ECHOK);
    (t.cc[VMIN], t.cc[VTIME]) = (1, 0);
}

// Speeds are kept in the structure and mean nothing to a terminal without a line.

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cfgetispeed(t: *const termios) -> c_uint {
    unsafe { (*t).ispeed }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cfgetospeed(t: *const termios) -> c_uint {
    unsafe { (*t).ospeed }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cfsetispeed(t: *mut termios, speed: c_uint) -> c_int {
    unsafe { (*t).ispeed = speed };
    0
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cfsetospeed(t: *mut termios, speed: c_uint) -> c_int {
    unsafe { (*t).ospeed = speed };
    0
}
