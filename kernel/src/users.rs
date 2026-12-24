//! Users: process credentials, file permission checks, and the accounts with
//! their passwords.
//!
//! Two accounts always exist: `root` (uid 0) and `user` (uid 1000), the
//! account the desktop runs as, an administrator. More can be listed in the
//! account file. Passwords are kept in `/home/.ochre/passwd` (root only,
//! `0600`, in a root-only directory, inside the sticky `/home`) as
//! PBKDF2-HMAC-SHA256 with a random salt. An account without a password can
//! never be elevated to, so a fresh system has no default password to guess.
//! A file that somebody else than root put there does not count (`fs/private.rs`).
//!
//! File lines: `name:uid:gid:admin(0|1):salt-hex:hash-hex` (both empty when
//! no password is set).
//!
//! Every account is in one group, its gid. Groups that are not just those of
//! one account have their names in `/home/.ochre/groups`, lines `name:gid`.
//! `useradd` and the tools beside it (`userland/shell/tools`) write both files.

use alloc::string::String;
use alloc::vec::Vec;

use abi::{Stat, err, user};

use crate::mm::user as um;
use crate::sched::Mutex;

/// Who a process acts as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cred {
    pub uid: u32,
    pub gid: u32,
}

impl Cred {
    pub const ROOT: Cred = Cred { uid: user::ROOT, gid: 0 };
    /// The desktop's account.
    pub const USER: Cred = Cred { uid: user::DEFAULT_UID, gid: user::DEFAULT_GID };

    pub fn pack(self) -> u64 {
        self.uid as u64 | (self.gid as u64) << 32
    }
    pub fn unpack(v: u64) -> Cred {
        Cred { uid: v as u32, gid: (v >> 32) as u32 }
    }
    pub fn is_root(self) -> bool {
        self.uid == user::ROOT
    }
}

/// Access wanted, as in the permission bits.
pub const R: u16 = 4;
pub const W: u16 = 2;
pub const X: u16 = 1;

/// Whether `c` may access a file with metadata `st` for `want` (`R|W|X`).
/// Root may read and write anything, and execute anything that has an
/// execute bit for someone (and search every directory).
pub fn may(c: Cred, st: &Stat, want: u16) -> bool {
    if c.is_root() {
        return want & X == 0 || st.is_dir != 0 || st.mode & 0o111 != 0;
    }
    let bits = if c.uid == st.uid {
        st.mode >> 6
    } else if c.gid == st.gid {
        st.mode >> 3
    } else {
        st.mode
    } & 7;
    bits & want == want
}

/// The calling process's credentials (root for the kernel's own threads).
pub fn current() -> Cred {
    crate::proc::current_process().map(|p| p.cred()).unwrap_or(Cred::ROOT)
}

// ---- accounts -------------------------------------------------------------------------

/// Files of the system folder ([`crate::fs::private`]).
const DB: &str = "passwd";
const GROUPS: &str = "groups";
const ROUNDS: u32 = 20_000;
/// Wait after a wrong password, so guessing is slow.
const FAIL_DELAY_MS: u64 = 1000;

#[derive(Clone)]
struct Account {
    name: String,
    uid: u32,
    gid: u32,
    admin: bool,
    salt: [u8; 16],
    hash: Option<[u8; 32]>,
}

/// One password check or change at a time (the file is read and written whole).
static LOCK: Mutex<()> = Mutex::new(());
/// Held from a password check until its failure delay is over, so the delay
/// limits guesses for the whole system. Without it a program could start
/// many threads and have each one wait out its own delay in parallel.
static ATTEMPT: Mutex<()> = Mutex::new(());

fn defaults() -> Vec<Account> {
    let a = |name: &str, uid, gid| Account { name: String::from(name), uid, gid, admin: true, salt: [0; 16], hash: None };
    alloc::vec![a("root", user::ROOT, 0), a("user", user::DEFAULT_UID, user::DEFAULT_GID)]
}

fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    if s.len() != 2 * N {
        return None;
    }
    let mut out = [0u8; N];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

fn hex(b: &[u8]) -> String {
    let mut s = String::new();
    for x in b {
        s.push_str(&alloc::format!("{:02x}", x));
    }
    s
}

/// The accounts: the built-in two, updated and extended by the file.
/// Malformed lines are skipped.
fn load() -> Vec<Account> {
    let mut list = defaults();
    let Ok(data) = crate::fs::private::read(DB) else { return list };
    let text = String::from_utf8_lossy(&data);
    for line in text.lines() {
        let f: Vec<&str> = line.split(':').collect();
        if f.len() != 6 || f[0].is_empty() {
            continue;
        }
        let (Ok(uid), Ok(gid)) = (f[1].parse::<u32>(), f[2].parse::<u32>()) else { continue };
        let hash = if f[5].is_empty() { None } else { unhex::<32>(f[5]) };
        let salt = unhex::<16>(f[4]).unwrap_or([0; 16]);
        let acc = Account { name: String::from(f[0]), uid, gid, admin: f[3] == "1", salt, hash };
        match list.iter_mut().find(|a| a.uid == uid) {
            Some(a) => *a = acc,
            None => list.push(acc),
        }
    }
    list
}

