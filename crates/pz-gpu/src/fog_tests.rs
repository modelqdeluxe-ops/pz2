//! The fog counted apart is the one the original paints row by row.

use super::*;
use pz_render::{FogDraw, FogRect, ScreenParams, Sprite};

const W: u32 = 1280;
const H: u32 = 720;

/// Smooth noise that repeats, one of its own per channel.
fn noise() -> Vec<u8> {
    const SIDE: usize = 256;
    let mut out = vec![0u8; SIDE * SIDE * 4];
    for channel in 0..4usize {
        let lattice = |cells: usize, x: usize, y: usize| {
            let mut h = ((x % cells) as u32).wrapping_mul(0x9E37_79B1) ^ ((y % cells) as u32).wrapping_mul(0x85EB_CA77) ^ ((channel * 7 + cells) as u32).wrapping_mul(0xC2B2_AE3D);
            h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
            f64::from((h ^ (h >> 13)) & 0xFFFF) / 65535.0
        };
        for y in 0..SIDE {
            for x in 0..SIDE {
                let mut v = 0.0;
                for (cells, weight) in [(8usize, 0.55), (16, 0.3), (32, 0.15)] {
                    let step = SIDE / cells;
                    let s = |a: usize| {
                        let t = (a % step) as f64 / step as f64;
                        t * t * (3.0 - 2.0 * t)
                    };
                    let (i, j, tx, ty) = (x / step, y / step, s(x), s(y));
                    let row = |j| lattice(cells, i, j) * (1.0 - tx) + lattice(cells, i + 1, j) * tx;
                    v += weight * (row(j) * (1.0 - ty) + row(j + 1) * ty);
                }
                out[(y * SIDE + x) * 4 + channel] = (v * 255.0) as u8;
            }
        }
    }
    out
}

/// How far the ground is at row `y`, nearer the lower it is.
fn ground(y: f32) -> f32 {
    0.6 - y / 32.0 * 0.001_443
}

/// The ground with walls on it, and two levels of rows of fog as the game
/// lays them, seen from `origin` in a buffer of `size`.
fn scene(noise: &pz_render::Texture, density: f32, zoom: f32) -> DrawList {
    let mut dl = DrawList::default();
    dl.cmds.extend([
        DrawCmd::OffscreenBegin { width: W, height: H },
        DrawCmd::Viewport { x: 0, y: 0, width: W, height: H },
        DrawCmd::DepthMask(true),
        DrawCmd::Clear(gl::COLOR_BUFFER_BIT | gl::DEPTH_BUFFER_BIT | gl::STENCIL_BUFFER_BIT),
        DrawCmd::GlEnable(gl::DEPTH_TEST),
        DrawCmd::DepthFunc(gl::LEQUAL),
    ]);
    let (w, h) = (W as f32 * zoom, H as f32 * zoom);
    dl.cmds.push(DrawCmd::Ortho { left: 0.0, right: w, bottom: h, top: 0.0, width: W, height: H });
    let mut block = |x: f32, y: f32, w: f32, h: f32, color: u32, z: f32| {
        let s = Sprite { texture: None, x: [x, x + w, x + w, x], y: [y, y, y + h, y + h], u: [0.0; 4], v: [0.0; 4], color: [color; 4], flipped: false };
        dl.cmds.push(DrawCmd::WorldSprite(s, WorldShader::Default { z }));
    };
    let mut y = 0.0;
    while y < h {
        block(0.0, y, w, 4.0, if (y / 4.0) as i32 % 8 == 0 { 0xFF40_6048 } else { 0xFF38_5040 }, ground(y));
        y += 4.0;
    }
    // Walls, poles and thin things: standing where their foot is.
    for (i, (x, wide)) in [(40.0, 130.0), (300.0, 6.0), (420.0, 200.0), (700.0, 12.0), (760.0, 90.0), (1010.0, 3.0), (1090.0, 150.0)].into_iter().enumerate() {
        for foot in [260.0 + i as f32 * 13.0, 610.0 - i as f32 * 17.0] {
            block(x, foot - 190.0, wide, 190.0, if i % 2 == 0 { 0xFF90_A0B8 } else { 0xFF20_2830 }, ground(foot) - 0.0004);
        }
    }
    let mut rects = Vec::new();
    for level in 0..2 {
        let lift = level as f32 * 192.0;
        let mut row = -4;
        while (row as f32) * 32.0 - lift < h + 160.0 {
            let foot = row as f32 * 32.0;
            let sy = foot - 160.0 - lift;
            let (bottom, z) = (ground(foot) - 0.0029 * (level + 1) as f32, level);
            let top = bottom - 0.0017;
            let offset = [0.3, 0.8, 0.0, 0.6, 0.3, 0.1, 0.5, 0.9, 0.2, 0.0, 0.7, 0.1, 0.4, 0.2, 0.5, 0.3, 0.8, 0.4, 0.9, 0.5, 0.8, 0.4, 0.7, 0.2, 0.0, 0.6, 0.1, 0.6, 0.9, 0.7][(row + 4) as usize % 30];
            rects.push(FogRect { pos: [-64.0, sy, w * 0.93, sy + 192.0], uv: [0.0, 0.0, 1.0, 1.0], depth: [top, top, bottom, bottom], offset, layer_alpha: if level == 0 { 1.0 } else { 0.5 }, z_layer: z });
            row += 1;
        }
    }
    dl.cmds.extend([
        DrawCmd::DepthMask(false),
        DrawCmd::DepthFunc(gl::LESS),
        DrawCmd::GlEnable(gl::BLEND),
        DrawCmd::BlendFunc(gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA),
        DrawCmd::ImprovedFog(Box::new(FogDraw {
            noise: Some(noise.clone()),
            screen: [w, h, zoom],
            texture_info: [0.0, 6.0, density, 2.0],
            world_offset: [5123.0, 2877.0, 0.0, 0.0],
            scaling: [40.0, 70.0, 1.0],
            color_info: [0.75, 0.8, 0.85, 1.0],
            param_info: [0.38, 0.24, 0.1, 1.25],
            camera: [0.0, 0.0, zoom],
            alpha: density,
            rects,
        })),
        DrawCmd::GlDisable(gl::DEPTH_TEST),
        DrawCmd::OffscreenEnd,
        DrawCmd::Viewport { x: 0, y: 0, width: W, height: H },
        DrawCmd::Ortho { left: 0.0, right: W as f32, bottom: H as f32, top: 0.0, width: W, height: H },
        DrawCmd::ScreenPass { x: 0.0, y: 0.0, w: W as f32, h: H as f32, tex: [0.0, 0.0, W as f32, H as f32], params: ScreenParams::default() },
    ]);
    dl
}

