// AMD FidelityFX Super Resolution 3.1, the upscaler (`fsr.rs`).
//
// A translation to WGSL of the shaders of the FidelityFX SDK 1.1.4, for an
// image whose colours are the screen's and a camera without perspective:
// what follows says where it departs from them. Theirs is under this notice:
//
// Copyright (C) 2024 Advanced Micro Devices, Inc.
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files(the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and /or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions :
//
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
// THE SOFTWARE.

struct Params {
    // The sizes of the image drawn and of the screen.
    render: vec2<f32>,
    screen: vec2<f32>,
    // How far the geometry of this image and of the last one is moved.
    jitter: vec2<f32>,
    last_jitter: vec2<f32>,
    // Images until the jitter comes round.
    phases: f32,
    // 1 with nothing of use before this image.
    fresh: f32,
    // What `fs_sharpen` is multiplied by.
    sharp: f32,
    pad: f32,
};

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var linear: sampler;
@group(0) @binding(2) var color: texture_2d<f32>;
@group(0) @binding(3) var depth: texture_2d<f32>;
@group(0) @binding(4) var motion: texture_2d<f32>;
// Of each pixel, those of the nearest around it.
@group(0) @binding(5) var near_motion: texture_2d<f32>;
@group(0) @binding(6) var near_depth: texture_2d<f32>;
@group(0) @binding(7) var luma: texture_2d<f32>;
@group(0) @binding(8) var last_luma: texture_2d<f32>;
// How near what is drawn now was, where it was in the image before: 1 minus
// its depth, as the bits of a float.
@group(0) @binding(9) var<storage, read_write> before: array<atomic<u32>>;
@group(0) @binding(10) var<storage, read> was: array<u32>;
@group(0) @binding(11) var finer: texture_2d<f32>;
@group(0) @binding(12) var change_2: texture_2d<f32>;
@group(0) @binding(13) var change_4: texture_2d<f32>;
@group(0) @binding(14) var change_8: texture_2d<f32>;
@group(0) @binding(15) var change: texture_2d<f32>;
@group(0) @binding(16) var last_gathered: texture_2d<f32>;
@group(0) @binding(17) var masks: texture_2d<f32>;
@group(0) @binding(18) var locks: texture_2d<f32>;
@group(0) @binding(19) var last_lumas: texture_2d<f32>;
@group(0) @binding(20) var unstable: texture_2d<f32>;
@group(0) @binding(21) var history: texture_2d<f32>;

const EPSILON = 6.10e-05;
const FP16_MAX = 65504.0;

// Depths are of a camera without perspective: a level of a building is
// 0.0029 of them (`iso::LEVEL_DEPTH`), so a metre is about 0.001. What the
// original measures from the eye is measured here from 20 metres, wherever
// it is.
const METRES = 1000.0;
const AWAY = 20.0;
// `Ksep`, for half the diagonal of the image and that distance.
const SEPARATION = 1.37e-05 * AWAY;
// `ReconstructedDepthMvPxThreshold` at that distance, in 4K pixels.
const STILL = 0.35;

const LANCZOS_AVERAGE = 0.74 / 16.0;

fn clamp_load(at: vec2<i32>, size: vec2<f32>) -> vec2<i32> {
    return clamp(at, vec2<i32>(0), vec2<i32>(size) - 1);
}

fn inside(uv: vec2<f32>) -> bool {
    return all(uv >= vec2<f32>(0.0)) && all(uv <= vec2<f32>(1.0));
}

fn velocity(uv_motion: vec2<f32>) -> f32 {
    return length(uv_motion * vec2<f32>(3840.0, 2160.0));
}

fn part(a: f32, b: f32, none: f32) -> f32 {
    let m = max(a, b);
    return select(none, min(a, b) / m, m != 0.0);
}

fn to_ycocg(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(0.25 * c.r + 0.5 * c.g + 0.25 * c.b, 0.5 * c.r - 0.5 * c.b, -0.25 * c.r + 0.5 * c.g - 0.25 * c.b);
}

fn to_rgb(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(c.x + c.y - c.z, c.x + c.z, c.x - c.y - c.z);
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

// PrepareInputs.

struct Prepared {
    // From each pixel to where it was, as part of the image.
    @location(0) motion: vec2<f32>,
    @location(1) depth: f32,
    @location(2) luma: f32,
};

@fragment
fn fs_prepare(@builtin(position) pos: vec4<f32>) -> Prepared {
    let at = vec2<i32>(pos.xy);
    let size = vec2<i32>(p.render);
    var nearest = textureLoad(depth, at, 0).r;
    var from_px = at;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let q = at + vec2<i32>(x, y);
            if any(q < vec2<i32>(0)) || any(q >= size) {
                continue;
            }
            let d = textureLoad(depth, q, 0).r;
            if d < nearest {
                nearest = d;
                from_px = q;
            }
        }
    }
    var o: Prepared;
    o.motion = textureLoad(motion, from_px, 0).xy / p.render;
    o.depth = nearest;
    // The game's colours are the screen's: light is what they stand for. The
    // little added keeps the steps of the darkest from passing for changes.
    let light = pow(max(textureLoad(color, at, 0).rgb, vec3<f32>(0.0)), vec3<f32>(2.2));
    o.luma = dot(light, vec3<f32>(0.2126, 0.7152, 0.0722)) + 0.001;
    return o;
}

