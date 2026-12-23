//! A small picture that shows whether the card does what is asked: a color everywhere, a triangle
//! whose corners and color come from a buffer, and a number that is calculated.

use wgpu::util::{BufferInitDescriptor, DeviceExt};

use crate::{Card, Screen};

const SIDE: u32 = 64;

const CODE: &str = "
struct Corner { at: vec2<f32>, spare: vec2<f32>, color: vec4<f32> }
struct Out { @builtin(position) at: vec4<f32>, @location(0) color: vec4<f32> }
@group(0) @binding(0) var<storage, read> corners: array<Corner>;
@vertex fn corner(@builtin(vertex_index) i: u32, @builtin(instance_index) n: u32) -> Out {
    let c = corners[i + 3u * n];
    return Out(vec4<f32>(c.at, 0.0, 1.0), c.color);
}
@fragment fn color(v: Out) -> @location(0) vec4<f32> {
    return select(v.color, vec4<f32>(0.0, 0.0, 1.0, 1.0), v.at.y < 24.0);
}
@group(0) @binding(1) var<storage, read_write> sum: array<f32>;
@compute @workgroup_size(1) fn add(@builtin(workgroup_id) id: vec3<u32>) {
    sum[id.x] = corners[3u + id.x].color.y + 4.0;
}";

pub fn run(card: &Card) -> Result<(), String> {
    let (device, queue) = (&card.device, &card.queue);
    let mut screen = Screen::new(card, (SIDE, SIDE))?;
    // The first three corners are never drawn: a card that forgets the first instance shows them.
    let red = [1.0, 0.0, 0.0, 1.0];
    let half = [0.0, 0.5, 0.0, 0.5];
    let corners = [([-1.0, -1.0], red), ([1.0, -1.0], red), ([0.0, 1.0], red), ([-1.0, 1.0], half), ([1.0, 1.0], half), ([-1.0, -1.0], half)];
    let bytes = |v: &[f32]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let contents: Vec<u8> = corners.iter().flat_map(|(at, color)| bytes(&[at[0], at[1], 0.0, 0.0, color[0], color[1], color[2], color[3]])).collect();
    let corners = device.create_buffer_init(&BufferInitDescriptor { label: None, contents: &contents, usage: wgpu::BufferUsages::STORAGE });
    let buffer = |usage| device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 16, usage, mapped_at_creation: false });
    let sum = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let answer = buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);

    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(CODE.into()) });
    let target =
        wgpu::ColorTargetState { format: Screen::FORMAT, blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL };
    let draws = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: wgpu::VertexState { module: &module, entry_point: Some("corner"), compilation_options: Default::default(), buffers: &[] },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("color"), compilation_options: Default::default(), targets: &[Some(target)] }),
        multiview_mask: None,
        cache: None,
    });
    let adds = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some("add"),
        compilation_options: Default::default(),
        cache: None,
    });
    let entries = [&corners, &sum].map(|b| b.as_entire_binding());
    let entries: Vec<_> = (0..).zip(entries).map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource }).collect();
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &draws.get_bind_group_layout(0), entries: &entries });

    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let load = wgpu::LoadOp::Clear(wgpu::Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 });
        let attachment = wgpu::RenderPassColorAttachment {
            view: &screen.view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor { color_attachments: &[Some(attachment)], ..Default::default() });
        pass.set_pipeline(&draws);
        pass.set_bind_group(0, &group, &[]);
        pass.set_scissor_rect(0, 8, SIDE, SIDE - 8);
        pass.draw(0..3, 1..2);
    }
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&adds);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(3, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&sum, 0, &answer, 0, Some(12));
    queue.submit([encoder.finish()]);

    let pixels = screen.read()?;
    let at = |x: u32, y: u32| {
        let i = (y * SIDE + x) as usize * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };
    // Left out by the scissor, above row 24, below it, and beside the triangle.
    for (x, y, wanted) in [(4, 4, [255, 0, 0, 255]), (4, 16, [0, 0, 255, 255]), (4, 40, [127, 127, 0, 255]), (60, 60, [255, 0, 0, 255])] {
        let got = at(x, y);
        if got.iter().zip(wanted).any(|(a, b)| a.abs_diff(b) > 2) {
            return Err(format!("the test picture has {got:?} instead of {wanted:?} at {x}, {y}"));
        }
    }
    let arrived = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = arrived.clone();
    answer.map_async(wgpu::MapMode::Read, .., move |r| flag.store(r.is_ok(), std::sync::atomic::Ordering::Release));
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    if !arrived.load(std::sync::atomic::Ordering::Acquire) {
        return Err(card.error().unwrap_or("a buffer did not come back").to_owned());
    }
    let got = answer.get_mapped_range(..12).map(|d| d.to_vec()).map_err(|e| e.to_string())?;
    if got != bytes(&[4.5; 3]) {
        return Err(format!("the card calculates {got:?}"));
    }
    card.error().map_or(Ok(()), |e| Err(e.to_owned()))
}
