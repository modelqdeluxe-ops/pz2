// Port of the game's `default` sprite shader (the program SpriteRenderer
// draws UI and sprite quads with): position through ModelViewProjection,
// texture times vertex colour, transparent fragments discarded. GL's
// fixed-function alpha test, which still applies after the shader in the
// compatibility profile, is folded in as `alpha_func`.

struct Globals {
    mvp: mat4x4<f32>,
    // GL comparison (GL_NEVER + n) for the alpha test, or 8 when disabled.
    alpha_func: u32,
    alpha_ref: f32,
    // Window-space depth of the quad (0.5 is GL clip z 0).
    clip_z: f32,
    // Per-program extra uniform (CircleStencil's discardValue).
    extra: f32,
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(1) @binding(0) var diffuse: texture_2d<f32>;
@group(1) @binding(1) var diffuse_sampler: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) col: vec4<f32>,
    @location(1) uv: vec2<f32>,
};

@vertex
fn vs_main(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) col: vec4<f32>) -> VsOut {
    var o: VsOut;
    let p = g.mvp * vec4<f32>(pos.x, pos.y, 0.0, 1.0);
    o.pos = vec4<f32>(p.x, p.y, g.clip_z, p.w);
    o.col = col;
    o.uv = uv;
    return o;
}

fn alpha_pass(a: f32) -> bool {
    switch g.alpha_func {
        case 0u: { return false; }
        case 1u: { return a < g.alpha_ref; }
        case 2u: { return a == g.alpha_ref; }
        case 3u: { return a <= g.alpha_ref; }
        case 4u: { return a > g.alpha_ref; }
        case 5u: { return a != g.alpha_ref; }
        case 6u: { return a >= g.alpha_ref; }
        default: { return true; }
    }
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // Untextured quads bind a 1x1 white texture, which samples as 1.0.
    var c = textureSample(diffuse, diffuse_sampler, in.uv);
    c = c * in.col;
    if (c.a == 0.0 || !alpha_pass(c.a)) {
        discard;
    }
    return c;
}

// `glClear` drawn as a quad: no alpha test, no discard.
@fragment
fn fs_clear(in: VsOut) -> @location(0) vec4<f32> {
    return in.col;
}

// Port of `fogCircle.frag`: texture times vertex colour, nothing discarded
// but by the (compatibility-profile) alpha test.
@fragment
fn fs_fog_circle(in: VsOut) -> @location(0) vec4<f32> {
    let c = textureSample(diffuse, diffuse_sampler, in.uv) * in.col;
    if (!alpha_pass(c.a)) {
        discard;
    }
    return c;
}

struct DistanceOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) col: vec4<f32>,
    @location(1) uv: vec2<f32>,
    // How soft the edge is, and how far out the outline goes (0.5: none).
    @location(2) @interpolate(flat) look: vec2<f32>,
};

@vertex
fn vs_distance(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) col: vec4<f32>, @location(3) look: vec2<f32>) -> DistanceOut {
    var o: DistanceOut;
    let p = g.mvp * vec4<f32>(pos.x, pos.y, 0.0, 1.0);
    o.pos = vec4<f32>(p.x, p.y, g.clip_z, p.w);
    o.col = col;
    o.uv = uv;
    o.look = look;
    return o;
}

// What is written on the map (the game's `sdf`). The alpha of the texture is
// how far the point is from the edge of the letter, which lies at a half, so
// a letter has the same crisp edge at any size. The outline is black.
@fragment
fn fs_distance(in: DistanceOut) -> @location(0) vec4<f32> {
    let far = textureSample(diffuse, diffuse_sampler, in.uv).a;
    let soft = max(in.look.x, 0.0001);
    let letter = smoothstep(0.5 - soft, 0.5 + soft, far);
    var c = vec4<f32>(in.col.rgb, in.col.a * letter);
    if (in.look.y != 0.5) {
        let reach = smoothstep(in.look.y - soft, in.look.y + soft, far);
        c = vec4<f32>(in.col.rgb * letter, in.col.a * reach);
    }
    if (c.a == 0.0 || !alpha_pass(c.a)) {
        discard;
    }
    return c;
}

// The world on the screen, for the cursor over it.
@group(2) @binding(0) var world: texture_2d<f32>;
@group(2) @binding(1) var world_sampler: sampler;

struct CursorOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) col: vec4<f32>,
    @location(1) uv: vec2<f32>,
    // The point of the world each pixel of the cursor is over.
    @location(2) under: vec2<f32>,
};

@vertex
fn vs_cursor(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) col: vec4<f32>, @location(3) under: vec2<f32>) -> CursorOut {
    let p = g.mvp * vec4<f32>(pos.x, pos.y, 0.0, 1.0);
    return CursorOut(vec4<f32>(p.x, p.y, g.clip_z, p.w), col, uv, under);
}

// The game's `isocursor`: the opposite colour of what is under it, or white
// where that would hardly be seen.
@fragment
fn fs_cursor(in: CursorOut) -> @location(0) vec4<f32> {
    let shape = textureSample(diffuse, diffuse_sampler, in.uv).a;
    let under = textureSample(world, world_sampler, in.under).rgb;
    if (shape < 0.1) {
        discard;
    }
    let seen = length(under - vec3<f32>(0.5)) >= 0.2;
    return vec4<f32>(select(vec3<f32>(1.0), 1.0 - under, seen), in.col.a);
}
