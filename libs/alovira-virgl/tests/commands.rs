//! A card that only looks at the commands: whatever they name has to be there.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use abi::{GpuCopy, GpuResource};
use alovira_virgl::words::{self, pieces};
use alovira_virgl::{Card, Link, Memory, Screen};

#[derive(Debug, Default)]
struct Seen {
    resources: HashMap<u32, GpuResource>,
    objects: HashMap<u32, u32>,
    last: u32,
    draws: u32,
    dispatches: u32,
    wrong: Vec<String>,
    /// The last thing that was written to the buffer with the number of the picture.
    stamp: Option<(u32, u32)>,
}

#[derive(Clone, Debug)]
struct Fake {
    caps: Vec<u32>,
    seen: Arc<Mutex<Seen>>,
    back: Arc<Mutex<HashMap<u32, Arc<Bytes>>>>,
    dead: Arc<std::sync::atomic::AtomicBool>,
    /// There is no memory left on it.
    full: Arc<std::sync::atomic::AtomicBool>,
}

/// Memory of the size of one number, for the check that the card still works.
#[derive(Debug)]
struct Bytes(Vec<std::sync::OnceLock<Box<[u8]>>>, std::sync::atomic::AtomicUsize);

#[derive(Debug)]
struct Behind(Arc<Bytes>, Box<[u8]>);

impl Memory for Behind {
    fn bytes(&self) -> &[u8] {
        let n = self.0.1.load(std::sync::atomic::Ordering::Acquire);
        n.checked_sub(1).and_then(|n| self.0.0[n].get()).map_or(&self.1, |b| b)
    }
}

impl Seen {
    fn look(&mut self, c: &[u32]) {
        let (command, kind, d) = (c[0] & 255, c[0] >> 8 & 255, &c[1..]);
        let mut objects: Vec<(u32, u32)> = Vec::new();
        let mut resources = Vec::new();
        match command {
            1 => {
                if kind == words::VIEW || kind == words::SURFACE {
                    resources.push(d[1]);
                }
                if self.objects.insert(d[0], kind).is_some() {
                    self.wrong.push(format!("object {} twice", d[0]));
                }
            }
            2 => objects.push((d[0], kind)),
            3 => {
                if self.objects.remove(&d[0]) != Some(kind) {
                    self.wrong.push(format!("destroys {} of kind {kind}", d[0]));
                }
            }
            5 => objects.push((d[2], words::SURFACE)),
            8 => self.draws += 1,
            9 => {
                resources.push(d[0]);
                self.stamp = Some((d[0], d[11]));
            }
            10 => objects.extend(d[2..].iter().filter(|o| **o != 0).map(|o| (*o, words::VIEW))),
            17 => resources.extend([d[0], d[5]]),
            18 => objects.extend(d[2..].iter().filter(|o| **o != 0).map(|o| (*o, words::SAMPLER))),
            27 | 34 => {
                resources.push(d[4]);
                let bind = if command == 27 { words::BIND_UNIFORM } else { words::BIND_STORAGE };
                if self.resources.get(&d[4]).is_some_and(|r| r.bind != bind || d[2] + d[3] > r.width) {
                    self.wrong.push(format!("binds {d:?}"));
                }
            }
            31 => objects.push((d[0], words::SHADER)),
            37 => self.dispatches += 1,
            4 | 7 | 12 | 15 | 28 | 29 | 36 => {}
            other => self.wrong.push(format!("command {other}")),
        }
        for (o, kind) in objects {
            if self.objects.get(&o) != Some(&kind) {
                self.wrong.push(format!("command {command} uses {o}, which is no object of kind {kind}"));
            }
        }
        for r in resources {
            if !self.resources.contains_key(&r) {
                self.wrong.push(format!("command {command} uses the resource {r}"));
            }
        }
    }
}

impl Link for Fake {
    fn caps(&self) -> &[u32] {
        &self.caps
    }

