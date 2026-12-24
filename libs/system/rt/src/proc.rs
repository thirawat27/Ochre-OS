//! Processes.

use alloc::string::String;
use alloc::vec::Vec;

use crate::sys::{self, call1, call2, call3, call4, call5, check};

pub fn exit(code: i32) -> ! {
    call1(sys::EXIT, code as usize);
    loop {
        core::hint::spin_loop();
    }
}

pub fn getpid() -> u32 {
    call1(sys::GETPID, 0) as u32
}

/// Start a program. `path` may be absolute or a bare app name (searched in
/// /sys/apps and /home/apps).
pub fn spawn(path: &str, args: &[&str]) -> Result<u32, isize> {
    let mut a = String::new();
    for x in args {
        a.push_str(x);
        a.push('\0');
    }
    check(call4(sys::SPAWN, path.as_ptr() as usize, path.len(), a.as_ptr() as usize, a.len())).map(|p| p as u32)
}

/// From now on this program and what it starts reach only the files of `rules` (lines of
/// `r PATH` to read and `w PATH` to change), and the network and windows if `allow` has them
/// ([`abi::sandbox`]). There is no way back.
pub fn sandbox(rules: &str, allow: usize) -> Result<(), isize> {
    check(call3(sys::SANDBOX, rules.as_ptr() as usize, rules.len(), allow)).map(|_| ())
}

/// Start a program with descriptors `stdio` (-1 for none) as its 0, 1, 2
/// and `cwd` (empty for the default) as its working directory. The
/// program's [`println!`](crate::println) output then goes to descriptor 1.
pub fn spawn_ex(path: &str, args: &[&str], cwd: &str, stdio: [i32; 3]) -> Result<u32, isize> {
    let mut a = String::new();
    for x in args {
        a.push_str(x);
        a.push('\0');
    }
    let ex = abi::SpawnEx { stdio, cwd_ptr: cwd.as_ptr() as u64, cwd_len: cwd.len() as u64, ..Default::default() };
    check(call5(sys::SPAWN_EX, path.as_ptr() as usize, path.len(), a.as_ptr() as usize, a.len(), &ex as *const abi::SpawnEx as usize)).map(|p| p as u32)
}

/// Like [`spawn_ex`] with environment variables, which are all that the program gets (others
/// start with their defaults). `EINVAL` for a name or value that cannot be one.
pub fn spawn_env(path: &str, args: &[&str], cwd: &str, stdio: [i32; 3], vars: &[(&str, &str)]) -> Result<u32, isize> {
    spawn_with(path, args, cwd, stdio, vars, None, false)
}

/// Like [`spawn_env`] for a command that the user has just typed and waits for
/// ([`abi::spawn::TYPED`]).
pub fn spawn_typed(path: &str, args: &[&str], cwd: &str, stdio: [i32; 3], vars: &[(&str, &str)]) -> Result<u32, isize> {
    spawn_with(path, args, cwd, stdio, vars, None, true)
}

/// Like [`spawn_env`] as the user and group `who`. Only for root (`EPERM`).
pub fn spawn_as(path: &str, args: &[&str], cwd: &str, stdio: [i32; 3], vars: &[(&str, &str)], who: (u32, u32)) -> Result<u32, isize> {
    spawn_with(path, args, cwd, stdio, vars, Some(who), false)
}

fn spawn_with(path: &str, args: &[&str], cwd: &str, stdio: [i32; 3], vars: &[(&str, &str)], who: Option<(u32, u32)>, typed: bool) -> Result<u32, isize> {
    let mut a = String::new();
    for x in args {
        a.push_str(x);
        a.push('\0');
    }
    let mut e = String::new();
    for (name, value) in vars {
        if !abi::env::is_variable(name, value) {
            return Err(-abi::err::EINVAL);
        }
        e.extend([name, "=", value, "\0"]);
    }
    let flags = abi::spawn::ENV | if who.is_some() { abi::spawn::AS } else { 0 } | if typed { abi::spawn::TYPED } else { 0 };
    let (uid, gid) = who.unwrap_or_default();
    let ex = abi::SpawnEx { stdio, flags, cwd_ptr: cwd.as_ptr() as u64, cwd_len: cwd.len() as u64 };
    let env = abi::SpawnEnv { ex, env_ptr: e.as_ptr() as u64, env_len: e.len() as u64 };
    let ex = abi::SpawnAs { env, uid, gid };
    check(call5(sys::SPAWN_EX, path.as_ptr() as usize, path.len(), a.as_ptr() as usize, a.len(), &ex as *const abi::SpawnAs as usize)).map(|p| p as u32)
}

/// The environment variables this program was started with, or `None` if it was given none.
pub fn env() -> Option<Vec<(String, String)>> {
    let len = check(call2(sys::GETENV, 0, 0)).ok()?;
    let mut buf = alloc::vec![0u8; len];
    check(call2(sys::GETENV, buf.as_mut_ptr() as usize, len)).ok()?;
    let all = String::from_utf8(buf).ok()?;
    Some(abi::env::entries(&all).map(|(n, v)| (n.into(), v.into())).collect())
}

/// Create a pipe; returns (read fd, write fd). `flags`: `abi::pipe`.
pub fn pipe(flags: usize) -> Result<(usize, usize), isize> {
    let mut fds = [0u32; 2];
    check(call2(sys::PIPE, fds.as_mut_ptr() as usize, flags))?;
    Ok((fds[0] as usize, fds[1] as usize))
}

/// Make descriptor `new` refer to the same object as `old`.
pub fn dup2(old: usize, new: usize) -> Result<usize, isize> {
    check(call2(sys::DUP2, old, new))
}

pub fn kill(pid: u32) -> Result<(), isize> {
    check(call1(sys::KILL, pid as usize)).map(|_| ())
}

/// Wait for a process to exit and return its exit code.
pub fn wait(pid: u32) -> Result<i32, isize> {
    let mut code: i32 = 0;
    check(sys::call3(sys::WAIT, pid as usize, usize::MAX, &mut code as *mut i32 as usize)).map(|_| code)
}

/// Like [`wait`] with a timeout in milliseconds.
pub fn wait_timeout(pid: u32, ms: u64) -> Result<i32, isize> {
    let mut code: i32 = 0;
    check(sys::call3(sys::WAIT, pid as usize, ms as usize, &mut code as *mut i32 as usize)).map(|_| code)
}

pub fn ps() -> Vec<abi::ProcInfo> {
    let mut v = alloc::vec![abi::ProcInfo::default(); 256];
    let n = call2(sys::PS, v.as_mut_ptr() as usize, v.len());
    v.truncate((n.max(0) as usize).min(256));
    v
}

pub fn yield_now() {
    call1(sys::YIELD, 0);
}
