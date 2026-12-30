//! The vehicle model pass (`Model.DrawVehicle` with the vehicle shaders):
//! one pipeline per shader variant, mesh layout and target, a uniform
//! block per draw and a bind group of the ten textures the shaders sample.

use rustc_hash::FxHashMap;

use bytemuck::{Pod, Zeroable};
use pz_render::model::{MeshKind, VehicleDraw, VehicleShader, MAX_BONES};

use crate::state::{self, TargetKind};

/// The `Vehicle` uniform block of vehicle.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct VehicleUniforms {
    pub mvp: [[f32; 4]; 4],
    pub transform: [[f32; 4]; 4],
    pub light_dir: [[f32; 4]; 5],
    pub light_col: [[f32; 4]; 5],
    pub ambient: [f32; 4],
    pub tint: [f32; 4],
    pub params: [f32; 4],
    pub paint: [f32; 4],
    pub reflection: [f32; 4],
    pub zones: [[u32; 4]; 32],
}

/// The bones of a part that bends.
pub type Palette = [[[f32; 4]; 4]; MAX_BONES];
pub const PALETTE_SIZE: u64 = std::mem::size_of::<Palette>() as u64;
/// Bound at 256-byte aligned offsets, too.
pub const PALETTE_STRIDE: u64 = PALETTE_SIZE.div_ceil(256) * 256;

/// The mask's zones in quarters of each colour, in the order of the enable
/// matrices: `texen1` by columns, then `texen2`. Those of `vehicle.frag`
/// differ in [`OLD_ZONES`].
const ZONES: [[u32; 3]; 27] = [
    [4, 0, 0],
    [0, 4, 0],
    [0, 4, 4],
    [4, 4, 0],
    [4, 0, 4],
    [0, 0, 4],
    [0, 2, 2],
    [2, 2, 0],
    [2, 0, 2],
    [0, 0, 2],
    [2, 0, 0],
    [0, 2, 0],
    [0, 3, 3],
    [3, 3, 0],
    [3, 0, 3],
    [0, 0, 3],
    [0, 0, 0],
    [1, 0, 0],
    [3, 0, 0],
    [0, 3, 0],
    [0, 1, 0],
    [2, 1, 0],
    [2, 3, 0],
    [3, 3, 3],
    [1, 1, 1],
    [4, 0, 2],
    [0, 4, 2],
];
/// Zones 12 to 15 of `vehicle.frag`.
const OLD_ZONES: [[u32; 3]; 4] = [[3, 0, 3], [0, 0, 3], [0, 3, 3], [3, 3, 0]];

/// What there is in each zone, by its colour, and what the whole draw has
/// any of.
fn zones(shader: VehicleShader, u: &pz_render::model::VehicleUniforms) -> ([[u32; 4]; 32], u32) {
    let mut table = [[0; 4]; 32];
    let mut uses = 0;
    for (i, usual) in ZONES.iter().enumerate() {
        let [r, g, b] = match i {
            12..=15 if shader == VehicleShader::Vehicle => OLD_ZONES[i - 12],
            _ => *usual,
        };
        // GLSL's [c][r] is `array[r * 4 + c]` (uploaded transposed).
        let of = |pair: &[[f32; 16]; 2]| pair[i / 16][i % 4 * 4 + i % 16 / 4];
        let half = |pair: &[[f32; 16]; 2], bit: u32| if of(pair) >= 0.5 { bit } else { 0 };
        let blood = (of(&u.matrix_blood1_enables).clamp(0.0, 1.0) * 65535.0).round() as u32;
        let mut has = half(&u.texture_lights_enables, 1)
            | half(&u.texture_damage1_enables, 2)
            | half(&u.texture_damage2_enables, 4)
            | half(&u.texture_uninstall, 8)
            | half(&u.matrix_blood2_enables, 16);
        uses |= has & 7;
        if has & 16 != 0 && blood > 0 {
            uses |= 16;
        }
        has |= match i {
            6..=11 => 32,
            0 | 17 | 18 => 64,
            1 | 19..=22 => 128,
            16 => 256,
            _ => 0,
        };
        let at = (r + 5 * g + 25 * b) as usize;
        table[at / 4][at % 4] = has | blood << 16;
    }
    if u.texture_rust_a != 0.0 {
        uses |= 512;
    }
    (table, uses)
}

