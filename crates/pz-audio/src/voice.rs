//! One sound of an event while it plays: where it is in its sample, how high
//! and how loud its instrument has it now, and how it ends.

use crate::automation::{value_of, way_out, Automation, Input, Life};
use crate::bank::{property, Follow};
use crate::reader::Guid;
use crate::samples::{Clip, Stream};
use crate::dsp::pan::Spot;
use crate::dsp::Spread;
use crate::studio::db_to_gain;
use std::sync::Arc;

const RATE: usize = crate::studio::SAMPLE_RATE as usize;
/// Frames a sound takes to leave when it is stopped: cut at once, it clicks.
pub(crate) const CUT: usize = RATE / 200;
pub(crate) const FADE: usize = 1024;
/// For those whose turns are already decoded when the last is asked for.
pub(crate) const LONG_FADE: usize = RATE * 3 / 4;

/// What a mono sound gives each side when it is put in the middle.
pub(crate) const MIDDLE: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// An instrument that was started: what it does to what it plays.
#[derive(Clone)]
pub(crate) struct Layer {
    pub moves: Arc<Vec<Automation>>,
    pub volume_db: f32,
    pub pitch: f32,
    pub follows: Option<Follow>,
    pub life: Life,
    /// Where from its event a scatterer put it.
    pub place: Option<[f32; 3]>,
}

impl Layer {
    pub fn level(&self, input: &mut dyn FnMut(&Guid) -> Option<Input>) -> f32 {
        if self.moves.is_empty() { return db_to_gain(self.volume_db); }
        db_to_gain(value_of(&self.moves, property::VOLUME, self.volume_db, &self.life, &mut *input))
            * value_of(&self.moves, property::FADE, 1.0, &self.life, &mut *input).clamp(0.0, 1.0)
    }

    pub fn semitones(&self, input: &mut dyn FnMut(&Guid) -> Option<Input>) -> f32 {
        let own = value_of(&self.moves, property::PITCH, self.pitch, &self.life, &mut *input);
        match self.follows.and_then(|f| Some((f, input(&f.parameter)?))) {
            Some((f, Input::Value(v))) => own + 12.0 * f.rate(v).max(1.0e-3).log2(),
            _ => own,
        }
    }

    /// How much of a snapshot it lets through.
    pub fn intensity(&self, input: &mut dyn FnMut(&Guid) -> Option<Input>) -> f32 {
        (value_of(&self.moves, property::INTENSITY, 100.0, &self.life, input) * 0.01).clamp(0.0, 1.0)
    }

    pub fn way_out(&self) -> usize {
        way_out(&self.moves)
    }
}

/// Where from its event what these play is, if a scatterer put it anywhere.
pub(crate) fn place_of(layers: &[Layer]) -> Option<[f32; 3]> {
    layers.iter().filter_map(|l| l.place).reduce(|a, b| std::array::from_fn(|i| a[i] + b[i]))
}

/// Buffers a block needs for a moment, kept from one to the next.
#[derive(Default)]
pub(crate) struct Spare {
    raw: Vec<f32>,
    bent: Vec<f32>,
    streamed: Vec<i16>,
    /// One that is put somewhere, before it is.
    pub alone: Vec<f32>,
}

pub(crate) struct Voice {
    pub clip: Arc<Clip>,
    /// What follows a long clip's start.
    pub stream: Option<Arc<Stream>>,
    /// Event bus the voice plays into (an audio track).
    pub track: Guid,
    pub pos: usize,
    pub loops_left: i32,
    pub loop_start: usize,
    pub loop_end: usize,
    /// The start it belongs to.
    pub serial: u32,
    /// The instruments it is in, from the outermost.
    pub layers: Vec<Layer>,
    /// The gain the last block ended with.
    pub gain: Option<f32>,
    /// Frames left of its way out, of how many.
    pub leaving: Option<(usize, usize)>,
    /// Frames until the voice starts.
    pub delay: usize,
    /// Timeline frames left before the placement ends, for those locked to it.
    pub remaining: Option<usize>,
    /// Frames left while an envelope takes it out.
    pub dies: Option<usize>,
    /// When it plays higher or lower: the two frames it is between, and
    /// how far from the first.
    between: Option<([f32; 2], [f32; 2], f32)>,
    /// What puts it where its scatterer said.
    pub spot: Spot,
    ended: bool,
    /// Blocks in a row there was not enough of it decoded for.
    short: u32,
    /// Some of it has been played.
    begun: bool,
}

