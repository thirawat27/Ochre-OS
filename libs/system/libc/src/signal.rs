//! `signal.h` (C11 7.14, POSIX): handlers, blocking, sending. Signal
//! numbers are Ochre's, which are the usual ones (SIGINT 2, SIGTERM 15, ...).
//! A `sigset_t` is a 64-bit mask with bit `n` for signal `n`.
//!
//! `sigaction` honours `sa_handler` and `sa_mask` is ignored (the kernel
//! blocks only the signal being handled while its handler runs); the
//! `SA_*` flags are accepted and have no effect. Stopping signals and
//! `SIGKILL` cannot be caught, as everywhere.

use core::ffi::c_int;

use crate::time::timeval;
use crate::{EINVAL, set_errno, sysret};
use rt::sys::{self, call2, call3};

pub type sigset_t = u64;
pub(crate) type Handler = usize;

const SIG_ERR: Handler = usize::MAX;
const MAX: c_int = abi::sig::MAX as c_int;

fn valid(s: c_int) -> bool {
    (1..=MAX).contains(&s)
}

pub(crate) fn set_handler(s: c_int, h: Handler) -> Result<Handler, ()> {
    if !valid(s) {
        set_errno(EINVAL);
        return Err(());
    }
    let r = sysret(call3(sys::SIG_ACTION, s as usize, h, rt::signal::restorer()));
    if r < 0 { Err(()) } else { Ok(r as Handler) }
}

#[unsafe(no_mangle)]
pub extern "C" fn signal(s: c_int, h: Handler) -> Handler {
    set_handler(s, h).unwrap_or(SIG_ERR)
}

#[repr(C)]
pub struct sigaction {
    sa_handler: Handler,
    sa_mask: sigset_t,
    sa_flags: c_int,
    sa_restorer: usize,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigaction(s: c_int, act: *const sigaction, old: *mut sigaction) -> c_int {
    if !valid(s) {
        set_errno(EINVAL);
        return -1;
    }
    let prev = if act.is_null() {
        // Read the handler by setting it back to what it was.
        let Ok(p) = set_handler(s, abi::sig::DFL) else { return -1 };
        if set_handler(s, p).is_err() {
            return -1;
        }
        p
    } else {
        match set_handler(s, unsafe { (*act).sa_handler }) {
            Ok(p) => p,
            Err(()) => return -1,
        }
    };
    if !old.is_null() {
        unsafe { *old = sigaction { sa_handler: prev, sa_mask: 0, sa_flags: 0, sa_restorer: 0 } };
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigprocmask(how: c_int, set: *const sigset_t, old: *mut sigset_t) -> c_int {
    let (how, mask) = if set.is_null() {
        (abi::sig::BLOCK, 0)
    } else {
        let h = match how {
            0 => abi::sig::BLOCK,
            1 => abi::sig::UNBLOCK,
            2 => abi::sig::SETMASK,
            _ => {
                set_errno(EINVAL);
                return -1;
            }
        };
        (h, unsafe { *set })
    };
    let r = sysret(call2(sys::SIG_MASK, how, mask as usize));
    if r < 0 {
        return -1;
    }
    if !old.is_null() {
        unsafe { *old = r as u64 };
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_sigmask(how: c_int, set: *const sigset_t, old: *mut sigset_t) -> c_int {
    if unsafe { sigprocmask(how, set, old) } < 0 { crate::errno() } else { 0 }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigemptyset(s: *mut sigset_t) -> c_int {
    unsafe { *s = 0 };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigfillset(s: *mut sigset_t) -> c_int {
    unsafe { *s = !1 };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigaddset(s: *mut sigset_t, n: c_int) -> c_int {
    if !valid(n) {
        set_errno(EINVAL);
        return -1;
    }
    unsafe { *s |= 1 << n };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigdelset(s: *mut sigset_t, n: c_int) -> c_int {
    if !valid(n) {
        set_errno(EINVAL);
        return -1;
    }
    unsafe { *s &= !(1 << n) };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigismember(s: *const sigset_t, n: c_int) -> c_int {
    if !valid(n) {
        set_errno(EINVAL);
        return -1;
    }
    (unsafe { *s } >> n & 1) as c_int
}

#[unsafe(no_mangle)]
pub extern "C" fn kill(pid: c_int, s: c_int) -> c_int {
    // Process groups (pid 0 or below) do not exist.
    if pid <= 0 {
        set_errno(abi::err::ESRCH as c_int);
        return -1;
    }
    if s != 0 && !valid(s) {
        set_errno(EINVAL);
        return -1;
    }
    sysret(call2(sys::SIG_SEND, pid as usize, s as usize)) as c_int
}

#[unsafe(no_mangle)]
pub extern "C" fn raise(s: c_int) -> c_int {
    kill(rt::proc::getpid() as c_int, s)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn psignal(s: c_int, msg: *const core::ffi::c_char) {
    let m = unsafe { crate::cstr(crate::string::strsignal(s)) };
    let pre = unsafe { crate::cstr(msg) };
    if pre.is_empty() {
        crate::stdio::err_line(&[m]);
    } else {
        crate::stdio::err_line(&[pre, b": ", m]);
    }
}

// ---- the timer (`alarm`, and `setitimer` of `sys/time.h`) --------------------------------------

/// Sets the process's timer; what it was.
fn timer(new: Option<abi::Timer>) -> Option<abi::Timer> {
    let mut old = abi::Timer::default();
    let new = new.as_ref().map_or(0, |t| t as *const _ as usize);
    (sysret(call2(sys::ITIMER, new, &mut old as *mut _ as usize)) >= 0).then_some(old)
}

/// Gives the seconds that an earlier alarm still had, at least 1.
#[unsafe(no_mangle)]
pub extern "C" fn alarm(secs: core::ffi::c_uint) -> core::ffi::c_uint {
    let old = timer(Some(abi::Timer { value: secs as u64 * 1_000_000_000, interval: 0 }));
    old.map_or(0, |t| t.value.div_ceil(1_000_000_000) as core::ffi::c_uint)
}

#[repr(C)]
pub struct itimerval {
    it_interval: timeval,
    it_value: timeval,
}

/// Only this clock: the others count the time that a process uses the processor.
const ITIMER_REAL: c_int = 0;

fn to_c(t: abi::Timer) -> itimerval {
    // Rounded up: 0 would say that it is off.
    let time = |ns: u64| {
        let us = ns.div_ceil(1000);
        timeval { tv_sec: (us / 1_000_000) as i64, tv_usec: (us % 1_000_000) as _ }
    };
    itimerval { it_interval: time(t.interval), it_value: time(t.value) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn setitimer(which: c_int, new: *const itimerval, old: *mut itimerval) -> c_int {
    let time = |t: &timeval| {
        let sec = u64::try_from(t.tv_sec).ok()?.checked_mul(1_000_000_000)?;
        (0..1_000_000).contains(&t.tv_usec).then(|| sec.checked_add(t.tv_usec as u64 * 1000)).flatten()
    };
    let set = unsafe { new.as_ref() }.map(|n| Some(abi::Timer { value: time(&n.it_value)?, interval: time(&n.it_interval)? }));
    if which != ITIMER_REAL || set == Some(None) {
        set_errno(EINVAL);
        return -1;
    }
    let Some(was) = timer(set.flatten()) else { return -1 };
    if let Some(o) = unsafe { old.as_mut() } {
        *o = to_c(was);
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getitimer(which: c_int, out: *mut itimerval) -> c_int {
    unsafe { setitimer(which, core::ptr::null(), out) }
}
