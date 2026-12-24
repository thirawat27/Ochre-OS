//! Environment variables for a new process (`SPAWN_EX` with `spawn::ENV`, `GETENV`).

use alloc::string::String;
use alloc::vec;

use rt::abi::{self, SpawnEnv, SpawnEx, err, fault, spawn};
use rt::{proc, sys};

const PROGRAM: &str = "/sys/apps/selftest";

/// Every check: (name, passed).
pub fn checks() -> [(&'static str, bool); 5] {
    [
        ("env: a child gets its variables", handed_over()),
        ("env: none and old callers", none_given()),
        ("env: refusals", refusals()),
        ("env: bad pointer killed", crate::run(&["env-badptr"]) == killed()),
        ("env: the largest", largest()),
    ]
}

fn killed() -> i32 {
    -(100 + fault::BAD_SYSCALL_POINTER)
}

/// Starts `selftest MODE` with a block as it is given.
fn start(mode: &str, flags: u32, env_ptr: u64, env_len: u64) -> isize {
    let args = alloc::format!("{mode}\0");
    let ex = SpawnEnv { ex: SpawnEx { stdio: [-1; 3], flags, ..Default::default() }, env_ptr, env_len };
    sys::call5(sys::SPAWN_EX, PROGRAM.as_ptr() as usize, PROGRAM.len(), args.as_ptr() as usize, args.len(), &ex as *const SpawnEnv as usize)
}

/// The exit code of a child with these variables, or the error.
fn child(mode: &str, vars: &[u8]) -> isize {
    match start(mode, spawn::ENV, vars.as_ptr() as u64, vars.len() as u64) {
        pid if pid > 0 => proc::wait(pid as u32).map_or(-1000, |c| c as isize),
        e => e,
    }
}

/// Children `selftest env-…`.
pub fn run_child(mode: &str) -> i32 {
    let mut small = [0xaau8; 4];
    let ok = match mode {
        "env-some" => {
            let full = sys::call2(sys::GETENV, small.as_mut_ptr() as usize, 3);
            let vars = proc::env().unwrap_or_default();
            // Cut to the buffer, and the whole length told.
            full == "A=1\0EMPTY=\0TH=ก=ข\0".len() as isize
                && small == [b'A', b'=', b'1', 0xaa]
                && vars.iter().map(|(n, v)| (n.as_str(), v.as_str())).eq([("A", "1"), ("EMPTY", ""), ("TH", "ก=ข")])
        }
        "env-empty" => proc::env().is_some_and(|v| v.is_empty()),
        "env-none" => proc::env().is_none() && sys::call2(sys::GETENV, small.as_mut_ptr() as usize, 4) == -err::ENOENT,
        "env-max" => proc::env().is_some_and(|v| v.len() == 1 && v[0].1.len() == abi::env::MAX - 3),
        "env-badptr" => {
            start("env-none", spawn::ENV, 8, 16);
            false // not reached
        }
        _ => false,
    };
    !ok as i32
}

fn handed_over() -> bool {
    let vars = [("A", "1"), ("EMPTY", ""), ("TH", "ก=ข")];
    let by_rt = proc::spawn_env(PROGRAM, &["env-some"], "", [-1; 3], &vars).and_then(proc::wait);
    let bad = |name, value| proc::spawn_env(PROGRAM, &["env-some"], "", [-1; 3], &[(name, value)]) == Err(-err::EINVAL);
    crate::check_all("env", &[by_rt == Ok(0), child("env-empty", b"") == 0, bad("", "1"), bad("A=B", "1"), bad("A\0", "1"), bad("A", "\0B=1")])
}

/// Without the bit what stands behind the old block is not looked at.
fn none_given() -> bool {
    let old = start("env-none", 0, 8, u64::MAX);
    crate::check_all(
        "no env",
        &[
            old > 0 && proc::wait(old as u32) == Ok(0),
            crate::run(&["env-none"]) == 0,
            proc::spawn_ex(PROGRAM, &["env-none"], "", [-1; 3]).and_then(proc::wait) == Ok(0),
        ],
    )
}

fn refusals() -> bool {
    let refused = |vars: &[u8]| child("env-none", vars) == -err::EINVAL;
    const UNKNOWN: u32 = (spawn::ENV | spawn::AS | spawn::TYPED) + 1;
    let sized = |len: u64| start("env-none", spawn::ENV, PROGRAM.as_ptr() as u64, len);
    crate::check_all(
        "env refusals",
        &[
            refused(b"A=1"),
            refused(b"A\0"),
            refused(b"=1\0"),
            refused(b"\0"),
            refused(b"A=1\0\0"),
            refused(b"A=\xff\0"),
            sized(abi::env::MAX as u64 + 1) == -err::E2BIG,
            sized(1 << 32) == -err::E2BIG,
            sized(u64::MAX) == -err::E2BIG,
            start("env-none", UNKNOWN, 0, 0) == -err::EINVAL,
            start("env-none", UNKNOWN | spawn::ENV, 0, 0) == -err::EINVAL,
            start("env-none", u32::MAX, 0, 0) == -err::EINVAL,
        ],
    )
}

fn largest() -> bool {
    let mut vars = String::from("A=");
    vars.extend(vec!['x'; abi::env::MAX - 3]);
    vars.push('\0');
    vars.len() == abi::env::MAX && child("env-max", vars.as_bytes()) == 0
}
