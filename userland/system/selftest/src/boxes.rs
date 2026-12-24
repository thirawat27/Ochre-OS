//! `/dev`, `/proc` and sandboxes (`SANDBOX`).
//!
//! A child puts itself in a sandbox and checks what it is refused; the child
//! it starts there checks that it is in the same one and cannot leave it.

use crate::check_all;
use alloc::format;
use alloc::string::String;

use rt::abi::{err, open, sandbox, sig};
use rt::{fs, proc, signal, sys, user};

const DIR: &str = "/tmp/.box";
/// What the sandbox of the checks allows.
const RULES: &str = "r /sys\nr /proc\nw /dev\nr /tmp/.box/look\nw /tmp/.box/in\n";

pub fn checks() -> [(&'static str, bool); 3] {
    [("files in /dev", devices()), ("files in /proc", processes()), ("sandbox: what a program in it is refused", sandboxed())]
}

fn text(path: &str) -> String {
    fs::read(path).ok().and_then(|b| String::from_utf8(b).ok()).unwrap_or_default()
}

fn devices() -> bool {
    let read = |path: &str| {
        let mut buf = [7u8; 64];
        let n = fs::File::open(path, open::READ).and_then(|f| f.read(&mut buf));
        n.map(|n| (n, buf))
    };
    let write = |path: &str| fs::File::open(path, open::WRITE).and_then(|f| f.write(b"abc"));
    let (a, b) = (read("/dev/urandom"), read("/dev/random"));
    check_all(
        "devices",
        &[
            read("/dev/null").is_ok_and(|r| r.0 == 0),
            read("/dev/zero") == Ok((64, [0; 64])),
            read("/dev/full") == Ok((64, [0; 64])),
            a.is_ok_and(|r| r.0 == 64 && r.1 != [7; 64]) && a != b,
            write("/dev/null") == Ok(3) && write("/dev/zero") == Ok(3) && write("/dev/random") == Ok(3),
            write("/dev/full") == Err(-err::ENOSPC),
            fs::read_dir("/dev").is_ok_and(|d| d.len() >= 5),
            // Only x86_64 has one; what it cannot sound is refused.
            matches!(write("/dev/speaker"), Err(e) if e == -err::EINVAL || e == -err::ENOENT),
            fs::write("/dev/new", b"x").is_err() && fs::remove("/dev/null").is_err(),
            read("/dev/none") == Err(-err::ENOENT),
        ],
    )
}

fn processes() -> bool {
    let own = format!("/proc/{}", proc::getpid());
    let status = text("/proc/self/status");
    check_all(
        "processes",
        &[
            text("/proc/version").contains(rt::abi::VERSION),
            text("/proc/meminfo").starts_with("MemTotal:") && text("/proc/cpuinfo").contains("model name"),
            text("/proc/uptime").split(' ').count() == 2 && text("/proc/stat").starts_with("cpu "),
            text("/proc/mounts").lines().any(|l| l.contains(" /proc proc ")),
            status.contains("Name:\tselftest") && status.contains(&format!("Pid:\t{}\n", proc::getpid())),
            text(&format!("{own}/cmdline")).starts_with("/sys/apps/selftest\0"),
            text("/proc/self/maps").lines().any(|l| l.contains(" r-x")),
            fs::read_link("/proc/self/exe").as_deref() == Ok("/sys/apps/selftest"),
            fs::read_dir("/proc").is_ok_and(|d| d.iter().any(|e| e.name() == format!("{}", proc::getpid()))),
            fs::stat("/proc/999999").is_err() && fs::stat("/proc/01").is_err(),
            fs::write("/proc/version", b"x").is_err() && fs::mkdir("/proc/x").is_err(),
        ],
    )
}

fn sandboxed() -> bool {
    let _ = fs::remove_all(DIR);
    let f = |n: &str| format!("{DIR}/{n}");
    let ready = [
        fs::mkdir(DIR).is_ok() && fs::mkdir(&f("in")).is_ok() && fs::mkdir(&f("inside")).is_ok(),
        fs::write(&f("look"), b"look").is_ok() && fs::write(&f("secret"), b"secret").is_ok(),
        fs::symlink("../secret", &f("in/way-out")).is_ok(),
        // Bad rules, and a sandbox is not entered by them.
        proc::sandbox("x /tmp", 0) == Err(-err::EINVAL) && proc::sandbox("r tmp", 0) == Err(-err::EINVAL),
        proc::sandbox("", 4) == Err(-err::EINVAL) && text(&f("secret")) == "secret",
    ];
    let code = crate::run(&["box-outer"]);
    if code != 0 {
        rt::println!("selftest: box-outer failed at check {}", code - 10);
    }
    let left = fs::remove_all(DIR).is_ok();
    check_all("sandbox", &[ready.iter().all(|r| *r), code == 0, left])
}

/// What both children check: 0, or 10 + the index of the first failure.
fn refused() -> [bool; 12] {
    let f = |n: &str| format!("{DIR}/{n}");
    let denied = |r: Result<alloc::vec::Vec<u8>, isize>| r == Err(-err::EACCES);
    [
        text(&f("look")) == "look" && fs::write(&f("look"), b"x") == Err(-err::EACCES),
        fs::write(&f("in/new"), b"new").is_ok() && text(&f("in/new")) == "new" && fs::remove(&f("in/new")).is_ok(),
        // Outside, also through a link, `..` and a name that only begins alike.
        denied(fs::read(&f("secret"))) && denied(fs::read(&f("in/way-out"))) && denied(fs::read(&f("in/../secret"))),
        fs::write(&f("inside/x"), b"x") == Err(-err::EACCES) && fs::remove(&f("secret")) == Err(-err::EACCES),
        // Whether something is there or not is not told either.
        denied(fs::read(&f("missing"))) && fs::stat("/home/missing").err() == Some(-err::EACCES),
        fs::read_dir("/tmp").is_err() && fs::read_dir("/home").is_err() && fs::read_dir("/sys").is_ok(),
        fs::rename(&f("secret"), &f("in/secret")) == Err(-err::EACCES) && user::chmod(&f("secret"), 0o777) == Err(-err::EACCES),
        // Other processes: neither seen nor reached.
        proc::ps().iter().all(|p| p.name() == "selftest") && fs::stat("/proc/1").is_err(),
        signal::send(1, sig::TERM) == Err(-err::ESRCH) && proc::kill(1) == Err(-err::ESRCH),
        sys::call3(sys::SOCKET, 0, 0, 0) == -err::EPERM && sys::call3(sys::WIN_CREATE, 0, 0, 0) == -err::EPERM,
        user::set_uid(user::DEFAULT_UID) == Err(-err::EPERM) && user::elevate("x") == Err(-err::EPERM),
        // No way to more.
        proc::sandbox("w /", 0) == Err(-err::EPERM)
            && proc::sandbox("w /tmp/.box/look", 0) == Err(-err::EPERM)
            && proc::sandbox(RULES, sandbox::NETWORK) == Err(-err::EPERM),
    ]
}

fn first_failure(ok: &[bool]) -> i32 {
    ok.iter().position(|o| !o).map_or(0, |i| 10 + i as i32)
}

pub fn outer() -> i32 {
    if proc::sandbox(RULES, 0).is_err() {
        return 9;
    }
    match first_failure(&refused()) {
        0 => crate::run(&["box-inner"]),
        failed => failed,
    }
}

pub fn inner() -> i32 {
    let failed = first_failure(&refused());
    if failed != 0 {
        return 100 + failed;
    }
    // Less is possible, and then the files of before are gone too.
    let less = proc::sandbox("r /sys", 0).is_ok();
    first_failure(&[less, fs::read("/tmp/.box/look").is_err(), fs::read_dir("/sys").is_ok(), proc::ps().len() == 1])
}