struct Four {
    base: vec2<i32>,
    weights: vec4<f32>,
};

const CORNERS = array<vec2<i32>, 4>(vec2<i32>(0, 0), vec2<i32>(1, 0), vec2<i32>(0, 1), vec2<i32>(1, 1));

fn four(uv: vec2<f32>) -> Four {
    let at = uv * p.render - 0.5;
    let f = fract(at);
    var o: Four;
    o.base = vec2<i32>(floor(at));
    o.weights = vec4<f32>((1.0 - f.x) * (1.0 - f.y), f.x * (1.0 - f.y), (1.0 - f.x) * f.y, f.x * f.y);
    return o;
}

// ReconstructPrevDepth: each pixel's depth, left where it was.
@compute @workgroup_size(8, 8)
fn cs_scatter(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = vec2<i32>(id.xy);
    let size = vec2<i32>(p.render);
    if any(at >= size) {
        return;
    }
    let to = textureLoad(near_motion, at, 0).xy;
    let near = 1.0 - textureLoad(near_depth, at, 0).r;
    let moves = select(vec2<f32>(0.0), to, velocity(to) > STILL);
    let s = four((vec2<f32>(at) + 0.5) / p.render + moves);
    for (var i = 0; i < 4; i++) {
        let q = s.base + CORNERS[i];
        if s.weights[i] > EPSILON * 10.0 && all(q >= vec2<i32>(0)) && all(q < size) {
            atomicMax(&before[q.y * size.x + q.x], bitcast<u32>(near));
        }
    }
}

// ComputeShadingChangePyramid: how much each pixel's light changed.

fn sorted(v: array<f32, 5>) -> array<f32, 5> {
    var s = v;
    var t: f32;
    t = min(s[0], s[3]); s[3] = max(s[0], s[3]); s[0] = t;
    t = min(s[1], s[4]); s[4] = max(s[1], s[4]); s[1] = t;
    t = min(s[0], s[2]); s[2] = max(s[0], s[2]); s[0] = t;
    t = min(s[1], s[3]); s[3] = max(s[1], s[3]); s[1] = t;
    t = min(s[0], s[1]); s[1] = max(s[0], s[1]); s[0] = t;
    t = min(s[2], s[4]); s[4] = max(s[2], s[4]); s[2] = t;
    t = min(s[1], s[2]); s[2] = max(s[1], s[2]); s[1] = t;
    t = min(s[3], s[4]); s[4] = max(s[3], s[4]); s[3] = t;
    t = min(s[2], s[3]); s[3] = max(s[2], s[3]); s[2] = t;
    return s;
}

fn least_difference(now: array<f32, 5>, then: array<f32, 5>) -> f32 {
    var a = 0;
    var b = 0;
    var s0 = now;
    var s1 = then;
    var least = FP16_MAX - 1.0;
    for (var i = 0; i < 5 && least < FP16_MAX; i++) {
        let x = s0[a];
        let y = s1[b];
        var d = x - y;
        if abs(d) > EPSILON {
            d = sign(d) * (1.0 - part(x, y, 0.0));
            least = select(least, d, abs(d) < abs(least));
            if x < y { a++; } else { b++; }
        } else {
            least = FP16_MAX;
        }
    }
    return select(0.0, least, least < FP16_MAX - 1.0);
}

