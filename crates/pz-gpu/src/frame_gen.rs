//! Frame generation for the isometric world: images between two rendered
//! ones, so the screen shows two to four for each the game simulates. It
//! runs on any GPU.
//!
//! Nothing is guessed and no picture is bent: what the frame draws is drawn
//! again as it stood in between. The world is a flat scene seen by a camera
//! that only slides and zooms, and the engine knows where that camera was in
//! each frame and where everything that moves by itself (characters,
//! zombies, vehicles) stood. Between two frames each of them is part of the
//! way, which is a viewport moved aside: the textures are as sharp as in any
//! frame, nothing leaves a trail and nothing behind has to be made up. Only
//! the strip at the border that this frame no longer sees comes from the
//! image before. The UI is not part of it: it is drawn on every image as it
//! is (see `Gpu::draw`).

use bytemuck::{Pod, Zeroable};
use rustc_hash::FxHashMap;

use crate::temporal::Mover;

/// The world camera of a rendered image: a world pixel `w` shows at
/// `(w - offset) / zoom` on the screen (`IsoCamera.getOffX/getOffY` and the
/// zoom).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldView {
    pub offset: [f32; 2],
    pub zoom: f32,
}

/// The most images shown per rendered one.
pub const MAX_MULTIPLIER: u32 = 4;

/// What moves further than this in one frame, in screen pixels, did not
/// walk there.
const JUMP: f64 = 200.0;

/// The camera's motion between two views: `cur = scale * prev + shift` in
/// screen pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraMotion {
    scale: f32,
    shift: [f32; 2],
}

impl CameraMotion {
    pub fn between(prev: WorldView, cur: WorldView) -> Self {
        let shift = std::array::from_fn(|i| (prev.offset[i] - cur.offset[i]) / cur.zoom);
        CameraMotion { scale: prev.zoom / cur.zoom, shift }
    }

    /// Whether the two images still show the same place: the view moved
    /// less than a quarter of the screen and zoomed by less than a fifth.
    /// Otherwise (a teleport, a new game) nothing in between exists.
    pub fn continuous(self, width: u32, height: u32) -> bool {
        // The middle of the screen, so a zoom about it counts as no motion.
        let mid = [width as f32 / 2.0, height as f32 / 2.0];
        let moved: [f32; 2] = std::array::from_fn(|i| (self.scale * mid[i] + self.shift[i] - mid[i]).abs());
        self.scale.is_finite()
            && (0.8..=1.25).contains(&self.scale)
            && moved[0] < width as f32 / 4.0
            && moved[1] < height as f32 / 4.0
    }
}

/// Where a mover stands in the world, in world pixels.
pub(crate) fn place(at: [f32; 2], view: WorldView) -> [f64; 2] {
    std::array::from_fn(|i| f64::from(at[i]) * f64::from(view.zoom) + f64::from(view.offset[i]))
}

/// A frame: its camera and where in the world what moves stood.
struct Seen {
    view: WorldView,
    places: FxHashMap<u64, [f64; 2]>,
}

/// How the world went from the last frame to this one.
pub struct Motion {
    last: WorldView,
    view: WorldView,
    /// For each of the frame's movers, how far it was from where it is now
    /// in the last one, in pixels of this one's screen.
    own: Vec<[f32; 2]>,
}

/// The world some way from the last frame to this one, and how what this
/// one draws has to be moved to show it.
#[derive(Clone, Debug)]
pub struct Moment {
    pub view: WorldView,
    /// What this frame draws at `p` belongs at `grow * p + shift`.
    pub grow: f32,
    pub shift: [f32; 2],
    /// And how much further each mover, before that.
    own: Vec<[f32; 2]>,
}

impl Motion {
    /// The world `t` of the way. `whole`: the camera moves by whole pixels
    /// of an image with this many for each one of the screen, so that every
    /// pixel of the floor is one of the frame's.
    pub fn at(&self, t: f32, whole: Option<[f32; 2]>) -> Moment {
        let (last, cur) = (self.last, self.view);
        let zoom = if last.zoom == cur.zoom { cur.zoom } else { last.zoom + (cur.zoom - last.zoom) * t };
        let grow = cur.zoom / zoom;
        let shift = std::array::from_fn(|i| {
            let behind = (cur.offset[i] - last.offset[i]) * (1.0 - t) / zoom;
            match whole {
                Some(pixels) if grow == 1.0 => (behind * pixels[i]).round() / pixels[i],
                _ => behind,
            }
        });
        let offset = std::array::from_fn(|i| cur.offset[i] - shift[i] * zoom);
        Moment { view: WorldView { offset, zoom }, grow, shift, own: self.own.iter().map(|o| o.map(|d| d * (1.0 - t))).collect() }
    }
}

