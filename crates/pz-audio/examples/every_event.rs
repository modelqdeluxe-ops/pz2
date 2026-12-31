//! Plays every event of the banks, many at once, from near, far and the very
//! place of the listener, and with its parameters anywhere in their range:
//! tells which leave a sample that is not a number, and which are far louder
//! than the rest.
//!
//! `cargo run -p pz-audio --release --example every_event -- <game dir> [seed]`

use pz_audio::studio::{Studio, SAMPLE_RATE};
use pz_audio::vorbis_setup::SetupHeaders;

const BLOCK: usize = 512;
const TOGETHER: usize = 12;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let game = std::path::PathBuf::from(&a[0]);
    let mut seed: u64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(7) * 0x9e37_79b9_7f4a_7c15 | 1;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 40) as f32 / (1u64 << 24) as f32
    };
    let mut s = Studio::new(SetupHeaders::from_game_dir(&game).unwrap());
    for path in pz_audio::startup_bank_paths(&game) {
        s.load_bank(&path).unwrap();
    }
    s.set_listener([10_600.0, 0.0, 9_400.0], [-0.707, 0.0, -0.707], [0.0, 1.0, 0.0]);
    let all: Vec<String> = s.event_paths().into_iter().filter(|p| p.starts_with("event:/") && !p.starts_with("event:/Music")).collect();
    println!("{} events", all.len());
    let mut block = vec![0f32; BLOCK * 2];
    let mut loud = Vec::new();
    for (n, some) in all.chunks(TOGETHER).enumerate() {
        let mut playing = Vec::new();
        for path in some {
            let Some(event) = s.event_by_path(path) else { continue };
            let Some(id) = s.create_instance(event) else { continue };
            let far = [0.0, 0.0, 1.0, 30.0][n % 4];
            s.set_position(id, [10_600.0 + far * (next() - 0.5), 0.0, 9_400.0 + far * (next() - 0.5)]);
            for (name, low, high) in s.event_info(&event).map_or_else(Vec::new, |i| i.parameters.iter().map(|p| (p.name.clone(), p.minimum, p.maximum)).collect::<Vec<_>>()) {
                s.set_parameter_by_name(id, &name, low + (high - low) * next());
            }
            s.start(id);
            playing.push(id);
        }
        let (mut peak, mut bad) = (0f32, 0);
        for _ in 0..(SAMPLE_RATE as usize * 3 / 4 / BLOCK) {
            block.fill(0.0);
            s.mix(&mut block);
            bad += usize::from(block.iter().any(|v| !v.is_finite()));
            peak = block.iter().fold(peak, |p, v| p.max(v.abs()));
        }
        if bad > 0 { println!("NOT A NUMBER in {bad} blocks, group {n}: {some:?}"); }
        loud.push((peak, n));
        for id in playing {
            s.stop(id, true);
            s.release(id);
        }
    }
    loud.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (peak, n) in loud.iter().take(12) { println!("{:.1} dB: {:?}", 20.0 * peak.max(1e-6).log10(), all.chunks(TOGETHER).nth(*n).unwrap()); }
}