const CROSS = array<vec2<i32>, 5>(vec2<i32>(0, 0), vec2<i32>(-1, 0), vec2<i32>(1, 0), vec2<i32>(0, -1), vec2<i32>(0, 1));

fn difference(at: vec2<i32>) -> f32 {
    let uv = (vec2<f32>(at) + 0.5) / p.render;
    let then_uv = uv + p.last_jitter / p.render + textureLoad(near_motion, at, 0).xy;
    if !inside(then_uv) {
        return 0.0;
    }
    let now_at = vec2<i32>(floor(uv * p.render + p.jitter));
    let then_at = vec2<i32>(floor(then_uv * p.render));
    var now: array<f32, 5>;
    var then: array<f32, 5>;
    for (var i = 0; i < 5; i++) {
        now[i] = textureLoad(luma, clamp_load(now_at + CROSS[i], p.render), 0).r;
        then[i] = textureLoad(last_luma, clamp_load(then_at + CROSS[i], p.render), 0).r;
    }
    return least_difference(sorted(now), sorted(then));
}

// The first level of it: the mean of four, and of their signs.
@fragment
fn fs_difference(@builtin(position) pos: vec4<f32>) -> @location(0) vec2<f32> {
    let at = vec2<i32>(pos.xy) * 2;
    var o = vec2<f32>(0.0);
    for (var i = 0; i < 4; i++) {
        let d = difference(clamp_load(at + CORNERS[i], p.render));
        o += vec2<f32>(d, sign(d));
    }
    return o * 0.25;
}

@fragment
fn fs_half(@builtin(position) pos: vec4<f32>) -> @location(0) vec2<f32> {
    let at = vec2<i32>(pos.xy) * 2;
    let size = vec2<f32>(textureDimensions(finer));
    var o = vec2<f32>(0.0);
    for (var i = 0; i < 4; i++) {
        o += textureLoad(finer, clamp_load(at + CORNERS[i], size), 0).xy;
    }
    return o * 0.25;
}

// ShadingChange.
@fragment
fn fs_change(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = pos.xy / vec2<f32>(textureDimensions(change_2)) + p.jitter / p.render;
    let a = textureSampleLevel(change_2, linear, uv, 0.0).xy;
    let b = textureSampleLevel(change_4, linear, uv, 0.0).xy;
    let c = textureSampleLevel(change_8, linear, uv, 0.0).xy;
    return vec4<f32>(saturate(max(abs(a.x * a.y), max(abs(b.x * b.y), abs(c.x * c.y)))));
}

// PrepareReactivity.

struct Reactive {
    // How little to trust the image before, what was hidden in it, how much
    // the light changed, and how many images are gathered.
    @location(0) masks: vec4<f32>,
    @location(1) gathered: f32,
    @location(2) lock: f32,
};

fn metres(d: f32) -> f32 {
    return d * METRES;
}

// What is seen now and something nearer covered in the image before.
fn uncovered(uv: vec2<f32>, to: vec2<f32>, now: f32) -> f32 {
    let moves = select(vec2<f32>(0.0), to, velocity(to) > STILL);
    let s = four(uv + moves);
    var covered = 0.0;
    var weights = 0.0;
    for (var i = 0; i < 4; i++) {
        let q = clamp_load(s.base + CORNERS[i], p.render);
        if s.weights[i] > EPSILON * 10.0 {
            let then = metres(1.0 - bitcast<f32>(was[q.y * i32(p.render.x) + q.x]));
            let behind = now - then;
            if behind <= 1.0e-4 {
                return 0.0;
            }
            covered += saturate(SEPARATION * length(p.render * 0.5) / behind) * s.weights[i];
            weights += s.weights[i];
        }
    }
    return select(0.0, saturate(1.0 - covered / weights), weights > 0.0);
}

// Where it was, something that moves otherwise is now.
fn divergence(uv: vec2<f32>, to: vec2<f32>, now: f32) -> f32 {
    let fast = velocity(to);
    if fast == 0.0 {
        return 0.0;
    }
    let q = vec2<i32>((uv + to) * p.render);
    if any(q < vec2<i32>(0)) || any(q >= vec2<i32>(p.render)) {
        return 0.0;
    }
    let there = metres(textureLoad(near_depth, q, 0).r);
    let other = velocity(textureLoad(near_motion, q, 0).xy);
    return (1.0 - saturate(other / fast)) * part(there + AWAY, now + AWAY, 0.0) * saturate(fast / 10.0);
}

