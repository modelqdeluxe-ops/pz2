// Port of the `fog` shader (`FogShader`, fog.vert / fog.frag) that
// `ImprovedFogDrawer` draws `ImprovedFog`'s rectangles with.
//
// The uniforms travel in the shared uniform block:
// screen[0] = screenInfo, screen[1] = rectangleInfo,
// surface[0] = worldOffset, surface[1] = paramInfo, surface[2] = cameraInfo,
// surface[3] = (colorInfo.rgb, textureInfo.z),
// surface[4] = (scalingInfo.x, scalingInfo.y, textureInfo.x, textureInfo.w)
// (fog.frag reads no other components), and `extra` the height to flip
// `gl_FragCoord` against on the main target (texture targets are drawn
// y-flipped, so their rows already count from the bottom as GL's do).
// The vertex's depth (`aDepth`) is written as the fragment depth.

struct Globals {
    mvp: mat4x4<f32>,
    alpha_func: u32,
    alpha_ref: f32,
    clip_z: f32,
    extra: f32,
    screen: array<vec4<f32>, 2>,
    surface: array<vec4<f32>, 5>,
    // [0] = the viewport in the target: its first column and row, its size.
    screen_ext: array<vec4<f32>, 2>,
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(1) @binding(0) var noise_tex: texture_2d<f32>;
@group(1) @binding(1) var noise_sampler: sampler;

// The pixel of the target `clip` falls on, wherever the image being drawn has
// moved the viewport to (`frame_gen.rs`): what is painted by its place on the
// screen moves with the rest of the world.
fn target_pixel(clip: vec4<f32>) -> vec2<f32> {
    let window = g.screen_ext[0];
    let p = clip.xy / clip.w;
    return window.xy + vec2<f32>(p.x + 1.0, 1.0 - p.y) * 0.5 * window.zw;
}

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) frag: vec2<f32>,
};

@vertex
fn vs_fog(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) col: vec4<f32>, @location(3) uv1: vec2<f32>, @location(4) uv2: vec2<f32>, @location(5) depth: vec2<f32>) -> VsOut {
    var o: VsOut;
    let p = g.mvp * vec4<f32>(pos.x, pos.y, 0.0, 1.0);
    // gl_FragDepth = vDepth.
    o.pos = vec4<f32>(p.x, p.y, depth.x * p.w, p.w);
    o.frag = target_pixel(p);
    return o;
}

fn screen_info() -> vec4<f32> { return g.screen[0]; }
fn rectangle_info() -> vec4<f32> { return g.screen[1]; }
fn world_offset() -> vec4<f32> { return g.surface[0]; }
fn param_info() -> vec4<f32> { return g.surface[1]; }
fn camera_info() -> vec4<f32> { return g.surface[2]; }
fn color_info() -> vec3<f32> { return g.surface[3].xyz; }
fn scaling_info() -> vec2<f32> { return g.surface[4].xy; }
fn texture_info_x() -> f32 { return g.surface[4].z; }
fn texture_info_z() -> f32 { return g.surface[3].w; }
fn texture_info_w() -> f32 { return g.surface[4].w; }

fn noise(uv: vec2<f32>) -> vec4<f32> {
    return textureSample(noise_tex, noise_sampler, uv);
}

