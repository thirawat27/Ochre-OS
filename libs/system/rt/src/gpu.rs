//! Drawing on the graphics card, where there is one that the kernel can hand out.
//!
//! What a [`Gpu`] is told are virgl commands. The crate `virgl` makes them.

use alloc::vec;
use alloc::vec::Vec;

use abi::{GpuCopy, GpuResource, mmap, sys};

use crate::sys::{call2, call3, check};

/// Largest number of 32 bit words for one [`Gpu::submit`].
pub const MOST_WORDS: usize = (2 << 20) / 4;

/// A context on the graphics card. Everything in it goes when it is dropped.
#[derive(Debug)]
pub struct Gpu {
    fd: usize,
    /// What the card can do, as the host says it (`struct virgl_caps_v2`).
    pub caps: Vec<u32>,
}

/// Memory that the program and the graphics card share.
#[derive(Debug)]
pub struct Shared {
    at: *mut u8,
    len: usize,
}

// It is plain memory that only this value refers to.
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

impl Gpu {
    /// A new context, if this machine has a card for it.
    pub fn open() -> Result<Self, isize> {
        let mut caps = vec![0u32; 512];
        let fd = check(call2(sys::GPU_OPEN, caps.as_mut_ptr() as usize, caps.len() * 4))?;
        Ok(Self { fd, caps })
    }

    /// A new texture or buffer; returns its number.
    pub fn create(&self, desc: &GpuResource) -> Result<u32, isize> {
        self.make(desc, usize::MAX)
    }

    /// The same with `len` bytes of memory behind it, see [`Gpu::copy`].
    pub fn create_shared(&self, desc: &GpuResource, len: usize) -> Result<(u32, Shared), isize> {
        let fd = crate::shm::create(len)?;
        let made = (|| {
            let at = crate::shm::map(fd, len, mmap::READ | mmap::WRITE, 0)? as *mut u8;
            let memory = Shared { at, len };
            Ok((self.make(desc, fd)?, memory))
        })();
        crate::fs::close_fd(fd);
        made
    }

    fn make(&self, desc: &GpuResource, memory: usize) -> Result<u32, isize> {
        check(call3(sys::GPU_CREATE, self.fd, desc as *const GpuResource as usize, memory)).map(|id| id as u32)
    }

    pub fn free(&self, resource: u32) {
        let _ = check(call2(sys::GPU_FREE, self.fd, resource as usize));
    }

    /// Has the card carry out commands, at most [`MOST_WORDS`].
    pub fn submit(&self, commands: &[u32]) -> Result<(), isize> {
        check(call3(sys::GPU_SUBMIT, self.fd, commands.as_ptr() as usize, size_of_val(commands))).map(|_| ())
    }

    /// Copies between a resource and the memory behind it, after everything that was submitted.
    pub fn copy(&self, what: &GpuCopy) -> Result<(), isize> {
        check(call2(sys::GPU_COPY, self.fd, what as *const GpuCopy as usize)).map(|_| ())
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        crate::fs::close_fd(self.fd);
    }
}

impl Shared {
    pub fn bytes(&self) -> &[u8] {
        // The card only writes there within `Gpu::copy`.
        unsafe { core::slice::from_raw_parts(self.at, self.len) }
    }

    pub fn bytes_mut(&mut self) -> &mut [u8] {
        unsafe { core::slice::from_raw_parts_mut(self.at, self.len) }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        crate::heap::munmap(self.at as usize, self.len);
    }
}
