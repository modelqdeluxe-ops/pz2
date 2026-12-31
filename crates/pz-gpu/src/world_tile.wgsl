// `tileWithDepth` and `opaqueWithDepth`; appended to world.wgsl.

@group(2) @binding(0) var depth_map: texture_2d<f32>;
@group(2) @binding(1) var depth_sampler: sampler;

struct DepthOut {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

// The depth of a pixel. On a target with half the pixels a side it is that
// of the four texels under it, only of those that have one: mixed with the
// nothing beside it, an edge would be somewhere else, before what it is
// next to.
fn map_depth(uv: vec2<f32>) -> f32 {
    let size = vec2<f32>(textureDimensions(depth_map));
    let whole = textureSample(depth_map, depth_sampler, uv).r;
    if (fwidth(uv.x) * size.x < 1.5) {
        return whole;
    }
    let first = vec2<i32>(floor(uv * size - 0.5));
    let last = vec2<i32>(size) - 1;
    var sum = 0.0;
    var some = 0.0;
    for (var i = 0; i < 4; i++) {
        let d = textureLoad(depth_map, clamp(first + vec2<i32>(i & 1, i >> 1u), vec2<i32>(0), last), 0).r;
        sum += d;
        some += select(0.0, 1.0, d > 0.0);
    }
    return sum / max(some, 1.0);
}

@fragment
fn fs_tile(in: VsOut) -> DepthOut {
    var c = textureSampleBias(diffuse, diffuse_sampler, in.uv, MIP_BIAS);
    let d = map_depth(in.uv1);
    c = c * in.col;
    c = vec4<f32>(c.rgb * in.col.a, c.a);
    if (!(d > 0.0) || !alpha_pass(c.a)) {
        discard;
    }
    var o: DepthOut;
    o.color = c;
    o.depth = (in.depth.y - in.depth.x) * d + in.depth.x;
    return o;
}

@fragment
fn fs_opaque(in: VsOut) -> DepthOut {
    let c0 = textureSampleBias(diffuse, diffuse_sampler, in.uv, MIP_BIAS);
    let d = map_depth(in.uv1);
    var c = c0 * in.col;
    c = vec4<f32>(c.rgb * in.col.a, c.a);
    if (!(c0.a > 0.8 && d > 0.0) || !alpha_pass(c.a)) {
        discard;
    }
    var o: DepthOut;
    o.color = c;
    o.depth = (in.depth.y - in.depth.x) * d + in.depth.x;
    return o;
}


// `seamFix2`: the tile drawn only where the seam mask covers it.
@group(3) @binding(0) var seam_mask: texture_2d<f32>;
@group(3) @binding(1) var seam_sampler: sampler;

@fragment
fn fs_seam(in: VsOut) -> DepthOut {
    var c = textureSampleBias(diffuse, diffuse_sampler, in.uv, MIP_BIAS);
    let d = map_depth(in.uv1);
    let m = textureSample(seam_mask, seam_sampler, in.uv2);
    c = c * in.col;
    c = vec4<f32>(c.rgb * in.col.a, c.a);
    if (!(d * m.a > 0.0) || !alpha_pass(c.a)) {
        discard;
    }
    var o: DepthOut;
    o.color = c;
    o.depth = (in.depth.y - in.depth.x) * d + in.depth.x;
    return o;
}

// `CircleStencil`: group 2 is the wall's depth texture, group 3 the
// cutaway stencil; `g.extra` is `discardValue`.
@fragment
fn fs_cutaway(in: VsOut) -> DepthOut {
    var c = textureSampleBias(diffuse, diffuse_sampler, in.uv, MIP_BIAS);
    let st = textureSample(seam_mask, seam_sampler, in.uv2);
    if (g.extra > 1.5) {
        // `CutawayAttached`: what hangs on the wall, only where the wall is
        // left (the red of the stencil) and not over its outline.
        let hung_depth = map_depth(in.uv1);
        var hung = c * vec4<f32>(st.r, st.r, st.r, st.a) * in.col;
        hung = vec4<f32>(hung.rgb * in.col.a, hung.a);
        if (st.g + st.b > 0.0 || !(hung.a * hung_depth * st.a > 0.0) || !alpha_pass(hung.a)) {
            discard;
        }
        var h: DepthOut;
        h.color = hung;
        h.depth = (in.depth.y - in.depth.x) * hung_depth + in.depth.x;
        return h;
    }
    if ((st.r > 0.0) != (g.extra > 0.0)) {
        discard;
    }
    c = vec4<f32>(c.rgb * in.col.rgb, c.a);
    c = c * vec4<f32>(st.r, st.r, st.r, st.a);
    c = vec4<f32>(c.rgb + 0.75 * st.b, c.a);
    c.a = max(c.a, st.b * st.a);
    c.a = max(c.a, st.g * st.a);
    c = vec4<f32>(c.rgb - st.g, c.a);
    c.a = c.a * in.col.a;
    let d = map_depth(in.uv1);
    if (c.a == 0.0 || d == 0.0 || !alpha_pass(c.a)) {
        discard;
    }
    var o: DepthOut;
    o.color = c;
    o.depth = (in.depth.y - in.depth.x) * d + in.depth.x;
    return o;
}

// `CutawayNoDepth`: the wall cut by the stencil (group 3, `uv2`) with no
// depth texture and no depth output.
@fragment
fn fs_cutaway_nodepth(in: VsOut) -> @location(0) vec4<f32> {
    var c = textureSampleBias(diffuse, diffuse_sampler, in.uv, MIP_BIAS);
    let st = textureSample(seam_mask, seam_sampler, in.uv2);
    if (st.g + st.b > 0.0) {
        discard;
    }
    c = vec4<f32>(c.rgb * in.col.rgb, c.a);
    c = c * vec4<f32>(st.r, st.r, st.r, st.a);
    c = vec4<f32>(c.rgb + 0.75 * st.b, c.a);
    c.a = max(c.a, st.b * st.a);
    c.a = max(c.a, st.g * st.a);
    c = vec4<f32>(c.rgb - st.g, c.a);
    if (!alpha_pass(c.a)) {
        discard;
    }
    return c;
}
