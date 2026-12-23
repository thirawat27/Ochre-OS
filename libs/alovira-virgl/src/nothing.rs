//! What is given out for things that are not supported, after the error was noted.

use std::ops::Range;

use wgpu::custom::*;

#[derive(Debug)]
pub struct Nothing;

impl Drop for Nothing {
    fn drop(&mut self) {}
}

impl TlasInterface for Nothing {}
impl RenderBundleInterface for Nothing {}

impl ExternalTextureInterface for Nothing {
    fn destroy(&self) {}
}

impl BlasInterface for Nothing {
    fn prepare_compact_async(&self, callback: BlasCompactCallback) {
        callback(Err(wgpu::BlasAsyncError));
    }

    fn ready_for_compaction(&self) -> bool {
        false
    }
}

impl QuerySetInterface for Nothing {
    fn destroy(&self) {}

    fn ty(&self) -> wgpu::QueryType {
        wgpu::QueryType::Occlusion
    }

    fn count(&self) -> u32 {
        0
    }
}

impl PipelineCacheInterface for Nothing {
    fn get_data(&self) -> Option<Vec<u8>> {
        None
    }
}

#[derive(Debug)]
struct NoLayout;
impl BindGroupLayoutInterface for NoLayout {}

impl RayTracingPipelineInterface for Nothing {
    fn get_bind_group_layout(&self, _: u32) -> DispatchBindGroupLayout {
        DispatchBindGroupLayout::custom(NoLayout)
    }
}

impl RayTracingPassInterface for Nothing {
    fn set_pipeline(&mut self, _: &DispatchRayTracingPipeline) {}
    fn set_bind_group(&mut self, _: u32, _: Option<&DispatchBindGroup>, _: &[u32]) {}
    fn set_immediates(&mut self, _: u32, _: &[u8]) {}
    fn insert_debug_marker(&mut self, _: &str) {}
    fn push_debug_group(&mut self, _: &str) {}
    fn pop_debug_group(&mut self) {}
    fn trace_rays(&mut self, _: u32, _: u32, _: u32) {}
    fn trace_rays_indirect(&mut self, _: &DispatchBuffer, _: u64) {}
}

impl RenderBundleEncoderInterface for Nothing {
    fn set_pipeline(&mut self, _: &DispatchRenderPipeline) {}
    fn set_bind_group(&mut self, _: u32, _: Option<&DispatchBindGroup>, _: &[u32]) {}
    fn set_index_buffer(&mut self, _: &DispatchBuffer, _: wgpu::IndexFormat, _: u64, _: Option<u64>) {}
    fn set_vertex_buffer(&mut self, _: u32, _: Option<&DispatchBuffer>, _: u64, _: Option<u64>) {}
    fn set_immediates(&mut self, _: u32, _: &[u8]) {}
    fn insert_debug_marker(&mut self, _: &str) {}
    fn push_debug_group(&mut self, _: &str) {}
    fn pop_debug_group(&mut self) {}
    fn draw(&mut self, _: Range<u32>, _: Range<u32>) {}
    fn draw_indexed(&mut self, _: Range<u32>, _: i32, _: Range<u32>) {}
    fn draw_indirect(&mut self, _: &DispatchBuffer, _: u64) {}
    fn draw_indexed_indirect(&mut self, _: &DispatchBuffer, _: u64) {}

    fn finish(self, _: &wgpu::RenderBundleDescriptor<'_>) -> DispatchRenderBundle {
        DispatchRenderBundle::custom(Self)
    }

    fn finish_boxed(self: Box<Self>, desc: &wgpu::RenderBundleDescriptor<'_>) -> DispatchRenderBundle {
        (*self).finish(desc)
    }
}
