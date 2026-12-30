//! AMD FidelityFX Super Resolution 3.1, for [`crate::temporal`]: what DLSS
//! does on an NVIDIA RTX, on any card with compute shaders. Its shaders are
//! AMD's, translated (`fsr.wgsl`, with their notice).

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::state;
use crate::temporal::{phases, Inputs, UpscaleQuality, Upscaler};

/// How sharp the image is left, from 0 to 1 (`sharpness`): with this one
/// it is closest to the image drawn whole.
const SHARPNESS: f32 = 0.5;

const MOTION: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
const LUMA: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;
const LUMAS: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const CHANGES: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;
const MASKS: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const PART: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
const HISTORY: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Params {
    render: [f32; 2],
    screen: [f32; 2],
    jitter: [f32; 2],
    last_jitter: [f32; 2],
    phases: f32,
    fresh: f32,
    sharp: f32,
    pad: f32,
}

/// What an image leaves for the next one.
struct Kept {
    luma: wgpu::TextureView,
    gathered: wgpu::TextureView,
    lumas: wgpu::TextureView,
    history: wgpu::TextureView,
}

struct Targets {
    render: [u32; 2],
    screen: [u32; 2],
    motion: wgpu::TextureView,
    depth: wgpu::TextureView,
    /// `before` and `was`.
    before: wgpu::Buffer,
    /// Half as wide each as the one before.
    changes: [wgpu::TextureView; 3],
    change: wgpu::TextureView,
    masks: wgpu::TextureView,
    locks: wgpu::TextureView,
    unstable: wgpu::TextureView,
    /// This image's and the last one's.
    kept: [Kept; 2],
    last_jitter: [f32; 2],
    /// Whether there is an image before.
    any: bool,
}

pub struct Fsr {
    ratio: f32,
    sampler: wgpu::Sampler,
    scatter: wgpu::ComputePipeline,
    prepare: wgpu::RenderPipeline,
    difference: wgpu::RenderPipeline,
    half: wgpu::RenderPipeline,
    change: wgpu::RenderPipeline,
    react: wgpu::RenderPipeline,
    instability: wgpu::RenderPipeline,
    accumulate: wgpu::RenderPipeline,
    sharpen: wgpu::RenderPipeline,
    targets: Option<Targets>,
}

/// The screen's pixels for each one drawn, a side.
fn ratio(quality: UpscaleQuality) -> f32 {
    match quality {
        UpscaleQuality::Native => 1.0,
        UpscaleQuality::Quality => 1.5,
        UpscaleQuality::Balanced => 1.7,
        UpscaleQuality::Performance => 2.0,
        UpscaleQuality::UltraPerformance => 3.0,
    }
}

impl Fsr {
    /// `None` on a card without compute shaders.
    pub fn new(device: &wgpu::Device, quality: UpscaleQuality) -> Option<Self> {
        let limits = device.limits();
        if limits.max_compute_workgroups_per_dimension == 0 || limits.max_storage_buffers_per_shader_stage == 0 || device.adapter_info().backend == wgpu::Backend::Gl {
            return None;
        }
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("fsr"), source: wgpu::ShaderSource::Wgsl(include_str!("fsr.wgsl").into()) });
        let pipeline = |entry: &str, formats: &[wgpu::TextureFormat]| {
            let targets: Vec<_> = formats.iter().map(|&format| Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })).collect();
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: None,
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some(entry), compilation_options: Default::default(), targets: &targets }),
                multiview_mask: None,
                cache: None,
            })
        };
        Some(Fsr {
            ratio: ratio(quality),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor { label: Some("fsr"), min_filter: wgpu::FilterMode::Linear, mag_filter: wgpu::FilterMode::Linear, ..Default::default() }),
            scatter: device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("cs_scatter"),
                layout: None,
                module: &module,
                entry_point: Some("cs_scatter"),
                compilation_options: Default::default(),
                cache: None,
            }),
            prepare: pipeline("fs_prepare", &[MOTION, DEPTH, LUMA]),
            difference: pipeline("fs_difference", &[CHANGES]),
            half: pipeline("fs_half", &[CHANGES]),
            change: pipeline("fs_change", &[PART]),
            react: pipeline("fs_react", &[MASKS, PART, PART]),
            instability: pipeline("fs_instability", &[LUMAS, PART]),
            accumulate: pipeline("fs_accumulate", &[HISTORY]),
            sharpen: pipeline("fs_sharpen", &[state::OFFSCREEN_COLOR_FORMAT]),
            targets: None,
        })
    }
}

impl Upscaler for Fsr {
    fn set_quality(&mut self, quality: UpscaleQuality) {
        self.ratio = ratio(quality);
    }