const RING = array<vec2<i32>, 8>(
    vec2<i32>(-1, -1), vec2<i32>(0, -1), vec2<i32>(1, -1), vec2<i32>(-1, 0),
    vec2<i32>(1, 0), vec2<i32>(-1, 1), vec2<i32>(0, 1), vec2<i32>(1, 1));

// Something a pixel wide: what is not like it is all lighter, or all darker.
fn thin(at: vec2<i32>) -> f32 {
    let centre = textureLoad(luma, at, 0).r;
    var around: array<f32, 8>;
    var low = centre;
    var high = centre;
    for (var i = 0; i < 8; i++) {
        around[i] = textureLoad(luma, clamp_load(at + RING[i], p.render), 0).r;
        low = min(low, around[i]);
        high = max(high, around[i]);
    }
    if high <= low {
        return 0.0;
    }
    var alike = 1u;
    var other_low = 3.4e38;
    var other_high = 0.0;
    for (var i = 0; i < 8; i++) {
        if abs(around[i] - centre) / (high - low) < 0.9 {
            alike |= 2u << u32(i);
        } else {
            other_low = min(other_low, around[i]);
            other_high = max(other_high, around[i]);
        }
    }
    if centre <= other_high && centre >= other_low {
        return 0.0;
    }
    // Part of a block of four.
    let blocks = vec4<u32>(0x17u, 0x2Du, 0xD1u, 0x1A1u);
    if any((vec4<u32>(alike) & blocks) == blocks) {
        return 0.0;
    }
    return 1.0 - low / high;
}

@fragment
fn fs_react(@builtin(position) pos: vec4<f32>) -> Reactive {
    let at = vec2<i32>(pos.xy);
    let uv = pos.xy / p.render;
    let to = textureLoad(near_motion, at, 0).xy;
    let now = metres(textureLoad(near_depth, at, 0).r);
    let hidden = uncovered(uv, to, now);
    let changed = saturate(textureSampleLevel(change, linear, uv - p.jitter / p.render, 0.0).r);

    var gathered = 0.0;
    if inside(uv + to) && p.fresh == 0.0 {
        gathered = saturate(textureSampleLevel(last_gathered, linear, uv + to, 0.0).r);
    }
    gathered = mix(gathered, 0.0, changed);
    gathered = mix(gathered, min(-1.0 / 3.0, gathered), hidden);
    gathered *= f32(round(gathered * 100.0) > 1.0);

    var o: Reactive;
    o.masks = vec4<f32>(divergence(uv, to, now), hidden, changed, gathered);
    o.gathered = saturate(gathered + 1.0 / 3.0);
    let lock = thin(at);
    o.lock = select(0.0, lock, lock > 0.01);
    return o;
}

// LumaInstability: light that comes and goes with the jitter.

struct Instability {
    @location(0) lumas: vec4<f32>,
    @location(1) unstable: f32,
};

@fragment
fn fs_instability(@builtin(position) pos: vec4<f32>) -> Instability {
    var o: Instability;
    let to = textureLoad(near_motion, vec2<i32>(pos.xy), 0).xy;
    let now_uv = (pos.xy + p.jitter) / p.render;
    let then_uv = (pos.xy + p.last_jitter) / p.render + to;
    if !inside(then_uv) || p.fresh > 0.0 {
        return o;
    }
    let m = saturate(textureSampleLevel(masks, linear, now_uv, 0.0));
    if m.w <= 0.9 {
        return o;
    }
    let now = textureSampleLevel(luma, linear, now_uv, 0.0).r;
    let then = textureSampleLevel(last_lumas, linear, then_uv, 0.0);
    let first = part(now, then.x, 1.0);
    var most = first;
    if first < 1.0 {
        for (var i = 1; i < 4; i++) {
            if sign(now - then.x) == sign(now - then[i]) {
                most = max(most, part(now, then[i], 0.0));
            }
        }
    }
    o.lumas = vec4<f32>(now, then.xyz);
    let slow = 1.0 - saturate(velocity(to) / 20.0);
    o.unstable = f32(most > first && then.z != 0.0) * slow * (1.0 - m.x) * (1.0 - m.y) * (1.0 - m.z);
    return o;
}