/// Write the account file, readable by root only. A `/home` that cannot
/// keep it private (FAT, no disk) is refused instead of storing passwords
/// where anyone can read or replace them.
fn save(list: &[Account]) -> Result<(), isize> {
    let mut text = String::new();
    for a in list {
        let (salt, hash) = match a.hash {
            Some(h) => (hex(&a.salt), hex(&h)),
            None => (String::new(), String::new()),
        };
        text.push_str(&alloc::format!("{}:{}:{}:{}:{}:{}\n", a.name, a.uid, a.gid, a.admin as u8, salt, hash));
    }
    crate::fs::private::write(DB, text.as_bytes())
}

fn hash_of(password: &[u8], salt: &[u8; 16]) -> [u8; 32] {
    let mut out = [0u8; 32];
    sha256::pbkdf2(password, salt, ROUNDS, &mut out);
    out
}

fn verify(a: &Account, password: &[u8]) -> bool {
    match a.hash {
        Some(h) => sha256::ct_eq(&hash_of(password, &a.salt), &h),
        None => false,
    }
}

fn read_password(ptr: usize, len: usize) -> Result<Vec<u8>, isize> {
    if len > user::MAX_PASSWORD {
        return Err(-err::EINVAL);
    }
    Ok(um::read_bytes(ptr, len)?)
}

fn refuse() -> isize {
    crate::sched::sleep_ms(FAIL_DELAY_MS);
    -err::EACCES
}

/// `ELEVATE(password, len)`.
pub fn sys_elevate(ptr: usize, len: usize) -> Result<isize, isize> {
    let pw = read_password(ptr, len)?;
    let p = crate::proc::current_process().ok_or(-err::ESRCH)?;
    let c = p.cred();
    if c.is_root() {
        return Ok(0);
    }
    let attempt = ATTEMPT.lock();
    let ok = {
        let _g = LOCK.lock();
        load().iter().find(|a| a.uid == c.uid).is_some_and(|a| a.admin && verify(a, &pw))
    };
    if !ok {
        klog!("users: pid {} ({}) was refused root", p.pid, p.name);
        let e = refuse();
        drop(attempt);
        return Err(e);
    }
    drop(attempt);
    p.set_cred(Cred::ROOT);
    klog!("users: pid {} ({}) became root", p.pid, p.name);
    Ok(0)
}

/// `RESET(password, len)`. The next start does it, before anything uses `/home`.
pub fn sys_reset(ptr: usize, len: usize) -> Result<isize, isize> {
    let pw = read_password(ptr, len)?;
    let p = crate::proc::current_process().ok_or(-err::ESRCH)?;
    let c = p.cred();
    if !c.is_root() {
        let is_admin = {
            let _g = LOCK.lock();
            load().iter().any(|a| a.uid == c.uid && a.admin)
        };
        if !is_admin || !crate::permission::who().is_user() {
            klog!("system: pid {} ({}) may not reset the system", p.pid, p.name);
            return Err(-err::EPERM);
        }
        if !check_password(c.uid, &pw) {
            return Err(-err::EACCES);
        }
    }
    let language = crate::config::get(abi::config::LANGUAGE);
    crate::fs::private::write(crate::fs::private::RESET, alloc::format!("language={language}\nsetup=1\n").as_bytes())?;
    crate::fs::sync_all();
    klog!("system: pid {} ({}) asked for a reset with the next start", p.pid, p.name);
    Ok(0)
}

/// `LOGIN(name, len, password, len)`: a program of root goes on as this account, if the password is
/// right. An account without one needs none, but nobody comes in as root without a password.
pub fn sys_login(name: usize, name_len: usize, ptr: usize, len: usize) -> Result<isize, isize> {
    if name_len > user::MAX_PASSWORD {
        return Err(-err::EINVAL);
    }
    let name = um::read_bytes(name, name_len)?;
    let pw = read_password(ptr, len)?;
    let p = crate::proc::current_process().ok_or(-err::ESRCH)?;
    if !p.cred().is_root() {
        return Err(-err::EPERM);
    }
    let _attempt = ATTEMPT.lock();
    let found = {
        let _g = LOCK.lock();
        load().into_iter().find(|a| a.name.as_bytes() == name).filter(|a| match a.hash {
            Some(_) => verify(a, &pw),
            None => a.uid != user::ROOT && pw.is_empty(),
        })
    };
    let Some(a) = found else {
        klog!("users: login as '{}' refused", String::from_utf8_lossy(&name).escape_debug());
        return Err(refuse());
    };
    p.set_cred(Cred { uid: a.uid, gid: a.gid });
    klog!("users: {} logged in (pid {})", a.name, p.pid);
    Ok(a.uid as isize)
}

