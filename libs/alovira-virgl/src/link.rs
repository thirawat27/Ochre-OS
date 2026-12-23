//! What takes the commands: the kernel, or something else in tests.

use std::fmt::Debug;

use abi::{GpuCopy, GpuResource};
use rt::gpu::{Gpu, Shared};

/// Memory that a resource on the card is copied from and to.
pub trait Memory: Debug + Send + Sync {
    fn bytes(&self) -> &[u8];
}

/// See [`rt::gpu::Gpu`]. Errors are those of the system.
pub trait Link: Debug + Send + Sync {
    fn caps(&self) -> &[u32];
    fn create(&self, desc: &GpuResource) -> Result<u32, isize>;
    fn create_shared(&self, desc: &GpuResource, len: usize) -> Result<(u32, Box<dyn Memory>), isize>;
    fn free(&self, resource: u32);
    fn submit(&self, commands: &[u32]) -> Result<(), isize>;
    fn copy(&self, what: &GpuCopy) -> Result<(), isize>;
}

impl Memory for Shared {
    fn bytes(&self) -> &[u8] {
        self.bytes()
    }
}

impl Link for Gpu {
    fn caps(&self) -> &[u32] {
        &self.caps
    }

    fn create(&self, desc: &GpuResource) -> Result<u32, isize> {
        self.create(desc)
    }

    fn create_shared(&self, desc: &GpuResource, len: usize) -> Result<(u32, Box<dyn Memory>), isize> {
        self.create_shared(desc, len).map(|(id, m)| (id, Box::new(m) as Box<dyn Memory>))
    }

    fn free(&self, resource: u32) {
        self.free(resource);
    }

    fn submit(&self, commands: &[u32]) -> Result<(), isize> {
        self.submit(commands)
    }

    fn copy(&self, what: &GpuCopy) -> Result<(), isize> {
        self.copy(what)
    }
}