// Accumulate. The colours stay the screen's all along: the game mixes them
// so, and so they need no tone mapping.

fn lanczos2(x: f32) -> f32 {
    let a = min(abs(x), 2.0) * 3.141592653589793;
    if a < 0.0002 {
        return 1.0;
    }
    return sin(a) / a * sin(0.5 * a) / (0.5 * a);
}

fn lanczos2_approx(squared: f32) -> f32 {
    let x2 = min(squared, 4.0);
    let a = 2.0 / 5.0 * x2 - 1.0;
    let b = 1.0 / 4.0 * x2 - 1.0;
    return (25.0 / 16.0 * a * a - (25.0 / 16.0 - 1.0)) * (b * b);
}

fn sample_history(uv: vec2<f32>) -> vec4<f32> {
    let at = uv * p.screen - 0.5;
    let f = fract(at);
    let base = vec2<i32>(floor(clamp(at, vec2<f32>(0.0), p.screen - 1.0)));
    let wx = vec4<f32>(lanczos2(-1.0 - f.x), lanczos2(-f.x), lanczos2(1.0 - f.x), lanczos2(2.0 - f.x));
    let wy = vec4<f32>(lanczos2(-1.0 - f.y), lanczos2(-f.y), lanczos2(1.0 - f.y), lanczos2(2.0 - f.y));
    var sum = vec4<f32>(0.0);
    var low = vec4<f32>(3.4e38);
    var high = vec4<f32>(-3.4e38);
    for (var y = 0; y < 4; y++) {
        var row = vec4<f32>(0.0);
        for (var x = 0; x < 4; x++) {
            let s = textureLoad(history, clamp_load(base + vec2<i32>(x - 1, y - 1), p.screen), 0);
            row += s * wx[x];
            if (x == 1 || x == 2) && (y == 1 || y == 2) {
                low = min(low, s);
                high = max(high, s);
            }
        }
        sum += row * wy[y];
    }
    sum /= (wx.x + wx.y + wx.z + wx.w) * (wy.x + wy.y + wy.z + wy.w);
    return clamp(sum, low, high);
}

// The lock of the pixel drawn that falls in this one of the screen.
fn new_lock(at: vec2<f32>) -> f32 {
    let ratio = p.render / p.screen;
    let q = ceil(at * ratio - 0.5 + p.jitter);
    if any(q >= (at + 1.0) * ratio - 0.5 + p.jitter) || any(q < vec2<f32>(0.0)) || any(q >= p.render) {
        return 0.0;
    }
    return textureLoad(locks, vec2<i32>(q), 0).r;
}