impl Moment {
    /// [`Moment::shift`] for what the frame's `mover`th mover is made of.
    pub fn shift_of(&self, mover: Option<u32>) -> [f32; 2] {
        let own = mover.and_then(|n| self.own.get(n as usize)).copied().unwrap_or_default();
        std::array::from_fn(|i| self.shift[i] + self.grow * own[i])
    }

    /// The frame's movers where they stand in it.
    pub fn movers(&self, movers: &[Mover]) -> Vec<Mover> {
        let stand = |(n, m): (usize, &Mover)| {
            let shift = self.shift_of(Some(n as u32));
            Mover { at: m.at.map(|at| std::array::from_fn(|i| self.grow * at[i] + shift[i])), ..*m }
        };
        movers.iter().enumerate().map(stand).collect()
    }
}

/// `frame_gen.wgsl`'s uniform block.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, PartialEq)]
struct Params {
    size: [f32; 2],
    grow: f32,
    pad: f32,
    shift: [f32; 2],
    pad2: [f32; 2],
}

pub struct FrameGen {
    format: wgpu::TextureFormat,
    border: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    /// One per generated image, so a frame's passes share a submission.
    params: Vec<wgpu::Buffer>,
    /// The world of the last frame and of this one; `cur` tells which.
    images: Option<[wgpu::Texture; 2]>,
    cur: usize,
    last: Option<Seen>,
}

impl FrameGen {
    /// `format` is the world images' and the outputs'.
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("frame gen"), source: wgpu::ShaderSource::Wgsl(include_str!("frame_gen.wgsl").into()) });
        let border = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("frame gen"),
            layout: None,
            vertex: wgpu::VertexState { module: &module, entry_point: None, compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: None,
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        FrameGen { format, border, sampler, params: Vec::new(), images: None, cur: 0, last: None }
    }

    /// The texture to draw this frame's world into.
    pub fn next_image(&mut self, device: &wgpu::Device, width: u32, height: u32) -> &wgpu::Texture {
        let fits = |i: &[wgpu::Texture; 2]| (i[0].width(), i[0].height()) == (width, height);
        if !self.images.as_ref().is_some_and(fits) {
            let texture = || {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("frame gen"),
                    size: wgpu::Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
            };
            self.images = Some([texture(), texture()]);
        }
        self.cur ^= 1;
        &self.images.as_ref().expect("images")[self.cur]
    }

    /// Notes what this frame sees, of `size`, and returns how the world came
    /// to it from the last one; `None` when it is not where that one was.
    pub fn follow(&mut self, view: WorldView, movers: &[Mover], size: [u32; 2]) -> Option<Motion> {
        let places: FxHashMap<u64, [f64; 2]> = movers.iter().filter_map(|m| Some((m.id, place(m.at?, view)))).collect();
        let last = self.last.replace(Seen { view, places })?;
        let same_size = self.images.as_ref().is_some_and(|i| [i[0].width(), i[0].height()] == size);
        if !same_size || !CameraMotion::between(last.view, view).continuous(size[0], size[1]) {
            return None;
        }
        let places = &self.last.as_ref().expect("noted").places;
        let own = |m: &Mover| {
            let (now, then) = (places.get(&m.id)?, last.places.get(&m.id)?);
            let own: [f64; 2] = std::array::from_fn(|i| (then[i] - now[i]) / f64::from(view.zoom));
            // What jumps to another place does not come from the last one.
            own.iter().all(|d| d.abs() <= JUMP).then(|| own.map(|d| d as f32))
        };
        Some(Motion { last: last.view, view, own: movers.iter().map(|m| own(m).unwrap_or_default()).collect() })
    }

    /// Draws into `target`, which shows `moment`, what this frame does not
    /// see and the last one did. It is the `i`th of the images in between,
    /// and [`FrameGen::next_image`] has not been asked for this one's yet.
    pub fn border(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, motion: &Motion, moment: &Moment, i: usize) {
        let Some(images) = &self.images else { return };
        let last = &images[self.cur];
        let size = [last.width(), last.height()];
        let strips = strips(moment, size);
        if strips.is_empty() {
            return;
        }
        while self.params.len() <= i {
            self.params.push(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("frame gen"),
                size: std::mem::size_of::<Params>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let (now, then) = (moment.view, motion.last);
        let params = Params {
            size: size.map(|s| s as f32),
            grow: now.zoom / then.zoom,
            pad: 0.0,
            shift: std::array::from_fn(|i| (now.offset[i] - then.offset[i]) / then.zoom),
            pad2: [0.0; 2],
        };
        queue.write_buffer(&self.params[i], 0, bytemuck::bytes_of(&params));
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame gen"),
            layout: &self.border.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.params[i].as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&last.create_view(&Default::default())) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("frame gen"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: target, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
            ..Default::default()
        });
        pass.set_pipeline(&self.border);
        pass.set_bind_group(0, &bind, &[]);
        for [x, y, w, h] in strips {
            pass.set_scissor_rect(x, y, w, h);
            pass.draw(0..3, 0..1);
        }
    }

    /// The next image has nothing before it: this one was not a world, or
    /// was not drawn through here.
    pub fn forget(&mut self) {
        self.last = None;
    }
}

