// The border of a generated image: what the frame it is drawn from no longer
// sees, from the image before (`frame_gen.rs`).

struct Params {
    size: vec2<f32>,
    // A pixel `p` of this image is `grow * p + shift` of the one before.
    grow: f32,
    pad: f32,
    shift: vec2<f32>,
    pad2: vec2<f32>,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var last: texture_2d<f32>;
@group(0) @binding(2) var linear: sampler;

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_border(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return textureSampleLevel(last, linear, (at.xy * params.grow + params.shift) / params.size, 0.0);
}
