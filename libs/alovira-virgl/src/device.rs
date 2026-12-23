//! The device and its queue.

use std::future::ready;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use virgl::tgsi::{Shader, Source};
use wgpu::custom::*;

use crate::core::{Core, locked};
use crate::nothing::Nothing;
use crate::pass::{Commands, Encoder};
use crate::resources::{Buffer, BufferObject, Group, GroupObject, Sampler, SamplerObject, Texture, TextureObject, format, part_of, write};
use crate::words;

#[derive(Debug)]
pub struct Device(pub Arc<Core>);

#[derive(Debug)]
pub struct Queue(pub Arc<Core>);

/// WGSL that was read, with the shaders of it that are on the card.
pub struct Read {
    source: Source,
    stages: Mutex<Vec<(String, Arc<Stage>)>>,
}

/// Nothing after an error.
struct Code(Option<Arc<Read>>);

impl std::fmt::Debug for Read {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Read")
    }
}

impl std::fmt::Debug for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Code")
    }
}

impl ShaderModuleInterface for Code {
    fn get_compilation_info(&self) -> Pin<Box<dyn ShaderCompilationInfoFuture>> {
        Box::pin(ready(wgpu::CompilationInfo { messages: Vec::new() }))
    }
}

/// A shader on the card.
#[derive(Debug)]
pub struct Stage {
    /// Its kind ([`words::VERTEX`] …).
    pub stage: u32,
    pub number: u32,
    pub shader: Shader,
}

#[derive(Debug)]
pub struct Pipeline {
    pub stages: Vec<Arc<Stage>>,
    /// Only for drawing.
    pub blend: Option<u32>,
    /// How vertices become triangles.
    pub mode: u32,
}

/// Empty after an error.
#[derive(Debug)]
pub struct RenderObject(pub Option<Arc<Pipeline>>);
#[derive(Debug)]
pub struct ComputeObject(pub Option<Arc<Pipeline>>);

/// The shaders tell where they want what, so layouts say nothing new.
#[derive(Debug)]
struct Layout;
impl BindGroupLayoutInterface for Layout {}
impl PipelineLayoutInterface for Layout {}

impl RenderPipelineInterface for RenderObject {
    fn get_bind_group_layout(&self, _: u32) -> DispatchBindGroupLayout {
        DispatchBindGroupLayout::custom(Layout)
    }
}

impl ComputePipelineInterface for ComputeObject {
    fn get_bind_group_layout(&self, _: u32) -> DispatchBindGroupLayout {
        DispatchBindGroupLayout::custom(Layout)
    }

    fn get_subgroup_size(&self) -> Option<u32> {
        None
    }
}

/// How a picture is mixed with what is there, as the word of the host.
fn blend_word(t: &wgpu::ColorTargetState) -> Option<u32> {
    use wgpu::{BlendFactor as F, BlendOperation as O};
    let factor = |f| {
        Some(match f {
            F::One => 1,
            F::Src => 2,
            F::SrcAlpha => 3,
            F::DstAlpha => 4,
            F::Dst => 5,
            F::Zero => 0x11,
            F::OneMinusSrc => 0x12,
            F::OneMinusSrcAlpha => 0x13,
            F::OneMinusDstAlpha => 0x14,
            F::OneMinusDst => 0x15,
            _ => return None,
        })
    };
    let part = |c: &wgpu::BlendComponent| {
        let op = match c.operation {
            O::Add => 0,
            O::Subtract => 1,
            O::ReverseSubtract => 2,
            O::Min => 3,
            O::Max => 4,
        };
        Some(op | factor(c.src_factor)? << 3 | factor(c.dst_factor)? << 8)
    };
    let how = match &t.blend {
        Some(b) => 1 | part(&b.color)? << 1 | part(&b.alpha)? << 14,
        None => 0,
    };
    Some(how | t.write_mask.bits() << 27)
}

impl Device {
    /// Reading and translating shaders takes long, and each window asks for the same ones.
    fn read(&self, wgsl: &str) -> Result<Arc<Read>, String> {
        let mut codes = locked(&self.0.codes);
        if let Some(known) = codes.get(wgsl) {
            return Ok(known.clone());
        }
        let new = Arc::new(Read { source: Source::read(wgsl)?, stages: Mutex::default() });
        codes.insert(wgsl.to_owned(), new.clone());
        Ok(new)
    }

