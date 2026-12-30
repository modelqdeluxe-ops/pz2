//! The images in between against the ones drawn for real at that moment: the
//! same world with the camera, the characters and the zoom part of the way.

use super::temporal_tests::{body, frame, hash, World, H, W};
use super::*;
use pz_render::Rgba;

fn gpu() -> Option<Gpu> {
    Gpu::new_headless(W, H).map_err(|e| eprintln!("skipped: {e}")).ok()
}

/// The world `t` of the way from `a` to `b`.
fn halfway(a: &World, b: &World, t: f32) -> World {
    let mix = |a: f32, b: f32| if a == b { a } else { a + (b - a) * t };
    World {
        camera: std::array::from_fn(|i| mix(a.camera[i], b.camera[i])),
        zoom: mix(a.zoom, b.zoom),
        movers: a.movers.iter().zip(&b.movers).map(|(a, b)| (a.0, std::array::from_fn(|i| mix(a.1[i], b.1[i])))).collect(),
    }
}

fn params() -> FrameParams {
    FrameParams { clear: Some([0.0, 0.0, 0.0, 1.0]), ..FrameParams::ui(W, H) }
}

/// `w` drawn by a renderer that generates nothing.
fn plain(w: &World) -> Vec<u8> {
    let mut g = gpu().unwrap();
    g.render_frame(&[(params(), &frame(w, &body()))], &mut TextureManager::new());
    g.read_pixels()
}

/// Draws `w`; the image drawn and those made before it.
fn draw(g: &mut Gpu, w: &World) -> (Vec<u8>, Vec<Vec<u8>>) {
    g.render_frame(&[(params(), &frame(w, &body()))], &mut TextureManager::new());
    assert!(g.error().is_none(), "{:?}", g.error());
    (g.read_pixels(), g.read_generated())
}

/// How many pixels of `a` are not `b`'s, by more than the rounding of a
/// colour, and how far off they are on average.
fn wrong(a: &[u8], b: &[u8]) -> (usize, f64) {
    let off: Vec<u32> = a.chunks_exact(4).zip(b.chunks_exact(4)).map(|(a, b)| (0..3).map(|i| u32::from(a[i].abs_diff(b[i]))).max().unwrap_or(0)).filter(|&d| d > 1).collect();
    (off.len(), off.iter().map(|&d| f64::from(d)).sum::<f64>() / off.len().max(1) as f64)
}

/// Some twenty characters, each with steps of its own, over a camera that
/// follows one of them.
fn street(by: [f32; 2], zoom: [f32; 2]) -> [World; 2] {
    let camera = [900.0, 500.0];
    let middle = [camera[0] + W as f32 / 2.0 * zoom[0], camera[1] + H as f32 / 2.0 * zoom[0]];
    let mut movers = vec![(1, middle, by)];
    for i in 0..20 {
        let r = |k: i32| hash(i, k, 99);
        let at = [camera[0] + r(0) * W as f32 * zoom[0], camera[1] + r(1) * H as f32 * zoom[0]];
        movers.push((i as u64 + 2, at, [r(2) * 12.0 - 6.0, r(3) * 9.0 - 4.5]));
    }
    // And one that crosses fast, as a car does.
    movers.push((40, [camera[0] + 40.0, camera[1] + 200.0], [60.0, -22.0]));
    let world = |t: f32, camera: [f32; 2], zoom: f32| World { camera, zoom, movers: movers.iter().map(|&(id, at, by)| (id, std::array::from_fn(|i| at[i] + by[i] * t))).collect() };
    let about = |i: usize, side: u32| camera[i] + by[i] + side as f32 / 2.0 * (zoom[0] - zoom[1]);
    [world(0.0, camera, zoom[0]), world(1.0, [about(0, W), about(1, H)], zoom[1])]
}

#[test]
fn an_image_in_between_is_the_one_that_would_be_drawn_then() {
    let Some(mut g) = gpu() else { return };
    // The camera moves by whole pixels in each of the images.
    let [a, b] = street([16.0, -8.0], [1.0; 2]);
    g.rehearse(None, 4);
    assert!(draw(&mut g, &a).1.is_empty(), "nothing comes before the first frame");
    let (drawn, made) = draw(&mut g, &b);
    assert!(drawn == plain(&b), "the drawn frame changed");
    assert_eq!(made.len(), 3);
    for (i, made) in made.iter().enumerate() {
        let truth = plain(&halfway(&a, &b, (i + 1) as f32 / 4.0));
        let (n, by) = wrong(made, &truth);
        println!("image {} of 3: {n} pixels of {} differ, by {by:.1}; repeating the last frame, {}", i + 1, W * H, wrong(&drawn, &truth).0);
        save(&format!("street{i}"), &[&drawn, &truth, made]);
        // Where this frame saw nothing of it, which is a border as wide as
        // what the camera has still to go, what moves is where it was in the
        // last one. All the rest is exact.
        let left = 1.0 - (i + 1) as f32 / 4.0;
        let (x0, y1) = ((16.0 * left) as u32 + 4, H - (8.0 * left) as u32 - 4);
        let inside = |img: &[u8]| (1..y1).flat_map(|y| (x0..W - 1).map(move |x| (x, y))).flat_map(|(x, y)| { let at = ((y * W + x) * 4) as usize; [img[at], img[at + 1], img[at + 2], img[at + 3]] }).collect::<Vec<u8>>();
        let (n_inside, _) = wrong(&inside(made), &inside(&truth));
        assert!(n_inside < 20, "{n_inside} pixels are not what would be drawn");
        assert!(n * 40 < (W * H) as usize, "{n} pixels are not what would be drawn");
    }
}

