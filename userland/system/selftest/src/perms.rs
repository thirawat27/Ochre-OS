//! Users and permissions: ids, `SETUID`/`SETGID`, file permission checks
//! (read, write, search, execute, sticky directories), `CHMOD`/`CHOWN`,
//! signal permission, `ELEVATE`/`PASSWD` refusals and the owners of `/home`.
//!
//! The boot self-test runs as root: it prepares files, then starts children
//! that drop to an ordinary user and check what that user is refused. It never
//! sets or removes a password (that would change the real account); the
//! success path of `admin`/`passwd` is the `users` boot case, on the test disk.

use crate::check_all;
use alloc::format;

use rt::abi::{err, sig};
use rt::{fs, proc, signal, sys, user};

const DIR: &str = "/tmp/.perm";
/// An ordinary user that has no account (so it can never be elevated).
const STRANGER: u32 = 2000;

/// Every check: (name, passed).
pub fn checks() -> [(&'static str, bool); 7] {
    // Wrong passwords are answered after a deliberate wait: run that child
    // while the other checks go on, so boot is not slowed down.
    let elevate = proc::spawn("/sys/apps/selftest", &["perm-elevate", "user"]);
    let elevate_stranger = proc::spawn("/sys/apps/selftest", &["perm-elevate", "stranger"]);
    [
        ("perm: ids and account names", ids()),
        ("perm: root's chmod / chown", root_attrs()),
        ("perm: what another user is refused", stranger()),
        ("perm: programs started as another user", started_as()),
        ("perm: signals only to own processes", crate::run(&["perm-signal", &format!("{}", proc::getpid())]) == 0),
        ("perm: elevate / passwd refusals", elevate.and_then(proc::wait) == Ok(0) && elevate_stranger.and_then(proc::wait) == Ok(0)),
        ("perm: /home owners", home()),
    ]
}

fn ids() -> bool {
    let mut small = [0u8; 2];
    check_all(
        "perm ids",
        &[
            user::uid() == user::ROOT && user::gid() == 0,
            user::name_of(0).as_deref() == Ok("root"),
            user::name_of(user::DEFAULT_UID).as_deref() == Ok("user"),
            user::name_of(424_242) == Err(-err::ENOENT),
            user::group_name(0).as_deref() == Ok("root") && user::group_name(user::DEFAULT_GID).as_deref() == Ok("user"),
            user::group_name(424_242) == Err(-err::ENOENT),
            sys::call3(sys::GROUP_NAME, 0, small.as_mut_ptr() as usize, small.len()) == -err::ERANGE,
            sys::call3(sys::USER_NAME, 0, small.as_mut_ptr() as usize, small.len()) == -err::ERANGE,
            sys::call3(sys::USER_NAME, 1 << 40, small.as_mut_ptr() as usize, small.len()) == -err::ENOENT,
            // Kernel-made and initial files: the system image is root's and read-only.
            fs::stat("/sys/apps/selftest").is_ok_and(|s| s.uid == 0 && s.mode == 0o755),
            fs::stat("/sys/apps").is_ok_and(|s| s.uid == 0 && s.mode == 0o755),
            fs::stat("/tmp").is_ok_and(|s| s.uid == 0 && s.mode == 0o1777),
        ],
    )
}

fn root_attrs() -> bool {
    let p = "/tmp/.perm-attrs";
    let _ = fs::remove(p);
    let made = fs::write(p, b"x").is_ok();
    let fresh = fs::stat(p).is_ok_and(|s| s.uid == 0 && s.gid == 0 && s.mode == 0o644);
    let chmod = user::chmod(p, 0o640).is_ok() && fs::stat(p).is_ok_and(|s| s.mode == 0o640);
    let chown = user::chown(p, 1234, 5678).is_ok() && fs::stat(p).is_ok_and(|s| s.uid == 1234 && s.gid == 5678);
    let keep = user::chown(p, user::KEEP, 9).is_ok() && fs::stat(p).is_ok_and(|s| s.uid == 1234 && s.gid == 9);
    let ok = [
        made,
        fresh,
        chmod,
        chown,
        keep,
        user::chmod(p, 0o10000) == Err(-err::EINVAL),
        sys::call3(sys::CHMOD, p.as_ptr() as usize, p.len(), usize::MAX) == -err::EINVAL,
        user::chmod("/tmp/.perm-none", 0o644) == Err(-err::ENOENT),
        // The system image cannot change.
        user::chmod("/sys/apps/selftest", 0o777).is_err(),
        // SETUID refusals that apply even to root.
        sys::call1(sys::SETUID, user::KEEP as usize) == -err::EINVAL,
        sys::call1(sys::SETUID, 1 << 40) == -err::EINVAL,
    ];
    let _ = fs::remove(p);
    check_all("perm attrs", &ok)
}

/// Files for the stranger: a private file, a public one, a private folder,
/// a program without execute permission, and a root file in sticky /tmp.
fn prepare() -> bool {
    let _ = fs::remove_all(DIR);
    let _ = fs::remove("/tmp/.perm-roots");
    fs::mkdir(DIR).is_ok()
        && fs::write(&format!("{}/secret", DIR), b"secret").is_ok()
        && user::chmod(&format!("{}/secret", DIR), 0o600).is_ok()
        && fs::write(&format!("{}/public", DIR), b"public").is_ok()
        && fs::mkdir(&format!("{}/private", DIR)).is_ok()
        && fs::write(&format!("{}/private/x", DIR), b"x").is_ok()
        && user::chmod(&format!("{}/private", DIR), 0o700).is_ok()
        && fs::copy("/sys/apps/whoami", &format!("{}/prog", DIR)).is_ok()
        && user::chmod(&format!("{}/prog", DIR), 0o644).is_ok()
        && fs::write("/tmp/.perm-roots", b"root's").is_ok()
}

fn stranger() -> bool {
    let ready = prepare();
    // Root itself may not run a file nobody may execute.
    let root_noexec = proc::spawn(&format!("{}/prog", DIR), &[]) == Err(-err::EACCES);
    // Things that the child must not see: root's open file, and a socket (if there is a network).
    let secret = fs::File::open_read(&format!("{}/secret", DIR));
    let fd = secret.as_ref().map_or(0, |f| f.fd());
    let own_file = fs::read_link(&format!("/proc/self/fd/{fd}")).as_deref() == Ok(&format!("{}/secret", DIR));
    let socket = sys::call1(sys::SOCKET, rt::abi::sock::UDP);
    let own_socket = socket < 0 || fs::read_to_string("/proc/sockets").is_ok_and(|s| s.lines().any(|l| l.ends_with(&format!(" {}", proc::getpid()))));
    let code = crate::run(&["perm-user", &format!("{}", proc::getpid()), &format!("{fd}")]);
    if socket >= 0 {
        fs::close_fd(socket as usize);
    }
    drop(secret);
    if code != 0 {
        rt::println!("selftest: perm-user failed at check {}", code - 10);
    }
    // After the child: root makes the program executable, and then it runs.
    let runs = user::chmod(&format!("{}/prog", DIR), 0o755).is_ok() && proc::spawn(&format!("{}/prog", DIR), &[]).and_then(proc::wait) == Ok(0);
    let _ = fs::remove_all(DIR);
    let _ = fs::remove("/tmp/.perm-roots");
    let _ = fs::remove("/tmp/.perm-mine");
    check_all("perm stranger", &[ready, root_noexec, code == 0, runs, own_file, own_socket])
}

fn start_as(path: &str, args: &[&str], uid: u32) -> Result<u32, isize> {
    proc::spawn_as(path, args, "/", [-1; 3], &[], (uid, uid))
}

/// Root starts a program as somebody else, and what that one may not run is not run.
fn started_as() -> bool {
    let private = "/tmp/.perm-program";
    let ready = fs::copy("/sys/apps/whoami", private).is_ok() && user::chmod(private, 0o700).is_ok();
    let ok = [
        start_as("/sys/apps/selftest", &["perm-as"], STRANGER).and_then(proc::wait) == Ok(0),
        user::uid() == user::ROOT,
        ready && start_as(private, &[], STRANGER) == Err(-err::EACCES),
        start_as("/sys/apps/selftest", &["perm-as"], user::KEEP) == Err(-err::EINVAL),
    ];
    let _ = fs::remove(private);
    check_all("perm as", &ok)
}

/// Child `selftest perm-as`, started as `STRANGER`.
pub fn as_child() -> i32 {
    let is_stranger = user::uid() == STRANGER && user::gid() == STRANGER && user::set_uid(0) == Err(-err::EPERM);
    let ok = [
        is_stranger,
        // Not even as itself.
        start_as("/sys/apps/whoami", &[], 0) == Err(-err::EPERM),
        start_as("/sys/apps/whoami", &[], STRANGER) == Err(-err::EPERM),
        // The names of the system.
        rt::local::listen("ochre.services", 1) == Err(-err::EPERM),
        rt::local::listen("ochre.anything", 1) == Err(-err::EPERM),
    ];
    !check_all("perm as another", &ok) as i32
}

fn drop_to(uid: u32) -> bool {
    user::set_gid(uid).is_ok() && user::set_uid(uid).is_ok() && user::uid() == uid && user::gid() == uid
}

/// Child `selftest perm-user`: runs as `STRANGER`; returns 0, or 10 + the
/// index of the first failed check.
pub fn user_child(root_pid: u32, root_fd: usize) -> i32 {
    if !drop_to(STRANGER) {
        return 9;
    }
    let f = |n: &str| format!("{}/{}", DIR, n);
    let open = |p: &str, flags: usize| fs::File::open(p, flags).map(|_| ());
    use rt::abi::open::{CREATE, READ, WRITE};
    let ok = [
        // Ids: no way back to root, no other group.
        user::set_uid(0) == Err(-err::EPERM),
        user::set_gid(0) == Err(-err::EPERM),
        user::set_uid(STRANGER).is_ok(),
        // Reading and writing.
        open(&f("secret"), READ) == Err(-err::EACCES),
        fs::read(&f("public")).as_deref() == Ok(&b"public"[..]),
        open(&f("public"), WRITE) == Err(-err::EACCES),
        open(&f("public"), READ | WRITE) == Err(-err::EACCES),
        // Changing a directory that is not ours.
        fs::write(&f("new"), b"n") == Err(-err::EACCES),
        fs::mkdir(&f("newdir")) == Err(-err::EACCES),
        // What is there already is "exists", whoever may write next to it.
        fs::mkdir("/home") == Err(-err::EEXIST) && fs::mkdir(&f("private")) == Err(-err::EEXIST),
        fs::symlink("x", &f("public")) == Err(-err::EEXIST),
        fs::remove(&f("public")) == Err(-err::EACCES),
        fs::rename(&f("public"), "/tmp/.perm-stolen") == Err(-err::EACCES),
        fs::symlink("public", &f("ln")) == Err(-err::EACCES),
        // A folder we may not search or list.
        fs::stat(&f("private/x")).err() == Some(-err::EACCES),
        fs::read(&f("private/x")) == Err(-err::EACCES),
        fs::chdir(&f("private")) == Err(-err::EACCES),
        fs::read_dir(&f("private")).err() == Some(-err::EACCES),
        // Changing what is not ours.
        user::chmod(&f("public"), 0o666) == Err(-err::EPERM),
        user::chown(&f("public"), STRANGER, STRANGER) == Err(-err::EPERM),
        user::chown("/tmp/.perm-roots", STRANGER, STRANGER) == Err(-err::EPERM),
        // A program without execute permission.
        proc::spawn(&f("prog"), &[]) == Err(-err::EACCES),
        // Sticky /tmp: our own file is ours; root's file stays root's.
        fs::write("/tmp/.perm-mine", b"m").is_ok(),
        fs::stat("/tmp/.perm-mine").is_ok_and(|s| s.uid == STRANGER && s.gid == STRANGER && s.mode == 0o644),
        user::chmod("/tmp/.perm-mine", 0o600).is_ok(),
        fs::remove("/tmp/.perm-roots") == Err(-err::EPERM),
        fs::rename("/tmp/.perm-roots", "/tmp/.perm-taken") == Err(-err::EPERM),
        open("/tmp/.perm-roots", WRITE) == Err(-err::EACCES),
        fs::remove("/tmp/.perm-mine").is_ok(),
        // Creating with CREATE where it is allowed gives a file we own.
        open("/tmp/.perm-mine", CREATE | WRITE).is_ok() && fs::remove("/tmp/.perm-mine").is_ok(),
        // What root's programs have open, and their sockets.
        root_pid > 0 && fs::read_dir(&format!("/proc/{root_pid}/fd")).is_err() && fs::read_link(&format!("/proc/{root_pid}/fd/{root_fd}")).is_err(),
        fs::read_to_string("/proc/sockets").is_ok_and(|s| !s.lines().any(|l| l.ends_with(&format!(" {root_pid}")))),
    ];
    match ok.iter().position(|x| !x) {
        None => 0,
        Some(i) => 10 + i as i32,
    }
}

/// Child `selftest perm-signal ROOT-PID`: an ordinary user may not signal or
/// kill a root process, but may signal its own.
pub fn signal_child(root_pid: Option<u32>) -> i32 {
    let Some(root_pid) = root_pid else { return 2 };
    if !drop_to(STRANGER) {
        return 3;
    }
    let ok = [
        signal::send(root_pid, sig::TERM) == Err(-err::EPERM),
        signal::send(root_pid, 0) == Err(-err::EPERM),
        proc::kill(root_pid) == Err(-err::EPERM),
        signal::send(0x7fff_fff0, sig::TERM) == Err(-err::ESRCH),
        // Our own process: allowed (signal 0 only checks).
        signal::send(proc::getpid(), 0).is_ok(),
    ];
    match ok.iter().position(|x| !x) {
        None => 0,
        Some(i) => 10 + i as i32,
    }
}

/// Child `selftest perm-elevate user|stranger`: wrong passwords and bad
/// input are refused and nothing changes. Never gives a password that could
/// be accepted: it must not change the real account.
pub fn elevate_child(who: Option<&str>) -> i32 {
    let long = "p".repeat(user::MAX_PASSWORD + 1);
    match who {
        Some("user") => {
            if !drop_to(user::DEFAULT_UID) {
                return 3;
            }
            let t0 = rt::time::uptime_ms();
            let wrong = user::elevate("definitely not the password") == Err(-err::EACCES);
            // Every wrong password costs a wait (guessing must be slow).
            let slow = rt::time::uptime_ms() - t0 >= 900;
            let ok = [
                wrong,
                slow,
                user::uid() == user::DEFAULT_UID,
                user::elevate(&long) == Err(-err::EINVAL),
                // A current password that cannot be right whether or not one is set
                // (it is longer than any password can be).
                user::change_password(&long, "new") == Err(-err::EINVAL),
                user::change_password("", &long) == Err(-err::EINVAL),
                // The account file is root's alone.
                fs::read("/home/.ochre/passwd").is_err(),
                fs::read_dir("/home/.ochre").is_err(),
                // Nor can another folder take its place.
                fs::mkdir("/home/.ochre") == Err(-err::EEXIST),
                fs::write("/home/.ochre/passwd", b"").is_err() && fs::write("/home/.ochre/groups", b"").is_err(),
                fs::rename("/home/.ochre", "/home/.selftest-taken").is_err(),
            ];
            match ok.iter().position(|x| !x) {
                None => 0,
                Some(i) => 10 + i as i32,
            }
        }
        Some("stranger") => {
            if !drop_to(STRANGER) {
                return 3;
            }
            // No account: nothing to elevate from, no password to set.
            let ok = [user::elevate("anything") == Err(-err::EACCES), user::change_password("", "x") == Err(-err::ENOENT), user::uid() == STRANGER];
            match ok.iter().position(|x| !x) {
                None => 0,
                Some(i) => 10 + i as i32,
            }
        }
        _ => 2,
    }
}

/// `/home` on ext4: root's and sticky; its standard folders are the user's.
fn home() -> bool {
    let Ok(h) = fs::stat("/home") else { return true };
    let mounts = fs::mounts();
    if !mounts.lines().any(|l| l.starts_with("/home ") && l.ends_with("ext4")) {
        return true; // FAT or memory: no owners to check
    }
    let ok = [
        h.uid == 0 && h.mode == 0o1777,
        fs::stat("/home/Documents").is_ok_and(|s| s.uid == user::DEFAULT_UID),
        // There from the start, so that nobody else can make it.
        fs::stat("/home/.ochre").is_ok_and(|s| s.uid == 0 && s.mode == 0o700),
    ];
    check_all("perm home", &ok)
}
