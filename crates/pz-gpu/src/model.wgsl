// Ports of `basicEffect.vert` (skinned), `basicEffect_static.vert` and
// `basicEffect.frag`: five directional lights plus ambient, optional hue
// shift, and the depth remap that puts the model's origin on its square's
// depth (`targetDepth`).
//
// `model.rs` puts one of two preambles before this: `model_one.wgsl` (the
// blocks and the texture of one draw are bound) or `model_all.wgsl` (all the
// frame's are, and a draw says which are its own).

// How much sharper a mip level than its size asks for (`state.rs`).
override MIP_BIAS: f32 = 0.0;

struct Model {
    transform: mat4x4<f32>,
    // Tint, HueChange.
    tint: vec4<f32>,
    // UVScale, unused.
    uv_scale: vec4<f32>,
    // For `model_all.wgsl`: texture, sampler, palette, place.
    ids: vec4<u32>,
    pad: array<vec4<f32>, 9>,
};

// What the draws of a character share.
struct Place {
    mvp: mat4x4<f32>,
    // Of length 1, or 0.
    light_dir: array<vec4<f32>, 5>,
    light_col: array<vec4<f32>, 5>,
    // Ambient, target y flip (-1 when drawing into a texture).
    ambient: vec4<f32>,
    // targetDepth, FinalScale, unused, Alpha.
    params: vec4<f32>,
};

// The bones, shared by the draws of a character.
struct Bones {
    palette: array<mat4x4<f32>, 60>,
};

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) draw: u32,
};

fn finish(draw: u32, local: vec4<f32>, normal: vec3<f32>, uv: vec2<f32>) -> VsOut {
    let m = &MODEL(draw);
    let at = &PLACE(draw);
    var p = local;
    p = vec4<f32>(p.xyz * at.params.y, p.w);
    var o = at.mvp * p;
    // HighResDepthMultiplier is 0 outside high-res chunk textures, so the
    // origin term drops out.
    var clip = (o.z / o.w + 1.0) / 2.0;
    clip = clip + at.params.x - 0.5;
    // Snow lies on the model it is a copy of.
    if (m.tint.w >= 100.0) {
        clip = clip - 0.00001;
    }
    var out: VsOut;
    // GL window depth `clip`; wgpu takes clip-space z in 0..w.
    out.pos = vec4<f32>(o.x, o.y * at.ambient.w, clip * o.w, o.w);
    out.normal = normal;
    out.uv = uv * m.uv_scale.xy;
    out.draw = draw;
    return out;
}

fn static_vertex(draw: u32, pos: vec3<f32>, normal: vec3<f32>, uv: vec2<f32>) -> VsOut {
    let m = &MODEL(draw);
    let n = (m.transform * vec4<f32>(normal, 0.0)).xyz;
    return finish(draw, m.transform * vec4<f32>(pos, 1.0), n, uv);
}

fn skinned_vertex(draw: u32, pos: vec3<f32>, normal: vec3<f32>, w: vec4<f32>, idx: vec4<f32>, uv: vec2<f32>) -> VsOut {
    let bones = &BONES(draw);
    var bone = mat4x4<f32>(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0));
    if (w.x > 0.0) { bone = bone + bones.palette[i32(idx.x)] * w.x; }
    if (w.y > 0.0) { bone = bone + bones.palette[i32(idx.y)] * w.y; }
    if (w.z > 0.0) { bone = bone + bones.palette[i32(idx.z)] * w.z; }
    if (w.w > 0.0) { bone = bone + bones.palette[i32(idx.w)] * w.w; }
    let n = (bone * vec4<f32>(normal, 0.0)).xyz;
    return finish(draw, bone * vec4<f32>(pos, 1.0), n, uv);
}

fn rgb2hsv(c: vec3<f32>) -> vec3<f32> {
    let k = vec4<f32>(0.0, -1.0 / 3.0, 2.0 / 3.0, -1.0);
    let p = mix(vec4<f32>(c.b, c.g, k.w, k.z), vec4<f32>(c.g, c.b, k.x, k.y), step(c.b, c.g));
    let q = mix(vec4<f32>(p.x, p.y, p.w, c.r), vec4<f32>(c.r, p.y, p.z, p.x), step(p.x, c.r));
    let d = q.x - min(q.w, q.y);
    let e = 1.0e-10;
    return vec3<f32>(abs(q.z + (q.w - q.y) / (6.0 * d + e)), d / (q.x + e), q.x);
}

