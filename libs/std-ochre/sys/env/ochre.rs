//! Environment variables. A program has those that `Command` started it with.
//! One that was started without any (by the desktop, say) begins with the same
//! defaults as the C library's (HOME, PATH, TMPDIR, USER, LOGNAME).

pub use super::common::Env;

use crate::ffi::{OsStr, OsString};
use crate::io;
use crate::sync::Mutex;
use crate::sys::pal::{abi, call};

static VARS: Mutex<Option<Vec<(OsString, OsString)>>> = Mutex::new(None);

fn user_name() -> OsString {
    let uid = call(abi::sys::GETUID, 0, 0, 0);
    if uid == 0 { OsString::from("root") } else { OsString::from("user") }
}

/// What the program was started with, if anything.
fn given() -> Option<Vec<(OsString, OsString)>> {
    let n = call(abi::sys::GETENV, 0, 0, 0);
    let mut buf = vec![0u8; usize::try_from(n).ok()?];
    if call(abi::sys::GETENV, buf.as_mut_ptr() as usize, buf.len(), 0) != n {
        return None;
    }
    let all = String::from_utf8(buf).ok()?;
    Some(abi::env::entries(&all).map(|(k, v)| (OsString::from(k), OsString::from(v))).collect())
}

fn with<R>(f: impl FnOnce(&mut Vec<(OsString, OsString)>) -> R) -> R {
    let mut g = VARS.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(|| given().unwrap_or_else(defaults)))
}

fn defaults() -> Vec<(OsString, OsString)> {
    let user = user_name();
    vec![
        (OsString::from("HOME"), OsString::from("/home")),
        (OsString::from("PATH"), OsString::from("/sys/apps:/home/apps")),
        (OsString::from("TMPDIR"), OsString::from("/tmp")),
        (OsString::from("USER"), user.clone()),
        (OsString::from("LOGNAME"), user),
    ]
}

pub fn env() -> Env {
    Env::new(with(|v| v.clone()))
}

pub fn getenv(k: &OsStr) -> Option<OsString> {
    with(|v| v.iter().find(|(n, _)| n == k).map(|(_, val)| val.clone()))
}

fn valid(k: &OsStr) -> bool {
    let b = k.as_encoded_bytes();
    !b.is_empty() && !b.contains(&b'=') && !b.contains(&0)
}

pub unsafe fn setenv(k: &OsStr, val: &OsStr) -> io::Result<()> {
    if !valid(k) || val.as_encoded_bytes().contains(&0) {
        return Err(io::const_error!(io::ErrorKind::InvalidInput, "invalid environment variable"));
    }
    with(|v| match v.iter_mut().find(|(n, _)| n == k) {
        Some(e) => e.1 = val.to_owned(),
        None => v.push((k.to_owned(), val.to_owned())),
    });
    Ok(())
}

pub unsafe fn unsetenv(k: &OsStr) -> io::Result<()> {
    if !valid(k) {
        return Err(io::const_error!(io::ErrorKind::InvalidInput, "invalid environment variable"));
    }
    with(|v| v.retain(|(n, _)| n != k));
    Ok(())
}
