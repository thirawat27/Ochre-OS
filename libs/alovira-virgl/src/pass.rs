//! Command encoders and their passes.

use std::any::Any;
use std::ops::Range;
use std::sync::{Arc, Mutex};

use wgpu::custom::*;

use crate::core::{Core, locked};
use crate::device::{ComputeObject, Pipeline, RenderObject, Stage};
use crate::nothing::Nothing;
use crate::resources::{Bound, BufferObject, Group, GroupObject, ViewObject, part_of, write};
use crate::words::{self, Words};

/// Commands, and what has to stay until they are submitted.
#[derive(Default)]
pub struct Record {
    pub words: Words,
    kept: Vec<Arc<dyn Any + Send + Sync>>,
}

impl std::fmt::Debug for Record {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} words", self.words.0.len())
    }
}

type Shared = Arc<Mutex<Record>>;

#[derive(Debug)]
pub struct Encoder {
    pub core: Arc<Core>,
    pub record: Shared,
}

#[derive(Debug)]
pub struct Commands(pub Shared);
impl CommandBufferInterface for Commands {}

fn buffer(b: &DispatchBuffer) -> Option<&BufferObject> {
    b.as_custom::<BufferObject>()
}

impl CommandEncoderInterface for Encoder {
    fn copy_buffer_to_buffer(&self, source: &DispatchBuffer, from: u64, destination: &DispatchBuffer, to: u64, size: Option<u64>) {
        let (Some(a), Some(b)) = (buffer(source), buffer(destination)) else { return self.core.fail("a copy of an unknown buffer") };
        let len = size.unwrap_or(a.0.size.saturating_sub(from));
        let (Some(b_id), true) = (b.0.id, a.0.has(from, len) && b.0.has(to, len)) else { return self.core.fail("a copy outside of a buffer") };
        let mut r = locked(&self.record);
        match a.0.id {
            Some(a_id) => r.words.copy_bytes((a_id, from as u32), (b_id, to as u32), len as u32),
            // One that could not be made has no bytes either.
            None => _ = a.0.on_host(|data| data.get(from as usize..(from + len) as usize).map(|d| r.words.write_bytes(b_id, to as u32, d))),
        }
        r.kept.extend([a.0.clone() as Arc<dyn Any + Send + Sync>, b.0.clone()]);
    }

    /// Takes the bytes as they are now, so the program must have written them before.
    fn copy_buffer_to_texture(&self, source: wgpu::TexelCopyBufferInfo<'_>, destination: wgpu::TexelCopyTextureInfo<'_>, size: wgpu::Extent3d) {
        let Some((t, part)) = part_of(&self.core, &destination, size) else { return };
        let mut r = locked(&self.record);
        let from = source.buffer.as_custom::<BufferObject>();
        if from.and_then(|b| b.0.on_host(|data| write(&self.core, &mut r.words, (&t, part), data, source.layout, size))).is_none() {
            self.core.missing("copying from a buffer on the card to a texture");
        }
        r.kept.push(t);
    }

    fn copy_texture_to_buffer(&self, _: wgpu::TexelCopyTextureInfo<'_>, _: wgpu::TexelCopyBufferInfo<'_>, _: wgpu::Extent3d) {
        self.core.missing("copying a texture to a buffer");
    }

    fn copy_texture_to_texture(&self, source: wgpu::TexelCopyTextureInfo<'_>, destination: wgpu::TexelCopyTextureInfo<'_>, size: wgpu::Extent3d) {
        let (Some((a, from)), Some((b, to))) = (part_of(&self.core, &source, size), part_of(&self.core, &destination, size)) else { return };
        if a.format != b.format {
            return self.core.missing("copying between formats");
        }
        let mut r = locked(&self.record);
        r.words.copy_pixels(from, to, (size.width, size.height));
        r.kept.extend([a as Arc<dyn Any + Send + Sync>, b]);
    }

    fn begin_compute_pass(&self, desc: &wgpu::ComputePassDescriptor<'_>) -> DispatchComputePass {
        if desc.timestamp_writes.is_some() {
            self.core.missing("measuring time");
        }
        DispatchComputePass::custom(Pass::new(self, (0, 0)))
    }