    fn stage(&self, stage: u32, module: &wgpu::ShaderModule, entry: Option<&str>) -> Result<Arc<Stage>, String> {
        let code = module.as_custom::<Code>().and_then(|c| c.0.as_ref()).ok_or("a shader that could not be read")?;
        let entry = entry.ok_or("a shader without a name")?;
        let mut stages = locked(&code.stages);
        if let Some((_, known)) = stages.iter().find(|(name, s)| name == entry && s.stage == stage) {
            return Ok(known.clone());
        }
        let shader = code.source.translate(entry).map_err(|e| format!("the shader {entry}: {e}"))?;
        let number = self.0.add(|s| {
            let n = s.number();
            s.words.shader(n, stage, &shader.text).map(|()| n)
        })?;
        let new = Arc::new(Stage { stage, number, shader: Shader { text: String::new(), ..shader } });
        stages.push((entry.to_owned(), new.clone()));
        Ok(new)
    }

    fn render_pipeline(&self, d: &wgpu::RenderPipelineDescriptor<'_>) -> Result<Pipeline, String> {
        let fragment = d.fragment.as_ref().ok_or("a pipeline without a fragment shader")?;
        let [Some(target)] = fragment.targets else { return Err("a pipeline without exactly one picture".into()) };
        let mode = match d.primitive.topology {
            wgpu::PrimitiveTopology::TriangleList => 4,
            wgpu::PrimitiveTopology::TriangleStrip => 5,
            other => return Err(format!("a pipeline for {other:?}")),
        };
        let constants = !d.vertex.compilation_options.constants.is_empty() || !fragment.compilation_options.constants.is_empty();
        let more = d.primitive.cull_mode.is_some() || d.primitive.polygon_mode != wgpu::PolygonMode::Fill || d.multisample.count != 1;
        if !d.vertex.buffers.is_empty() || d.depth_stencil.is_some() || d.multiview_mask.is_some() || constants || more || format(target.format).is_none() {
            return Err("such a pipeline is not supported".into());
        }
        let how = blend_word(target).ok_or("such a way to blend is not supported")?;
        let stages =
            vec![self.stage(words::VERTEX, d.vertex.module, d.vertex.entry_point)?, self.stage(words::FRAGMENT, fragment.module, fragment.entry_point)?];
        Ok(Pipeline { stages, blend: Some(self.0.add(|s| s.blend(how))), mode })
    }

    fn noted<T>(&self, r: Result<T, String>) -> Option<Arc<T>> {
        r.map_err(|e| self.0.fail(e)).ok().map(Arc::new)
    }
}

impl DeviceInterface for Device {
    fn features(&self) -> wgpu::Features {
        wgpu::Features::empty()
    }

    fn limits(&self) -> wgpu::Limits {
        let c = &self.0.caps;
        wgpu::Limits {
            max_texture_dimension_2d: c.most_side,
            min_uniform_buffer_offset_alignment: c.uniform_step,
            min_storage_buffer_offset_alignment: c.storage_step,
            ..wgpu::Limits::downlevel_defaults()
        }
    }

    fn is_surface_supported(&self, _: &DispatchSurface) -> bool {
        false
    }

    /// Calls itself OpenGL, which is what is behind it: then nobody makes pipelines on many threads
    /// at once.
    fn adapter_info(&self) -> wgpu::AdapterInfo {
        wgpu::AdapterInfo { name: self.0.caps.name.clone(), ..wgpu::AdapterInfo::new(wgpu::DeviceType::VirtualGpu, wgpu::Backend::Gl) }
    }

    fn queue(&self) -> DispatchQueue {
        DispatchQueue::custom(Queue(self.0.clone()))
    }

    fn create_shader_module(&self, desc: wgpu::ShaderModuleDescriptor<'_>, _: wgpu::ShaderRuntimeChecks) -> DispatchShaderModule {
        let read = match &desc.source {
            wgpu::ShaderSource::Wgsl(text) => self.read(text),
            _ => Err("a shader that is not WGSL".into()),
        };
        DispatchShaderModule::custom(Code(read.map_err(|e| self.0.fail(e)).ok()))
    }

    unsafe fn create_shader_module_passthrough(&self, _: &wgpu::ShaderModuleDescriptorPassthrough<'_>) -> DispatchShaderModule {
        self.0.missing("a shader for another system");
        DispatchShaderModule::custom(Code(None))
    }

    fn create_bind_group_layout(&self, _: &wgpu::BindGroupLayoutDescriptor<'_>) -> DispatchBindGroupLayout {
        DispatchBindGroupLayout::custom(Layout)
    }

