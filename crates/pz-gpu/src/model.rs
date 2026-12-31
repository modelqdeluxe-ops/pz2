//! The 3D model pass: `basicEffect` pipelines, uploaded meshes and the
//! per-draw uniform block.

use rustc_hash::FxHashMap;
use std::rc::Rc;

use bytemuck::{Pod, Zeroable};
use pz_render::model::{MeshData, MeshKind, ModelDraw, ModelPass, ModelPlace, MAX_BONES};

use crate::crowd::{Arena, Span};
use crate::state::{self, TargetKind};

/// The `Model` uniform block of model.wgsl, what each draw has of its own,
/// padded to the 256-byte alignment uniform blocks are bound at.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct ModelUniforms {
    pub transform: [[f32; 4]; 4],
    /// Tint, `HueChange`.
    pub tint: [f32; 4],
    /// `UVScale`.
    pub uv_scale: [f32; 4],
    /// For the draws that find everything by number ([`crate::crowd`]):
    /// texture, sampler, palette, place.
    pub ids: [u32; 4],
    pad: [[f32; 4]; 9],
}

/// The `Place` uniform block, what the draws of a character share.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct PlaceUniforms {
    mvp: [[f32; 4]; 4],
    light_dir: [[f32; 4]; 5],
    light_col: [[f32; 4]; 5],
    /// The ambient light and the target's y flip.
    ambient: [f32; 4],
    params: [f32; 4],
}

/// The `Palette` uniform block. It has a block of its own because the body
/// and every piece of clothing of a character move with the same bones:
/// most of what a character needs on the GPU is this, once.
pub type Palette = [[[f32; 4]; 4]; MAX_BONES];

pub const MODEL_STRIDE: u64 = std::mem::size_of::<ModelUniforms>() as u64;
pub const PALETTE_STRIDE: u64 = std::mem::size_of::<Palette>() as u64;
pub const PLACE_STRIDE: u64 = std::mem::size_of::<PlaceUniforms>() as u64;
const _: () = assert!(MODEL_STRIDE % 256 == 0 && PALETTE_STRIDE % 256 == 0 && PLACE_STRIDE % 256 == 0);

/// Of length 1; 0 as it is.
pub(crate) fn unit(v: [f32; 3]) -> [f32; 3] {
    let long = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if long > 0.0 {
        v.map(|x| x / long)
    } else {
        v
    }
}

impl PlaceUniforms {
    fn new(p: &ModelPlace, flip_y: bool) -> Self {
        let light = |v: [f32; 3]| [v[0], v[1], v[2], 0.0];
        PlaceUniforms {
            mvp: p.mvp,
            light_dir: p.lights.map(|l| light(unit(l.direction))),
            light_col: p.lights.map(|l| light(l.colour)),
            ambient: [p.ambient[0], p.ambient[1], p.ambient[2], if flip_y { -1.0 } else { 1.0 }],
            params: [p.target_depth, p.final_scale, 0.0, p.alpha],
        }
    }
}

/// The frame's model blocks, places and palettes.
#[derive(Default)]
pub struct ModelBlocks {
    pub uniforms: Vec<ModelUniforms>,
    pub places: Vec<PlaceUniforms>,
    /// A [`Palette`] after another.
    pub palettes: Vec<[[f32; 4]; 4]>,
}

/// What the draw before had, which the next one may share: a character's
/// come one after another.
#[derive(Default)]
pub struct Before {
    /// The palette of the last skinned draw and where it is.
    palette: Option<(Rc<Vec<[[f32; 4]; 4]>>, u32)>,
    /// The same of the place, and whether it was flipped.
    place: Option<(Rc<ModelPlace>, bool, u32)>,
}

/// Where a draw's blocks are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelBlock {
    pub uniform: u32,
    pub palette: u32,
    pub place: u32,
}

impl ModelBlock {
    /// The dynamic offset of the `Model` binding.
    pub fn own(self) -> [u32; 1] {
        [self.uniform * MODEL_STRIDE as u32]
    }

