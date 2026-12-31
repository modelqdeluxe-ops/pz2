//! The fog over the world's buffer (`ImprovedFog`). The original paints up to
//! a dozen rows one over another, and works each pixel out from the noise
//! for every one: with hardly any fog to be seen it is the dearest thing on
//! the screen. All the rows have the same colour in a pixel, so what is left
//! to see through them is just multiplied: it is counted with half the
//! pixels each way, in a buffer of its own, and laid over the world once.
//! Where the world is drawn straight to the screen they are painted as the
//! original does.

use pz_render::FogDraw;

use super::*;
use crate::state::{Program, FOG_DEPTH_FORMAT, FOG_FORMAT};

pub struct FogTargets {
    size: (u32, u32),
    /// The noise, and how dense a whole row is.
    base: wgpu::TextureView,
    /// What is let through, and how far what is under it is.
    sum: wgpu::TextureView,
    depth: wgpu::TextureView,
    base_bind: wgpu::BindGroup,
    sum_bind: wgpu::BindGroup,
}

/// Of an odd side the last pixel has none of its own, and takes the one
/// before: rounded up, nothing would be drawn in it.
fn half(side: u32) -> u32 {
    (side / 2).max(1)
}

impl Drawer {
    /// The buffers for a world of `pixels`; whether there are any.
    fn ensure_fog(&mut self, pixels: (u32, u32)) -> bool {
        let size = (half(pixels.0), half(pixels.1));
        if self.fog.as_ref().is_some_and(|t| t.size == size) {
            return true;
        }
        let tex = |device: &wgpu::Device, format, label| {
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let size = wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 };
            let made = device.create_texture(&wgpu::TextureDescriptor { label: Some(label), size, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage, view_formats: &[] });
            made.create_view(&Default::default())
        };
        let made = self.allocate(&format!("fog {}x{}", size.0, size.1), |d| (tex(d, FOG_FORMAT, "fog base"), tex(d, FOG_FORMAT, "fog sum"), tex(d, FOG_DEPTH_FORMAT, "fog depth")));
        self.fog = made.map(|(base, sum, depth)| {
            let sampler = self.sampler((false, false, false, true));
            let bind = |view: &wgpu::TextureView| {
                self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("fog"),
                    layout: &self.texture_layout,
                    entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) }, wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) }],
                })
            };
            let (base_bind, sum_bind) = (bind(&base), bind(&sum));
            FogTargets { size, base, sum, depth, base_bind, sum_bind }
        });
        self.fog.is_some()
    }

    /// The rows of `d`, in the buffer apart and over the world; `false` when
    /// they have to be painted one by one.
    pub(super) fn record_fog(&mut self, f: &mut FrameBuilder, d: &FogDraw) -> bool {
        let Some(pixels) = self.offscreen.as_ref().map(|o| o.pixels) else { return false };
        // Its first number paints the rows yellow, to look at them.
        if self.fog_as_ever || f.target != PassTarget::Offscreen || d.texture_info[0] >= 1.0 || d.rects.is_empty() || !self.ensure_fog(pixels) {
            return false;
        }
        let key = |program| PipeKey { blend: None, equation: gl::FUNC_ADD, color_mask: 15, stencil: None, program, depth: None, target: TargetKind::Offscreen };
        let noise = d.noise.as_ref().and_then(|t| t.id);
        let at = f.batches.len();
        f.passes.push(PassDesc { target: PassTarget::Fog, clear: true, mips: Vec::new(), scene: None, wipe: Wipe::default(), batches: at..at });
        let mover = f.mover.take();
        f.target = PassTarget::Fog;
        let globals: Vec<u32> = (0..d.rects.len()).map(|i| self.fog_globals(f, d, i, 0.0)).collect();
        let corner = |x: f32, y: f32, depth: f32| Vertex { pos: [x, y], uv: [0.0; 2], color: u32::MAX, uv1: [0.0; 2], uv2: [0.0; 2], depth: [depth, 0.0] };
        let whole = [corner(-1.0, -1.0, 0.0), corner(1.0, -1.0, 0.0), corner(1.0, 1.0, 0.0), corner(-1.0, 1.0, 0.0)];
        f.push_split(key(Program::FogBase), noise, Tex2::None, &self.state, globals[0], whole, true);
        for (r, &g) in d.rects.iter().zip(&globals) {
            let [sx, sy, ex, ey] = r.pos;
            let v = [corner(sx, sy, r.depth[0]), corner(ex, sy, r.depth[1]), corner(ex, ey, r.depth[2]), corner(sx, ey, r.depth[3])];
            f.push_split(key(Program::FogRow), noise, Tex2::None, &self.state, g, v, true);
        }
        f.push_split(key(Program::FogOver), None, Tex2::None, &self.state, globals[0], whole, true);
        f.target = PassTarget::Offscreen;
        f.mover = mover;
        true
    }

    /// The uniforms of rectangle `i` of `d`.
    pub(super) fn fog_globals(&self, f: &mut FrameBuilder, d: &FogDraw, i: usize, flip: f32) -> u32 {
        let u = d.uniforms(i);
        let c = u.color_info;
        let mut g = Globals::zeroed();
        g.mvp = f.mvp_for_target();
        g.alpha_func = 8;
        g.clip_z = 0.5;
        g.extra = flip;
        g.screen_ext[0] = f.window(self.height);
        g.screen = [u.screen_info, u.rectangle_info];
        g.surface = [u.world_offset, u.param_info, u.camera_info, [c[0], c[1], c[2], u.texture_info[2]], [u.scaling_info[0], u.scaling_info[1], u.texture_info[0], u.texture_info[3]]];
        f.push_globals(g)
    }

    /// Draws what [`Self::record_fog`] left. Without all its pipelines yet
    /// the image has no fog.
    pub(super) fn fog_pass(&self, enc: &mut wgpu::CommandEncoder, batches: &[Batch], frame: (&wgpu::BindGroup, &wgpu::Buffer, &wgpu::Buffer), px: Pixels) {
        let (Some(o), Some(t), Some(white)) = (self.offscreen.as_ref(), self.fog.as_ref(), self.white.as_ref()) else { return };
        let Some(under) = &o.depth_bind else { return };
        if batches.iter().any(|b| !self.pipelines.contains_key(&b.key)) {
            return;
        }
        let small = Pixels { scale: px.scale.map(|v| v * 0.5), jitter: px.jitter.map(|v| v * 0.5), shift: px.shift.map(|v| v * 0.5), size: t.size, ..px };
        let run = |enc: &mut wgpu::CommandEncoder, program: Program| {
            let to = |view, load| Some(wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load, store: wgpu::StoreOp::Store } });
            let clear = |r| wgpu::LoadOp::Clear(wgpu::Color { r, g: 0.0, b: 0.0, a: 0.0 });
            let (colors, depth_ops) = match program {
                Program::FogBase => (vec![to(&t.base, clear(0.0)), to(&t.sum, clear(1.0))], Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store })),
                Program::FogRow => (vec![to(&t.sum, wgpu::LoadOp::Load)], None),
                _ => (vec![to(&o.color, wgpu::LoadOp::Load)], None),
            };
            let depth = (program != Program::FogOver).then(|| wgpu::RenderPassDepthStencilAttachment { view: &t.depth, depth_ops, stencil_ops: None });
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor { label: Some("fog"), color_attachments: &colors, depth_stencil_attachment: depth, timestamp_writes: None, occlusion_query_set: None, multiview_mask: None });
            pass.set_vertex_buffer(0, frame.1.slice(..));
            pass.set_index_buffer(frame.2.slice(..), wgpu::IndexFormat::Uint32);
            let mut set = false;
            for b in batches.iter().filter(|b| b.key.program == program) {
                if !set {
                    let over = program == Program::FogOver;
                    let px = if over { px } else { small };
                    set_viewport(&mut pass, b, o.width, o.height, px, true);
                    if let (true, Some(s)) = (over, b.scissor) {
                        set_scissor(&mut pass, clip_scissor(s, o.width, o.height), px);
                    }
                    pass.set_pipeline(&self.pipelines[&b.key]);
                    let noise = b.texture.and_then(|id| self.textures.get(&id)).unwrap_or(white);
                    pass.set_bind_group(1, if over { &t.base_bind } else { noise }, &[]);
                    pass.set_bind_group(2, if program == Program::FogRow { &t.base_bind } else { under }, &[]);
                    if over {
                        pass.set_bind_group(3, &t.sum_bind, &[]);
                    }
                    set = true;
                }
                pass.set_bind_group(0, frame.0, &[b.globals * GLOBALS_STRIDE as u32]);
                pass.draw_indexed(b.indices.clone(), 0, 0..1);
            }
        };
        for program in [Program::FogBase, Program::FogRow, Program::FogOver] {
            run(enc, program);
        }
    }
}