impl Voice {
    #[allow(clippy::too_many_arguments)]
    pub fn new(clip: Arc<Clip>, stream: Option<Arc<Stream>>, track: Guid, pos: usize, loops_left: i32, serial: u32, layers: Vec<Layer>, delay: usize, remaining: Option<usize>) -> Voice {
        let (loop_start, loop_end) = clip.loop_points.unwrap_or((0, clip.frames));
        Voice { clip, stream, track, pos, loops_left, loop_start, loop_end, serial, layers, gain: None, leaving: None, delay, remaining, dies: None, between: None, spot: Spot::default(), ended: false, short: 0, begun: false }
    }

    pub fn channels(&self) -> usize {
        self.clip.channels.clamp(1, 2)
    }

    /// The next `n` frames of the sound, or those left of it.
    fn raw(&mut self, n: usize, into: &mut Vec<f32>, streamed: &mut Vec<i16>) {
        let step = self.clip.channels;
        let clip = self.clip.clone();
        let end = clip.kept();
        let add = |into: &mut Vec<f32>, from: &[i16]| {
            const ONE: f32 = 1.0 / 32768.0;
            match step {
                1 | 2 => into.extend(from.iter().map(|&s| f32::from(s) * ONE)),
                _ => into.extend(from.chunks_exact(step).flat_map(|f| {
                    let f = |i: usize| f32::from(f[i]) * ONE;
                    // Two in front and two behind; from six on, one in the
                    // middle and the low one before those behind.
                    match step {
                        3 => [f(0) + f(2) * MIDDLE, f(1) + f(2) * MIDDLE],
                        4 | 5 => [f(0) + f(2) * MIDDLE, f(1) + f(3) * MIDDLE],
                        _ => [f(0) + (f(2) + f(4)) * MIDDLE, f(1) + (f(2) + f(5)) * MIDDLE],
                    }
                })),
            }
        };
        // Up to `n` of the frames at hand from `pos` on.
        let take = |pos: usize, n: usize, into: &mut Vec<f32>| {
            let mut done = 0;
            while done < n {
                let have = clip.from(pos + done);
                if have.is_empty() { break; }
                let some = (n - done).min(have.len() / step);
                add(into, &have[..some * step]);
                done += some;
            }
            done
        };
        let mut left = n;
        if clip.long && (self.stream.is_some() || self.ended) {
            let from_start = left.min(end.saturating_sub(self.pos));
            let some = take(self.pos, from_start, into);
            self.pos += some;
            left -= some;
            if some < from_start { return self.wait(left, into); }
            let Some(stream) = self.stream.as_ref().filter(|_| left > 0) else { return };
            streamed.resize(left * step, 0);
            let (got, more) = stream.read(&mut streamed[..left * step]);
            add(into, &streamed[..got]);
            left -= got / step;
            if more && left > 0 {
                self.wait(left, into);
            } else if more {
                self.short = 0;
                self.begun = true;
            } else {
                self.stream = None;
                self.ended = true;
                self.pos = clip.frames;
            }
            return;
        }
        while left > 0 {
            // The resampled audio may end a frame before its loop.
            let stop = if self.loops_left != 0 { self.loop_end.min(end) } else { end };
            let due = left.min(stop.saturating_sub(self.pos));
            let some = take(self.pos, due, into);
            self.pos += some;
            left -= some;
            if some < due { return self.wait(left, into); }
            if self.pos < stop { break; }
            if self.loops_left == 0 || self.loop_start >= stop {
                (self.ended, self.pos) = (true, clip.frames);
                break;
            }
            self.pos = self.loop_start;
            if self.loops_left > 0 { self.loops_left -= 1; }
        }
        self.short = 0;
        self.begun = true;
    }

    /// Short of data, the rest of the block is silent and its place kept,
    /// but for one locked to its timeline.
    fn wait(&mut self, frames: usize, into: &mut Vec<f32>) {
        // Until its first frames come it has not begun, which is no hole.
        self.begun |= !into.is_empty();
        into.resize(into.len() + frames * self.channels(), 0.0);
        self.short += 1;
        if self.begun { self.clip.late.hole(self.short); }
        if self.remaining.is_some() && self.stream.is_none() { self.pos += frames; }
    }