    /// Those of the `Palette` and `Place` ones, the same for all the draws of
    /// a character.
    pub fn shared(self) -> [u32; 2] {
        [self.palette * PALETTE_STRIDE as u32, self.place * PLACE_STRIDE as u32]
    }
}

impl ModelBlocks {
    /// Forgets the frame's blocks, not their memory.
    pub fn clear(&mut self) {
        self.uniforms.clear();
        self.places.clear();
        self.palettes.clear();
    }

    /// Nothing can be bound to an empty buffer.
    pub fn fill(&mut self) {
        if self.uniforms.is_empty() {
            self.uniforms.push(ModelUniforms::zeroed());
        }
        if self.places.is_empty() {
            self.places.push(PlaceUniforms::zeroed());
        }
        if self.palettes.is_empty() {
            self.palettes.resize(MAX_BONES, [[0.0; 4]; 4]);
        }
    }

    pub fn push(&mut self, before: &mut Before, d: &ModelDraw, flip_y: bool) -> ModelBlock {
        let palette = match (&before.palette, d.mesh.kind) {
            // Nothing reads it.
            (_, MeshKind::Static | MeshKind::StaticUv2) => 0,
            (Some((p, at)), _) if Rc::ptr_eq(p, &d.palette) => *at,
            _ => {
                let at = self.palettes.len();
                self.palettes.extend_from_slice(&d.palette[..d.palette.len().min(MAX_BONES)]);
                self.palettes.resize(at + MAX_BONES, [[0.0; 4]; 4]);
                let at = (at / MAX_BONES) as u32;
                before.palette = Some((d.palette.clone(), at));
                at
            }
        };
        let place = match &before.place {
            Some((p, flipped, at)) if Rc::ptr_eq(p, &d.place) && *flipped == flip_y => *at,
            _ => {
                let at = self.places.len() as u32;
                self.places.push(PlaceUniforms::new(&d.place, flip_y));
                before.place = Some((d.place.clone(), flip_y, at));
                at
            }
        };
        let uniform = self.uniforms.len() as u32;
        self.uniforms.push(ModelUniforms {
            transform: d.transform,
            tint: [d.tint[0], d.tint[1], d.tint[2], d.hue],
            uv_scale: [d.uv_scale[0], d.uv_scale[1], 0.0, 0.0],
            ids: [0, 0, palette, place],
            pad: [[0.0; 4]; 9],
        });
        ModelBlock { uniform, palette, place }
    }
}

/// Everything baked into a model pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ModelKey {
    pub kind: MeshKind,
    pub pass: ModelPass,
    pub target: TargetKind,
    /// Marks its pixels ([`state::mark`]).
    pub mark: bool,
}

/// An uploaded mesh, in buffers of its own.
pub struct GpuMesh {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    pub count: u32,
}

