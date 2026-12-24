//! Buffers, textures, and what binds them to shaders.

use std::ops::Range;
use std::sync::{Arc, Mutex};

use abi::{GpuCopy, GpuResource};
use wgpu::custom::*;
use wgpu::{BufferUsages, TextureFormat, TextureUsages};

use crate::core::{Callback, Core, Gone, Waiting, locked};
use crate::link::Memory;
use crate::words::{self, Part};

/// The number of the host for a format, and the bytes of a pixel.
pub fn format(f: TextureFormat) -> Option<(u32, u32)> {
    Some(match f {
        TextureFormat::R8Unorm => (words::R8, 1),
        TextureFormat::Rgba8Unorm => (words::RGBA8, 4),
        TextureFormat::Rgb10a2Unorm => (words::RGB10A2, 4),
        TextureFormat::Rgba16Float => (words::RGBA16F, 8),
        _ => return None,
    })
}

// ---- Buffers ----

#[derive(Debug)]
pub struct Buffer {
    core: Arc<Core>,
    /// Not there for a buffer that only brings data from the program: it stays in `host`.
    pub id: Option<u32>,
    pub size: u64,
    usage: BufferUsages,
    /// What the program sees while the buffer is mapped.
    host: Mutex<Vec<u8>>,
    /// Behind a buffer that brings data back.
    memory: Option<Box<dyn Memory>>,
}

impl Buffer {
    pub fn new(core: Arc<Core>, desc: &wgpu::BufferDescriptor<'_>) -> Self {
        let (size, usage) = (desc.size, desc.usage);
        let on_host = usage.contains(BufferUsages::MAP_WRITE);
        let kept = if desc.mapped_at_creation || on_host { size as usize } else { 0 };
        let mut new = Self { core, id: None, size, usage, host: Mutex::new(vec![0; kept]), memory: None };
        if !on_host && let Err(e) = new.allocate() {
            new.core.fail(format!("a buffer of {size} bytes: {e}"));
        }
        new
    }

    fn allocate(&mut self) -> Result<(), String> {
        let bind = match (self.usage.contains(BufferUsages::STORAGE), self.usage.contains(BufferUsages::UNIFORM)) {
            (true, true) => return Err("one use at a time".into()),
            (true, false) => words::BIND_STORAGE,
            (false, true) => words::BIND_UNIFORM,
            _ => words::BIND_VERTEX,
        };
        // Shaders read uniforms in steps of 16 bytes.
        let width = u32::try_from(self.size.max(1).next_multiple_of(16)).map_err(|_| "too large")?;
        let desc = GpuResource { format: words::R8, bind, width, height: 1, depth: 1, array_size: 1, ..Default::default() };
        let link = &self.core.link;
        self.id = Some(if self.usage.contains(BufferUsages::MAP_READ) {
            let (id, memory) = link.create_shared(&desc, (width as usize).next_multiple_of(4096)).map_err(abi::err::name)?;
            self.memory = Some(memory);
            id
        } else {
            link.create(&desc).map_err(abi::err::name)?
        });
        Ok(())
    }

    /// Whether these bytes are in it.
    pub fn has(&self, at: u64, len: u64) -> bool {
        at.checked_add(len).is_some_and(|end| end <= self.size)
    }

    /// Bytes of a buffer that has not left the program.
    pub fn on_host<T>(&self, f: impl FnOnce(&[u8]) -> T) -> Option<T> {
        self.id.is_none().then(|| f(&locked(&self.host)))
    }

    /// The copy of everything from the card.
    pub fn whole(&self) -> Option<GpuCopy> {
        Some(GpuCopy { resource: self.id?, w: self.size as u32, h: 1, ..Default::default() })
    }

    /// Takes what [`Buffer::whole`] has brought.
    pub fn arrive(&self) -> bool {
        let Some(m) = &self.memory else { return false };
        *locked(&self.host) = m.bytes()[..self.size as usize].to_vec();
        true
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            self.core.leave(Gone::Resource(id));
        }
    }
}

#[derive(Debug)]
pub struct BufferObject(pub Arc<Buffer>);

impl BufferInterface for BufferObject {
    fn map_async(&self, mode: wgpu::MapMode, _: Range<u64>, callback: Callback) {
        let reads = matches!(mode, wgpu::MapMode::Read);
        if self.0.usage.contains(if reads { BufferUsages::MAP_READ } else { BufferUsages::MAP_WRITE }) {
            locked(&self.0.core.state).waiting.push(Waiting { buffer: self.0.clone(), reads, callback });
        } else {
            self.0.core.missing("mapping a buffer without the usage for it");
            callback(Err(wgpu::BufferAsyncError));
        }
    }