    fn create(&self, desc: &GpuResource) -> Result<u32, isize> {
        if self.full.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(-abi::err::ENOMEM);
        }
        let mut s = self.seen.lock().unwrap();
        s.last += 1;
        let id = s.last;
        s.resources.insert(id, *desc);
        Ok(id)
    }

    fn create_shared(&self, desc: &GpuResource, len: usize) -> Result<(u32, Box<dyn Memory>), isize> {
        let id = self.create(desc)?;
        let b = Arc::new(Bytes((0..64).map(|_| Default::default()).collect(), Default::default()));
        self.back.lock().unwrap().insert(id, b.clone());
        Ok((id, Box::new(Behind(b, vec![0; len].into()))))
    }

    fn free(&self, resource: u32) {
        assert!(self.seen.lock().unwrap().resources.remove(&resource).is_some(), "frees {resource}");
    }

    fn submit(&self, commands: &[u32]) -> Result<(), isize> {
        pieces(commands, 1).into_iter().for_each(|c| self.seen.lock().unwrap().look(c));
        Ok(())
    }

    fn copy(&self, what: &GpuCopy) -> Result<(), isize> {
        let s = self.seen.lock().unwrap();
        if let Some((_, value)) = s.stamp.filter(|(r, _)| *r == what.resource && !self.dead.load(std::sync::atomic::Ordering::Relaxed)) {
            let b = &self.back.lock().unwrap()[&what.resource];
            let n = b.1.load(std::sync::atomic::Ordering::Relaxed);
            let _ = b.0[n].set([&value.to_le_bytes()[..], &[0; 60]].concat().into());
            b.1.store(n + 1, std::sync::atomic::Ordering::Release);
        }
        Ok(())
    }
}

fn fake() -> Fake {
    let mut caps = vec![0; 512];
    caps[1..33].fill(!0);
    (caps[108], caps[109], caps[121], caps[96], caps[97]) = (8, 8, 8192, 16, 16);
    Fake { caps, seen: Default::default(), back: Default::default(), dead: Default::default(), full: Default::default() }
}

const CODE: &str = "
@group(0) @binding(0) var<uniform> tint: vec4<f32>;
@group(0) @binding(1) var how: sampler;
@group(1) @binding(0) var picture: texture_2d<f32>;
@vertex fn corner(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> { return vec4<f32>(f32(i), 0.0, 0.0, 1.0); }
@fragment fn color(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return tint * textureSampleLevel(picture, how, at.xy, 0.0);
}";

fn texture(card: &Card, side: u32, levels: u32) -> wgpu::Texture {
    card.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

/// Draws a picture whose texture, binding and buffer are dropped before the commands are submitted.
fn frame(card: &Card, pipeline: &wgpu::RenderPipeline, screen: &Screen) {
    let d = &card.device;
    let uniform = d.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 16,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: true,
    });
    uniform.get_mapped_range_mut(..).unwrap().copy_from_slice(&[1; 16]);
    uniform.unmap();
    let picture = texture(card, 32, 6);
    let row = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(128), rows_per_image: None };
    card.queue.write_texture(picture.as_image_copy(), &[7; 128 * 32], row, picture.size());
    let sampler = d.create_sampler(&Default::default());
    let view = picture.create_view(&Default::default());
    let group = |index, resources: Vec<wgpu::BindingResource<'_>>| {
        let entries: Vec<_> = (0..).zip(resources).map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource }).collect();
        d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &pipeline.get_bind_group_layout(index), entries: &entries })
    };
    let groups =
        [group(0, vec![uniform.as_entire_binding(), wgpu::BindingResource::Sampler(&sampler)]), group(1, vec![wgpu::BindingResource::TextureView(&view)])];
    let mut e = d.create_command_encoder(&Default::default());
    let ops = wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store };
    let target = wgpu::RenderPassColorAttachment { view: &screen.view, depth_slice: None, resolve_target: None, ops };
    let mut pass = e.begin_render_pass(&wgpu::RenderPassDescriptor { color_attachments: &[Some(target)], ..Default::default() });
    pass.set_pipeline(pipeline);
    (0..).zip(&groups).for_each(|(i, g)| pass.set_bind_group(i, g, &[]));
    pass.draw(0..3, 0..1);
    drop(pass);
    drop((groups, view, picture, uniform, sampler));
    // Something else is sent before.
    card.queue.submit([]);
    card.queue.submit([e.finish()]);
}

