// Ports of the vehicle shaders (`vehicle`, `vehicle_multiuv`,
// `vehicle_norandom_multiuv`, each with and without `_noreflect`, and
// `vehiclewheel`; static and skinned vertex stages), and what the cars of
// the Workshop are painted with. The Rust side prepends `SHADER`
// (0 vehicle, 1 multiuv, 2 norandom multiuv, 3 wheel, 4 Workshop, 5 its wheel) and
// `REFLECT`.
//
// The game's mask zones never overlap, so what its enable matrices say of
// each one comes put together in a table (`vehicle.rs`), with the zones'
// colours for index: a pixel looks its own up once instead of going through
// the 27 for each of the six pairs of matrices.

// How much sharper a mip level than its size asks for (`state.rs`).
override MIP_BIAS: f32 = 0.0;

struct Vehicle {
    mvp: mat4x4<f32>,
    transform: mat4x4<f32>,
    // Of length 1, or 0.
    light_dir: array<vec4<f32>, 5>,
    light_col: array<vec4<f32>, 5>,
    ambient: vec4<f32>,
    tint: vec4<f32>,
    // targetDepth, TextureRustA, target y flip (-1 into a texture), and the
    // bits of what the draw has any of (`USES_*`).
    params: vec4<f32>,
    // TexturePainColor (Alpha for the wheel shader).
    paint: vec4<f32>,
    // ReflectionParam.
    reflection: vec4<f32>,
    // What there is in each zone (`IN_*`, and its blood in the upper half),
    // by its colour in the mask in quarters: r + 5g + 25b.
    zones: array<vec4<u32>, 32>,
};

@group(0) @binding(0) var<uniform> v: Vehicle;
@group(0) @binding(1) var<uniform> palette: array<mat4x4<f32>, 60>;
@group(1) @binding(0) var t_tex0: texture_2d<f32>;
@group(1) @binding(1) var t_rust: texture_2d<f32>;
@group(1) @binding(2) var t_mask: texture_2d<f32>;
@group(1) @binding(3) var t_lights: texture_2d<f32>;
@group(1) @binding(4) var t_d1o: texture_2d<f32>;
@group(1) @binding(5) var t_d1s: texture_2d<f32>;
@group(1) @binding(6) var t_d2o: texture_2d<f32>;
@group(1) @binding(7) var t_d2s: texture_2d<f32>;
@group(1) @binding(8) var t_refa: texture_2d<f32>;
@group(1) @binding(9) var t_refb: texture_2d<f32>;
@group(1) @binding(10) var s_tex0: sampler;
@group(1) @binding(11) var s_rust: sampler;
@group(1) @binding(12) var s_mask: sampler;
@group(1) @binding(13) var s_lights: sampler;
@group(1) @binding(14) var s_d1o: sampler;
@group(1) @binding(15) var s_d1s: sampler;
@group(1) @binding(16) var s_d2o: sampler;
@group(1) @binding(17) var s_d2s: sampler;
@group(1) @binding(18) var s_refa: sampler;
@group(1) @binding(19) var s_refb: sampler;

// TextureLightsEnables, Damage1Enables, Damage2Enables, Uninstall and
// MatBlood2Enables are at least a half.
const IN_LIGHTS: u32 = 1u;
const IN_DAMAGE1: u32 = 2u;
const IN_DAMAGE2: u32 = 4u;
const IN_UNINSTALLED: u32 = 8u;
const IN_BLOOD: u32 = 16u;
// The windows, the lamps in front and behind, and the zone in black.
const IN_WINDOW: u32 = 32u;
const IN_FRONT: u32 = 64u;
const IN_TAIL: u32 = 128u;
const IN_BLACK: u32 = 256u;

const USES_LIGHTS: u32 = 1u;
const USES_DAMAGE1: u32 = 2u;
const USES_DAMAGE2: u32 = 4u;
const USES_BLOOD: u32 = 16u;
const USES_RUST: u32 = 512u;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) uv1: vec2<f32>,
    @location(3) eye: vec4<f32>,
};