    fn create_bind_group(&self, desc: &wgpu::BindGroupDescriptor<'_>) -> DispatchBindGroup {
        DispatchBindGroup::custom(GroupObject(Arc::new(Group::new(&self.0, desc))))
    }

    fn create_pipeline_layout(&self, _: &wgpu::PipelineLayoutDescriptor<'_>) -> DispatchPipelineLayout {
        DispatchPipelineLayout::custom(Layout)
    }

    fn create_render_pipeline(&self, desc: &wgpu::RenderPipelineDescriptor<'_>) -> DispatchRenderPipeline {
        DispatchRenderPipeline::custom(RenderObject(self.noted(self.render_pipeline(desc))))
    }

    fn create_mesh_pipeline(&self, _: &wgpu::MeshPipelineDescriptor<'_>) -> DispatchRenderPipeline {
        self.0.missing("a mesh shader");
        DispatchRenderPipeline::custom(RenderObject(None))
    }

    fn create_compute_pipeline(&self, d: &wgpu::ComputePipelineDescriptor<'_>) -> DispatchComputePipeline {
        let made = if d.compilation_options.constants.is_empty() {
            self.stage(words::COMPUTE, d.module, d.entry_point).map(|s| Pipeline { stages: vec![s], blend: None, mode: 0 })
        } else {
            Err("constants of a pipeline are not supported".into())
        };
        DispatchComputePipeline::custom(ComputeObject(self.noted(made)))
    }

    fn create_ray_tracing_pipeline(&self, _: &wgpu::RayTracingPipelineDescriptor<'_>) -> DispatchRayTracingPipeline {
        self.0.missing("tracing rays");
        DispatchRayTracingPipeline::custom(Nothing)
    }

    unsafe fn create_pipeline_cache(&self, _: &wgpu::PipelineCacheDescriptor<'_>) -> DispatchPipelineCache {
        self.0.missing("a pipeline cache");
        DispatchPipelineCache::custom(Nothing)
    }

    fn create_buffer(&self, desc: &wgpu::BufferDescriptor<'_>) -> DispatchBuffer {
        DispatchBuffer::custom(BufferObject(Arc::new(Buffer::new(self.0.clone(), desc))))
    }

    fn create_texture(&self, desc: &wgpu::TextureDescriptor<'_>) -> DispatchTexture {
        let made = Texture::new(self.0.clone(), desc).unwrap_or_else(|e| {
            self.0.fail(e);
            Texture::none(self.0.clone(), desc)
        });
        DispatchTexture::custom(TextureObject(Arc::new(made)))
    }

    fn create_external_texture(&self, _: &wgpu::ExternalTextureDescriptor<'_>, _: &[&wgpu::TextureView]) -> DispatchExternalTexture {
        self.0.missing("an external texture");
        DispatchExternalTexture::custom(Nothing)
    }

    fn create_blas(&self, _: &wgpu::CreateBlasDescriptor<'_>, _: wgpu::BlasGeometrySizeDescriptors) -> (Option<u64>, DispatchBlas) {
        self.0.missing("tracing rays");
        (None, DispatchBlas::custom(Nothing))
    }

    fn create_tlas(&self, _: &wgpu::CreateTlasDescriptor<'_>) -> DispatchTlas {
        self.0.missing("tracing rays");
        DispatchTlas::custom(Nothing)
    }

    fn create_sampler(&self, desc: &wgpu::SamplerDescriptor<'_>) -> DispatchSampler {
        DispatchSampler::custom(SamplerObject(Arc::new(Sampler::new(self.0.clone(), desc))))
    }

    fn create_query_set(&self, _: &wgpu::QuerySetDescriptor<'_>) -> DispatchQuerySet {
        self.0.missing("a query");
        DispatchQuerySet::custom(Nothing)
    }

    fn create_command_encoder(&self, _: &wgpu::CommandEncoderDescriptor<'_>) -> DispatchCommandEncoder {
        DispatchCommandEncoder::custom(Encoder { core: self.0.clone(), record: Arc::new(Mutex::default()) })
    }

    fn create_render_bundle_encoder(&self, _: &wgpu::RenderBundleEncoderDescriptor<'_>) -> DispatchRenderBundleEncoder {
        self.0.missing("a render bundle");
        DispatchRenderBundleEncoder::custom(Nothing)
    }

    // Errors are asked for with `Card::error`.
    fn set_device_lost_callback(&self, _: BoxDeviceLostCallback) {}
    fn on_uncaptured_error(&self, _: Arc<dyn wgpu::UncapturedErrorHandler>) {}