    fn get_mapped_range(&self, range: Range<u64>) -> Result<DispatchBufferMappedRange, wgpu::MapRangeError> {
        let part = locked(&self.0.host).get(range.start as usize..range.end as usize).map(<[u8]>::to_vec);
        let data = part.unwrap_or_else(|| {
            self.0.core.fail("a buffer was read before it was mapped");
            vec![0; range.end.saturating_sub(range.start).min(self.0.size) as usize]
        });
        Ok(DispatchBufferMappedRange::custom(Mapped { buffer: self.0.clone(), at: range.start as usize, data, written: false }))
    }

    fn unmap(&self) {
        let b = &self.0;
        let Some(id) = b.id else { return };
        let data = std::mem::take(&mut *locked(&b.host));
        if b.memory.is_none() && !data.is_empty() {
            b.core.add(|s| s.words.write_bytes(id, 0, &data));
        }
    }

    // It goes with the last of those who have it.
    fn destroy(&self) {}

    fn size(&self) -> u64 {
        self.0.size
    }

    fn usage(&self) -> BufferUsages {
        self.0.usage
    }
}

/// A copy of a part of a buffer, which goes back when it was written.
#[derive(Debug)]
struct Mapped {
    buffer: Arc<Buffer>,
    at: usize,
    data: Vec<u8>,
    written: bool,
}

impl BufferMappedRangeInterface for Mapped {
    unsafe fn read_slice(&self) -> &[u8] {
        &self.data
    }

    unsafe fn write_slice(&mut self) -> wgpu::WriteOnly<'_, [u8]> {
        self.written = true;
        wgpu::WriteOnly::from_mut(&mut self.data)
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        if self.written
            && let Some(to) = locked(&self.buffer.host).get_mut(self.at..self.at + self.data.len())
        {
            to.copy_from_slice(&self.data);
        }
    }
}

// ---- Textures ----

#[derive(Debug)]
pub struct Texture {
    core: Arc<Core>,
    pub id: u32,
    pub size: (u32, u32),
    levels: u32,
    pub format: TextureFormat,
    /// The number of the host for the format, and the bytes of a pixel.
    host: (u32, u32),
    usage: TextureUsages,
}

impl Texture {
    pub fn new(core: Arc<Core>, desc: &wgpu::TextureDescriptor<'_>) -> Result<Self, String> {
        let (w, h, levels) = (desc.size.width, desc.size.height, desc.mip_level_count);
        let what = || format!("a texture of {w} x {h}, {:?}", desc.format);
        let (code, _) = format(desc.format).ok_or_else(what)?;
        let flat = desc.dimension == wgpu::TextureDimension::D2 && desc.size.depth_or_array_layers == 1 && desc.sample_count == 1;
        let most = core.caps.most_side;
        if !flat || w == 0 || h == 0 || w > most || h > most || levels == 0 || levels > w.max(h).ilog2() + 1 {
            return Err(what());
        }
        let mut bind = words::BIND_SAMPLED;
        if desc.usage.contains(TextureUsages::RENDER_ATTACHMENT) {
            bind |= words::BIND_TARGET;
        }
        let host = GpuResource { target: 2, format: code, bind, width: w, height: h, depth: 1, array_size: 1, last_level: levels - 1, ..Default::default() };
        let id = core.link.create(&host).map_err(|e| format!("{}: {}", what(), abi::err::name(e)))?;
        Self::over(core, id, (w, h), levels, desc.format, desc.usage)
    }

    /// Over a resource that is there. It belongs to the texture from here on.
    pub fn over(core: Arc<Core>, id: u32, size: (u32, u32), levels: u32, f: TextureFormat, usage: TextureUsages) -> Result<Self, String> {
        let host = format(f).ok_or("a format that is not known")?;
        Ok(Self { core, id, size, levels, format: f, host, usage })
    }

    /// Stands for a texture that could not be made.
    pub fn none(core: Arc<Core>, desc: &wgpu::TextureDescriptor<'_>) -> Self {
        let size = (desc.size.width, desc.size.height);
        Self { core, id: 0, size, levels: desc.mip_level_count, format: desc.format, host: (0, 1), usage: desc.usage }
    }

    fn side(&self, level: u32) -> (u32, u32) {
        ((self.size.0 >> level).max(1), (self.size.1 >> level).max(1))
    }