// GLSL's smoothstep.
fn ss(e0: f32, e1: f32, x: f32) -> f32 {
    let t = clamp((x - e0) / (e1 - e0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// `bias`: how many levels of the noise's to go down, for a target with fewer
// pixels than the picture it is for.
fn fog_noise(fcoord: vec2<f32>, bias: f32) -> f32 {
    let si = screen_info();
    let sc = scaling_info();
    let scaling = 0.0008;
    var uv = vec2<f32>(fcoord.x * si.x * scaling, fcoord.y * si.y * scaling) + world_offset().xy * scaling;
    uv = uv * 0.25;

    var scaling_mod = 0.00035;
    var uv2 = vec2<f32>(uv.x + sc.x * scaling_mod, uv.y + sc.y * scaling_mod);

    var value = 0.0;
    var amplitude = 0.5;
    var amp_tot = amplitude;

    var tex1 = textureSampleBias(noise_tex, noise_sampler, uv2, bias);
    value = value + amplitude * tex1.r;
    amplitude = amplitude * 0.5;
    amp_tot = amp_tot + amplitude;

    scaling_mod = 0.00070;
    uv2 = vec2<f32>(uv.x + sc.x * scaling_mod, uv.y + sc.y * scaling_mod);
    tex1 = textureSampleBias(noise_tex, noise_sampler, uv2, bias);
    value = value + amplitude * tex1.g;
    amplitude = amplitude * 0.5;
    amp_tot = amp_tot + amplitude;

    scaling_mod = 0.00040;
    uv2 = vec2<f32>(uv.x + sc.x * scaling_mod, uv.y + sc.y * scaling_mod);

    uv2 = uv2 * 3.0;
    tex1 = textureSampleBias(noise_tex, noise_sampler, uv2, bias);
    value = value + amplitude * tex1.b;

    value = 0.5 + 0.50 * (value / amp_tot);
    return clamp(value, 0.0, 1.0);
}

fn alpha_borders(coord: vec2<f32>, fcoord: vec2<f32>) -> f32 {
    let si = screen_info();
    let ri = rectangle_info();
    let pi = param_info();
    let ci = camera_info();
    var border_alpha = 1.0;

    var scaling = 0.00035;
    var uv = vec2<f32>(fcoord.x * si.x * scaling, fcoord.y * si.y * scaling) + world_offset().xy * scaling;

    // Row-based offsets.
    uv.x = uv.x + ci.w;
    uv.y = uv.y + ci.w;

    var tex1 = noise(uv);
    var n = tex1.a;

    tex1 = noise(uv + 0.5);
    let n2 = tex1.a;

    // Irregular alpha fading borders at the top and bottom, linear at the
    // left and right of the rectangle.
    var rec_coord = ri.xy / si.xy;
    let rec_dim = vec2<f32>(ri.z, ri.w) / si.xy;
    rec_coord.y = 1.0 - rec_coord.y;

    var p = coord;
    p.y = (rec_coord.y - coord.y) / rec_dim.y;
    p.x = (coord.x - rec_coord.x) / rec_dim.x;

    // top
    var height = pi.x - ((pi.x * 0.5) * n);
    border_alpha = min(p.y / height, 1.0);
    // bottom
    height = pi.y - ((pi.y * 0.5) * n2);
    border_alpha = min(max((1.0 - p.y) / height, 0.0), border_alpha);

    var sides_width = (32.0 * texture_info_w()) / si.x;
    sides_width = sides_width / rec_dim.x;
    // right
    border_alpha = min(max((1.0 - p.x) / sides_width, 0.0), border_alpha);
    // left
    border_alpha = min(p.x / sides_width, border_alpha);

    // A last noise over the areas left below full alpha.
    scaling = 0.00085;
    uv = vec2<f32>(fcoord.x * si.x * scaling, fcoord.y * si.y * scaling) + world_offset().xy * scaling;

    uv.x = uv.x + ci.w;
    uv.y = uv.y + ci.w;

    tex1 = noise(uv);
    n = tex1.a;
    border_alpha = border_alpha + (1.0 - border_alpha) * (n * border_alpha);
    border_alpha = border_alpha * border_alpha;

    border_alpha = clamp(border_alpha, 0.0, 1.0);
    return border_alpha;
}

fn alpha_circle(alpha: f32, rad: f32, coord: vec2<f32>, zoom: f32) -> f32 {
    let si = screen_info();
    let wo = world_offset();
    var center = vec2<f32>(0.5, 0.5);
    // The right-click view-in-distance offset.
    center.x = center.x - wo.z / si.x;
    center.y = center.y + wo.w / si.y;
    let dist = distance(coord.xy, center);
    let base_alpha = ss(0.01, 0.99, dist * rad * zoom);
    return alpha + ((1.0 - alpha) * base_alpha);
}

@fragment
fn fs_fog(in: VsOut) -> @location(0) vec4<f32> {
    var frag = in.frag;
    if (g.extra > 0.0) {
        frag.y = g.extra - frag.y;
    }
    let si = screen_info();
    let ci = camera_info();
    let pi = param_info();
    let zoom = si.z;
    let coord = (vec2<f32>(frag.x - ci.x, frag.y - ci.y) * zoom) / si.xy;
    let alpha = alpha_circle(pi.z, pi.w, coord, zoom);

    let fcoord = vec2<f32>(frag.x / (si.x / zoom), 1.0 - frag.y / (si.y / zoom));
    let layer_alpha = si.w;

    let border_alpha = alpha_borders(coord, fcoord);
    let n = fog_noise(fcoord, 0.0);

    if (texture_info_x() >= 1.0) {
        let alp = clamp(texture_info_z() * alpha * border_alpha * layer_alpha, 0.0, 1.0);
        return vec4<f32>(1.0, 1.0, 0.0, alp);
    }

    var alp = max(0.0, (n - 0.50) / 0.50);
    alp = alp * texture_info_z() * alpha * border_alpha * layer_alpha;
    alp = clamp(alp, 0.0, 1.0);

    let c = color_info();
    return vec4<f32>(n * c.r, n * c.g, n * c.b, alp);
}

// --- The fog of the world's buffer, in three steps (`fog.rs`) ---
//
// Every row paints a pixel with the same colour, and what they let through
// multiplies: it is counted in a buffer with half the pixels each way, and
// laid over the world once.

// The depth of the world, or in `fs_fog_row` what `fs_fog_base` left.
@group(2) @binding(0) var under_tex: texture_2d<f32>;
// What is let through, and how far what is under it is.
@group(3) @binding(0) var sum_tex: texture_2d<f32>;

// The whole viewport, from corners in clip space.
@vertex
fn vs_fog_whole(@location(0) pos: vec2<f32>) -> VsOut {
    var o: VsOut;
    o.pos = vec4<f32>(pos, 0.0, 1.0);
    o.frag = target_pixel(o.pos);
    return o;
}

struct Place {
    coord: vec2<f32>,
    fcoord: vec2<f32>,
};

fn place(at: vec2<f32>) -> Place {
    var frag = at;
    if (g.extra > 0.0) {
        frag.y = g.extra - frag.y;
    }
    let si = screen_info();
    let ci = camera_info();
    let zoom = si.z;
    return Place((vec2<f32>(frag.x - ci.x, frag.y - ci.y) * zoom) / si.xy, vec2<f32>(frag.x / (si.x / zoom), 1.0 - frag.y / (si.y / zoom)));
}

struct Base {
    // The noise, and how dense a whole row is.
    @location(0) fog: vec4<f32>,
    @location(1) sum: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

// What is the same for every row.
@fragment
fn fs_fog_base(in: VsOut) -> Base {
    let at = min(vec2<i32>(in.pos.xy) * 2, vec2<i32>(textureDimensions(under_tex)) - 1);
    let depth = textureLoad(under_tex, at, 0).x;
    let p = place(in.frag);
    let pi = param_info();
    let n = fog_noise(p.fcoord, -1.0);
    let dense = max(0.0, (n - 0.50) / 0.50) * texture_info_z() * alpha_circle(pi.z, pi.w, p.coord, screen_info().z);
    return Base(vec4<f32>(n, dense, 0.0, 0.0), vec4<f32>(1.0, depth, 0.0, 0.0), depth);
}

// `alpha_borders`, without looking up the noise where it changes nothing.
fn row_borders(coord: vec2<f32>, fcoord: vec2<f32>, level: f32) -> f32 {
    let si = screen_info();
    let ri = rectangle_info();
    let pi = param_info();
    let ci = camera_info();
    let dim = ri.zw / si.xy;
    let p = vec2<f32>((coord.x - ri.x / si.x) / dim.x, (1.0 - ri.y / si.y - coord.y) / dim.y);
    let sides = ((32.0 * texture_info_w()) / si.x) / dim.x;
    let across = min(p.x, 1.0 - p.x) / sides;
    if (min(across, min(p.y, 1.0 - p.y)) <= 0.0) {
        return 0.0;
    }
    let world = vec2<f32>(fcoord.x * si.x, fcoord.y * si.y) + world_offset().xy;
    var border = min(across, 1.0);
    // The top is ragged up to its height, and the bottom to its own.
    if (p.y < pi.x) {
        let n = textureSampleLevel(noise_tex, noise_sampler, world * 0.00035 + ci.w, level - 11.480).a;
        border = min(border, p.y / (pi.x - (pi.x * 0.5) * n));
    }
    if (1.0 - p.y < pi.y) {
        let n = textureSampleLevel(noise_tex, noise_sampler, world * 0.00035 + ci.w + 0.5, level - 11.480).a;
        border = min(border, (1.0 - p.y) / (pi.y - (pi.y * 0.5) * n));
    }
    if (border < 1.0) {
        let n = textureSampleLevel(noise_tex, noise_sampler, world * 0.00085 + ci.w, level - 10.200).a;
        border = border + (1.0 - border) * (n * border);
    }
    return border * border;
}

// How much one row hides: what was let through is multiplied by the rest.
@fragment
fn fs_fog_row(in: VsOut) -> @location(0) vec4<f32> {
    // How many texels of the noise there are from one of the world's pixels
    // to the next, for a noise as large as the screen: half a pixel of this
    // buffer.
    let step = abs(dpdx(in.frag.x)) * 0.5 * screen_info().z * f32(textureDimensions(noise_tex).x);
    let dense = textureLoad(under_tex, vec2<i32>(in.pos.xy), 0).g * screen_info().w;
    if (dense < 0.0002) {
        return vec4<f32>(0.0);
    }
    let p = place(in.frag);
    return vec4<f32>(clamp(dense * row_borders(p.coord, p.fcoord, log2(step)), 0.0, 1.0), 0.0, 0.0, 0.0);
}

// Lays it over the world. Of the four nearest pixels, those as far as this
// one count most, so that the fog in front of a wall does not stain what is
// before it.
@fragment
fn fs_fog_over(in: VsOut) -> @location(0) vec4<f32> {
    let last = vec2<i32>(textureDimensions(sum_tex)) - 1;
    let at = in.pos.xy * 0.5 - 0.5;
    let first = floor(at);
    let f = at - first;
    let i = vec2<i32>(first);
    let depth = textureLoad(under_tex, vec2<i32>(in.pos.xy), 0).x;
    let a = textureLoad(sum_tex, clamp(i, vec2<i32>(0), last), 0).rg;
    let b = textureLoad(sum_tex, clamp(i + vec2<i32>(1, 0), vec2<i32>(0), last), 0).rg;
    let c = textureLoad(sum_tex, clamp(i + vec2<i32>(0, 1), vec2<i32>(0), last), 0).rg;
    let d = textureLoad(sum_tex, clamp(i + vec2<i32>(1, 1), vec2<i32>(0), last), 0).rg;
    let off = abs(vec4<f32>(a.g, b.g, c.g, d.g) - depth);
    let near = vec4<f32>((1.0 - f.x) * (1.0 - f.y), f.x * (1.0 - f.y), (1.0 - f.x) * f.y, f.x * f.y);
    let weights = (near + 0.001) / (off + 0.0004);
    let through = dot(vec4<f32>(a.r, b.r, c.r, d.r), weights) / dot(weights, vec4<f32>(1.0));
    let n = textureSampleLevel(noise_tex, noise_sampler, in.pos.xy * 0.5 / vec2<f32>(last + 1), 0.0).r;
    return vec4<f32>(n * color_info(), 1.0 - through);
}