pub fn upload(device: &wgpu::Device, queue: &wgpu::Queue, mesh: &MeshData) -> GpuMesh {
    let buf = |data: &[u8], usage| {
        let size = (data.len() as u64).max(4).div_ceil(4) * 4;
        let b = device.create_buffer(&wgpu::BufferDescriptor { label: Some("mesh"), size, usage: usage | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let mut padded = data.to_vec();
        padded.resize(size as usize, 0);
        queue.write_buffer(&b, 0, &padded);
        b
    };
    GpuMesh {
        vertices: buf(bytemuck::cast_slice(&mesh.vertices), wgpu::BufferUsages::VERTEX),
        indices: buf(bytemuck::cast_slice(&mesh.indices), wgpu::BufferUsages::INDEX),
        count: mesh.indices.len() as u32,
    }
}

/// `model.wgsl` after `preamble`, where a draw's blocks are `model`, `bones`
/// and `place`.
pub fn shader(device: &wgpu::Device, label: &str, preamble: &str, model: &str, bones: &str, place: &str) -> wgpu::ShaderModule {
    let source = format!("{preamble}{}", include_str!("model.wgsl"))
        .replace("MODEL(draw)", model)
        .replace("MODEL(in.draw)", &model.replace("[draw]", "[in.draw]"))
        .replace("PLACE(draw)", place)
        .replace("PLACE(in.draw)", &place.replace("[draw]", "[in.draw]"))
        .replace("BONES(draw)", bones)
        .replace("TEXEL(", "texel(");
    crate::program(device, wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(source.into()) })
}

/// Every kind of mesh.
const KINDS: usize = 4;

/// Model pipelines by key, and the meshes: those of a kind one after another
/// in one buffer, so that between a draw and the next there is less to bind.
pub struct ModelPipelines {
    pub module: wgpu::ShaderModule,
    pub uniform_layout: wgpu::BindGroupLayout,
    /// Of what a character's draws share.
    pub shared_layout: wgpu::BindGroupLayout,
    pub layout: wgpu::PipelineLayout,
    pub pipelines: FxHashMap<ModelKey, wgpu::RenderPipeline>,
    /// Where each mesh is; `None` for one that does not fit.
    pub meshes: FxHashMap<u64, Option<Span>>,
    vertices: [Option<Arena>; KINDS],
    indices: Option<Arena>,
}

impl ModelPipelines {
    pub fn new(device: &wgpu::Device, texture_layout: &wgpu::BindGroupLayout) -> Self {
        let module = shader(device, "basicEffect", include_str!("model_one.wgsl"), "model_block", "bones_block", "place_block");
        let block = |(binding, visibility, size)| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: wgpu::BufferSize::new(size),
            },
            count: None,
        };
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("model"),
            entries: &[block((0, wgpu::ShaderStages::VERTEX_FRAGMENT, MODEL_STRIDE))],
        });
        let shared_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("character"),
            entries: &[(0, wgpu::ShaderStages::VERTEX, PALETTE_STRIDE), (1, wgpu::ShaderStages::VERTEX_FRAGMENT, PLACE_STRIDE)].map(block),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("model"),
            bind_group_layouts: &[Some(&uniform_layout), Some(texture_layout), Some(&shared_layout)],
            immediate_size: 0,
        });
        ModelPipelines { module, uniform_layout, shared_layout, layout, pipelines: Default::default(), meshes: Default::default(), vertices: Default::default(), indices: None }
    }

    /// Where `mesh` is, putting it in the buffers the first time.
    pub fn mesh(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, mesh: &MeshData) -> Option<Span> {
        if let Some(span) = self.meshes.get(&mesh.id) {
            return *span;
        }
        let arena = |usage, size| Arena::new(device, usage, size);
        let vertices = self.vertices[mesh.kind as usize].get_or_insert_with(|| arena(wgpu::BufferUsages::VERTEX, 4 << 20));
        let indices = self.indices.get_or_insert_with(|| arena(wgpu::BufferUsages::INDEX, 2 << 20));
        let span = (|| {
            let base = vertices.push(device, queue, bytemuck::cast_slice(&mesh.vertices))? / (mesh.kind.stride() as u64 * 4);
            let first = indices.push(device, queue, bytemuck::cast_slice(&mesh.indices))? / 4;
            Some(Span { first: first as u32, count: mesh.indices.len() as u32, base: i32::try_from(base).ok()? })
        })();
        self.meshes.insert(mesh.id, span);
        span
    }

    /// Forgets the meshes (`Gpu::clear_character_mesh_cache`).
    pub fn clear_meshes(&mut self) {
        self.meshes.clear();
        self.vertices.iter_mut().chain([&mut self.indices]).flatten().for_each(|a| a.used = 0);
    }

    /// Sets the buffers with the meshes of a kind.
    pub fn bind_meshes(&self, pass: &mut wgpu::RenderPass<'_>, kind: MeshKind) {
        if let (Some(vertices), Some(indices)) = (&self.vertices[kind as usize], &self.indices) {
            pass.set_vertex_buffer(0, vertices.buffer.slice(..));
            pass.set_index_buffer(indices.buffer.slice(..), wgpu::IndexFormat::Uint32);
        }
    }

    /// Builds the pipeline of `key` if there is none; whether it did.
    pub fn ensure(&mut self, device: &wgpu::Device, main_format: wgpu::TextureFormat, key: ModelKey, mip_bias: f32) -> bool {
        let new = !self.pipelines.contains_key(&key);
        if new {
            self.pipelines.insert(key, self.builder()(device, main_format, key, mip_bias));
        }
        new
    }

    /// Builds pipelines on its own, in any thread.
    pub fn builder(&self) -> impl Fn(&wgpu::Device, wgpu::TextureFormat, ModelKey, f32) -> wgpu::RenderPipeline + Send + 'static {
        let (module, layout) = (self.module.clone(), self.layout.clone());
        move |device, main_format, key, mip_bias| {
        let (vs, attrs, stride): (&str, &[wgpu::VertexAttribute], u64) = match key.kind {
            MeshKind::Static => ("vs_static", &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2], 32),
            MeshKind::Skinned => ("vs_skinned", &SKINNED_VERTEX, 64),
            // The vehicle layouts through basicEffect: the first UV set.
            MeshKind::StaticUv2 => ("vs_static", &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2], 40),
            MeshKind::SkinnedUv2 => ("vs_skinned", &SKINNED_VERTEX, 72),
        };
        pipeline(device, main_format, &module, &layout, vs, attrs, stride, (key.pass, key.target, key.mark), mip_bias)
        }
    }
}

