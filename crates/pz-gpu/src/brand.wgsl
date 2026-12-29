// Our own picture while the game starts. Three claws rip the dark, and the
// mark comes out through the rips; blood runs down it; its name flickers on
// like a bad tube. From then on it beats like a heart, drips, and the name
// fails now and then, for as long as the start takes. Spores rise behind.

struct Now {
    size: vec2<f32>,
    time: f32,
    done: f32,
    // How much of the picture shows.
    shown: f32,

};

@group(0) @binding(0) var<uniform> now: Now;
@group(0) @binding(1) var sheet: texture_2d<f32>;
@group(0) @binding(2) var smooth_in: sampler;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i32(i & 1u) * 4 - 1), f32(i32(i & 2u) * 2 - 1), 0.0, 1.0);
}

fn random(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(0.1031, 0.1127));
    let d = dot(q, q.yx + 33.33);
    return fract((q.x + d) * (q.y + d) * 7.13);
}

// What the sheet has at `at`, of a piece of it (corner and size, in pixels
// of 1024) put on `place` (corner and size, in pixels of the window).
fn piece(at: vec2<f32>, from_: vec4<f32>, place: vec4<f32>) -> vec4<f32> {
    let p = (at - place.xy) / place.zw;
    let inside = step(0.0, p.x) * step(p.x, 1.0) * step(0.0, p.y) * step(p.y, 1.0);
    let uv = (from_.xy + clamp(p, vec2<f32>(0.0), vec2<f32>(1.0)) * from_.zw) / 1024.0;
    return textureSampleLevel(sheet, smooth_in, uv, max(log2(from_.z / place.z), 0.0)) * inside;
}

fn over(under: vec3<f32>, on: vec4<f32>) -> vec3<f32> {
    return under * (1.0 - on.a) + on.rgb;
}

fn embers(at: vec2<f32>, unit: f32) -> f32 {
    var sum = 0.0;
    for (var layer = 0; layer < 2; layer++) {
        let k = f32(layer);
        let cell = unit * (0.11 + 0.07 * k);
        let rise = now.time * unit * (0.030 + 0.022 * k);
        let p = vec2<f32>(at.x + sin(now.time * 0.35 + at.y / unit * 3.0) * unit * 0.01, at.y + rise) / cell;
        let id = floor(p) + vec2<f32>(k * 57.0, 0.0);
        let r = random(id);
        let middle = vec2<f32>(0.2 + 0.6 * random(id + 7.0), 0.2 + 0.6 * random(id + 13.0));
        let d = length(fract(p) - middle) * cell / (unit * 0.0016 * (1.0 + k));
        let alive = 0.5 + 0.5 * sin(now.time * (1.0 + r) + r * 40.0);
        sum += step(0.62, r) * alive * exp(-d * d);
    }
    return sum;
}

// 0 before `a`, 1 after `b`; slow to settle.
fn settle(a: f32, b: f32) -> f32 {
    let x = 1.0 - clamp((now.time - a) / (b - a), 0.0, 1.0);
    return 1.0 - x * x * x;
}

fn uneven(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let above = mix(random(i), random(i + vec2<f32>(1.0, 0.0)), u.x);
    let below = mix(random(i + vec2<f32>(0.0, 1.0)), random(i + 1.0), u.x);
    return mix(above, below, u.y);
}