/// `PASSWD(old, old_len, new, new_len)`.
pub fn sys_passwd(old: usize, old_len: usize, new: usize, new_len: usize) -> Result<isize, isize> {
    let old = read_password(old, old_len)?;
    let new = read_password(new, new_len)?;
    let c = current();
    let attempt = ATTEMPT.lock();
    let _g = LOCK.lock();
    let list = load();
    let a = list.iter().find(|a| a.uid == c.uid).ok_or(-err::ENOENT)?;
    let allowed = match a.hash {
        Some(_) => verify(a, &old),
        None => old.is_empty(),
    };
    if !allowed {
        drop(_g);
        let e = refuse();
        drop(attempt);
        return Err(e);
    }
    drop(attempt);
    let (mut salt, mut hash) = ([0; 16], None);
    if !new.is_empty() {
        crate::random::fill(&mut salt);
        hash = Some(hash_of(&new, &salt));
    }
    // Hashing takes a while. What an account tool wrote meanwhile has to stay.
    let mut list = load();
    let a = list.iter_mut().find(|a| a.uid == c.uid).ok_or(-err::ENOENT)?;
    (a.salt, a.hash) = (salt, hash);
    save(&list)?;
    klog!("users: password of uid {} {}", c.uid, if new.is_empty() { "removed" } else { "changed" });
    Ok(0)
}

/// `USER_NAME(uid, buf, len)`.
pub fn sys_user_name(uid: usize, buf: usize, len: usize) -> Result<isize, isize> {
    let uid = u32::try_from(uid).map_err(|_| -err::ENOENT)?;
    let name = {
        let _g = LOCK.lock();
        load().into_iter().find(|a| a.uid == uid).map(|a| a.name).ok_or(-err::ENOENT)?
    };
    give_name(&name, buf, len)
}

/// `GROUP_NAME(gid, buf, len)`. Without a name of its own a group is called like the account with
/// the same number.
pub fn sys_group_name(gid: usize, buf: usize, len: usize) -> Result<isize, isize> {
    let gid = u32::try_from(gid).map_err(|_| -err::ENOENT)?;
    let name = {
        let _g = LOCK.lock();
        let data = crate::fs::private::read(GROUPS).unwrap_or_default();
        let text = String::from_utf8_lossy(&data);
        let named = text.lines().filter_map(|l| l.split_once(':')).find(|(n, g)| !n.is_empty() && g.parse() == Ok(gid)).map(|g| String::from(g.0));
        named.or_else(|| load().into_iter().find(|a| a.uid == gid).map(|a| a.name)).ok_or(-err::ENOENT)?
    };
    give_name(&name, buf, len)
}

fn give_name(name: &str, buf: usize, len: usize) -> Result<isize, isize> {
    if len < name.len() {
        return Err(-err::ERANGE);
    }
    um::copy_to_user(buf, name.as_bytes())?;
    Ok(name.len() as isize)
}

/// Whether account `uid` has a password set.
pub fn has_password(uid: u32) -> bool {
    let _g = LOCK.lock();
    load().iter().any(|a| a.uid == uid && a.hash.is_some())
}

/// Check the password of `uid` without changing any credentials (the lock
/// screen). An account without a password accepts only the empty one. A
/// wrong password waits as `ELEVATE` does, under the same system-wide lock.
pub fn check_password(uid: u32, password: &[u8]) -> bool {
    let attempt = ATTEMPT.lock();
    let ok = {
        let _g = LOCK.lock();
        load().iter().find(|a| a.uid == uid).is_some_and(|a| match a.hash {
            Some(_) => verify(a, password),
            None => password.is_empty(),
        })
    };
    if !ok {
        klog!("wm: unlock refused");
        refuse();
    }
    drop(attempt);
    ok
}

/// `SETUID(uid)` / `SETGID(gid)`: root may become anyone; others may only
/// "change" to what they already are.
pub fn sys_setid(id: usize, group: bool) -> Result<isize, isize> {
    let id = u32::try_from(id).map_err(|_| -err::EINVAL)?;
    if id == user::KEEP {
        return Err(-err::EINVAL);
    }
    let p = crate::proc::current_process().ok_or(-err::ESRCH)?;
    let mut c = p.cred();
    let same = if group { c.gid == id } else { c.uid == id };
    if !c.is_root() && !same {
        return Err(-err::EPERM);
    }
    if group {
        c.gid = id;
    } else {
        c.uid = id;
    }
    p.set_cred(c);
    Ok(0)
}
