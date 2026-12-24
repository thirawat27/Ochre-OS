//! What a program may do only if the user agrees (`kernel/src/permission.rs`), as far as nobody has
//! to answer: the boot self-test runs as a part of the system and acts for a script now and then.
//! The questions themselves are the boot case `permissions`, which starts a copy of this program as
//! `selftest ask WHAT`.

use alloc::format;
use alloc::string::String;
use core::sync::atomic::{AtomicU32, Ordering};

use rt::abi::permission::TYPED;
use rt::abi::{Rect, config, err, key, pty::cmd::SET_FG, sig, wm};
use rt::permission::{self, State, act_for};
use rt::{fs, proc, pty, signal, sys, win};

use crate::check_all;

const NO: isize = -err::EPERM;
const SCRIPT: &str = "/tmp/.asks-script";
const COPY: &str = "/tmp/.asks-program";

/// Every check: (name, passed).
pub fn checks() -> [(&'static str, bool); 4] {
    if permission::list().is_ok_and(|l| !l.0) {
        rt::println!("selftest: the user allows everything; questions are not checked");
        return [("permission: refusals", true), ("permission: other programs", true), ("permission: who is meant", true), ("permission: answers", answers())];
    }
    [("permission: refusals", refusals()), ("permission: other programs", others()), ("permission: who is meant", chain()), ("permission: answers", answers())]
}

/// Sets a setting to what it is. This is not about a setting that programs need for themselves.
fn setting() -> isize {
    rt::config_set(config::CLOCK_12H, rt::config_get(config::CLOCK_12H)).err().unwrap_or(0)
}

fn picture() -> isize {
    win::screen_part(Rect::new(0, 0, 1, 1), &mut [0]).err().unwrap_or(0)
}

fn notices() -> isize {
    sys::call2(sys::NOTIFY_LIST, 0, 0)
}

fn refusals() -> bool {
    let before = [setting() == 0, picture() != NO, notices() >= 0];
    let Ok(acts) = act_for(SCRIPT, b"text", false) else { return false };
    let during = [
        setting() == NO,
        rt::config_set(config::VOLUME, rt::config_get(config::VOLUME)).is_ok(),
        picture() == NO,
        win::screen_capture(&mut []) == Err(NO),
        notices() == NO,
        win::wm_config(wm::RELOAD_WALLPAPER, 0) == NO,
        sys::call1(sys::NOTIFY_CLEAR, 0) == NO,
        win::press_key(key::SPACE, None, 0) == Err(NO),
        // What is no key is no question.
        win::press_key(key::LGUI, None, 0) == Err(-err::EINVAL),
    ];
    drop(acts);
    let after = [setting() == 0, picture() != NO, notices() >= 0];
    check_all("permission before", &before) & check_all("permission refusals", &during) & check_all("permission after", &after)
}

fn sleeper() -> Result<u32, isize> {
    proc::spawn("/sys/apps/selftest", &["spin"])
}

fn others() -> bool {
    let Ok(other) = sleeper() else { return false };
    let Ok(acts) = act_for(SCRIPT, b"text", false) else { return false };
    let own = sleeper();
    let terminal = pty::open(0);
    let to_front = |pid: u32| terminal.map_or(-err::EIO, |(master, _)| sys::call3(sys::PTY_CTL, master, SET_FG, pid as usize));
    let ok = [
        proc::kill(other) == Err(NO),
        signal::send(other, sig::TERM) == Err(NO),
        // Whether it is there may be asked.
        signal::send(other, 0) == Ok(()),
        to_front(other) == NO,
        own.is_ok_and(|p| to_front(p) == 0),
        own.and_then(|p| signal::send(p, sig::TERM)) == Ok(()),
        own.and_then(proc::wait) == Ok(-(sig::TERM as i32)),
        signal::send(proc::getpid(), 0) == Ok(()),
    ];
    if let Ok((master, slave)) = terminal {
        fs::close_fd(slave);
        fs::close_fd(master);
    }
    drop(acts);
    let ended = proc::kill(other).is_ok() && proc::wait(other).is_ok();
    check_all("permission others", &ok) & ended
}

/// `selftest asks-child`: 0 if it is refused, 1 if not.
pub fn child() -> i32 {
    i32::from(setting() != NO)
}

fn chain() -> bool {
    const REFUSED: Result<i32, isize> = Ok(0);
    const ALLOWED: Result<i32, isize> = Ok(1);
    let start = |path: &str, typed: bool| {
        let run = if typed { proc::spawn_typed } else { proc::spawn_env };
        run(path, &["asks-child"], "/", [-1; 3], &[]).and_then(proc::wait)
    };
    const SYSTEM: &str = "/sys/apps/selftest";
    let ready = fs::copy(SYSTEM, COPY).is_ok() && rt::user::chmod(COPY, 0o755).is_ok();
    let free = [ready, start(SYSTEM, false) == ALLOWED, start(COPY, false) == REFUSED, start(COPY, true) == ALLOWED];
    let Ok(acts) = act_for(SCRIPT, b"text", false) else { return false };
    static THREAD: AtomicU32 = AtomicU32::new(0);
    let thread = rt::thread::spawn(|| THREAD.store(if setting() == NO { 1 } else { 2 }, Ordering::Release));
    let limit = rt::time::uptime_ms() + 5000;
    while thread.is_ok() && THREAD.load(Ordering::Acquire) == 0 && rt::time::uptime_ms() < limit {
        rt::time::sleep_ms(2);
    }
    let bound = [
        // A program of the system does it for whoever started it, and only the user types.
        start(SYSTEM, false) == REFUSED,
        start(SYSTEM, true) == REFUSED,
        THREAD.load(Ordering::Acquire) == 1,
        act_for("/sys/apps/sh", b"", true).is_ok_and(|_inner| setting() == NO),
        setting() == NO,
    ];
    drop(acts);
    let typed = act_for(SCRIPT, b"text", true).is_ok_and(|_acts| setting() == 0);
    let more = [
        typed,
        setting() == 0,
        // There is nothing to end any more.
        sys::call2(sys::ACT_FOR, 0, 0) == -err::EINVAL,
        sys::call5(sys::ACT_FOR, SCRIPT.as_ptr() as usize, SCRIPT.len(), 0, 0, TYPED << 1) == -err::EINVAL,
    ];
    let _ = fs::remove(COPY);
    check_all("permission free", &free) & check_all("permission bound", &bound) & check_all("permission typed", &more)
}

fn answers() -> bool {
    let own = [
        permission::list().is_ok(),
        permission::set("/home/nobody", 0, State::Allow) == Err(-err::ENOENT),
        permission::set("/home/nobody", 99, State::Allow) == Err(-err::EINVAL),
        permission::forget("/home/nobody") == Err(-err::ENOENT),
        // Only the desktop shows questions.
        permission::asked().is_none(),
        permission::answer(1, State::Allow).is_err(),
    ];
    let Ok(_acts) = act_for(SCRIPT, b"text", false) else { return false };
    let for_script = [
        permission::list().err() == Some(NO),
        permission::set(SCRIPT, 0, State::Allow) == Err(NO),
        permission::forget(SCRIPT) == Err(NO),
        permission::set_asking(false) == Err(NO),
        permission::answer(1, State::Allow).is_err(),
    ];
    check_all("permission answers", &own) & check_all("permission answers for a script", &for_script)
}

/// `selftest ask WHAT`: does it, and says in the log how that went.
pub fn ask(what: &str) -> i32 {
    let result = match what {
        "screen" => picture(),
        "settings" => setting(),
        "power" => rt::shutdown(),
        "notices" => notices().min(0),
        "typing" => win::press_key(rt::abi::key::A, Some('a'), 0).err().unwrap_or(0),
        // What it has posted itself is no question.
        "own" => win::notify("Self-test", "of its own", "").map_or_else(|e| e, |id| sys::call1(sys::NOTIFY_CLEAR, id as usize)),
        // The desktop is the one that is always there.
        "programs" => win::windows().iter().find(|w| w.flags & rt::abi::win::DESKTOP != 0).map_or(-err::ENOENT, |w| proc::kill(w.pid).err().unwrap_or(0)),
        // A program of the system that takes pictures.
        "tool" => match proc::spawn("/sys/apps/shot", &[]).and_then(proc::wait) {
            Ok(0) => 0,
            Ok(_) => NO,
            Err(e) => e,
        },
        _ => -err::EINVAL,
    };
    let how = if result == 0 { String::from("done") } else { format!("{}", err::name(result)) };
    rt::log(&format!("selftest: ask {what}: {how}"));
    i32::from(result != 0)
}