    fn begin_render_pass(&self, desc: &wgpu::RenderPassDescriptor<'_>) -> DispatchRenderPass {
        let plain = desc.depth_stencil_attachment.is_none() && desc.timestamp_writes.is_none() && desc.occlusion_query_set.is_none();
        let target = match desc.color_attachments {
            [Some(a)] if plain && a.resolve_target.is_none() => a.view.as_custom::<ViewObject>().and_then(|v| Some((&v.0, v.0.drawn?, a.ops.load))),
            _ => None,
        };
        let Some((view, surface, load)) = target else {
            self.core.missing("such a render pass");
            return DispatchRenderPass::custom(Pass::new(self, (0, 0)));
        };
        let mut r = locked(&self.record);
        r.words.target(surface, view.size);
        if let wgpu::LoadOp::Clear(c) = load {
            r.words.clear([c.r, c.g, c.b, c.a].map(|v| v as f32));
        }
        r.kept.push(view.clone());
        DispatchRenderPass::custom(Pass::new(self, view.size))
    }

    fn begin_ray_tracing_pass(&self, _: &wgpu::RayTracingPassDescriptor<'_>) -> DispatchRayTracingPass {
        self.core.missing("tracing rays");
        DispatchRayTracingPass::custom(Nothing)
    }

    fn finish(&mut self) -> DispatchCommandBuffer {
        DispatchCommandBuffer::custom(Commands(self.record.clone()))
    }

    fn clear_texture(&self, _: &DispatchTexture, _: &wgpu::ImageSubresourceRange) {
        self.core.missing("clearing a texture");
    }

    fn clear_buffer(&self, _: &DispatchBuffer, _: u64, _: Option<u64>) {
        self.core.missing("clearing a buffer");
    }

    fn insert_debug_marker(&self, _: &str) {}
    fn push_debug_group(&self, _: &str) {}
    fn pop_debug_group(&self) {}

    fn write_timestamp(&self, _: &DispatchQuerySet, _: u32) {
        self.core.missing("measuring time");
    }

    fn resolve_query_set(&self, _: &DispatchQuerySet, _: u32, _: u32, _: &DispatchBuffer, _: u64) {
        self.core.missing("a query");
    }

    fn mark_acceleration_structures_built<'a>(&self, _: &mut dyn Iterator<Item = &'a wgpu::Blas>, _: &mut dyn Iterator<Item = &'a wgpu::Tlas>) {
        self.core.missing("tracing rays");
    }

    fn build_acceleration_structures<'a>(&self, _: &mut dyn Iterator<Item = &'a wgpu::BlasBuildEntry<'a>>, _: &mut dyn Iterator<Item = &'a wgpu::Tlas>) {
        self.core.missing("tracing rays");
    }

    // The host keeps track of that itself.
    fn transition_resources<'a>(
        &mut self,
        _: &mut dyn Iterator<Item = wgpu::wgt::BufferTransition<&'a DispatchBuffer>>,
        _: &mut dyn Iterator<Item = wgpu::wgt::TextureTransition<&'a DispatchTexture>>,
    ) {
    }
}

/// A pass that draws or computes.
#[derive(Debug)]
struct Pass {
    core: Arc<Core>,
    record: Shared,
    pipeline: Option<Arc<Pipeline>>,
    groups: [Option<Arc<Group>>; 4],
    /// The pipeline or what is bound has changed since the last drawing.
    changed: bool,
    /// The number of the first instance that the shaders know.
    first: Option<u32>,
    size: (u32, u32),
}

impl Pass {
    fn new(e: &Encoder, size: (u32, u32)) -> Self {
        Self { core: e.core.clone(), record: e.record.clone(), pipeline: None, groups: Default::default(), changed: true, first: None, size }
    }

    fn use_pipeline(&mut self, p: Option<Arc<Pipeline>>) {
        let Some(p) = p else { return self.core.fail("an unknown pipeline") };
        let mut r = locked(&self.record);
        if let Some(blend) = p.blend {
            r.words.bind(words::BLEND, blend);
        }
        p.stages.iter().for_each(|s| r.words.bind_shader(s.stage, s.number));
        drop(r);
        (self.pipeline, self.changed) = (Some(p), true);
    }

    fn use_group(&mut self, index: u32, group: Option<&DispatchBindGroup>, offsets: &[u32]) {
        let Some(slot) = self.groups.get_mut(index as usize) else { return self.core.missing("a fifth group") };
        if !offsets.is_empty() {
            return self.core.missing("a dynamic offset");
        }
        *slot = group.and_then(|g| g.as_custom::<GroupObject>()).map(|g| g.0.clone());
        self.changed = true;
        if let Some(g) = slot {
            locked(&self.record).kept.push(g.clone());
        }
    }

