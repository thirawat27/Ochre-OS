//! `selftest service …`: services that do odd things, and the checks of `tests/cases/services.test`.

use alloc::format;
use alloc::string::{String, ToString};

use rt::abi::{err, local, sig};
use rt::{fs, log, proc, signal, time, user};

use crate::check_all;

const FILES: &str = "/home/.ochre/services";
const ONCE: &str = "/tmp/.service-once";

pub fn main(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("crash") => {
            rt::println!("about to crash");
            crash()
        }
        // Crashes at its first start after a boot, and then stays.
        Some("once") if !fs::exists(ONCE) => {
            let _ = fs::write(ONCE, b"");
            crash()
        }
        Some("once") => {
            // To the kernel's log, which the test reads, and to its own.
            log(&format!("service: once stays, uid {} gid {}", user::uid(), user::gid()));
            rt::println!("once stays");
            stay()
        }
        Some("stubborn") => {
            let _ = signal::ignore(sig::TERM);
            stay()
        }
        Some("setup") => tell("setup", setup()),
        Some("user") => tell("user", as_user()),
        Some("root") => tell("root", as_root()),
        Some("after") => tell("after", after()),
        _ => 2,
    }
}

fn tell(name: &str, ok: bool) -> i32 {
    log(&format!("service: {name}: {}", if ok { "PASS" } else { "FAIL" }));
    !ok as i32
}

fn crash() -> ! {
    // SAFETY: none; the kernel ends the process here, which is what this is for.
    unsafe { core::ptr::null_mut::<u8>().write_volatile(1) };
    proc::exit(0)
}

fn stay() -> ! {
    loop {
        time::sleep_ms(60_000);
    }
}

fn service_file(name: &str, does: &str, user: &str, boot: &str) -> bool {
    let text = format!("about = Test\nprogram = /sys/apps/selftest\narguments = service {does}\nuser = {user}\nboot = {boot}\n");
    fs::write(&format!("{FILES}/{name}.service"), text.as_bytes()).is_ok()
}

/// Root's service files and a folder for the web server.
fn setup() -> bool {
    let www = "/home/www";
    let _ = fs::mkdir(www);
    let _ = fs::mkdir(&format!("{www}/sub"));
    let big: alloc::vec::Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    check_all(
        "service setup",
        &[
            service_file("once", "once", "990", "yes"),
            service_file("crashes", "crash", "990", "yes"),
            service_file("stubborn", "stubborn", "991", "no"),
            fs::write(&format!("{FILES}/wrong.service"), b"program = /sys/apps/hello\n").is_ok(),
            // What others can change is not believed.
            service_file("open", "stubborn", "root", "yes") && user::chmod(&format!("{FILES}/open.service"), 0o666).is_ok(),
            // A program of an ordinary user, to be run as root.
            fs::copy("/sys/apps/whoami", "/home/own-program").is_ok() && user::chown("/home/own-program", 1000, 1000).is_ok(),
            fs::write(&format!("{FILES}/swap.service"), b"program = /home/own-program\nuser = root\nboot = yes\n").is_ok(),
            fs::write(&format!("{www}/index.html"), b"<h1>served by Ochre</h1>\n").is_ok(),
            fs::write(&format!("{www}/big.bin"), &big).is_ok(),
            fs::write(&format!("{www}/.hidden"), b"secret").is_ok(),
            fs::write("/home/outside.txt", b"secret").is_ok(),
            fs::symlink("/home/outside.txt", &format!("{www}/link.txt")).is_ok(),
            fs::symlink("/home", &format!("{www}/out")).is_ok(),
        ],
    )
}

/// What `service ARGS` prints and how it ends.
fn service(args: &[&str]) -> (i32, String) {
    let Ok((r, w)) = proc::pipe(0) else { return (-1, String::new()) };
    let pid = proc::spawn_ex("/sys/apps/service", args, "", [-1, w as i32, w as i32]);
    fs::close_fd(w);
    let text = fs::File::from_fd(r).read_to_end().unwrap_or_default();
    (pid.and_then(proc::wait).unwrap_or(-1), String::from_utf8_lossy(&text).into_owned())
}

fn says(args: &[&str], ok: bool, part: &str) -> bool {
    let (code, text) = service(args);
    let right = (code == 0) == ok && text.contains(part);
    if !right {
        log(&format!("service: {args:?} gave {code}: {text}"));
    }
    right
}

/// The first word after "pid " in the state of a service.
fn pid_of(name: &str) -> Option<u32> {
    let (_, text) = service(&["status", name]);
    text.split("runs (pid ").nth(1)?.split(',').next()?.parse().ok()
}