    /// Goes on for `frames` without being heard. `rate` is 1 at its own pitch.
    pub fn skip(&mut self, frames: usize, rate: f32, spare: &mut Spare) {
        let late = self.delay.min(frames);
        self.delay -= late;
        let mut n = frames - late;
        if let Some(r) = &mut self.remaining {
            n = n.min(*r);
            *r -= n;
        }
        self.age(frames);
        if n == 0 { return; }
        let steps = (n as f32 * rate).round() as usize;
        if self.clip.long && self.stream.is_some() {
            spare.raw.clear();
            self.raw(steps, &mut spare.raw, &mut spare.streamed);
        } else if self.clip.begun() || self.remaining.is_some() {
            self.pos += steps;
            while self.loops_left != 0 && self.pos >= self.loop_end && self.loop_end > self.loop_start {
                self.pos -= self.loop_end - self.loop_start;
                if self.loops_left > 0 { self.loops_left -= 1; }
            }
            self.ended |= self.pos >= self.clip.frames;
        }
    }

    /// Time passes for the ways out.
    fn age(&mut self, frames: usize) {
        if let Some(l) = &mut self.leaving { l.0 = l.0.saturating_sub(frames); }
        if let Some(d) = &mut self.dies { *d = d.saturating_sub(frames); }
    }

    /// How one in more than two channels compares in the speakers it is for
    /// with the two it is played in: each has half of those behind too.
    pub fn spread(&self) -> Option<Spread> {
        (self.clip.channels >= 4).then_some(Spread { power: 4.0 / 3.0, peak: 0.82, placed: false })
    }

    /// Add the voice's next frames to `out`, of one or two channels, at the
    /// gain it ends the block with.
    pub fn play(&mut self, out: &mut [f32], channels: usize, gain: f32, rate: f32, spare: &mut Spare) {
        let frames = out.len() / channels;
        let from = self.gain.replace(gain).unwrap_or(gain);
        let late = self.delay.min(frames);
        self.delay -= late;
        let fading = self.leaving;
        let before = frames - late;
        let mut n = before;
        if let Some(r) = &mut self.remaining {
            n = n.min(*r);
            *r -= n;
        }
        if let Some(d) = self.dies { n = n.min(d); }
        self.age(frames);
        if n == 0 { return; }
        if !self.clip.has(self.pos) && self.between.is_none() && self.short == 0 {
            // Still being decoded. A layer placed on the timeline keeps its
            // place in it; the others start whole a moment later.
            if self.remaining.is_some() { self.pos += (n as f32 * rate).round() as usize; }
            return;
        }
        let ch = self.channels();
        spare.raw.clear();
        let sound: &[f32] = if rate == 1.0 && self.between.is_none() {
            let mut raw = std::mem::take(&mut spare.raw);
            self.raw(n, &mut raw, &mut spare.streamed);
            spare.raw = raw;
            &spare.raw
        } else {
            self.bend(n, rate, spare);
            &spare.bent
        };
        let out = &mut out[late * channels..];
        let step = (gain - from) / frames as f32;
        let level = |i: usize| {
            let g = from + step * (late + i + 1) as f32;
            match fading {
                Some((left, total)) => g * left.saturating_sub(late + i) as f32 / total as f32,
                None => g,
            }
        };
        let steady = step == 0.0 && fading.is_none();
        match (ch, channels) {
            (1, 1) if steady => out.iter_mut().zip(sound).for_each(|(o, s)| *o += s * gain),
            (1, 1) => out.iter_mut().zip(sound).enumerate().for_each(|(i, (o, s))| *o += s * level(i)),
            (1, _) => for (i, (o, s)) in out.as_chunks_mut::<2>().0.iter_mut().zip(sound).enumerate() {
                let s = s * level(i) * MIDDLE;
                *o = [o[0] + s, o[1] + s];
            },
            (_, 1) => for (i, (o, s)) in out.iter_mut().zip(sound.as_chunks::<2>().0).enumerate() {
                *o += (s[0] + s[1]) * MIDDLE * level(i);
            },
            _ => for (i, (o, s)) in out.as_chunks_mut::<2>().0.iter_mut().zip(sound.as_chunks::<2>().0).enumerate() {
                let g = level(i);
                *o = [o[0] + s[0] * g, o[1] + s[1] * g];
            },
        }
    }