/// Uniform blocks are bound at 256-byte aligned offsets.
pub const VEHICLE_STRIDE: u64 = (std::mem::size_of::<VehicleUniforms>() as u64).div_ceil(256) * 256;

impl VehicleUniforms {
    pub fn new(d: &VehicleDraw, flip_y: bool) -> Self {
        let b = &d.base;
        let mut u = VehicleUniforms::zeroed();
        u.mvp = b.mvp;
        u.transform = b.transform;
        for i in 0..5 {
            let l = b.lights[i];
            let [x, y, z] = crate::model::unit(l.direction);
            u.light_dir[i] = [x, y, z, 0.0];
            u.light_col[i] = [l.colour[0], l.colour[1], l.colour[2], 0.0];
        }
        u.ambient = [b.ambient[0], b.ambient[1], b.ambient[2], 0.0];
        u.tint = [b.tint[0], b.tint[1], b.tint[2], 0.0];
        let vu = &d.uniforms;
        let uses;
        (u.zones, uses) = zones(d.shader, vu);
        u.params = [
            b.target_depth,
            vu.texture_rust_a,
            if flip_y { -1.0 } else { 1.0 },
            f32::from_bits(uses),
        ];
        u.paint = vu.paint_color;
        u.reflection = [vu.reflection[0], vu.reflection[1], vu.reflection[2], 0.0];
        u
    }
}

/// Everything baked into a vehicle pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VehicleKey {
    pub kind: MeshKind,
    pub shader: VehicleShader,
    pub reflect: bool,
    /// `invertX`: back faces culled instead of front faces.
    pub invert_x: bool,
    pub target: TargetKind,
    /// Marks its pixels ([`state::mark`]).
    pub mark: bool,
}

/// Vehicle shader modules, layouts and pipelines.
pub struct VehiclePipelines {
    pub modules: Modules,
    pub uniform_layout: wgpu::BindGroupLayout,
    pub texture_layout: wgpu::BindGroupLayout,
    pub layout: wgpu::PipelineLayout,
    pub pipelines: FxHashMap<VehicleKey, wgpu::RenderPipeline>,
    /// Texture bind groups by the texture ids they sample (`u32::MAX` =
    /// none).
    pub bind_groups: FxHashMap<[u32; 10], wgpu::BindGroup>,
    /// Meshes in the vehicle layouts, by mesh id.
    pub meshes: FxHashMap<u64, crate::model::GpuMesh>,
}

fn shader_index(s: VehicleShader) -> u32 {
    match s {
        VehicleShader::Vehicle => 0,
        VehicleShader::MultiUv => 1,
        VehicleShader::NoRandomMultiUv => 2,
        VehicleShader::Wheel => 3,
        VehicleShader::Workshop => 4,
        VehicleShader::WorkshopWheel => 5,
    }
}

impl VehiclePipelines {
    pub fn new(device: &wgpu::Device) -> Self {
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vehicle"),
            entries: &[(0, wgpu::ShaderStages::VERTEX_FRAGMENT, std::mem::size_of::<VehicleUniforms>() as u64), (1, wgpu::ShaderStages::VERTEX, PALETTE_SIZE)].map(
                |(binding, visibility, size)| wgpu::BindGroupLayoutEntry {
                    binding,
                    visibility,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: true, min_binding_size: wgpu::BufferSize::new(size) },
                    count: None,
                },
            ),
        });
        let mut entries = Vec::new();
        for i in 0..10 {
            entries.push(wgpu::BindGroupLayoutEntry {
                binding: i,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            });
        }
        for i in 10..20 {
            entries.push(wgpu::BindGroupLayoutEntry {
                binding: i,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            });
        }
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vehicle textures"),
            entries: &entries,
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("vehicle"),
            bind_group_layouts: &[Some(&uniform_layout), Some(&texture_layout)],
            immediate_size: 0,
        });
        VehiclePipelines {
            modules: Default::default(),
            uniform_layout,
            texture_layout,
            layout,
            pipelines: Default::default(),
            bind_groups: Default::default(),
            meshes: Default::default(),
        }
    }

    /// Builds the pipeline of `key` if there is none; whether it did.
    pub fn ensure(&mut self, device: &wgpu::Device, main_format: wgpu::TextureFormat, key: VehicleKey, mip_bias: f32) -> bool {
        let new = !self.pipelines.contains_key(&key);
        if new {
            let p = build(device, &mut self.modules, &self.layout, main_format, key, mip_bias);
            self.pipelines.insert(key, p);
        }
        new
    }
}