@fragment
fn fs_accumulate(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = pos.xy / p.screen;
    let ratio = p.render / p.screen;
    let to = textureLoad(near_motion, vec2<i32>(uv * p.render), 0).xy;
    let fast = velocity(to);
    let then_uv = uv + to;
    let known = inside(then_uv) && p.fresh == 0.0;
    let m = saturate(textureSampleLevel(masks, linear, uv + p.jitter / p.render, 0.0));
    let reactive = m.x;
    let hidden = m.y;
    let changed = m.z;
    let gathered = m.w * f32(round(m.w * 100.0) > 1.0);

    var old = vec3<f32>(0.0);
    var lock = 0.0;
    if known {
        let h = sample_history(then_uv);
        old = to_ycocg(h.rgb);
        lock = h.a;
    }

    // UpdateLockStatus.
    let fades = max(changed, max(reactive, hidden));
    lock = max(0.0, lock - fades * 2.0);
    let held = saturate(lock - 1.0);
    lock = min(lock + new_lock(floor(pos.xy)) * (1.0 - reactive), 2.0);
    lock = max(0.0, lock - 0.1 / p.phases * (1.0 - fades));
    lock *= f32(inside(uv - to));

    // ComputeBaseAccumulationWeight.
    var old_weight = min(gathered, mix(gathered, 0.15, saturate(fast / 0.5)));

    // ComputeUpsampledColorAndWeight.
    let first = gathered == 0.0;
    let source = pos.xy * ratio;
    let source_px = vec2<i32>(floor(source));
    let centre = vec2<f32>(source_px) + 0.5 - p.jitter;
    let aside = centre - source;
    let corner = select(vec2<i32>(-1), vec2<i32>(-2), aside > vec2<f32>(0.0));
    let flip = aside > vec2<f32>(0.0);
    let widest = min(1.99, 1.0 / ratio.x);
    let narrow = max(1.0, (1.0 + widest) * 0.3);
    let bias = mix(narrow, widest, min(1.0 - hidden * 0.5, min(1.0 - changed, saturate(old_weight * 5.0))));
    var now_color = vec3<f32>(0.0);
    var now_weight = 0.0;
    var mean = vec3<f32>(0.0);
    var squares = vec3<f32>(0.0);
    var mean_weight = 0.0;
    var low = vec3<f32>(3.4e38);
    var high = vec3<f32>(-3.4e38);
    for (var row = 0; row < 3; row++) {
        for (var col = 0; col < 3; col++) {
            let step = corner + select(vec2<i32>(col, row), 3 - vec2<i32>(col, row), flip);
            let q = source_px + step;
            let within = clamp_load(q, p.render);
            let c = to_ycocg(textureLoad(color, within, 0).rgb);
            let on = f32(all(q == within));
            let d = aside + vec2<f32>(step);
            let far = dot(d, d);
            let w = on * lanczos2_approx(far * bias * bias);
            now_color += c * w;
            now_weight += w;
            let b = on * exp(-2.3 * far);
            mean += c * b;
            squares += c * c * b;
            mean_weight += b;
            low = min(low, c);
            high = max(high, c);
        }
    }
    mean_weight = select(1.0, mean_weight, mean_weight > 1.0e-30);
    mean /= mean_weight;
    let spread = sqrt(abs(squares / mean_weight - mean * mean));
    if now_weight > EPSILON && !first {
        now_color = clamp(now_color / now_weight, low, high);
        now_weight *= LANCZOS_AVERAGE;
    } else {
        now_color = mean;
        now_weight = select(0.0, 1.0, first);
    }
    if first {
        old_weight = 0.0;
    }

    // RectifyHistory: what the image before says is kept near what this one
    // does. From this far, distance asks for nothing.
    let doubt = max(saturate(fast / 20.0), max(1.0 - gathered, max(sqrt(reactive), changed)));
    let box = spread * vec3<f32>(1.7, 1.0, 1.0) * mix(3.0, 1.0, doubt);
    let off = (old - mean) / max(box, vec3<f32>(1.193e-7));
    if length(off) > 1.0 {
        let near = normalize(off) * box + mean;
        let steady = textureSampleLevel(unstable, linear, uv, 0.0).r;
        old = mix(near, old, saturate(max(steady, held) * gathered * (1.0 - hidden)));
    }

    // Accumulate.
    old_weight = max(EPSILON, old_weight * f32(old_weight > EPSILON) + now_weight);
    let mixed = to_rgb(mix(old, now_color, saturate(now_weight / old_weight)));
    return vec4<f32>(clamp(mixed, vec3<f32>(0.0), vec3<f32>(1.0)), lock);
}

// RCAS (FidelityFX Super Resolution 1).
@fragment
fn fs_sharpen(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let at = vec2<i32>(pos.xy);
    let e = textureLoad(history, at, 0).rgb;
    let b = textureLoad(history, clamp_load(at + vec2<i32>(0, -1), p.screen), 0).rgb;
    let d = textureLoad(history, clamp_load(at + vec2<i32>(-1, 0), p.screen), 0).rgb;
    let f = textureLoad(history, clamp_load(at + vec2<i32>(1, 0), p.screen), 0).rgb;
    let h = textureLoad(history, clamp_load(at + vec2<i32>(0, 1), p.screen), 0).rgb;
    let low = min(min(b, d), min(f, h));
    let high = max(max(b, d), max(f, h));
    let to_black = low / max(4.0 * high, vec3<f32>(EPSILON));
    let to_white = (1.0 - high) / min(4.0 * low - 4.0, vec3<f32>(-EPSILON));
    let lobes = max(-to_black, to_white);
    let lobe = max(-0.1875, min(max(lobes.r, max(lobes.g, lobes.b)), 0.0)) * p.sharp;
    return vec4<f32>((lobe * (b + d + f + h) + e) / (4.0 * lobe + 1.0), 1.0);
}