    fn bound(&self, (group, binding): (u32, u32)) -> Result<&Bound, String> {
        let g = self.groups.get(group as usize).and_then(Option::as_ref);
        g.and_then(|g| g.get(binding)).ok_or_else(|| format!("nothing is bound at {group}, {binding}"))
    }

    fn bind_stage(&self, out: &mut Words, s: &Stage) -> Result<(), String> {
        let buffer = |place| match self.bound(place)? {
            Bound::Buffer(b, offset, len) => Ok((b.id.ok_or("a buffer that is not on the card")?, *offset, *len)),
            other => Err(format!("{other:?} instead of a buffer")),
        };
        for (i, place) in (1..).zip(&s.shader.uniforms) {
            let (id, offset, len) = buffer(*place)?;
            out.uniform(s.stage, i, (id, offset, len.next_multiple_of(16)));
        }
        for (i, place) in (0..).zip(&s.shader.buffers) {
            out.storage(s.stage, i, buffer(*place)?);
        }
        if s.shader.textures.is_empty() {
            return Ok(());
        }
        let (mut views, mut samplers) = (Vec::new(), Vec::new());
        for (texture, sampler) in &s.shader.textures {
            views.push(match self.bound(*texture)? {
                Bound::View(v) => v.read.ok_or("a texture that cannot be read")?,
                other => return Err(format!("{other:?} instead of a texture")),
            });
            samplers.push(match sampler.map(|s| self.bound(s)).transpose()? {
                Some(Bound::Sampler(s)) => s.number,
                None => 0,
                other => return Err(format!("{other:?} instead of a sampler")),
            });
        }
        out.textures(s.stage, &views, &samplers);
        Ok(())
    }

    /// Has the shaders see what is bound, and then does something. Nothing is done after an error.
    fn go(&mut self, first: Option<u32>, f: impl FnOnce(&mut Words, &Pipeline)) {
        let Some(p) = &self.pipeline else { return self.core.fail("drawing without a pipeline") };
        let mut r = locked(&self.record);
        if self.changed {
            for s in &p.stages {
                if let Err(e) = self.bind_stage(&mut r.words, s) {
                    return self.core.fail(e);
                }
            }
        }
        if let Some(n) = first.filter(|_| self.first != first) {
            r.words.constants(words::VERTEX, [n, 0, 0, 0]);
            self.first = first;
        }
        f(&mut r.words, p);
        self.changed = false;
    }
}

impl Drop for Pass {
    fn drop(&mut self) {}
}

impl ComputePassInterface for Pass {
    fn set_pipeline(&mut self, p: &DispatchComputePipeline) {
        self.use_pipeline(p.as_custom::<ComputeObject>().and_then(|p| p.0.clone()));
    }

    fn set_bind_group(&mut self, index: u32, group: Option<&DispatchBindGroup>, offsets: &[u32]) {
        self.use_group(index, group, offsets);
    }

    fn set_immediates(&mut self, _: u32, _: &[u8]) {
        self.core.missing("immediate data");
    }

    fn insert_debug_marker(&mut self, _: &str) {}
    fn push_debug_group(&mut self, _: &str) {}
    fn pop_debug_group(&mut self) {}

    fn write_timestamp(&mut self, _: &DispatchQuerySet, _: u32) {
        self.core.missing("measuring time");
    }

    fn begin_pipeline_statistics_query(&mut self, _: &DispatchQuerySet, _: u32) {
        self.core.missing("a query");
    }

    fn end_pipeline_statistics_query(&mut self) {}

    fn dispatch_workgroups(&mut self, x: u32, y: u32, z: u32) {
        self.go(None, |w, _| w.dispatch([x, y, z]));
    }

    fn dispatch_workgroups_indirect(&mut self, _: &DispatchBuffer, _: u64) {
        self.core.missing("indirect work");
    }

    fn transition_resources<'a>(
        &mut self,
        _: &mut dyn Iterator<Item = wgpu::wgt::BufferTransition<&'a DispatchBuffer>>,
        _: &mut dyn Iterator<Item = wgpu::wgt::TextureTransition<&'a DispatchTextureView>>,
    ) {
    }
}

impl RenderPassInterface for Pass {
    fn set_pipeline(&mut self, p: &DispatchRenderPipeline) {
        self.use_pipeline(p.as_custom::<RenderObject>().and_then(|p| p.0.clone()));
    }