/// The shaders built so far, by program and whether it reflects.
pub type Modules = FxHashMap<(VehicleShader, bool), wgpu::ShaderModule>;

/// The pipeline of `key`, and its shader if `modules` lacks it.
pub fn build(
    device: &wgpu::Device,
    modules: &mut Modules,
    layout: &wgpu::PipelineLayout,
    main_format: wgpu::TextureFormat,
    key: VehicleKey,
    mip_bias: f32,
) -> wgpu::RenderPipeline {
        let module = modules
            .entry((key.shader, key.reflect))
            .or_insert_with(|| {
                let src = format!(
                    "const SHADER: u32 = {}u;\nconst REFLECT: bool = {};\n{}",
                    shader_index(key.shader),
                    key.reflect,
                    include_str!("vehicle.wgsl")
                );
                crate::program(device, wgpu::ShaderModuleDescriptor {
                    label: Some("vehicle"),
                    source: wgpu::ShaderSource::Wgsl(src.into()),
                })
            });
        let alpha = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::SrcAlpha,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        let blend = wgpu::BlendState {
            color: alpha,
            alpha,
        };
        // glCullFace(invertX ? GL_BACK : GL_FRONT) with counter-clockwise
        // front faces; drawing into a texture flips y, which flips the
        // winding.
        let flipped = key.target != TargetKind::Main;
        let cull_front = !key.invert_x;
        let cull_mode = Some(if cull_front != flipped {
            wgpu::Face::Front
        } else {
            wgpu::Face::Back
        });
        let (vs, attrs, stride): (&str, &[wgpu::VertexAttribute], u64) = match key.kind {
            MeshKind::StaticUv2 | MeshKind::Static => (
                "vs_static",
                &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x2],
                40,
            ),
            MeshKind::SkinnedUv2 | MeshKind::Skinned => (
                "vs_skinned",
                &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4, 3 => Float32x4, 4 => Float32x2, 5 => Float32x2],
                72,
            ),
        };
        let (format, depth_format) = match key.target {
            TargetKind::Main => (main_format, state::DEPTH_STENCIL_FORMAT),
            TargetKind::Offscreen => (state::OFFSCREEN_COLOR_FORMAT, state::DEPTH_STENCIL_FORMAT),
            TargetKind::Chunk => (state::CHUNK_COLOR_FORMAT, state::CHUNK_DEPTH_FORMAT),
        };
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("vehicle"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some(vs),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: stride,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: attrs,
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_format,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: state::mark(key.mark),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some("fs_vehicle"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &state::mip_bias_constant(key.target, mip_bias),
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
}

/// The mesh layout a vehicle mesh is uploaded with: the 1-UV layouts
/// are widened with a zero second UV set.
pub fn vehicle_vertices(kind: MeshKind, vertices: &[f32]) -> Vec<f32> {
    match kind {
        MeshKind::StaticUv2 | MeshKind::SkinnedUv2 => vertices.to_vec(),
        MeshKind::Static | MeshKind::Skinned => {
            let s = kind.stride();
            let mut v = Vec::with_capacity(vertices.len() / s * (s + 2));
            for c in vertices.chunks_exact(s) {
                v.extend_from_slice(c);
                v.extend_from_slice(&[0.0, 0.0]);
            }
            v
        }
    }
}

/// Uploads a mesh in its vehicle layout.
pub fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mesh: &pz_render::model::MeshData,
) -> crate::model::GpuMesh {
    let vertices = vehicle_vertices(mesh.kind, &mesh.vertices);
    let kind = match mesh.kind {
        MeshKind::Static | MeshKind::StaticUv2 => MeshKind::StaticUv2,
        MeshKind::Skinned | MeshKind::SkinnedUv2 => MeshKind::SkinnedUv2,
    };
    let m = pz_render::model::MeshData {
        id: mesh.id,
        kind,
        vertices,
        indices: mesh.indices.clone(),
    };
    crate::model::upload(device, queue, &m)
}

/// The pipeline layout of a mesh kind (the 1-UV kinds are widened).
pub fn layout_kind(kind: MeshKind) -> MeshKind {
    match kind {
        MeshKind::Static | MeshKind::StaticUv2 => MeshKind::StaticUv2,
        MeshKind::Skinned | MeshKind::SkinnedUv2 => MeshKind::SkinnedUv2,
    }
}