/// What a raw client gets for `request`.
fn raw(request: &[u8]) -> String {
    let mut fd = rt::local::connect(local::SERVICES, 0);
    // Full, because the manager has not looked at the clients before this one yet.
    for _ in 0..50 {
        if fd != Err(-err::EAGAIN) {
            break;
        }
        time::sleep_ms(100);
        fd = rt::local::connect(local::SERVICES, 0);
    }
    let Ok(fd) = fd else { return "refused".to_string() };
    let f = fs::File::from_fd(fd);
    let _ = f.write_all(request);
    String::from_utf8_lossy(&f.read_to_end().unwrap_or_default()).into_owned()
}

/// As the ordinary user, a few seconds after boot.
fn as_user() -> bool {
    let once = pid_of("once");
    // Clients that say nothing: at most four of one user, and they do not stop the others.
    let mute: alloc::vec::Vec<_> = (0..20).filter_map(|_| rt::local::connect(local::SERVICES, local::NONBLOCK).ok()).map(fs::File::from_fd).collect();
    let crowded = raw(b"list\n");
    drop(mute);
    time::sleep_ms(300);
    let refused = "only root may";
    let ok = [
        user::uid() == user::DEFAULT_UID,
        once.is_some(),
        crowded.starts_with("error\n"),
        says(&["list"], true, "stubborn"),
        says(&["status", "crashes"], true, "given up"),
        says(&["status", "wrong"], true, "there is no 'user'"),
        says(&["status", "open"], true, "can be changed by others"),
        says(&["status", "swap"], true, "can be changed by others"),
        says(&["start", "stubborn"], false, refused),
        says(&["stop", "once"], false, refused),
        says(&["restart", "once"], false, refused),
        says(&["enable", "httpd"], false, refused),
        says(&["disable", "once"], false, refused),
        says(&["log", "once"], false, "may read its log"),
        says(&["status", "../../etc"], false, "service list"),
        raw(b"start stubborn\n").contains(refused),
        raw(b"start /sys/apps/hello\n").contains("not understood"),
        raw(b"\n").contains("not understood"),
        raw(&[0xff; 300]).contains("not understood"),
        raw(&[b'x'; 60_000]).contains("not understood"),
        // Nothing of all that has changed anything.
        pid_of("once") == once && pid_of("stubborn").is_none(),
        fs::read_dir(FILES).is_err(),
        fs::write("/home/.ochre/services/evil.service", b"").is_err(),
        rt::local::listen(local::SERVICES, 1) == Err(-err::EPERM),
        rt::proc::spawn("/sys/apps/services", &[]).and_then(proc::wait) == Ok(1),
    ];
    check_all("service user", &ok)
}

fn until(what: impl Fn() -> bool) -> bool {
    (0..60).any(|_| {
        time::sleep_ms(200);
        what()
    })
}

fn gone(pid: Option<u32>) -> bool {
    pid.is_some_and(|p| signal::send(p, 0) == Err(-err::ESRCH))
}

fn as_root() -> bool {
    let started = says(&["start", "stubborn"], true, "runs (pid");
    let stubborn = pid_of("stubborn");
    let t = time::uptime_ms();
    let stopped = says(&["stop", "stubborn"], true, "off");
    let took = time::uptime_ms() - t;
    let once = pid_of("once");
    let restarted = says(&["restart", "once"], true, "runs (pid") && pid_of("once").is_some_and(|p| Some(p) != once);
    // The manager itself is killed: another one ends what is left and starts the services again.
    let manager = proc::ps().iter().find(|p| p.name() == "services").map(|p| p.pid);
    let before = pid_of("once");
    let killed = manager.is_some_and(|p| proc::kill(p).is_ok());
    let back = until(|| pid_of("once").is_some_and(|p| Some(p) != before));
    let ok = [
        started && stubborn.is_some(),
        // Killed after five seconds.
        stopped && gone(stubborn) && (4500..9000).contains(&took),
        restarted && gone(once),
        killed && back && gone(before),
        says(&["log", "once"], true, "once stays"),
        says(&["log", "crashes"], true, "about to crash"),
        says(&["start", "swap"], false, "can be changed by others"),
        says(&["start", "none"], false, "there is no service"),
        says(&["start", "wrong"], false, "there is no 'user'"),
        // For after the next boot.
        says(&["disable", "once"], true, "off"),
        says(&["enable", "httpd"], true, "runs (pid"),
        fs::stat(&format!("{FILES}/choices")).is_ok_and(|s| s.uid == 0),
    ];
    check_all("service root", &ok)
}

/// As root after another boot.
fn after() -> bool {
    check_all(
        "service after",
        &[says(&["status", "once"], true, "off"), !fs::exists(ONCE), pid_of("httpd").is_some(), says(&["log", "httpd"], true, "serves /home/www on port 80")],
    )
}