    fn set_bind_group(&mut self, index: u32, group: Option<&DispatchBindGroup>, offsets: &[u32]) {
        self.use_group(index, group, offsets);
    }

    fn set_index_buffer(&mut self, _: &DispatchBuffer, _: wgpu::IndexFormat, _: u64, _: Option<u64>) {
        self.core.missing("an index buffer");
    }

    fn set_vertex_buffer(&mut self, _: u32, _: Option<&DispatchBuffer>, _: u64, _: Option<u64>) {
        self.core.missing("a vertex buffer");
    }

    fn set_immediates(&mut self, _: u32, _: &[u8]) {
        self.core.missing("immediate data");
    }

    fn set_blend_constant(&mut self, _: wgpu::Color) {
        self.core.missing("a blend constant");
    }

    fn set_scissor_rect(&mut self, x: u32, y: u32, w: u32, h: u32) {
        let inside = |at: u32, len: u32, all: u32| at.checked_add(len).is_some_and(|end| end <= all);
        if !inside(x, w, self.size.0) || !inside(y, h, self.size.1) {
            return self.core.fail("a scissor outside of the picture");
        }
        locked(&self.record).words.scissor(x, y, w, h);
    }

    fn set_viewport(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {
        self.core.missing("a viewport");
    }

    fn set_stencil_reference(&mut self, _: u32) {
        self.core.missing("a stencil");
    }

    fn draw(&mut self, vertices: Range<u32>, instances: Range<u32>) {
        if !vertices.is_empty() && !instances.is_empty() {
            self.go(Some(instances.start), |w, p| w.draw(p.mode, vertices, instances));
        }
    }

    fn draw_indexed(&mut self, _: Range<u32>, _: i32, _: Range<u32>) {
        self.core.missing("an index buffer");
    }

    fn draw_mesh_tasks(&mut self, _: u32, _: u32, _: u32) {
        self.core.missing("a mesh shader");
    }

    fn draw_indirect(&mut self, _: &DispatchBuffer, _: u64) {
        self.core.missing("indirect drawing");
    }

    fn draw_indexed_indirect(&mut self, _: &DispatchBuffer, _: u64) {
        self.core.missing("indirect drawing");
    }

    fn draw_mesh_tasks_indirect(&mut self, _: &DispatchBuffer, _: u64) {
        self.core.missing("indirect drawing");
    }

    fn multi_draw_indirect(&mut self, _: &DispatchBuffer, _: u64, _: u32) {
        self.core.missing("indirect drawing");
    }

    fn multi_draw_indexed_indirect(&mut self, _: &DispatchBuffer, _: u64, _: u32) {
        self.core.missing("indirect drawing");
    }

    fn multi_draw_indirect_count(&mut self, _: &DispatchBuffer, _: u64, _: &DispatchBuffer, _: u64, _: u32) {
        self.core.missing("indirect drawing");
    }

    fn multi_draw_mesh_tasks_indirect(&mut self, _: &DispatchBuffer, _: u64, _: u32) {
        self.core.missing("indirect drawing");
    }

    fn multi_draw_indexed_indirect_count(&mut self, _: &DispatchBuffer, _: u64, _: &DispatchBuffer, _: u64, _: u32) {
        self.core.missing("indirect drawing");
    }

    fn multi_draw_mesh_tasks_indirect_count(&mut self, _: &DispatchBuffer, _: u64, _: &DispatchBuffer, _: u64, _: u32) {
        self.core.missing("indirect drawing");
    }

    fn insert_debug_marker(&mut self, _: &str) {}
    fn push_debug_group(&mut self, _: &str) {}
    fn pop_debug_group(&mut self) {}

    fn write_timestamp(&mut self, _: &DispatchQuerySet, _: u32) {
        self.core.missing("measuring time");
    }

    fn begin_occlusion_query(&mut self, _: u32) {
        self.core.missing("a query");
    }

    fn end_occlusion_query(&mut self) {}

    fn begin_pipeline_statistics_query(&mut self, _: &DispatchQuerySet, _: u32) {
        self.core.missing("a query");
    }

    fn end_pipeline_statistics_query(&mut self) {}

    fn execute_bundles(&mut self, _: &mut dyn Iterator<Item = &DispatchRenderBundle>) {
        self.core.missing("a render bundle");
    }
}
