//! `speed VIDEO [FRAMES]`: what each frame of a video takes to decode and to
//! turn into RGBA, in milliseconds.
use std::time::Instant;

use pz_video::bink::{split_packet, BinkFile};
use pz_video::{decoder_for, yuv};

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("VIDEO");
    let most: u32 = args.next().and_then(|n| n.parse().ok()).unwrap_or(200);
    let mut file = BinkFile::open(path.as_ref()).expect("a Bink video");
    let h = file.header.clone();
    let mut decoder = decoder_for(&h).expect("a decoder");
    let mut rgba = vec![0; (h.width * h.height * 4) as usize];
    let (mut decoding, mut painting) = (Vec::new(), Vec::new());
    let mut sum = 0u64;
    for i in 0..h.frames.min(most) {
        let data = file.read_frame(i).unwrap();
        let packet = split_packet(&data, h.audio.len()).unwrap();
        let start = Instant::now();
        decoder.decode(i, packet.video, false).unwrap();
        decoding.push(start.elapsed().as_secs_f64() * 1e3);
        let start = Instant::now();
        yuv::copy_rgba(&decoder.planes().unwrap(), &mut rgba, (h.width * 4) as usize);
        painting.push(start.elapsed().as_secs_f64() * 1e3);
        sum = rgba.iter().step_by(97).fold(sum, |s, &b| s.wrapping_mul(31).wrapping_add(u64::from(b)));
    }
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    println!("{}x{} at {:.2} a second: decoding {:.2}, painting {:.2}, both {:.2}; {sum:016x}", h.width, h.height, 1.0 / h.frame_period(), mean(&decoding), mean(&painting), mean(&decoding) + mean(&painting));
}