    /// The part of this texture that a copy means, if all of it is there.
    fn part(&self, info: &wgpu::TexelCopyTextureInfo<'_>, size: wgpu::Extent3d) -> Option<Part> {
        let (w, h) = self.side(info.mip_level.min(31));
        let o = info.origin;
        let fits = |at: u32, len: u32, all: u32| at.checked_add(len).is_some_and(|end| end <= all);
        let all = info.mip_level < self.levels && o.z == 0 && size.depth_or_array_layers == 1;
        (all && fits(o.x, size.width, w) && fits(o.y, size.height, h)).then_some(Part { resource: self.id, level: info.mip_level, x: o.x, y: o.y })
    }
}

impl Drop for Texture {
    fn drop(&mut self) {
        if self.id != 0 {
            self.core.leave(Gone::Resource(self.id));
        }
    }
}

/// The texture of a copy and its part, or an error is noted.
pub fn part_of(core: &Core, info: &wgpu::TexelCopyTextureInfo<'_>, size: wgpu::Extent3d) -> Option<(Arc<Texture>, Part)> {
    let t = info.texture.as_custom::<TextureObject>().map(|t| t.0.clone());
    let found = t.and_then(|t| t.part(info, size).map(|p| (t, p)));
    if found.is_none() {
        core.fail("a copy outside of a texture");
    }
    found
}

/// Writes rows of pixels into a part of a texture.
pub fn write(core: &Core, out: &mut words::Words, (texture, part): (&Texture, Part), data: &[u8], layout: wgpu::TexelCopyBufferLayout, size: wgpu::Extent3d) {
    if size.width == 0 || size.height == 0 {
        return;
    }
    let row = size.width as usize * texture.host.1 as usize;
    let stride = layout.bytes_per_row.map_or(row, |b| b as usize);
    let needed = stride.checked_mul(size.height as usize - 1).and_then(|n| n.checked_add(row));
    match (usize::try_from(layout.offset).ok().and_then(|o| data.get(o..)), needed) {
        (Some(data), Some(n)) if stride >= row && data.len() >= n => out.write_pixels(part, (size.width, size.height), row, stride, data),
        _ => core.fail("too few pixels for a texture"),
    }
}

#[derive(Debug)]
pub struct TextureObject(pub Arc<Texture>);

impl TextureInterface for TextureObject {
    fn create_view(&self, desc: &wgpu::TextureViewDescriptor<'_>) -> DispatchTextureView {
        DispatchTextureView::custom(ViewObject(Arc::new(View::new(&self.0, desc))))
    }

    fn destroy(&self) {}

    fn size(&self) -> wgpu::Extent3d {
        wgpu::Extent3d { width: self.0.size.0, height: self.0.size.1, depth_or_array_layers: 1 }
    }

    fn mip_level_count(&self) -> u32 {
        self.0.levels
    }

    fn sample_count(&self) -> u32 {
        1
    }

    fn dimension(&self) -> wgpu::TextureDimension {
        wgpu::TextureDimension::D2
    }

    fn format(&self) -> TextureFormat {
        self.0.format
    }

    fn usage(&self) -> TextureUsages {
        self.0.usage
    }

    fn texture_binding_view_dimension(&self) -> Option<wgpu::TextureViewDimension> {
        None
    }
}

/// Some levels of a texture, to read from and to draw into.
#[derive(Debug)]
pub struct View {
    pub texture: Arc<Texture>,
    /// Of the first level.
    pub size: (u32, u32),
    /// Numbers of the objects for reading and for drawing.
    pub read: Option<u32>,
    pub drawn: Option<u32>,
}

impl View {
    fn new(texture: &Arc<Texture>, desc: &wgpu::TextureViewDescriptor<'_>) -> Self {
        let (t, first) = (texture, desc.base_mip_level);
        let levels = desc.mip_level_count.unwrap_or(t.levels.saturating_sub(first));
        let mut new = Self { texture: t.clone(), size: t.side(first.min(31)), read: None, drawn: None };
        let known = desc.format.is_none_or(|f| f == t.format) && desc.base_array_layer == 0;
        if !known || levels == 0 || first.checked_add(levels).is_none_or(|end| end > t.levels) {
            t.core.missing("such a view of a texture");
            return new;
        }
        t.core.add(|s| {
            if t.usage.contains(TextureUsages::TEXTURE_BINDING) {
                let n = s.number();
                // The kind of texture (2: flat) is a part of the format, and the last word leaves
                // red, green, blue and alpha where they are.
                s.words.create(words::VIEW, &[n, t.id, t.host.0 | 2 << 24, 0, first | (first + levels - 1) << 8, 1 << 3 | 2 << 6 | 3 << 9]);
                new.read = Some(n);
            }
            if t.usage.contains(TextureUsages::RENDER_ATTACHMENT) {
                let n = s.number();
                s.words.create(words::SURFACE, &[n, t.id, t.host.0, first, 0]);
                new.drawn = Some(n);
            }
        });
        new
    }
}

