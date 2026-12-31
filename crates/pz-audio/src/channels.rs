//! FMOD core sounds and channels: loose files played outside the Studio
//! banks (`System::createSound` / `playSound`). They mix straight into the
//! master output, after the Studio buses.

use crate::dsp::pan::{Pan, Rolloff};
use crate::sound_file::SoundFile;
use crate::studio::Pcm;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Output sample rate the mixer runs at.
const OUTPUT_RATE: f64 = 48000.0;

struct Sound {
    pcm: Arc<Pcm>,
    rate: u32,
    looped: bool,
    is_3d: bool,
}

struct Channel {
    sound: Arc<Pcm>,
    /// Source frames per output frame at pitch 1.
    step: f64,
    pos: f64,
    volume: f32,
    pitch: f32,
    paused: bool,
    looped: bool,
    /// Mode and the last submitted position are independent.
    is_3d: bool,
    position: [f32; 3],
    level: f32,
    min_distance: f32,
    max_distance: f32,
    /// In the in-game non-bank group, which pauses as a whole.
    non_bank: bool,
    done: bool,
}

impl Channel {
    fn position_ms(&self) -> u32 {
        (self.pos * 1000.0 / (self.step * OUTPUT_RATE)) as u32
    }
}

#[derive(Default)]
pub struct Channels {
    sounds: Vec<Option<Sound>>,
    channels: BTreeMap<ChannelId, Channel>,
    /// Master channel group volume.
    pub master_volume: Option<f32>,
    pub non_bank_paused: bool,
}

pub type SoundId = usize;
/// Never given twice.
pub type ChannelId = u64;

impl Channels {
    /// New channels inherit the sound's initial spatial mode.
    pub fn add_sound(&mut self, file: SoundFile, looped: bool, is_3d: bool) -> SoundId {
        self.sounds.push(Some(Sound {
            pcm: Arc::new(file.pcm),
            rate: file.rate,
            looped,
            is_3d,
        }));
        self.sounds.len() - 1
    }

    pub fn release_sound(&mut self, id: SoundId) {
        if let Some(s) = self.sounds.get_mut(id) {
            *s = None;
        }
    }

    /// `System::playSound`: a new channel, `channel`, at full volume,
    /// inheriting its sound's mode. False if there is no such sound.
    pub fn play(&mut self, channel: ChannelId, id: SoundId, paused: bool) -> bool {
        let Some(Some(s)) = self.sounds.get(id) else { return false };
        self.channels.insert(channel, Channel {
            sound: s.pcm.clone(),
            step: s.rate as f64 / OUTPUT_RATE,
            pos: 0.0,
            volume: 1.0,
            pitch: 1.0,
            paused,
            looped: s.looped,
            is_3d: s.is_3d,
            position: [0.0; 3],
            level: 1.0,
            min_distance: 1.0,
            max_distance: 10000.0,
            non_bank: false,
            done: false,
        });
        true
    }

    fn get(&mut self, id: ChannelId) -> Option<&mut Channel> {
        self.channels.get_mut(&id).filter(|c| !c.done)
    }

    pub fn set_volume(&mut self, id: ChannelId, v: f32) {
        if let Some(c) = self.get(id) {
            c.volume = v;
        }
    }
    pub fn set_pitch(&mut self, id: ChannelId, p: f32) {
        if let Some(c) = self.get(id) {
            c.pitch = p.max(0.0);
        }
    }
    pub fn set_paused(&mut self, id: ChannelId, p: bool) {
        if let Some(c) = self.get(id) {
            c.paused = p;
        }
    }
    pub fn set_looped(&mut self, id: ChannelId, l: bool) {
        if let Some(c) = self.get(id) {
            c.looped = l;
        }
    }
    /// `FMOD_2D` or `FMOD_3D`, retaining the last submitted position.
    pub fn set_3d(&mut self, id: ChannelId, on: bool) {
        if let Some(c) = self.get(id) {
            c.is_3d = on;
        }
    }
    pub fn set_position(&mut self, id: ChannelId, p: [f32; 3]) {
        if let Some(c) = self.get(id) {
            c.position = p;
        }
    }
    pub fn set_3d_level(&mut self, id: ChannelId, level: f32) {
        if let Some(c) = self.get(id) {
            c.level = level.clamp(0.0, 1.0);
        }
    }
    pub fn set_min_max_distance(&mut self, id: ChannelId, min: f32, max: f32) {
        if let Some(c) = self.get(id) {
            c.min_distance = min;
            c.max_distance = max;
        }
    }
    pub fn set_non_bank(&mut self, id: ChannelId) {
        if let Some(c) = self.get(id) {
            c.non_bank = true;
        }
    }
    pub fn stop(&mut self, id: ChannelId) {
        self.channels.remove(&id);
    }
    pub fn stop_all(&mut self) {
        self.channels.clear();
    }
    pub fn is_playing(&self, id: ChannelId) -> bool {
        self.channels.get(&id).is_some_and(|c| !c.done)
    }
    pub fn position_ms(&self, id: ChannelId) -> u32 {
        self.channels.get(&id).map_or(0, Channel::position_ms)
    }

    /// Those that play, and where each is, in milliseconds.
    pub fn playing(&self) -> impl Iterator<Item = (ChannelId, u32)> + '_ {
        self.channels.iter().map(|(id, c)| (*id, c.position_ms()))
    }

    /// Mix every playing channel into `out` (stereo, added). `relative`
    /// maps a world position to listener space.
    pub fn mix(&mut self, out: &mut [f32], relative: impl Fn([f32; 3]) -> [f32; 3]) {
        let master = self.master_volume.unwrap_or(1.0);
        let frames = out.len() / 2;
        for c in self.channels.values_mut() {
            if c.done || c.paused || (c.non_bank && self.non_bank_paused) {
                continue;
            }
            let (mut gl, mut gr) = (1.0, 1.0);
            if c.is_3d {
                let pan = Pan {
                    rolloff: Rolloff::Inverse,
                    min_distance: c.min_distance,
                    max_distance: c.max_distance,
                    extent_mode: 2,
                    position: relative(c.position),
                    ..Pan::new()
                };
                let [l, r] = pan.gains(1).0[0];
                gl = (1.0 - c.level) + c.level * l;
                gr = (1.0 - c.level) + c.level * r;
            }
            let v = c.volume * master;
            let ch = c.sound.channels as usize;
            let n = c.sound.frames();
            let step = c.step * c.pitch as f64;
            for f in 0..frames {
                if c.pos >= n as f64 {
                    if c.looped && n > 0 {
                        c.pos %= n as f64;
                    } else {
                        c.done = true;
                        break;
                    }
                }
                let i = c.pos as usize;
                let t = (c.pos - i as f64) as f32;
                let j = if i + 1 < n {
                    i + 1
                } else if c.looped {
                    0
                } else {
                    i
                };
                let at = |k: usize, s: usize| c.sound.data[k * ch + s.min(ch - 1)];
                let l = at(i, 0) + (at(j, 0) - at(i, 0)) * t;
                let r = at(i, 1) + (at(j, 1) - at(i, 1)) * t;
                out[f * 2] += l * v * gl;
                out[f * 2 + 1] += r * v * gr;
                c.pos += step;
            }
        }
    }

    /// Forget the finished channels (`is_playing` is then false).
    pub fn reap(&mut self) {
        self.channels.retain(|_, c| !c.done);
    }
}
