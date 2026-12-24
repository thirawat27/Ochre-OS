//! `/dev`: devices that are plain streams of bytes.
//!
//! `null` swallows what is written and is empty, `zero` and `full` give zeros
//! (`full` is always out of space), `random` and `urandom` give random bytes
//! and mix in what is written. `speaker` (x86_64) sounds a tone for the text `HERTZ MILLISECONDS`.
//!
//! `serial` is the serial port. In the text mode (see `crate::textmode`) `screen` and `keys` are
//! there as well. These three are root's.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;

use super::{FileSystem, FsResult, Inode, dirent};
use crate::textmode;
use abi::{DirEntry, FileInfo, Stat, err, kind};

#[cfg(target_arch = "x86_64")]
const NAMES: [&str; 9] = ["full", "keys", "null", "random", "screen", "serial", "speaker", "urandom", "zero"];
#[cfg(not(target_arch = "x86_64"))]
const NAMES: [&str; 8] = ["full", "keys", "null", "random", "screen", "serial", "urandom", "zero"];

fn names() -> impl Iterator<Item = &'static str> {
    NAMES.into_iter().filter(|n| textmode::active() || !matches!(*n, "keys" | "screen"))
}

struct Root;
struct Device(&'static str);

pub struct DevFs;

impl FileSystem for DevFs {
    fn root(&self) -> Arc<dyn Inode> {
        Arc::new(Root)
    }
    fn name(&self) -> &'static str {
        "devfs"
    }
}

impl Inode for Root {
    fn stat(&self) -> Stat {
        Stat { is_dir: 1, read_only: 1, mode: 0o755, ..Default::default() }
    }
    fn id(&self) -> Option<(u64, u64)> {
        Some((super::DEV_DEVFS, 1))
    }
    fn lookup(&self, name: &str) -> FsResult<Arc<dyn Inode>> {
        let name = names().find(|n| *n == name).ok_or(-err::ENOENT)?;
        Ok(Arc::new(Device(name)))
    }
    fn readdir(&self) -> FsResult<Vec<DirEntry>> {
        Ok(names().map(|n| dirent(n, 0, false, 0)).collect())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl Inode for Device {
    fn stat(&self) -> Stat {
        Stat { mode: if matches!(self.0, "keys" | "screen" | "serial") { 0o600 } else { 0o666 }, ..Default::default() }
    }
    fn id(&self) -> Option<(u64, u64)> {
        // The directory itself is 1.
        Some((super::DEV_DEVFS, NAMES.iter().position(|n| *n == self.0)? as u64 + 2))
    }
    fn info(&self) -> FileInfo {
        FileInfo { kind: kind::DEVICE, ..super::info_of(&self.stat(), self.id().unwrap_or_default()) }
    }
    fn read_at(&self, off: u64, buf: &mut [u8]) -> FsResult<usize> {
        match self.0 {
            "null" | "speaker" => return Ok(0),
            "keys" => return textmode::read_keys(buf),
            "serial" => return textmode::read_serial(buf),
            "screen" => {
                let size = textmode::screen_size()?;
                let rest = size.get(off as usize..).unwrap_or_default();
                let n = rest.len().min(buf.len());
                buf[..n].copy_from_slice(&rest[..n]);
                return Ok(n);
            }
            "zero" | "full" => buf.fill(0),
            _ => crate::random::fill(buf),
        }
        Ok(buf.len())
    }
    fn write_at(&self, off: u64, buf: &[u8]) -> FsResult<usize> {
        match self.0 {
            "full" => return Err(-err::ENOSPC),
            "keys" => return Err(-err::EACCES),
            "serial" => crate::hal::serial_write(buf),
            "screen" => return textmode::draw(off, buf),
            #[cfg(target_arch = "x86_64")]
            "speaker" => crate::drivers::speaker::write(buf)?,
            "random" | "urandom" => crate::random::add_seed(buf),
            _ => {}
        }
        Ok(buf.len())
    }
    /// A device keeps no times, and `touch` is no mistake.
    fn set_times(&self, _atime: Option<i64>, _mtime: Option<i64>) -> FsResult<()> {
        Ok(())
    }
    fn truncate(&self, _size: u64) -> FsResult<()> {
        Ok(())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}