impl Drop for View {
    fn drop(&mut self) {
        for (kind, object) in [(words::VIEW, self.read), (words::SURFACE, self.drawn)] {
            if let Some(n) = object {
                self.texture.core.leave(Gone::Object(kind, n));
            }
        }
    }
}

#[derive(Debug)]
pub struct ViewObject(pub Arc<View>);
impl TextureViewInterface for ViewObject {}

// ---- Bindings ----

#[derive(Debug)]
pub struct Sampler {
    core: Arc<Core>,
    pub number: u32,
}

impl Sampler {
    pub fn new(core: Arc<Core>, d: &wgpu::SamplerDescriptor<'_>) -> Self {
        let wrap = |m: wgpu::AddressMode| match m {
            wgpu::AddressMode::Repeat => 0,
            wgpu::AddressMode::MirrorRepeat => 4,
            // The border is what no one needs here.
            _ => 2,
        };
        if d.compare.is_some() || d.anisotropy_clamp > 1 || d.border_color.is_some() {
            core.missing("such a sampler");
        }
        let near = |f| u32::from(f == wgpu::FilterMode::Linear);
        let how = wrap(d.address_mode_u)
            | wrap(d.address_mode_v) << 3
            | wrap(d.address_mode_w) << 6
            | near(d.min_filter) << 9
            | u32::from(d.mipmap_filter == wgpu::MipmapFilterMode::Linear) << 11
            | near(d.mag_filter) << 13;
        let number = core.add(|s| {
            let n = s.number();
            s.words.create(words::SAMPLER, &[n, how, 0, d.lod_min_clamp.to_bits(), d.lod_max_clamp.to_bits(), 0, 0, 0, 0]);
            n
        });
        Self { core, number }
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        self.core.leave(Gone::Object(words::SAMPLER, self.number));
    }
}

#[derive(Debug)]
pub struct SamplerObject(pub Arc<Sampler>);
impl SamplerInterface for SamplerObject {}

#[derive(Clone, Debug)]
pub enum Bound {
    /// With offset and length.
    Buffer(Arc<Buffer>, u32, u32),
    View(Arc<View>),
    Sampler(Arc<Sampler>),
}

#[derive(Debug)]
pub struct Group(Vec<(u32, Bound)>);

impl Group {
    pub fn new(core: &Core, desc: &wgpu::BindGroupDescriptor<'_>) -> Self {
        let bound = |r: &wgpu::BindingResource<'_>| match r {
            wgpu::BindingResource::Buffer(b) => {
                let buffer = b.buffer.as_custom::<BufferObject>()?.0.clone();
                let len = b.size.map_or(buffer.size.checked_sub(b.offset)?, |s| s.get());
                let step = if buffer.usage.contains(BufferUsages::UNIFORM) { core.caps.uniform_step } else { core.caps.storage_step };
                let fits = buffer.has(b.offset, len) && b.offset.is_multiple_of(step.into()) && buffer.id.is_some();
                fits.then_some(Bound::Buffer(buffer, b.offset as u32, len as u32))
            }
            wgpu::BindingResource::TextureView(v) => Some(Bound::View(v.as_custom::<ViewObject>()?.0.clone())),
            wgpu::BindingResource::Sampler(s) => Some(Bound::Sampler(s.as_custom::<SamplerObject>()?.0.clone())),
            _ => None,
        };
        let all = desc.entries.iter().filter_map(|e| {
            let b = bound(&e.resource);
            if b.is_none() {
                core.fail(format!("the resource {} cannot be bound", e.binding));
            }
            Some((e.binding, b?))
        });
        Self(all.collect())
    }

    pub fn get(&self, binding: u32) -> Option<&Bound> {
        self.0.iter().find(|(n, _)| *n == binding).map(|(_, b)| b)
    }
}

#[derive(Debug)]
pub struct GroupObject(pub Arc<Group>);
impl BindGroupInterface for GroupObject {}