    /// `n` frames of the sound played `rate` times as fast, into `spare.bent`.
    fn bend(&mut self, n: usize, rate: f32, spare: &mut Spare) {
        let ch = self.channels();
        let (mut now, mut next, mut t, first) = match self.between {
            Some((a, b, t)) => (a, b, t, 0),
            None => ([0.0; 2], [0.0; 2], 0.0, 2),
        };
        let need = first + (t + rate * n as f32).ceil() as usize + 1;
        let mut raw = std::mem::take(&mut spare.raw);
        // Only as many as the steps below take: what is read is gone.
        let taken = first + steps(t, rate, n);
        self.raw(taken.min(need), &mut raw, &mut spare.streamed);
        let mut frames = raw.chunks_exact(ch).map(|f| if ch == 1 { [f[0]; 2] } else { [f[0], f[1]] });
        if first == 2 {
            now = frames.next().unwrap_or_default();
            next = frames.next().unwrap_or_default();
        }
        spare.bent.clear();
        for _ in 0..n {
            for c in 0..ch { spare.bent.push(now[c] + (next[c] - now[c]) * t); }
            t += rate;
            while t >= 1.0 {
                t -= 1.0;
                now = next;
                next = frames.next().unwrap_or_default();
            }
        }
        self.between = Some((now, next, t));
        spare.raw = raw;
    }

    /// Goes silent within `frames`.
    pub fn leave(&mut self, frames: usize) {
        let audible = self.delay == 0 && self.clip.begun();
        let left = self.leaving.map_or(frames, |(left, _)| left.min(frames));
        self.leaving = Some(if audible { (left, self.leaving.map_or(frames, |l| l.1)) } else { (0, 1) });
    }

    /// Told to stop: its envelopes take it out, or it stays for as long as
    /// those around it take.
    pub fn release(&mut self, around: usize) {
        if self.dies.is_some() || self.leaving.is_some() { return; }
        let own = self.layers.iter().map(Layer::way_out).max().unwrap_or(0);
        self.layers.iter_mut().for_each(|l| l.life.release());
        match if own > 0 { own } else { around } {
            0 => self.leave(FADE),
            out => (self.dies, self.remaining) = (Some(out), None),
        }
    }

    pub fn finished(&self) -> bool {
        self.leaving.is_some_and(|l| l.0 == 0) || self.ended || self.remaining == Some(0) || self.dies == Some(0)
            || self.clip.is_empty()
    }
}

/// Whole frames passed after `n` steps of `rate` from `t`, counted as
/// [`Voice::bend`] does.
fn steps(mut t: f32, rate: f32, n: usize) -> usize {
    let mut many = 0;
    for _ in 0..n {
        t += rate;
        while t >= 1.0 {
            t -= 1.0;
            many += 1;
        }
    }
    many
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsb5::Codec;
    use crate::samples::{tests::bank, Decoding, Need};
    use crate::vorbis_setup::SetupHeaders;

    /// There are samples with less audio than they say: what reads past it
    /// hears nothing. It once took the mixer down, and all that sounded with
    /// it for a second.
    #[test]
    fn a_sample_shorter_than_it_says_ends_where_its_audio_does() {
        let audio: Vec<u8> = 1000i16.to_le_bytes().repeat(3000);
        for (points, from, loops, plays) in [
            (None, 0, 0, Some(3000)),
            (None, 2990, 0, Some(10)),
            (None, 4500, 0, Some(0)),
            (Some((100, 4999)), 0, 1, Some(5900)),
            (Some((100, 4999)), 4500, -1, None),
            (Some((3500, 4999)), 0, -1, Some(3000)),
        ] {
            let short = bank(Codec::Pcm16, 1, 48000, 5000, points, &audio);
            let clip = Decoding::new(SetupHeaders::default()).clip(0, &short, 0, Need::Now).unwrap();
            assert!(clip.frames > 3000 && clip.kept() == 3000);
            let mut voice = Voice::new(clip, None, Guid([0; 16]), from, loops, 0, Vec::new(), 0, None);
            let mut heard = Vec::new();
            for _ in 0..20 {
                voice.raw(512, &mut heard, &mut Vec::new());
            }
            assert!(heard.iter().all(|s| *s > 0.0), "{points:?} from {from}");
            assert_eq!((heard.len(), voice.finished()), plays.map_or((20 * 512, false), |n| (n, true)), "{points:?} from {from}");
        }
    }
}