    fn push_error_scope(&self, _: wgpu::ErrorFilter) -> u32 {
        0
    }

    fn pop_error_scope(&self, _: u32) -> Pin<Box<dyn PopErrorScopeFuture>> {
        Box::pin(ready(None))
    }

    unsafe fn start_graphics_debugger_capture(&self) {}
    unsafe fn stop_graphics_debugger_capture(&self) {}

    fn poll(&self, _: wgpu::wgt::PollType<u64>) -> Result<wgpu::PollStatus, wgpu::PollError> {
        self.0.poll();
        Ok(wgpu::PollStatus::QueueEmpty)
    }

    fn get_internal_counters(&self) -> wgpu::InternalCounters {
        Default::default()
    }

    fn generate_allocator_report(&self) -> Option<wgpu::AllocatorReport> {
        None
    }

    fn destroy(&self) {}
}

impl QueueInterface for Queue {
    fn write_buffer(&self, buffer: &DispatchBuffer, offset: u64, data: &[u8]) {
        let b = buffer.as_custom::<BufferObject>().filter(|b| b.0.has(offset, data.len() as u64));
        match b.and_then(|b| b.0.id) {
            Some(id) => self.0.add(|s| s.words.write_bytes(id, offset as u32, data)),
            None => self.0.fail("writing outside of a buffer"),
        }
    }

    fn create_staging_buffer(&self, size: wgpu::BufferSize) -> Option<DispatchQueueWriteBuffer> {
        Some(DispatchQueueWriteBuffer::custom(Staging(vec![0; size.get() as usize])))
    }

    fn validate_write_buffer(&self, buffer: &DispatchBuffer, offset: u64, size: wgpu::BufferSize) -> Option<()> {
        buffer.as_custom::<BufferObject>().filter(|b| b.0.has(offset, size.get())).map(|_| ())
    }

    fn write_staging_buffer(&self, buffer: &DispatchBuffer, offset: u64, staging: DispatchQueueWriteBuffer) {
        match staging.as_custom::<Staging>() {
            Some(s) => self.write_buffer(buffer, offset, &s.0),
            None => self.0.fail("an unknown buffer"),
        }
    }

    fn write_texture(&self, texture: wgpu::TexelCopyTextureInfo<'_>, data: &[u8], layout: wgpu::TexelCopyBufferLayout, size: wgpu::Extent3d) {
        if let Some((t, part)) = part_of(&self.0, &texture, size) {
            self.0.add(|s| write(&self.0, &mut s.words, (&t, part), data, layout, size));
        }
    }

    fn submit(&self, buffers: &mut dyn Iterator<Item = DispatchCommandBuffer>) -> Option<u64> {
        let all: Vec<_> = buffers.collect();
        let mut state = locked(&self.0.state);
        for b in &all {
            match b.as_custom::<Commands>() {
                Some(c) => state.words.0.append(&mut locked(&c.0).words.0),
                None => self.0.fail("unknown commands"),
            }
        }
        self.0.flush(&mut state);
        None
    }

    fn get_timestamp_period(&self) -> f32 {
        1.0
    }

    fn on_submitted_work_done(&self, callback: BoxSubmittedWorkDoneCallback) {
        callback();
    }

    fn compact_blas(&self, _: &DispatchBlas) -> (Option<u64>, DispatchBlas) {
        self.0.missing("tracing rays");
        (None, DispatchBlas::custom(Nothing))
    }

    fn present(&self, _: &DispatchSurfaceOutputDetail) {
        self.0.missing("a surface");
    }
}

#[derive(Debug)]
struct Staging(Vec<u8>);

impl QueueWriteBufferInterface for Staging {
    fn len(&self) -> usize {
        self.0.len()
    }

    unsafe fn write_slice(&mut self) -> wgpu::WriteOnly<'_, [u8]> {
        wgpu::WriteOnly::from_mut(&mut self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blending_becomes_the_word_of_the_host() {
        let state = |blend| wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba8Unorm, blend, write_mask: wgpu::ColorWrites::ALL };
        assert_eq!(blend_word(&state(None)), Some(0xf << 27));
        let over = 1 | 1 << 4 | 0x13 << 9 | 1 << 17 | 0x13 << 22 | 0xf << 27;
        assert_eq!(blend_word(&state(Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING))), Some(over));
        let odd = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Constant, ..wgpu::BlendComponent::OVER };
        assert_eq!(blend_word(&state(Some(wgpu::BlendState { color: odd, alpha: odd }))), None);
    }
}