fn hsv2rgb(c: vec3<f32>) -> vec3<f32> {
    let k = vec4<f32>(1.0, 2.0 / 3.0, 1.0 / 3.0, 3.0);
    let p = abs(fract(c.xxx + k.xyz) * 6.0 - k.www);
    return c.z * mix(k.xxx, clamp(p - k.xxx, vec3<f32>(0.0), vec3<f32>(1.0)), c.y);
}

fn hue_shift(col: vec3<f32>, amount: f32) -> vec3<f32> {
    var c = rgb2hsv(col);
    c.x = c.x + amount;
    // As many turns of 2 as it takes to be from -1 to 1.
    c.x = c.x - 2.0 * max(ceil((c.x - 1.0) * 0.5), 0.0);
    c.x = c.x + 2.0 * max(ceil((-1.0 - c.x) * 0.5), 0.0);
    return hsv2rgb(c);
}

// Specks from 0 to 1, soft between one and the next.
fn speck(at: vec2<i32>) -> f32 {
    var h = u32(at.x) * 0x9E3779B1u ^ (u32(at.y) * 0x85EBCA77u);
    h = (h ^ (h >> 15u)) * 0x2C1B3C6Du;
    h = h ^ (h >> 13u);
    return f32(h & 0xFFFFu) / 65535.0;
}

fn specks(p: vec2<f32>) -> f32 {
    let i = vec2<i32>(floor(p));
    let f = smoothstep(vec2<f32>(0.0), vec2<f32>(1.0), fract(p));
    let top = mix(speck(i), speck(i + vec2<i32>(1, 0)), f.x);
    let low = mix(speck(i + vec2<i32>(0, 1)), speck(i + vec2<i32>(1, 1)), f.x);
    return mix(top, low, f.y);
}

// How deep the snow is at a place of a model that has `much` of it (0 to 1),
// below 0 where there is none: most on what looks up, some stuck to the
// sides, none underneath.
fn snow_depth(uv: vec2<f32>, up: f32, much: f32) -> f32 {
    let lies = 1.0 - (1.0 - much) * (1.0 - much);
    let reach = lies * (0.12 + 0.88 * smoothstep(0.1, 0.8, up)) * smoothstep(-0.5, 0.0, up);
    let where_ = specks(uv * 21.0) * 0.6 + specks(uv * 55.0) * 0.4;
    return where_ - (1.0 - reach * 0.85);
}

fn snow_colour(depth: f32) -> vec3<f32> {
    return mix(vec3<f32>(0.70, 0.77, 0.86), vec3<f32>(0.92, 0.94, 0.96), smoothstep(0.0, 0.2, depth));
}

@fragment
fn fs_model(in: VsOut) -> @location(0) vec4<f32> {
    let m = &MODEL(in.draw);
    let at = &PLACE(in.draw);
    let n = normalize(in.normal);
    let t = TEXEL(in.draw, in.uv);
    if (t.a < 0.01) {
        discard;
    }
    var col = t.rgb;
    var tint = m.tint.xyz;
    if (m.tint.w >= 100.0) {
        // The snow of a mod (`pz_render::model::snow`).
        var much = m.tint.w - 101.0;
        if (much >= 100.0) {
            much = much - 100.0;
        }
        if (much < 0.0) {
            much = clamp(tint.x, 0.0, 1.0);
        }
        let depth = snow_depth(in.uv, n.y, much);
        if (m.tint.w < 200.0) {
            if (depth < 0.0 || t.a < 0.5) {
                discard;
            }
            col = snow_colour(depth);
            tint = vec3<f32>(1.0);
        } else if (depth >= 0.0) {
            col = snow_colour(depth);
            tint = vec3<f32>(1.0);
        }
    } else if (m.tint.w != 0.0) {
        col = hue_shift(col, m.tint.w);
    }
    var lighting = vec3<f32>(0.0);
    for (var i = 0; i < 5; i = i + 1) {
        let d = max(dot(n, at.light_dir[i].xyz), 0.0);
        lighting = lighting + at.light_col[i].xyz * d;
    }
    lighting = min(lighting + at.ambient.xyz, vec3<f32>(1.0));
    col = col * tint * lighting;
    let a = at.params.w;
    // GL alpha test GREATER 0.01 on top of the shader's own discard.
    if (!(a * t.a > 0.01)) {
        discard;
    }
    return vec4<f32>(a * col, a * t.a);
}
