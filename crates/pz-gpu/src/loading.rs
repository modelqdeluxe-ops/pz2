//! The loading screen, on a thread of its own: the game loads on the thread
//! that draws, and its window would stand still for as long as it takes.
//! Behind is our own picture ([`Brand`]), with how much is done. What else
//! can show is drawn beforehand, one picture a layer over black; the thread
//! only adds them up, each as bright as its moment says.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::presenter::WindowSurface;
use super::{headless_texture, DrawList, FrameParams, Gpu, Target, TextureManager};

/// How bright a layer is so many seconds after the start.
pub type Glow = Box<dyn Fn(f32) -> f32 + Send>;

/// How long the picture takes to come out of the black.
const COMES: f32 = 0.12;

/// Shows the loading screen until it is dropped.
pub struct LoadingScreen {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for LoadingScreen {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The mark, its name and the bar (`brand.wgsl`). The mark is drawn by
/// `launcher/herramientas/marca.py`.
pub(crate) struct Brand {
    pipeline: wgpu::RenderPipeline,
    bound: wgpu::BindGroup,
    now: wgpu::Buffer,
}

/// How many sizes of the picture there are, each half of the one before: the
/// mark is drawn small too.
const SMALLER: u32 = 4;

/// The picture at half its size.
fn half(pixels: &[u8], width: usize) -> Vec<u8> {
    let row = width * 4;
    let of = |x: usize, y: usize| usize::from(pixels[y * row + x]);
    let mut out = Vec::with_capacity(pixels.len() / 4);
    for y in (0..pixels.len() / row).step_by(2) {
        for x in (0..row).step_by(8) {
            out.extend((x..x + 4).map(|x| ((of(x, y) + of(x + 4, y) + of(x, y + 1) + of(x + 4, y + 1) + 2) / 4) as u8));
        }
    }
    out
}

/// What it shows at a moment.
#[derive(Clone, Copy)]
struct Moment {
    size: (u32, u32),
    /// Seconds since it began.
    time: f32,
    /// How much is done, of 1.
    done: f32,
}

impl Brand {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Option<Self> {
        let sheet = pz_render::ImageData::from_png(std::io::Cursor::new(include_bytes!("marca.img")), false).ok()?.data;
        let extent = wgpu::Extent3d { width: sheet.width as u32, height: sheet.height as u32, depth_or_array_layers: 1 };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("brand"),
            size: extent,
            mip_level_count: SMALLER,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let (mut size, mut pixels) = (extent, sheet.pixels);
        for mip_level in 0..SMALLER {
            let rows = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * size.width), rows_per_image: None };
            queue.write_texture(wgpu::TexelCopyTextureInfo { mip_level, ..texture.as_image_copy() }, &pixels, rows, size);
            pixels = half(&pixels, size.width as usize);
            (size.width, size.height) = (size.width / 2, size.height / 2);
        }
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("brand"),
            source: wgpu::ShaderSource::Wgsl(include_str!("brand.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("brand"),
            layout: None,
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let now = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("brand"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let bound = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("brand"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: now.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&sampler) },
            ],
        });
        Some(Self { pipeline, bound, now })
    }

    fn paint(&self, queue: &wgpu::Queue, pass: &mut wgpu::RenderPass<'_>, at: Moment) {
        let shown = (at.time / COMES).clamp(0.0, 1.0);
        let now = [at.size.0 as f32, at.size.1 as f32, at.time, at.done, shown, 0.0, 0.0, 0.0];
        queue.write_buffer(&self.now, 0, &now.map(f32::to_le_bytes).concat());
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bound, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn on_black<'a>(encoder: &'a mut wgpu::CommandEncoder, target: &wgpu::TextureView) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("loading"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
        })],
        ..Default::default()
    })
}

struct Painter {
    device: wgpu::Device,
    queue: wgpu::Queue,
    brand: Option<Arc<Brand>>,
    size: (u32, u32),
    pipeline: wgpu::RenderPipeline,
    layers: Vec<(wgpu::BindGroup, Glow)>,
}