fn pipeline(card: &Card) -> wgpu::RenderPipeline {
    let module = card.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(CODE.into()) });
    card.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: wgpu::VertexState { module: &module, entry_point: Some("corner"), compilation_options: Default::default(), buffers: &[] },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("color"),
            compilation_options: Default::default(),
            targets: &[Some(Screen::FORMAT.into())],
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[test]
fn commands_only_name_what_is_there_and_nothing_stays() {
    let fake = fake();
    let card = Card::on(Box::new(fake.clone())).unwrap();
    let pipeline = pipeline(&card);
    let mut screen = Screen::new(&card, (64, 48)).unwrap();
    let mut after = Vec::new();
    for _ in 0..20 {
        frame(&card, &pipeline, &screen);
        assert_eq!(screen.read().map(<[u8]>::len), Ok(64 * 48 * 4));
        let s = fake.seen.lock().unwrap();
        after.push((s.resources.len(), s.objects.len()));
    }
    let s = fake.seen.lock().unwrap();
    assert_eq!(s.wrong, [""; 0]);
    assert_eq!(s.draws, 20);
    assert_eq!(after[2], after[19]);
    assert_eq!(card.error(), None);
}

#[test]
fn a_card_that_has_stopped_is_noticed() {
    let fake = fake();
    let card = Card::on(Box::new(fake.clone())).unwrap();
    let mut screen = Screen::new(&card, (8, 8)).unwrap();
    assert!(screen.read().is_ok());
    fake.dead.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(screen.read(), Err("the graphics card has stopped".into()));
    assert!(card.error().is_some());
}

#[test]
fn a_card_without_memory_gives_an_error_and_no_panic() {
    let fake = fake();
    let card = Card::on(Box::new(fake.clone())).unwrap();
    let (pipeline, mut screen) = (pipeline(&card), Screen::new(&card, (64, 48)).unwrap());
    fake.full.store(true, std::sync::atomic::Ordering::Relaxed);
    let buffer = || {
        let usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST;
        card.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 64, usage, mapped_at_creation: false })
    };
    let (from, missing) = (buffer(), buffer());
    fake.full.store(false, std::sync::atomic::Ordering::Relaxed);
    let to = buffer();
    let mut e = card.device.create_command_encoder(&Default::default());
    e.copy_buffer_to_buffer(&from, 0, &to, 0, 64);
    e.copy_buffer_to_buffer(&to, 0, &missing, 0, 64);
    card.queue.submit([e.finish()]);
    fake.full.store(true, std::sync::atomic::Ordering::Relaxed);
    frame(&card, &pipeline, &screen);
    assert!(card.error().is_some_and(|e| e.starts_with("a buffer of 64 bytes")));
    assert!(screen.read().is_err());
    assert!(Screen::new(&card, (8, 8)).is_err());
}

#[test]
fn what_is_not_supported_gives_an_error_and_no_panic() {
    let all: [fn(&Card); 6] = [
        |c| _ = c.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl("nonsense".into()) }),
        |c| _ = c.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 1 << 40, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false }),
        |c| _ = texture(c, 10_000, 1).create_view(&Default::default()),
        |c| {
            c.queue.write_texture(
                texture(c, 8, 1).as_image_copy(),
                &[0; 8],
                Default::default(),
                wgpu::Extent3d { width: 8, height: 8, depth_or_array_layers: 1 },
            )
        },
        |c| _ = c.device.create_query_set(&wgpu::QuerySetDescriptor { label: None, ty: wgpu::QueryType::Occlusion, count: 1 }),
        |c| {
            let screen = Screen::new(c, (8, 8)).unwrap();
            let mut e = c.device.create_command_encoder(&Default::default());
            let ops = wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store };
            let target = wgpu::RenderPassColorAttachment { view: &screen.view, depth_slice: None, resolve_target: None, ops };
            e.begin_render_pass(&wgpu::RenderPassDescriptor { color_attachments: &[Some(target)], ..Default::default() }).draw(0..3, 0..1);
        },
    ];
    for (i, f) in all.into_iter().enumerate() {
        let card = Card::on(Box::new(fake())).unwrap();
        f(&card);
        assert!(card.error().is_some(), "case {i}");
        // Whatever follows is quiet.
        card.queue.submit([]);
        assert!(Screen::new(&card, (8, 8)).unwrap().read().is_err());
    }
}