struct Difference {
    mean: f64,
    /// The same with its sign.
    lean: f64,
    /// What 99.9 % of the channels are under.
    most: u8,
    largest: u8,
}

fn difference(a: &[u8], b: &[u8]) -> Difference {
    let mut all: Vec<u8> = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).collect();
    all.sort_unstable();
    let lean = a.iter().zip(b).map(|(x, y)| f64::from(*y) - f64::from(*x)).sum::<f64>() / a.len() as f64;
    Difference { lean, mean: all.iter().map(|v| f64::from(*v)).sum::<f64>() / all.len() as f64, most: all[all.len() * 999 / 1000], largest: all[all.len() - 1] }
}

fn save(name: &str, pixels: &[u8]) {
    let Some(folder) = std::env::var_os("PZ_FOG_IMAGES") else { return };
    let mut out = format!("P6\n{W} {H}\n255\n").into_bytes();
    out.extend(pixels.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
    let _ = std::fs::write(std::path::Path::new(&folder).join(format!("{name}.ppm")), out);
}

#[test]
fn counted_apart_it_is_the_same_fog() {
    let Ok(mut g) = Gpu::new_headless(W, H) else { return };
    let mut tm = TextureManager::new();
    let noise = tm.texture_from_pixels("noise", 256, 256, noise(), 0);
    let mut draw = |old: bool, scale: f32, dl: &DrawList| {
        g.fog_as_ever = old;
        g.set_world_scale(scale);
        let clear = FrameParams { clear: Some([0.0, 0.0, 0.0, 1.0]), ..FrameParams::ui(W, H) };
        g.render_frame(&[(clear, dl)], &mut tm);
        let _ = g.read_pixels();
        let started = std::time::Instant::now();
        g.render_frame(&[(clear, dl)], &mut tm);
        assert!(g.error().is_none(), "{:?}", g.error());
        (g.read_pixels(), started.elapsed().as_secs_f64() * 1000.0)
    };
    let (_, none) = {
        let mut bare = scene(&noise, 0.5, 1.0);
        bare.cmds.retain(|c| !matches!(c, DrawCmd::ImprovedFog(_)));
        draw(true, 1.0, &bare)
    };
    eprintln!("without fog: {none:.1} ms");
    for (density, zoom, scale) in [(0.05, 1.0, 1.0), (0.4, 1.0, 1.0), (1.0, 1.0, 1.0), (0.6, 2.0, 1.0), (0.6, 1.0, 0.7), (0.6, 1.0, 0.701)] {
        let dl = scene(&noise, density, zoom);
        let (clear, _) = draw(true, scale, &scene(&noise, 0.0, zoom));
        let (old, before) = draw(true, scale, &dl);
        let (new, after) = draw(false, scale, &dl);
        let (much, d) = (difference(&clear, &old), difference(&old, &new));
        eprintln!("fog {density} zoom {zoom} scale {scale}: it changes {:.2} (most {}); mean {:.3}, 99.9 % under {}, largest {}; {before:.1} -> {after:.1} ms", much.mean, much.most, d.mean, d.most, d.largest);
        save(&format!("{density}-{zoom}-{scale}-old"), &old);
        save(&format!("{density}-{zoom}-{scale}-new"), &new);
        assert!(much.mean > 0.5, "there is fog to compare");
        // The original rounds to 8 bits after each row, a dozen times: the
        // thinner the fog, the more of its colour is that.
        let (mean, most) = if density < 0.1 { (2.0, 10) } else { (1.2, 8) };
        assert!(d.mean < mean && d.most <= most, "{density} {zoom} {scale}: {} {} {}", d.mean, d.most, d.largest);
        assert!(density < 0.1 || d.lean.abs() < 0.3, "one is denser than the other: {}", d.lean);
    }
}