fn finish(local: vec4<f32>, normal: vec3<f32>, uv: vec2<f32>, uv1: vec2<f32>) -> VsOut {
    let o = v.mvp * local;
    var clip = (o.z / o.w + 1.0) / 2.0;
    clip = clip + v.params.x - 0.5;
    var out: VsOut;
    // GL window depth `clip`; wgpu takes clip-space z in 0..w.
    out.pos = vec4<f32>(o.x, o.y * v.params.z, clip * o.w, o.w);
    out.normal = normal;
    out.uv = uv;
    out.uv1 = uv1;
    out.eye = o - vec4<f32>(-0.2, 0.2, 0.2, 0.0);
    return out;
}

// `<shader>_static.vert`: attribute 2 is the first UV set, 3 the second
// (`vehiclewheel_static` reads its texture coordinates from 3).
@vertex
fn vs_static(@location(0) pos: vec3<f32>, @location(1) normal: vec3<f32>, @location(2) uv: vec2<f32>, @location(3) uv2: vec2<f32>) -> VsOut {
    let n = (v.transform * vec4<f32>(normal, 0.0)).xyz;
    var t0 = uv;
    var t1 = uv2;
    if (SHADER == 3u) {
        t0 = uv2;
    } else if (SHADER == 0u) {
        t1 = uv;
    }
    return finish(v.transform * vec4<f32>(pos, 1.0), n, t0, t1);
}

// `<shader>.vert`: the skinned stage (the second UV set at attribute 5).
@vertex
fn vs_skinned(@location(0) pos: vec3<f32>, @location(1) normal: vec3<f32>, @location(2) w: vec4<f32>, @location(3) idx: vec4<f32>, @location(4) uv: vec2<f32>, @location(5) uv2: vec2<f32>) -> VsOut {
    var bone = mat4x4<f32>(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0));
    if (w.x > 0.0) { bone = bone + palette[i32(idx.x)] * w.x; }
    if (w.y > 0.0) { bone = bone + palette[i32(idx.y)] * w.y; }
    if (w.z > 0.0) { bone = bone + palette[i32(idx.z)] * w.z; }
    if (w.w > 0.0) { bone = bone + palette[i32(idx.w)] * w.w; }
    let n = (bone * vec4<f32>(normal, 0.0)).xyz;
    var t1 = uv2;
    if (SHADER == 0u) {
        t1 = uv;
    }
    return finish(bone * vec4<f32>(pos, 1.0), n, uv, t1);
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

fn desaturate(color: vec3<f32>, amount: f32) -> vec3<f32> {
    let gray = vec3<f32>(dot(vec3<f32>(0.2126, 0.7152, 0.0722), color));
    return mix(color, gray, amount);
}

fn quantise(amount: f32, steps: f32) -> f32 {
    return ceil(amount * steps) / steps;
}

fn glsl_mod1(x: vec3<f32>) -> vec3<f32> {
    return x - floor(x);
}

// `util/sphereMap`.
fn sphere_map(n: vec3<f32>, ec: vec3<f32>) -> vec2<f32> {
    let u = normalize(ec);
    let r = reflect(u, -n);
    let m = 2.0 * sqrt(r.x * r.x + r.y * r.y + (r.z + 1.0) * (r.z + 1.0));
    return vec2<f32>(r.x / m + 0.5, r.y / m + 0.5);
}

// The five lights plus ambient, each dot product quantised to thirds.
fn one_light(n: vec3<f32>, i: i32) -> vec3<f32> {
    return v.light_col[i].xyz * quantise(max(dot(n, v.light_dir[i].xyz), 0.0), 3.0);
}

fn lighting(n: vec3<f32>) -> vec3<f32> {
    let l = v.ambient.xyz + one_light(n, 0) + one_light(n, 1) + one_light(n, 2) + one_light(n, 3) + one_light(n, 4);
    return clamp(l, vec3<f32>(0.0), vec3<f32>(1.0));
}

// What there is in the zone of a colour of the mask, `1 - step(0.01,
// length(mask - zone))`; nothing between zones.
fn zone(mask: vec3<f32>) -> u32 {
    let q = floor(mask * 4.0 + 0.5);
    if (!(length(mask - q * 0.25) < 0.01)) {
        return 0u;
    }
    let at = u32(q.x) + 5u * u32(q.y) + 25u * u32(q.z);
    return v.zones[at >> 2u][at & 3u];
}

