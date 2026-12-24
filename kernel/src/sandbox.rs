//! Sandboxes: a program that sees only some folders and may do only some things.
//!
//! A process restricts itself (`SANDBOX`), and the programs it starts inherit
//! that. There is no way out: a second call can only take more away.
//!
//! Files: a list of folders and files, each to read or also to change; the
//! rest does not exist for it as far as opening and listing go (`EACCES`).
//! Paths are compared after symbolic links, so a link cannot lead out.
//! Processes: it sees and signals only those in the same sandbox or one made in it.
//! The network, and windows with sound, are allowed or not. What concerns the whole
//! computer (accounts, disks, settings, power, pictures of the screen, local
//! sockets of others) is never allowed.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::{err, sandbox, sys};

pub struct Sandbox {
    /// Folders and files, and whether they may be changed.
    rules: Vec<(String, bool)>,
    /// `abi::sandbox` flags.
    allow: usize,
    outer: Option<Arc<Sandbox>>,
}

/// Most folders and files in one sandbox.
const MAX_RULES: usize = 64;

/// Whether `path` is `folder` or in it.
fn within(path: &str, folder: &str) -> bool {
    folder == "/" || path.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

impl Sandbox {
    fn permits(&self, path: &str, change: bool) -> bool {
        self.rules.iter().any(|(folder, w)| (*w || !change) && within(path, folder))
    }
}

/// The caller's sandbox.
fn current() -> Option<Arc<Sandbox>> {
    crate::proc::current_process().and_then(|p| p.sandbox.lock().clone())
}

/// Whether the calling process may open `path` (after symbolic links), or change it.
pub fn check_path(path: &str, change: bool) -> Result<(), isize> {
    if current().is_none_or(|s| s.permits(path, change)) { Ok(()) } else { Err(-err::EACCES) }
}

/// Whether the calling process may know of `p`: it is in the same sandbox, or in one made there.
pub fn sees(p: &crate::proc::Process) -> bool {
    let Some(own) = current() else { return true };
    let mut at = p.sandbox.lock().clone();
    while let Some(s) = at {
        if Arc::ptr_eq(&s, &own) {
            return true;
        }
        at = s.outer.clone();
    }
    false
}

/// Whether the calling process may use system call `num` at all.
pub fn check_call(num: usize) -> Result<(), isize> {
    let need = match num {
        sys::SOCKET..=sys::NET_INFO6 | sys::NET_BIND..=sys::NET_SHUTDOWN => sandbox::NETWORK,
        sys::ELEVATE | sys::SETUID | sys::SETGID | sys::PASSWD | sys::CHOWN => usize::MAX,
        sys::SHUTDOWN | sys::REBOOT | sys::RESET | sys::SET_TIME | sys::CONFIG_SET | sys::DMESG => usize::MAX,
        sys::DISK_CHECK | sys::DISK_LIST | sys::DISK_OPEN | sys::BOOT_FILE => usize::MAX,
        sys::LOCAL_LISTEN | sys::LOCAL_CONNECT => usize::MAX,
        sys::SCREEN_CAPTURE | sys::SCREEN_PART | sys::WIN_SNAPSHOT | sys::LOCK_SCREEN | sys::UNLOCK | sys::PRESS_KEY => usize::MAX,
        sys::NOTIFY_LIST | sys::NOTIFY_CLEAR | sys::NOTIFY_OPEN | sys::WM_CONFIG | sys::PERMISSION => usize::MAX,
        // Needed also without windows: the size of the screen, waiting for events, timers.
        sys::EVENT_WAIT | sys::TIMER_SET | sys::SCREEN_INFO | sys::SCREENS => return Ok(()),
        sys::WIN_CREATE..=sys::NOTIFY | sys::WIN_GLASS..=sys::WIN_HEADER | sys::DRAG_START..=sys::DRAG_TAKE => sandbox::WINDOWS,
        sys::AUDIO_OPEN..=sys::AUDIO_VOLUME | sys::GPU_OPEN..=sys::GPU_COPY => sandbox::WINDOWS,
        _ => return Ok(()),
    };
    if current().is_none_or(|s| need != usize::MAX && s.allow & need != 0) { Ok(()) } else { Err(-err::EPERM) }
}

/// `SANDBOX(rules, len, allow)`: one rule per line, `r PATH` or `w PATH`.
pub fn sys_sandbox(ptr: usize, len: usize, allow: usize) -> Result<isize, isize> {
    let p = crate::proc::current_process().ok_or(-err::ESRCH)?;
    if allow & !(sandbox::NETWORK | sandbox::WINDOWS) != 0 || len > crate::mm::user::MAX_STR {
        return Err(-err::EINVAL);
    }
    let text = crate::mm::user::read_str(ptr, len)?;
    let mut rules = Vec::new();
    for line in text.lines() {
        let (kind, path) = line.split_once(' ').ok_or(-err::EINVAL)?;
        if !matches!(kind, "r" | "w") || !path.starts_with('/') || rules.len() >= MAX_RULES {
            return Err(-err::EINVAL);
        }
        rules.push((crate::fs::normalize("/", path), kind == "w"));
    }
    let mut own = p.sandbox.lock();
    if let Some(outer) = own.as_ref()
        && (allow & !outer.allow != 0 || rules.iter().any(|(path, w)| !outer.permits(path, *w)))
    {
        return Err(-err::EPERM);
    }
    *own = Some(Arc::new(Sandbox { rules, allow, outer: own.take() }));
    drop(own);
    klog!("proc: pid {} ({}) is in a sandbox now", p.pid, p.name);
    Ok(0)
}
