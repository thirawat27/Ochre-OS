//! Draws with `wgpu` on the graphics card of a virtual machine (virgl).
//!
//! `wgpu` lets others put something of their own behind its types. Here that is [`rt::gpu`], with
//! shaders that the crate `virgl` translates. It knows what `alovira-wgpu` needs and no more:
//! whatever else is asked for, or goes wrong, is kept as an error ([`Card::error`]). From then on
//! nothing is drawn any more, and the caller has to draw in another way.

mod core;
mod device;
mod link;
mod nothing;
mod pass;
mod resources;
mod test;
pub mod words;

use std::sync::Arc;

use abi::{GpuCopy, GpuResource};

use crate::core::{Core, locked};
pub use crate::link::{Link, Memory};
use crate::resources::{Texture, TextureObject};

/// A graphics card, ready for `wgpu`.
#[derive(Clone, Debug)]
pub struct Card {
    core: Arc<Core>,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl Card {
    /// The graphics card of this machine, if it can do what is needed. It has drawn a small
    /// picture that came back right.
    pub fn open() -> Result<Self, String> {
        let gpu = rt::gpu::Gpu::open().map_err(|e| format!("no graphics card: {}", abi::err::name(e)))?;
        let card = Self::on(Box::new(gpu))?;
        test::run(&card)?;
        Ok(card)
    }

    /// The same for anything that takes the commands, without the test.
    pub fn on(link: Box<dyn Link>) -> Result<Self, String> {
        let core = Arc::new(Core::new(link)?);
        let device = wgpu::Device::from_custom(device::Device(core.clone()));
        let queue = wgpu::Queue::from_custom(device::Queue(core.clone()));
        Ok(Self { core, device, queue })
    }

    pub fn name(&self) -> &str {
        &self.core.caps.name
    }

    /// The first thing that went wrong.
    pub fn error(&self) -> Option<&str> {
        self.core.error()
    }
}

/// A picture to draw into that comes back into memory.
#[derive(Debug)]
pub struct Screen {
    core: Arc<Core>,
    id: u32,
    memory: Box<dyn Memory>,
    size: (u32, u32),
    pub view: wgpu::TextureView,
}

impl Screen {
    /// Four bytes for each pixel.
    pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

    pub fn new(card: &Card, (w, h): (u32, u32)) -> Result<Self, String> {
        let most = card.core.caps.most_side;
        if w == 0 || h == 0 || w > most || h > most {
            return Err(format!("a picture of {w} x {h}"));
        }
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let desc =
            GpuResource { target: 2, format: words::RGBA8, bind: words::BIND_TARGET, width: w, height: h, depth: 1, array_size: 1, ..Default::default() };
        let len = (w as usize * h as usize * 4).next_multiple_of(4096);
        let (id, memory) = card.core.link.create_shared(&desc, len).map_err(|e| format!("a picture of {w} x {h}: {}", abi::err::name(e)))?;
        let texture = Texture::over(card.core.clone(), id, (w, h), 1, Self::FORMAT, usage)?;
        let view = wgpu::Texture::from_custom(TextureObject(Arc::new(texture))).create_view(&Default::default());
        Ok(Self { core: card.core.clone(), id, memory, size: (w, h), view })
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Waits until everything is drawn, and returns the picture, row by row without gaps.
    pub fn read(&mut self) -> Result<&[u8], String> {
        let (w, h) = self.size;
        self.core.finish(&mut locked(&self.core.state), &[GpuCopy { resource: self.id, w, h, stride: w * 4, ..Default::default() }]);
        match self.core.error() {
            Some(e) => Err(e.to_owned()),
            None => Ok(&self.memory.bytes()[..w as usize * h as usize * 4]),
        }
    }
}
