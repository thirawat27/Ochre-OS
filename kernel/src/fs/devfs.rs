//! `/dev`: devices that are plain streams of bytes.
//!
//! `null` swallows what is written and is empty, `zero` and `full` give zeros
//! (`full` is always out of space), `random` and `urandom` give random bytes
//! and mix in what is written. `speaker` (x86_64) sounds a tone for the text `HERTZ MILLISECONDS`.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;

use super::{FileSystem, FsResult, Inode, dirent};
use abi::{DirEntry, Stat, err};

#[cfg(target_arch = "x86_64")]
const NAMES: [&str; 6] = ["full", "null", "random", "speaker", "urandom", "zero"];
#[cfg(not(target_arch = "x86_64"))]
const NAMES: [&str; 5] = ["full", "null", "random", "urandom", "zero"];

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
    fn lookup(&self, name: &str) -> FsResult<Arc<dyn Inode>> {
        let name = NAMES.iter().find(|n| **n == name).ok_or(-err::ENOENT)?;
        Ok(Arc::new(Device(name)))
    }
    fn readdir(&self) -> FsResult<Vec<DirEntry>> {
        Ok(NAMES.iter().map(|n| dirent(n, 0, false, 0)).collect())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl Inode for Device {
    fn stat(&self) -> Stat {
        Stat { mode: 0o666, ..Default::default() }
    }
    fn read_at(&self, _off: u64, buf: &mut [u8]) -> FsResult<usize> {
        match self.0 {
            "null" | "speaker" => return Ok(0),
            "zero" | "full" => buf.fill(0),
            _ => crate::random::fill(buf),
        }
        Ok(buf.len())
    }
    fn write_at(&self, _off: u64, buf: &[u8]) -> FsResult<usize> {
        match self.0 {
            "full" => return Err(-err::ENOSPC),
            #[cfg(target_arch = "x86_64")]
            "speaker" => crate::drivers::speaker::write(buf)?,
            "random" | "urandom" => crate::random::add_seed(buf),
            _ => {}
        }
        Ok(buf.len())
    }
    fn truncate(&self, _size: u64) -> FsResult<()> {
        Ok(())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}