fn has(zone: u32, what: u32) -> f32 {
    return select(0.0, 1.0, (zone & what) != 0u);
}

// The paint's hue and the texel's saturation and value moved by it.
fn paint_hsv(rgb: vec3<f32>, paint: vec3<f32>) -> vec3<f32> {
    var f = rgb2hsv(rgb);
    f.x = paint.x;
    f.y = clamp(f.y + paint.y - 0.5, 0.0, 0.9999);
    f.z = clamp(f.z + paint.z - 0.5, 0.0, 0.9999);
    return hsv2rgb(glsl_mod1(f));
}

// `vehicle_common.frag` addDamage.
fn add_damage(col: vec3<f32>, dmg: vec4<f32>, paint: vec3<f32>, alpha: f32) -> vec3<f32> {
    return mix(col, paint_hsv(dmg.xyz, paint), dmg.a * 0.75 * alpha);
}

// `vehicle_common.frag` addBlood.
fn add_blood(blood: vec4<f32>, colmask: vec4<f32>, intensity: f32, alpha2: f32, col_out: vec3<f32>) -> vec3<f32> {
    var col = blood.rgb;
    let a = 1.0 - pow(1.0 - blood.a, 3.0);
    let mask_a = 1.0 - pow(1.0 - colmask.a, 3.0);
    var fa = a * mask_a;
    let intens = clamp(intensity, 0.0, 1.0);
    if (intens < 0.0001) {
        return col_out;
    }
    fa = clamp((fa - (1.0 - intens)) / intens, 0.0, 1.0);
    col = col * fa;
    return mix(col_out, col, fa * blood.a * alpha2);
}