#[test]
fn the_floor_stays_as_sharp_zoomed_out() {
    let Some(mut g) = gpu() else { return };
    // Moves that fall between pixels.
    let [a, b] = street([7.0, 3.0], [1.5; 2]);
    g.rehearse(None, 2);
    let (before, _) = draw(&mut g, &a);
    let (drawn, made) = draw(&mut g, &b);
    let made = &made[0];
    save("zoomed", &[&drawn, &plain(&halfway(&a, &b, 0.5)), made]);
    // What each pixel differs from the one beside it: mixing or resampling
    // an image takes a good part of it away.
    let detail = |img: &[u8]| {
        let beside = |i: usize| (0..3).map(|c| f64::from(img[i * 4 + c].abs_diff(img[i * 4 + 4 + c]))).sum::<f64>();
        (0..(W * H) as usize).filter(|i| i % W as usize != W as usize - 1).map(beside).sum::<f64>()
    };
    let mixed: Vec<u8> = drawn.iter().zip(&before).map(|(a, b)| ((u16::from(*a) + u16::from(*b)) / 2) as u8).collect();
    let (whole, kept, blurred) = (detail(&drawn), detail(made), detail(&mixed));
    println!("detail kept: {:.1} %; mixing the two frames, {:.1} %", kept / whole * 100.0, blurred / whole * 100.0);
    assert!(kept > whole * 0.98);
    assert!(blurred < whole * 0.9);
}

#[test]
fn a_zoom_in_between_has_the_zoom_in_between() {
    let Some(mut g) = gpu() else { return };
    let [a, b] = street([4.0, 2.0], [1.0, 1.1]);
    g.rehearse(None, 2);
    draw(&mut g, &a);
    let (drawn, made) = draw(&mut g, &b);
    let truth = plain(&halfway(&a, &b, 0.5));
    let mean = |img: &[u8]| {
        let sum: f64 = img.chunks_exact(4).zip(truth.chunks_exact(4)).map(|(a, b)| (0..3).map(|i| f64::from(a[i].abs_diff(b[i]))).sum::<f64>()).sum();
        sum / f64::from(W * H * 3)
    };
    save("zoom", &[&drawn, &truth, &made[0]]);
    println!("off by {:.2}, repeating the last frame by {:.2}", mean(&made[0]), mean(&drawn));
    assert!(mean(&made[0]) * 3.0 < mean(&drawn), "{} {}", mean(&made[0]), mean(&drawn));
}

/// Drawn small and enlarged with the images before it, those in between
/// included, each as good as the rest.
#[test]
fn the_images_in_between_are_enlarged_like_the_rest() {
    let Some(mut g) = gpu() else { return };
    if g.device.adapter_info().backend == wgpu::Backend::Gl {
        return;
    }
    g.rehearse(Some(1.5), 2);
    let [start, _] = street([0.0; 2], [1.0; 2]);
    let at = |t: f32| World {
        camera: [start.camera[0] + (t * 6.0).round(), start.camera[1] + (t * 4.0).round()],
        zoom: 1.0,
        movers: start.movers.iter().map(|&(id, at)| (id, [at[0] + t * (id % 5) as f32, at[1] - t * (id % 3) as f32])).collect(),
    };
    let mean = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(a, b)| f64::from(a.abs_diff(*b))).sum::<f64>() / a.len() as f64;
    let mut last = None;
    for i in 0..30 {
        last = Some(draw(&mut g, &at(i as f32)));
    }
    let (drawn, made) = last.unwrap();
    let (of_drawn, of_made) = (mean(&drawn, &plain(&at(29.0))), mean(&made[0], &plain(&at(28.5))));
    println!("off by {of_drawn:.2} in the frame drawn and {of_made:.2} in the one made");
    save("enlarged", &[&drawn, &plain(&at(28.5)), &made[0]]);
    assert!(of_made < of_drawn * 1.3, "{of_drawn} {of_made}");
}

#[test]
fn a_teleport_has_nothing_in_between() {
    let Some(mut g) = gpu() else { return };
    let [a, _] = street([0.0; 2], [1.0; 2]);
    let b = World { camera: [a.camera[0] + 400.0, a.camera[1]], zoom: 1.0, movers: Vec::new() };
    g.rehearse(None, 2);
    draw(&mut g, &a);
    assert!(draw(&mut g, &b).1.is_empty());
    // Nor does a menu, which has no world.
    let mut menu = DrawList::default();
    menu.render_rect(10, 10, 50, 50, Rgba(1.0, 0.0, 0.0, 1.0));
    g.render_frame(&[(params(), &menu)], &mut TextureManager::new());
    assert!(g.read_generated().is_empty());
    assert!(draw(&mut g, &b).1.is_empty(), "nothing comes before the first frame after a menu");
    assert_eq!(draw(&mut g, &b).1.len(), 1);
}

/// `PZ_FRAME_GEN_OUT`: the images, side by side.
fn save(name: &str, images: &[&Vec<u8>]) {
    let Some(dir) = std::env::var_os("PZ_FRAME_GEN_OUT") else { return };
    let row = (W * 4) as usize;
    let all: Vec<u8> = (0..H as usize).flat_map(|y| images.iter().flat_map(move |i| &i[y * row..(y + 1) * row])).copied().collect();
    let mut e = png::Encoder::new(std::fs::File::create(std::path::Path::new(&dir).join(format!("{name}.png"))).unwrap(), W * images.len() as u32, H);
    e.set_color(png::ColorType::Rgba);
    e.write_header().unwrap().write_image_data(&all).unwrap();
}