/// The parts of a screen of `size` that show at `moment` what the frame it is
/// drawn from does not see.
fn strips(moment: &Moment, [w, h]: [u32; 2]) -> Vec<[u32; 4]> {
    // The pixels the frame's view covers whole.
    let span = |side: u32, shift: f32| {
        let (start, end) = (shift, moment.grow * side as f32 + shift);
        let start = (start - 1.0e-3).ceil().clamp(0.0, side as f32) as u32;
        let end = (end + 1.0e-3).floor().clamp(0.0, side as f32) as u32;
        // The filter of the screen pass reads two pixels further.
        let start = if start > 0 { (start + 2).min(side) } else { 0 };
        (start, if end < side { end.saturating_sub(2) } else { side }.max(start))
    };
    let ((x0, x1), (y0, y1)) = (span(w, moment.shift[0]), span(h, moment.shift[1]));
    [[0, 0, w, y0], [0, y1, w, h - y1], [0, y0, x0, y1 - y0], [x1, y0, w - x1, y1 - y0]].into_iter().filter(|s| s[2] > 0 && s[3] > 0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_floor_moves_by_whole_pixels_and_what_walks_on_it_with_it() {
        let view = |x: f32, y: f32| WorldView { offset: [x, y], zoom: 1.0 };
        let motion = Motion { last: view(100.0, 50.0), view: view(105.0, 50.0), own: vec![[-5.0, 0.0], [0.0, 3.0]] };
        let half = motion.at(0.5, Some([1.0; 2]));
        // Two pixels and a half behind, which is three.
        assert_eq!(half.shift, [3.0, 0.0]);
        assert_eq!(half.view.offset, [102.0, 50.0]);
        // The player, whom the camera follows, does not leave the middle by
        // more than what the floor was rounded by.
        assert_eq!(half.shift_of(Some(0)), [0.5, 0.0]);
        assert_eq!(half.shift_of(Some(1)), [3.0, 1.5]);
        assert_eq!(half.shift_of(None), half.shift);
        // An image that is enlarged takes any place.
        assert_eq!(motion.at(0.5, None).shift, [2.5, 0.0]);
        assert_eq!(motion.at(1.0, None).shift, [0.0; 2]);
    }

    #[test]
    fn the_border_is_what_the_frame_does_not_see() {
        let moment = |grow, shift| Moment { view: WorldView { offset: [0.0; 2], zoom: 1.0 }, grow, shift, own: Vec::new() };
        assert!(strips(&moment(1.0, [0.0; 2]), [100, 50]).is_empty());
        assert_eq!(strips(&moment(1.0, [3.0, -2.0]), [100, 50]), [[0, 46, 100, 4], [0, 0, 5, 46]]);
        // Zooming in, the last one saw more all around.
        assert_eq!(strips(&moment(0.9, [5.0, 2.5]), [100, 50]).len(), 4);
        assert!(strips(&moment(1.1, [-5.0, -2.5]), [100, 50]).is_empty());
    }

    #[test]
    fn a_zoom_keeps_what_is_in_the_middle_there() {
        let at = |v: WorldView, w: [f32; 2]| -> [f32; 2] { std::array::from_fn(|i| (w[i] - v.offset[i]) / v.zoom) };
        let (last, view) = (WorldView { offset: [0.0, 0.0], zoom: 1.0 }, WorldView { offset: [-40.0, -20.0], zoom: 1.1 });
        let motion = Motion { last, view, own: Vec::new() };
        let m = motion.at(0.5, Some([1.0; 2]));
        for w in [[0.0, 0.0], [400.0, 200.0], [123.0, -45.0]] {
            let (drawn, belongs) = (at(view, w), at(m.view, w));
            for i in 0..2 {
                assert!((m.grow * drawn[i] + m.shift[i] - belongs[i]).abs() < 1.0e-2);
            }
        }
    }
}
