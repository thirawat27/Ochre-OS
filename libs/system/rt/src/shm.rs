//! Shared memory between processes, and mapping files.
//!
//! ```ignore
//! let fd = rt::shm::create(4096)?;           // zero-filled object
//! let p = rt::shm::map(fd, 4096, READ | WRITE, 0)? as *mut u8;
//! // pass `fd` to a child at spawn (e.g. as its stdin); it maps the same pages
//! ```

use crate::sys::{call1, call4, check};
use abi::sys;

/// A new shared memory object of `len` bytes; returns its descriptor.
pub fn create(len: usize) -> Result<usize, isize> {
    check(call1(sys::SHM_CREATE, len))
}

/// Map `len` bytes of descriptor `fd` from `offset` (page aligned) with `prot`
/// (`abi::mmap` bits). Shared memory is shared; a file is a private copy, or
/// the file itself if it is one of `/sys` and `prot` is only `READ`.
pub fn map(fd: usize, len: usize, prot: usize, offset: usize) -> Result<usize, isize> {
    check(call4(sys::MMAP_FD, fd, len, prot, offset))
}

/// All of a file, to read, for as long as the program runs. A large one of `/sys` takes no
/// memory: every program sees the same pages.
pub fn file(path: &str) -> crate::fs::Result<&'static [u8]> {
    let f = crate::fs::File::open_read(path)?;
    let len = f.stat()?.size as usize;
    match map(f.fd(), len, abi::mmap::READ, 0) {
        // SAFETY: the kernel has mapped `len` bytes there, which nobody writes to or takes away.
        Ok(at) => Ok(unsafe { core::slice::from_raw_parts(at as *const u8, len) }),
        // An empty file, or a system that cannot do it (`ochre preview`).
        Err(_) => Ok(crate::fs::read(path)?.leak()),
    }
}