@fragment
fn fs_vehicle(in: VsOut) -> @location(0) vec4<f32> {
    let normal = normalize(in.normal);
    let tex = textureSampleBias(t_tex0, s_tex0, in.uv, MIP_BIAS);
    var col = tex.xyz;
    let light = lighting(normal);
    let tint = desaturate(v.tint.xyz, 0.3);
    if (SHADER == 3u || SHADER == 5u) {
        // vehiclewheel.frag.
        return vec4<f32>(col * light * tint, v.paint.w);
    }
    // Only the textures that show: which ones is the same for all the draw.
    let uses = bitcast<u32>(v.params.w);
    let mask = textureSampleBias(t_mask, s_mask, in.uv, MIP_BIAS);
    var rust = vec4<f32>(0.0);
    var lights = vec4<f32>(0.0);
    var d1o = vec4<f32>(0.0);
    var d1s = vec4<f32>(0.0);
    var d2o = vec4<f32>(0.0);
    var d2s = vec4<f32>(0.0);
    if ((uses & USES_RUST) != 0u) {
        rust = textureSample(t_rust, s_rust, in.uv1);
    }
    if ((uses & USES_LIGHTS) != 0u) {
        lights = textureSample(t_lights, s_lights, in.uv);
    }
    if ((uses & USES_DAMAGE1) != 0u) {
        d1s = textureSample(t_d1s, s_d1s, in.uv1);
    }
    if ((uses & USES_DAMAGE2) != 0u) {
        d2s = textureSample(t_d2s, s_d2s, in.uv1);
    }
    // The overlays are dents for one program and blood for the others.
    if ((uses & select(USES_BLOOD, USES_DAMAGE1, SHADER == 0u)) != 0u) {
        d1o = textureSample(t_d1o, s_d1o, in.uv1);
    }
    if ((uses & select(USES_BLOOD, USES_DAMAGE2, SHADER == 0u)) != 0u) {
        d2o = textureSample(t_d2o, s_d2o, in.uv1);
    }
    var tex_ref = vec3<f32>(0.0);
    if (REFLECT || SHADER == 4u) {
        let ref_coord = sphere_map(normal, in.eye.xyz);
        let ref_a = textureSample(t_refa, s_refa, ref_coord).xyz;
        let ref_b = textureSample(t_refb, s_refb, ref_coord).xyz;
        tex_ref = mix(ref_b, ref_a, v.reflection.x);
    }

    let z = zone(mask.xyz);
    let t1en = has(z, IN_LIGHTS);
    let t2en = has(z, IN_DAMAGE1);
    let t3en = has(z, IN_DAMAGE2);
    let t4en = has(z, IN_UNINSTALLED);
    let mask_alpha = has(z, IN_BLOOD);
    let intensity = f32(z >> 16u) / 65535.0;
    let paint = v.paint.xyz;
    // texen1[1][2] .. texen1[2][3]: the window zones.
    let ref_en = has(z, IN_WINDOW);

    if (SHADER == 4u) {
        // The skin as it is painted, lit first; what is worn off it is lit
        // apart, and the lamps are under the rust and the dents.
        let lit = light * tint;
        let shiny = has(z, IN_WINDOW | IN_BLACK);
        var glass = 0.4;
        var body = 0.3;
        if (REFLECT) {
            col = col * lit;
        } else {
            col = col * lit * 1.1;
            glass = 0.1;
            body = 0.15;
        }
        col = mix(col, tex_ref, shiny * (0.1 + v.reflection.y * glass));
        col = mix(col, tex_ref / 4.0, (1.0 - shiny) * (0.05 + v.reflection.z * body));
        col = mix(col, lights.xyz, lights.a * t1en);
        col = mix(col, rust.xyz * vec3<f32>(1.1, 0.7, 0.5) * lit, rust.a * v.params.y);
        let blood = vec4<f32>(d2o.rgb * light, d2o.a);
        col = add_blood(blood, d1o, intensity, mask_alpha * shiny, col);
        col = mix(col, d1s.xyz * lit, d1s.a * t2en);
        col = mix(col, d2s.xyz * lit, d2s.a * t3en);
        col = add_blood(blood, d1o, intensity, mask_alpha * (1.0 - shiny), col);
    } else if (SHADER == 0u) {
        col = mix(col, paint_hsv(col, paint), 1.0 - tex.a);
        if (REFLECT) {
            col = mix(col, tex_ref, ref_en * (0.1 + v.reflection.y * 0.5));
            col = mix(col, tex_ref / 4.0, (1.0 - ref_en) * (0.05 + v.reflection.z * 0.3));
        } else {
            col = mix(col, lights.xyz, lights.a * t1en);
        }
        col = mix(col, rust.xyz, rust.a * v.params.y);
        col = mix(col, paint_hsv(d1s.xyz, paint), d1s.a * t2en);
        col = mix(col, d1o.xyz, d1o.a * t2en);
        col = mix(col, paint_hsv(d2s.xyz, paint), d2s.a * t3en);
        col = mix(col, d2o.xyz, d2o.a * t3en);
        col = mix(col, vec3<f32>(0.2), t4en);
        col = col * light * tint;
        if (REFLECT) {
            col = mix(col, lights.xyz, lights.a * t1en);
        }
    } else {
        let window_alpha = ref_en;
        let no_tint_alpha = has(z, IN_WINDOW | IN_FRONT | IN_TAIL);
        if (SHADER == 1u) {
            col = mix(col, paint_hsv(col, paint), 1.0 - tex.a);
        }
        if (REFLECT) {
            col = mix(col, tex_ref, ref_en * (0.1 + v.reflection.y * 0.5));
            col = mix(col, tex_ref / 4.0, (1.0 - ref_en) * (0.05 + v.reflection.z * 0.3));
        }
        col = mix(col, rust.xyz, rust.a * v.params.y);
        var paint_color = paint;
        if (SHADER == 2u) {
            paint_color = rgb2hsv(tex.rgb);
        }
        col = add_blood(d2o, d1o, intensity, mask_alpha * window_alpha, col);
        col = add_damage(col, d1s, paint_color, t2en * (1.0 - no_tint_alpha));
        col = mix(col, d1s.xyz, d1s.a * t2en * no_tint_alpha);
        col = add_damage(col, d2s, paint_color, t3en * (1.0 - no_tint_alpha));
        col = mix(col, d2s.xyz, d2s.a * t3en * no_tint_alpha);
        col = add_blood(d2o, d1o, intensity, mask_alpha * (1.0 - window_alpha), col);
        col = mix(col, vec3<f32>(0.2), t4en);
        col = col * light * tint;
        col = mix(col, lights.xyz, lights.a * t1en);
    }
    // glAlphaFunc(GL_GREATER, 0): the draws whose alpha is not are left out.
    return vec4<f32>(col, v.paint.w);
}