    fn prepare(&mut self, device: &wgpu::Device, _: &wgpu::Queue, screen: [u32; 2]) -> Result<[u32; 2], String> {
        self.targets = None;
        let render = screen.map(|s| ((s as f32 / self.ratio) as u32).max(1));
        if render.iter().any(|&s| s < 16) {
            return Err("the window is too small".into());
        }
        let tex = |label, format, [width, height]: [u32; 2]| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let half = |by: u32| render.map(|s| s >> by);
        let kept = || Kept {
            luma: tex("fsr luma", LUMA, render),
            gathered: tex("fsr gathered", PART, render),
            lumas: tex("fsr lumas", LUMAS, render),
            history: tex("fsr history", HISTORY, screen),
        };
        self.targets = Some(Targets {
            render,
            screen,
            motion: tex("fsr motion", MOTION, render),
            depth: tex("fsr depth", DEPTH, render),
            before: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("fsr before"),
                size: u64::from(render[0]) * u64::from(render[1]) * 4,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            changes: [1, 2, 3].map(|n| tex("fsr changes", CHANGES, half(n))),
            change: tex("fsr change", PART, half(1)),
            masks: tex("fsr masks", MASKS, render),
            locks: tex("fsr locks", PART, render),
            unstable: tex("fsr unstable", PART, render),
            kept: [kept(), kept()],
            last_jitter: [0.0; 2],
            any: false,
        });
        Ok(render)
    }

    fn upscale(&mut self, device: &wgpu::Device, enc: &mut wgpu::CommandEncoder, i: Inputs<'_>) -> Result<Option<wgpu::CommandBuffer>, String> {
        let t = self.targets.as_mut().ok_or("not prepared")?;
        t.kept.swap(0, 1);
        let fresh = i.reset || !t.any;
        let params = Params {
            render: t.render.map(|s| s as f32),
            screen: t.screen.map(|s| s as f32),
            jitter: i.jitter,
            last_jitter: t.last_jitter,
            phases: phases(t.screen, t.render) as f32,
            fresh: f32::from(u8::from(fresh)),
            sharp: (2.0 * SHARPNESS - 2.0).exp2(),
            pad: 0.0,
        };
        t.last_jitter = i.jitter;
        t.any = true;
        // One of its own: a frame may be drawn into several images, sent
        // together.
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("fsr"), contents: bytemuck::bytes_of(&params), usage: wgpu::BufferUsages::UNIFORM });
        let [now, last] = &t.kept;
        let view = wgpu::BindingResource::TextureView;
        let bind = |layout: wgpu::BindGroupLayout, entries: &[(u32, wgpu::BindingResource<'_>)]| {
            let entries: Vec<_> = entries.iter().map(|(binding, resource)| wgpu::BindGroupEntry { binding: *binding, resource: resource.clone() }).collect();
            device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("fsr"), layout: &layout, entries: &entries })
        };
        let uniform = || (0, params.as_entire_binding());
        let linear = || (1, wgpu::BindingResource::Sampler(&self.sampler));
        let draw = |enc: &mut wgpu::CommandEncoder, pipeline: &wgpu::RenderPipeline, to: &[&wgpu::TextureView], with: &[(u32, wgpu::BindingResource<'_>)]| {
            let to: Vec<_> = to
                .iter()
                .map(|view| Some(wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store } }))
                .collect();
            let bind = bind(pipeline.get_bind_group_layout(0), with);
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor { label: Some("fsr"), color_attachments: &to, ..Default::default() });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        };

        draw(enc, &self.prepare, &[&t.motion, &t.depth, &now.luma], &[uniform(), (2, view(i.color)), (3, view(i.depth)), (4, view(i.motion))]);
        enc.clear_buffer(&t.before, 0, None);
        {
            let with = [uniform(), (5, view(&t.motion)), (6, view(&t.depth)), (9, t.before.as_entire_binding())];
            let bind = bind(self.scatter.get_bind_group_layout(0), &with);
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("fsr"), timestamp_writes: None });
            pass.set_pipeline(&self.scatter);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(t.render[0].div_ceil(8), t.render[1].div_ceil(8), 1);
        }
        draw(enc, &self.difference, &[&t.changes[0]], &[uniform(), (5, view(&t.motion)), (7, view(&now.luma)), (8, view(&last.luma))]);
        for n in 1..3 {
            draw(enc, &self.half, &[&t.changes[n]], &[(11, view(&t.changes[n - 1]))]);
        }
        draw(enc, &self.change, &[&t.change], &[uniform(), linear(), (12, view(&t.changes[0])), (13, view(&t.changes[1])), (14, view(&t.changes[2]))]);
        draw(
            enc,
            &self.react,
            &[&t.masks, &now.gathered, &t.locks],
            &[uniform(), linear(), (5, view(&t.motion)), (6, view(&t.depth)), (7, view(&now.luma)), (10, t.before.as_entire_binding()), (15, view(&t.change)), (16, view(&last.gathered))],
        );
        draw(enc, &self.instability, &[&now.lumas, &t.unstable], &[uniform(), linear(), (5, view(&t.motion)), (7, view(&now.luma)), (17, view(&t.masks)), (19, view(&last.lumas))]);
        draw(
            enc,
            &self.accumulate,
            &[&now.history],
            &[uniform(), linear(), (2, view(i.color)), (5, view(&t.motion)), (17, view(&t.masks)), (18, view(&t.locks)), (20, view(&t.unstable)), (21, view(&last.history))],
        );
        draw(enc, &self.sharpen, &[i.output], &[uniform(), (21, view(&now.history))]);
        Ok(None)
    }
}