/// A [`MeshKind::Skinned`] vertex.
pub const SKINNED_VERTEX: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4, 3 => Float32x4, 4 => Float32x2];

/// The pipeline of `pass` into `target`, marking its pixels or not.
#[allow(clippy::too_many_arguments)]
pub fn pipeline(
    device: &wgpu::Device,
    main_format: wgpu::TextureFormat,
    module: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    vs: &str,
    attrs: &[wgpu::VertexAttribute],
    stride: u64,
    (pass, target, mark): (ModelPass, TargetKind, bool),
    mip_bias: f32,
) -> wgpu::RenderPipeline {
    let (blend, depth_compare, cull) = match pass {
        ModelPass::Character { cull } => (
            wgpu::BlendState { color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add }, alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add } },
            wgpu::CompareFunction::Less,
            cull,
        ),
        ModelPass::AnimatedModel { .. } | ModelPass::AnimatedModelCullBack => (
            wgpu::BlendState { color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add }, alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add } },
            wgpu::CompareFunction::Less,
            !matches!(pass, ModelPass::AnimatedModel { cull: false }),
        ),
        ModelPass::Item { cull } => (
            wgpu::BlendState { color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add }, alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::OneMinusDstAlpha, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add } },
            wgpu::CompareFunction::LessEqual,
            cull,
        ),
    };
    // glCullFace(GL_FRONT) with counter-clockwise front faces; drawing
    // into a texture flips y, which flips the winding.
    let flipped = target != TargetKind::Main;
    let back = pass == ModelPass::AnimatedModelCullBack;
    let cull_mode = cull.then_some(if flipped != back { wgpu::Face::Back } else { wgpu::Face::Front });
    let (format, depth_format) = match target {
        TargetKind::Main => (main_format, state::DEPTH_STENCIL_FORMAT),
        TargetKind::Offscreen => (state::OFFSCREEN_COLOR_FORMAT, state::DEPTH_STENCIL_FORMAT),
        TargetKind::Chunk => (state::CHUNK_COLOR_FORMAT, state::CHUNK_DEPTH_FORMAT),
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("basicEffect"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(vs),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout { array_stride: stride, step_mode: wgpu::VertexStepMode::Vertex, attributes: attrs })],
        },
        primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, front_face: wgpu::FrontFace::Ccw, cull_mode, ..Default::default() },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: depth_format,
            depth_write_enabled: Some(true),
            depth_compare: Some(depth_compare),
            stencil: state::mark(mark),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs_model"),
            compilation_options: wgpu::PipelineCompilationOptions { constants: &state::mip_bias_constant(target, mip_bias), ..Default::default() },
            targets: &[Some(wgpu::ColorTargetState { format, blend: Some(blend), write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: None,
    })
}