// How far a point is from the stretch between two others, and how far along
// it, of 1.
fn from_line(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> vec2<f32> {
    let ab = b - a;
    let s = clamp(dot(p - a, ab) / dot(ab, ab), 0.0, 1.0);
    return vec2<f32>(length(p - a - ab * s), s);
}

// A tube that is about to go: 0 dark, 1 lit.
fn tube(from_: f32, lit_at: f32) -> f32 {
    let t = now.time;
    if (t < from_) { return 0.0; }
    let tick = random(vec2<f32>(floor(t * 24.0), from_ * 10.0));
    if (t < lit_at) { return 0.9 * step(1.0 - (t - from_) / (lit_at - from_) * 0.8, tick); }
    // Now and then it fails for a moment.
    let turn = fract((t - lit_at) / 3.7) * 3.7;
    return 1.0 - 0.75 * step(3.38, turn) * step(0.45, tick);
}

// A drop that grows at the end of a trickle, lets go and falls: how much of
// the point it covers.
fn fallen(p: vec2<f32>, tip: vec2<f32>, r: f32, every: f32, late: f32) -> f32 {
    let t = now.time - 1.75 - late;
    let k = fract(t / every);
    let grown = smoothstep(0.0, 0.45, k);
    let fall = max(k - 0.5, 0.0) * every;
    let q = p - tip - vec2<f32>(0.0, r * grown * 0.6 + 260.0 * fall * fall);
    let long = 1.0 + min(fall * 1.6, 0.9);
    let d = length(vec2<f32>(q.x * (1.0 + 0.35 * step(q.y, 0.0) * -q.y / r), q.y / long)) - r * grown;
    let gone = 1.0 - smoothstep(0.30, 0.52, fall);
    return (1.0 - smoothstep(-0.7, 0.7, d)) * gone * step(0.0, t) * step(0.02, grown);
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let at = pos.xy;
    let unit = min(now.size.y, now.size.x * 0.62);
    let centre = now.size * 0.5;
    let green = vec3<f32>(0.62, 0.95, 0.22);
    let moss = vec3<f32>(0.16, 0.50, 0.10);
    let blood = vec3<f32>(0.80, 0.07, 0.08);

    // Two beats close together and a rest, once it is whole.
    let beat_at = fract(max(now.time - 1.3, 0.0) / 1.5) * 1.5;
    let beat = (exp(-pow((beat_at - 0.10) * 13.0, 2.0)) + 0.65 * exp(-pow((beat_at - 0.36) * 12.0, 2.0))) * step(1.3, now.time);

    // Each blow of the claws shakes it.
    var blow = 0.0;
    for (var i = 0; i < 3; i++) {
        let t = now.time - 0.20 - 0.13 * f32(i);
        blow += step(0.0, t) * exp(-t * 11.0);
    }
    let shake = vec2<f32>(sin(now.time * 97.0), cos(now.time * 83.0)) * blow * 0.009 * unit;

    // Night, sick and green behind the mark, red near the ground.
    let mark = vec2<f32>(0.70, 0.574) * unit * (1.0 + 0.020 * beat);
    let mark_y = centre.y - unit * 0.105;
    let near = length((at - vec2<f32>(centre.x, mark_y)) / unit / vec2<f32>(1.35, 1.0));
    let ground = at.y / now.size.y;
    let lit = settle(0.3, 1.2);
    var c = vec3<f32>(0.010, 0.014, 0.012) + vec3<f32>(0.030, 0.070, 0.016) * lit * (0.75 + 0.75 * beat) * exp(-near * near * 7.0);
    c += vec3<f32>(0.070, 0.006, 0.006) * lit * pow(ground, 5.0) * (1.0 + 0.5 * beat);
    c += mix(green, blood, ground * ground) * embers(at, unit) * 0.40 * lit * smoothstep(0.1, 1.0, ground);

    // The rips: `open` is how far from the nearest one the dark has gone.
    let place = vec4<f32>(centre.x - mark.x * 0.5 + shake.x, mark_y - mark.y * 0.5 + shake.y, mark.x, mark.y);
    let p = (at - place.xy) / mark;
    let q = p * vec2<f32>(421.0, 345.0);
    let rough = (uneven(q / 9.0) - 0.5) * 16.0 + (uneven(q / 2.7) - 0.5) * 5.0;
    var claws = 0.0;
    var open = -1000.0;
    for (var i = 0; i < 3; i++) {
        let k = f32(i);
        let a = vec2<f32>(236.0 + 122.0 * k, -70.0 + 14.0 * k);
        let b = vec2<f32>(-42.0 + 122.0 * k, 292.0 + 34.0 * k);
        let t = now.time - 0.17 - 0.13 * k;
        let to = mix(a, b, clamp(t / 0.10, 0.001, 1.0));
        // A little bent, as the arm that gives it.
        let l = from_line(q + vec2<f32>(sin((q.y + 70.0) / 365.0 * 3.14159) * -16.0, 0.0), a, to);
        let thick = 5.5 * sqrt(max(sin(clamp(l.y, 0.0, 1.0) * 3.14159), 0.0)) + 0.4;
        let left = step(0.0, t) * (1.0 - smoothstep(0.10, 0.75, t));
        claws += ((1.0 - smoothstep(thick - 1.5, thick + 1.5, l.x + rough * 0.12)) + 0.30 * exp(-l.x * l.x / 900.0)) * left;
        let wide = max(t - 0.10, 0.0);
        open = max(open, 330.0 * wide * wide + 24.0 * step(0.001, wide) - l.x);
    }
    let drawn = smoothstep(-1.5, 1.5, open + rough);
    let rim = exp(-pow((open + rough) / 5.0, 2.0)) * (1.0 - smoothstep(0.7, 1.1, now.time));

    // The mark, as much as the rips let see; the red of it runs down later.
    var m = piece(at, vec4<f32>(0.0, 0.0, 800.0, 656.0), place);
    if (m.r > m.g) {
        let down = 105.0 + 245.0 * settle(0.62, 1.9);
        let wavy = (uneven(vec2<f32>(q.x / 11.0, 3.0)) - 0.5) * 46.0 * (1.0 - smoothstep(1.2, 1.9, now.time));
        m *= 1.0 - smoothstep(down - 1.5, down + 1.5, q.y + wavy);
        // Wet: a glint that goes with the beat.
        m = vec4<f32>(m.rgb * (1.0 + 0.35 * beat), m.a);
    } else {
        m = vec4<f32>(m.rgb * (0.92 + 0.22 * beat), m.a) * drawn;
        m = vec4<f32>(m.rgb + vec3<f32>(0.75, 0.95, 0.55) * rim * m.a, m.a);
    }
    c = over(c, m);
    c += vec3<f32>(0.80, 1.0, 0.55) * claws;

    // The blood that lets go.
    let wet = max(max(fallen(q, vec2<f32>(210.0, 326.0), 6.2, 2.6, 0.0), fallen(q, vec2<f32>(146.0, 275.0), 5.2, 3.4, 0.7)),
        max(fallen(q, vec2<f32>(302.0, 244.0), 4.8, 4.1, 1.5), fallen(q, vec2<f32>(243.0, 274.0), 4.2, 3.7, 2.4)));
    c = mix(c, vec3<f32>(0.42, 0.018, 0.030), wet);

    // Its name, a bad tube; the Z is another, and lights later.
    let name_w = unit * 0.82;
    let name = vec4<f32>(centre.x - name_w * 0.5, centre.y + unit * 0.205, name_w, name_w * 100.0 / 1024.0);
    let of_z = step(895.0 / 1024.0, (at.x - name.x) / name_w);
    let on_now = mix(tube(0.75, 1.35), tube(1.05, 1.60), of_z);
    let n = piece(at, vec4<f32>(0.0, 700.0, 1024.0, 100.0), name);
    c = over(c, vec4<f32>(n.rgb * on_now, n.a * min(on_now * 1.4, 1.0)));
    let off_name = (at - name.xy - name.zw * vec2<f32>(0.937, 0.5)) / unit;
    c += green * 0.10 * tube(1.05, 1.60) * exp(-dot(off_name, off_name) * 190.0);

    // The bar: how much is done, with a lit end.
    let bar_w = unit * 0.70;
    let bar_h = max(unit * 0.0055, 3.0);
    let bar = vec2<f32>(centre.x - bar_w * 0.5, centre.y + unit * 0.362);
    let b = at - bar;
    let on = step(0.0, b.x) * step(b.x, bar_w) * step(0.0, b.y) * step(b.y, bar_h);
    let full = bar_w * now.done;
    let filled = step(b.x, full);
    let to_end = (b.x - full) / unit;
    let flow = 0.85 + 0.15 * sin(b.x / unit * 40.0 - now.time * 5.0);
    c = mix(c, mix(vec3<f32>(0.10, 0.105, 0.10), mix(moss, green, clamp(b.x / max(full, 1.0), 0.0, 1.0)) * flow, filled), on);
    let off = (b.y - bar_h * 0.5) / unit;
    c += green * (0.5 + 0.25 * beat) * exp(-(to_end * to_end * 1800.0 + off * off * 9000.0)) * step(0.001, full);

    // And the number, over the right end of the bar.
    let whole = i32(clamp(now.done, 0.0, 1.0) * 100.0 + 0.5);
    let digit = vec2<f32>(64.0, 96.0) * unit * 0.00032;
    let digits = select(select(1, 2, whole > 9), 3, whole > 99);
    var x = bar.x + bar_w - digit.x * f32(digits + 1);
    var of_ten = select(select(1, 10, digits > 1), 100, digits > 2);
    var numbers = 0.0;
    for (var i = 0; i <= digits; i++) {
        var which = 10;
        if (i < digits) {
            which = (whole / of_ten) % 10;
            of_ten = max(of_ten / 10, 1);
        }
        numbers += piece(at, vec4<f32>(f32(which) * 64.0, 860.0, 64.0, 96.0), vec4<f32>(x, bar.y - digit.y * 1.25, digit.x, digit.y)).a;
        x += digit.x;
    }
    c = mix(c, vec3<f32>(0.75, 0.765, 0.72), clamp(numbers, 0.0, 1.0));

    // Not a flat dark: without this, bands show in it.
    c += (random(at + fract(now.time) * 91.0) - 0.5) / 255.0;
    return vec4<f32>(max(c, vec3<f32>(0.0)) * now.shown, 1.0);
}
