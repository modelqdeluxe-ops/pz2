//! Plays a script of events offline into a 16-bit stereo WAV, to compare a
//! whole scene with what another player makes of the same script.
//!
//! `cargo run -p pz-audio --release --example scene -- <game dir> <script> <out.wav> [live]`
//!
//! With `live` it goes at the pace of the clock with the samples decoded
//! meanwhile, as in the game, and says how much of the sound came late.
//!
//! One command a line, its arguments after `|`: `event|n|path`,
//! `pos|n|x|y|z`, `param|n|name|value`, `gparam|name|value`, `vol|n|volume`,
//! `start|n`, `stop|n|0 or 1`, `keyoff|n`, `release|n`, `vca|path|volume`, `listener|x|y|z`,
//! `axes|forward x|y|z|up x|y|z`, `say` (what plays, to the error output), `what|path` (how it is made) and
//! `wait|milliseconds`.

use pz_audio::studio::{Studio, SAMPLE_RATE};
use pz_audio::vorbis_setup::SetupHeaders;
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;

const BLOCK: usize = 1024;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let game = PathBuf::from(&a[0]);
    let mut s = Studio::new(SetupHeaders::from_game_dir(&game).unwrap());
    for path in pz_audio::startup_bank_paths(&game) {
        s.load_bank(&path).unwrap();
    }
    let mut out: Vec<f32> = Vec::new();
    let mut ids = HashMap::new();
    let (mut at, mut forward, mut up) = ([0.0; 3], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
    let mut left = 0.0f64;
    let live = a.get(3).is_some_and(|w| w == "live");
    if live { s.decode_in_background(2, || ()).unwrap(); }
    let began = std::time::Instant::now();
    let mut busy = std::time::Duration::ZERO;
    for (k, line) in std::fs::read_to_string(&a[1]).unwrap().lines().enumerate() {
        let w: Vec<&str> = line.trim().split('|').collect();
        let f = |i: usize| w[i].parse::<f32>().unwrap_or_else(|_| panic!("line {}: {line}", k + 1));
        let v = |i: usize| [f(i), f(i + 1), f(i + 2)];
        let id = |i: usize| *ids.get(w[i]).unwrap_or_else(|| panic!("line {}: no event {}", k + 1, w[i]));
        match w[0] {
            "event" => {
                let Some(event) = s.event_by_path(w[2]) else { panic!("line {}: no {}", k + 1, w[2]) };
                let made = s.create_instance(event).unwrap();
                ids.insert(w[1].to_string(), made);
            }
            "pos" => s.set_position(id(1), v(2)),
            "param" => { s.set_parameter_by_name(id(1), w[2], f(3)); }
            "gparam" => { s.set_global_parameter(w[1], f(2)); }
            "vol" => s.set_volume(id(1), f(2)),
            "start" => s.start(id(1)),
            "stop" => s.stop(id(1), w[2] == "1"),
            "keyoff" => s.key_off(id(1)),
            "release" => s.release(id(1)),
            "vca" => {
                if let Some(vca) = s.mixer_object(w[1]) { s.set_vca_volume(vca, f(2)); }
            }
            "listener" => { at = v(1); s.set_listener(at, forward, up); }
            "axes" => { (forward, up) = (v(1), v(4)); s.set_listener(at, forward, up); }
            "what" => s.describe_event(w[1]).iter().for_each(|l| eprintln!("{l}")),
            "say" => s.now_playing().iter().for_each(|l| eprintln!("{:.1}s {l}", out.len() as f32 / 2.0 / SAMPLE_RATE as f32)),
            "wait" => {
                left += f64::from(f(1)) * f64::from(SAMPLE_RATE) / 1000.0;
                while left >= BLOCK as f64 {
                    left -= BLOCK as f64;
                    let from = out.len();
                    out.resize(from + BLOCK * 2, 0.0);
                    if live {
                        let due = std::time::Duration::from_secs_f64(from as f64 / 2.0 / f64::from(SAMPLE_RATE));
                        std::thread::sleep(due.saturating_sub(began.elapsed()));
                    }
                    let mixing = std::time::Instant::now();
                    s.mix(&mut out[from..]);
                    busy += mixing.elapsed();
                }
            }
            _ => {}
        }
    }
    eprintln!("{:.1} s of sound in {:.1} s; not read: {:?}", out.len() as f32 / 2.0 / SAMPLE_RATE as f32, busy.as_secs_f32(), s.unread());
    if live { eprintln!("{}", s.take_late()); }
    let bytes = (out.len() * 2) as u32;
    let mut f = std::io::BufWriter::new(std::fs::File::create(&a[2]).unwrap());
    f.write_all(b"RIFF").unwrap();
    f.write_all(&(36 + bytes).to_le_bytes()).unwrap();
    f.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x02\0").unwrap();
    f.write_all(&SAMPLE_RATE.to_le_bytes()).unwrap();
    f.write_all(&(SAMPLE_RATE * 4).to_le_bytes()).unwrap();
    f.write_all(b"\x04\0\x10\0data").unwrap();
    f.write_all(&bytes.to_le_bytes()).unwrap();
    for x in out {
        f.write_all(&((x.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).unwrap();
    }
}
