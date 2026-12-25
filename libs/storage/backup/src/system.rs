//! The files of this computer.

use std::fs;
use std::io::{self, Read, Write};

use rt::sys;

use crate::files::{Files, Info, Kind, Out};

pub struct System;

/// Where a backup can go: disks other than that of `/home` that stay when the computer is off.
pub fn places() -> Vec<String> {
    let mounts = rt::fs::mounts();
    let mut all: Vec<String> = mounts
        .lines()
        .filter_map(|l| l.split(' ').next())
        .filter(|m| m.starts_with('/') && !matches!(*m, "/" | "/home" | "/sys" | "/proc" | "/dev" | "/boot" | "/tmp"))
        .map(str::to_owned)
        .collect();
    all.sort();
    all
}

fn error(e: isize) -> io::Error {
    io::Error::from_raw_os_error(e.unsigned_abs() as i32)
}

fn check(r: isize) -> io::Result<()> {
    if r < 0 { Err(error(r)) } else { Ok(()) }
}

#[cfg(target_os = "ochre")]
mod know {
    use super::*;

    pub fn path(path: &str, follow: bool) -> io::Result<abi::FileInfo> {
        let mut i = abi::FileInfo::default();
        check(sys::call4(sys::FILE_INFO, path.as_ptr() as usize, path.len(), usize::from(follow), &mut i as *mut _ as usize))?;
        Ok(i)
    }

    pub fn file(f: &rt::fs::File) -> io::Result<abi::FileInfo> {
        let mut i = abi::FileInfo::default();
        check(sys::call2(sys::FD_INFO, f.fd(), &mut i as *mut _ as usize))?;
        Ok(i)
    }
}

/// For previews on another system, which has less to say.
#[cfg(not(target_os = "ochre"))]
mod know {
    use super::*;

    fn of(m: &fs::Metadata, dev: u64) -> abi::FileInfo {
        let kind = if m.is_symlink() {
            abi::kind::LINK
        } else if m.is_dir() {
            abi::kind::DIR
        } else {
            abi::kind::FILE
        };
        let time = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |t| t.as_secs());
        abi::FileInfo { size: m.len(), dev, mtime: time as i64, uid: 1000, gid: 1000, mode: if m.is_dir() { 0o755 } else { 0o644 }, kind, ..Default::default() }
    }

    pub fn path(path: &str, follow: bool) -> io::Result<abi::FileInfo> {
        let m = if follow { fs::metadata(path) } else { fs::symlink_metadata(path) }?;
        let dev = places().iter().position(|p| path == p || path.starts_with(&format!("{p}/"))).map_or(0, |i| i as u64 + 1);
        Ok(of(&m, dev))
    }

    pub fn file(f: &rt::fs::File) -> io::Result<abi::FileInfo> {
        let s = f.stat().map_err(error)?;
        Ok(abi::FileInfo { size: s.size, mtime: s.mtime as i64, uid: s.uid, gid: s.gid, mode: s.mode, kind: s.is_dir, ..Default::default() })
    }
}

fn info(i: &abi::FileInfo, link: impl FnOnce() -> io::Result<String>) -> io::Result<Info> {
    let kind = match i.kind {
        abi::kind::FILE => Kind::File,
        abi::kind::DIR => Kind::Folder,
        abi::kind::LINK => Kind::Link(link()?),
        _ => Kind::Other,
    };
    Ok(Info { kind, size: i.size, time: i.mtime.max(0) as u64, mode: i.mode, uid: i.uid, gid: i.gid, id: (i.dev, i.ino) })
}

/// A file that is read. That of the standard library does not say which file it is.
struct In(rt::fs::File);

impl Read for In {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        self.0.read(to).map_err(error)
    }
}

struct File(fs::File);

impl Write for File {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl Out for File {
    fn sync(&mut self) -> io::Result<()> {
        self.0.sync_all()
    }
}

impl Files for System {
    fn info(&self, path: &str) -> io::Result<Info> {
        info(&know::path(path, false)?, || Ok(fs::read_link(path)?.to_string_lossy().into_owned()))
    }

    fn names(&self, folder: &str) -> io::Result<Vec<String>> {
        fs::read_dir(folder)?.map(|e| Ok(e?.file_name().to_string_lossy().into_owned())).collect()
    }

    fn volume(&self, folder: &str) -> io::Result<u64> {
        Ok(know::path(folder, true)?.dev)
    }

    fn open(&self, path: &str) -> io::Result<(Box<dyn Read>, Info)> {
        let f = rt::fs::File::open_read(path).map_err(error)?;
        let i = info(&know::file(&f)?, || Ok(String::new()))?;
        Ok((Box::new(In(f)), i))
    }

    fn create(&self, path: &str) -> io::Result<Box<dyn Out>> {
        let f = fs::File::create_new(path)?;
        // A stick has no permissions.
        _ = self.set_mode(path, 0o600);
        Ok(Box::new(File(f)))
    }

    fn create_folder(&self, path: &str) -> io::Result<()> {
        fs::create_dir(path)?;
        _ = self.set_mode(path, 0o700);
        Ok(())
    }

    fn create_link(&self, to: &str, path: &str) -> io::Result<()> {
        check(sys::call4(sys::SYMLINK, to.as_ptr() as usize, to.len(), path.as_ptr() as usize, path.len()))
    }

    fn remove(&self, path: &str) -> io::Result<()> {
        if fs::symlink_metadata(path)?.is_dir() { fs::remove_dir(path) } else { fs::remove_file(path) }
    }

    fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn sync(&self, path: &str) -> io::Result<()> {
        // Another system may want to write to a file before it can wait for it.
        if cfg!(target_os = "ochre") { fs::File::open(path)?.sync_all() } else { Ok(()) }
    }

    fn set_owner(&self, path: &str, uid: u32, gid: u32) -> io::Result<()> {
        rt::user::chown(path, uid, gid).map_err(error)
    }

    fn set_mode(&self, path: &str, mode: u16) -> io::Result<()> {
        rt::user::chmod(path, mode).map_err(error)
    }

    fn set_time(&self, path: &str, time: u64) -> io::Result<()> {
        let t = abi::FileTimes { atime: abi::times::KEEP, mtime: time as i64 };
        check(sys::call4(sys::SET_TIMES, path.as_ptr() as usize, path.len(), 0, &t as *const _ as usize))
    }

    fn user(&self) -> u32 {
        rt::user::uid()
    }

    fn now(&self) -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_secs())
    }
}