impl Painter {
    fn new(device: wgpu::Device, queue: wgpu::Queue, format: wgpu::TextureFormat, brand: Option<Arc<Brand>>, size: (u32, u32), layers: Vec<(wgpu::Texture, Glow)>) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("loading"),
            source: wgpu::ShaderSource::Wgsl(include_str!("loading.wgsl").into()),
        });
        let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Constant, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("loading"),
            layout: None,
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState { color: add, alpha: add }), write_mask: wgpu::ColorWrites::ALL })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let group = pipeline.get_bind_group_layout(0);
        let layers = layers.into_iter().map(|(texture, glow)| {
            let view = texture.create_view(&Default::default());
            let bound = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("loading"),
                layout: &group,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }],
            });
            (bound, glow)
        }).collect();
        Self { device, queue, brand, size, pipeline, layers }
    }

    fn paint(&self, target: &wgpu::TextureView, time: f32, done: f32) {
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("loading") });
        {
            let mut pass = on_black(&mut encoder, target);
            if let Some(brand) = &self.brand {
                brand.paint(&self.queue, &mut pass, Moment { size: self.size, time, done });
            }
            pass.set_pipeline(&self.pipeline);
            for (layer, glow) in &self.layers {
                let glow = f64::from(glow(time).clamp(0.0, 1.0));
                if glow > 0.0 {
                    pass.set_blend_constant(wgpu::Color { r: glow, g: glow, b: glow, a: glow });
                    pass.set_bind_group(0, layer, &[]);
                    pass.draw(0..3, 0..1);
                }
            }
        }
        self.queue.submit([encoder.finish()]);
    }

    /// One picture on the window. Whatever is wrong with it is left for the
    /// next ordinary frame to find.
    fn show(&self, window: &WindowSurface, time: f32, done: f32) {
        let config = window.config.lock().unwrap_or_else(|p| p.into_inner());
        match window.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                self.paint(&frame.texture.create_view(&Default::default()), time, done);
                self.queue.present(frame);
            }
            wgpu::CurrentSurfaceTexture::Outdated => window.surface.configure(&self.device, &config),
            _ => {}
        }
    }
}

impl Gpu {
    fn brand(&mut self) -> Option<Arc<Brand>> {
        if self.brand.is_none() {
            self.brand = Brand::new(&self.device, &self.queue, self.format).map(Arc::new);
        }
        self.brand.clone()
    }

    fn painter(&mut self, ours: bool, layers: Vec<(DrawList, Glow)>, textures: &mut TextureManager) -> Painter {
        let (w, h) = self.size();
        let params = FrameParams { clear: Some([0.0, 0.0, 0.0, 1.0]), ..FrameParams::ui(w, h) };
        let layers = layers.into_iter().map(|(list, glow)| {
            let texture = headless_texture(&self.device, self.format, w, h);
            self.draw(&[(params, &list)], textures, &texture.create_view(&Default::default()), &[]);
            (texture, glow)
        }).collect();
        let brand = if ours { self.brand() } else { None };
        Painter::new(self.device.clone(), wgpu::Queue::clone(&self.queue), self.format, brand, (w, h), layers)
    }

    /// Shows `layers` on the window, over our picture if `ours`, from `time`
    /// seconds on, while this thread does something else
    /// ([`pz_jobs::progress`] says how much of it is done). Nothing without a
    /// window.
    pub fn show_loading(&mut self, ours: bool, layers: Vec<(DrawList, Glow)>, time: f32, textures: &mut TextureManager) -> Option<LoadingScreen> {
        let Target::Surface(window) = &self.target else { return None };
        if self.error().is_some() { return None; }
        let window = window.clone();
        let painter = self.painter(ours, layers, textures);
        // The threads of a small computer have better things to do.
        let frame = Duration::from_millis(if self.is_discrete() || ours { 16 } else { 33 });
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let start = Instant::now();
        let thread = std::thread::Builder::new().name("loading screen".into()).spawn(move || {
            // The bar goes to where it should be, it does not jump.
            let mut bar = pz_jobs::progress::done().unwrap_or(0.0);
            while !stopped.load(Ordering::Acquire) {
                let begun = Instant::now();
                bar += (pz_jobs::progress::done().unwrap_or(1.0) - bar).max(0.0) * 0.12;
                painter.show(&window, time + start.elapsed().as_secs_f32(), bar);
                std::thread::sleep(frame.saturating_sub(begun.elapsed()));
            }
            // What stays on the window until the next picture.
            painter.show(&window, time + start.elapsed().as_secs_f32(), pz_jobs::progress::done().map_or(1.0, |d| bar.max(d)));
        }).ok()?;
        Some(LoadingScreen { stop, thread: Some(thread) })
    }

    /// Our picture at `time` with `done` of it, into the offscreen target.
    pub fn draw_loading(&mut self, time: f32, done: f32, textures: &mut TextureManager) {
        let Target::Headless { texture } = &self.target else { return };
        let view = texture.create_view(&Default::default());
        self.painter(true, Vec::new(), textures).paint(&view, time, done);
    }
}
