//! The banks' samples, decoded away from the sound callback.
//!
//! A sample is decoded once and kept, as 16-bit audio at the mixer's rate,
//! while there is room for it. It is made a piece at a time, so a voice can
//! play the start while the rest is on its way, and those that may be played
//! soon only have their first piece made. Long ones (music, rain, wind) only
//! keep their first half second: the rest is decoded a little ahead of the
//! voice that plays it. With [`Decoding::start`] threads of its own do the
//! work, always what is needed first, so neither the device's callback nor
//! the game waits for it; without them, decoding happens on the spot (tests
//! and offline rendering).

use crate::fsb5::{chunk, Codec};
use crate::studio::SAMPLE_RATE;
use crate::vorbis::{setup_crc, PacketDecoder};
use crate::vorbis_setup::SetupHeaders;
use crate::BankFile;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

/// Samples longer than this are played from a stream.
const LONG_SECONDS: u32 = 8;
/// Frames in a piece of a decoded sample.
const PIECE: usize = 8192;
/// Frames of a long sample kept at hand.
const HEAD: usize = 3 * PIECE;
/// Frames a stream keeps decoded ahead of its voice.
const AHEAD: usize = SAMPLE_RATE as usize * 3 / 4;
/// With fewer than these a stream goes before everything else.
const SHORT: usize = SAMPLE_RATE as usize / 4;
/// Frames of a stream made in one go.
const TURN: usize = 4096;
/// Room for decoded samples nobody is playing.
const KEPT_BYTES: usize = 48 << 20;
/// Decoders of a kind kept for the next sample.
const IDLE_DECODERS: usize = 8;

const FADPCM_BLOCK: usize = 0x8c;
const FADPCM_FRAMES: usize = 256;
const FADPCM_COEFFICIENTS: [(i32, i32); 7] = [(0, 0), (60, 0), (122, 60), (115, 52), (98, 55), (0, 0), (0, 0)];

/// One FADPCM block of one channel: a 12-byte header (eight predictors, eight
/// shifts, the last two samples) and eight groups of 32 nibbles.
fn fadpcm_block(b: &[u8], mut put: impl FnMut(usize, i16)) {
    let u32_at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let i16_at = |o: usize| i32::from(i16::from_le_bytes(b[o..o + 2].try_into().unwrap()));
    let (predictors, shifts) = (u32_at(0), u32_at(4));
    let (mut last, mut before) = (i16_at(8), i16_at(10));
    let mut n = 0;
    for group in 0..8 {
        let (c1, c2) = FADPCM_COEFFICIENTS[((predictors >> (group * 4)) & 0xf) as usize % 7];
        let shift = 22 - ((shifts >> (group * 4)) & 0xf) as i32;
        for word in 0..4 {
            let nibbles = u32_at(0x0c + 0x10 * group + 4 * word);
            for k in 0..8 {
                let step = (((nibbles >> (k * 4)) << 28) as i32) >> shift;
                let s = ((step - before * c2 + last * c1) >> 6).clamp(-32768, 32767);
                put(n, s as i16);
                n += 1;
                before = last;
                last = s;
            }
        }
    }
}

/// Vorbis decoders by what they were made from: reading a setup packet takes
/// as long as decoding a second of sound.
#[derive(Default)]
struct Decoders(Mutex<HashMap<(u32, u8, u32), Vec<Box<PacketDecoder>>>>);

impl Decoders {
    fn take(&self, kind: (u32, u8, u32), setups: &SetupHeaders) -> Result<Box<PacketDecoder>, Fault> {
        if let Some(mut d) = self.0.lock().ok().and_then(|mut d| d.get_mut(&kind).and_then(Vec::pop)) {
            d.restart();
            return Ok(d);
        }
        let packet = setups.get(kind.0).ok_or(Fault::MissingSetup(kind.0))?;
        PacketDecoder::new(packet, kind.1, kind.2).map(Box::new).map_err(|e| Fault::Coding(e.to_string()))
    }

    fn give_back(&self, kind: (u32, u8, u32), decoder: Box<PacketDecoder>) {
        if let Ok(mut d) = self.0.lock() {
            let idle = d.entry(kind).or_default();
            if idle.len() < IDLE_DECODERS { idle.push(decoder); }
        }
    }
}

enum Coding {
    Vorbis { kind: (u32, u8, u32), decoder: Option<Box<PacketDecoder>> },
    FAdpcm,
    Pcm { bytes: usize, float: bool },
}

/// Why a sample cannot be decoded.
#[derive(Debug, PartialEq, Eq)]
enum Fault {
    NoSample,
    MissingSetup(u32),
    Coding(String),
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fault::NoSample => write!(f, "the bank has no such sample"),
            Fault::MissingSetup(c) => write!(f, "no Vorbis setup packet {c:08x}"),
            Fault::Coding(c) => write!(f, "{c}"),
        }
    }
}

/// Decodes one sample of a bank, block after block, at its own rate.
struct SampleDecoder {
    bank: Arc<BankFile>,
    index: usize,
    coding: Coding,
    tools: Arc<Tools>,
    /// Next byte of the sample's data.
    at: usize,
    /// Frames given since the start.
    given: usize,
    channels: usize,
}

impl Drop for SampleDecoder {
    fn drop(&mut self) {
        if let Coding::Vorbis { kind, decoder } = &mut self.coding {
            if let Some(d) = decoder.take() { self.tools.decoders.give_back(*kind, d); }
        }
    }
}

impl SampleDecoder {
    fn new(bank: Arc<BankFile>, index: usize, tools: &Arc<Tools>) -> Result<Self, Fault> {
        let fsb = bank.fsb.as_ref().ok_or(Fault::NoSample)?;
        let s = fsb.samples.get(index).ok_or(Fault::NoSample)?;
        let channels = s.channels.max(1) as usize;
        let coding = match fsb.codec {
            Codec::Vorbis => {
                let crc = setup_crc(bank.fsb_bytes(), s).ok_or_else(|| Fault::Coding("no Vorbis data chunk".into()))?;
                let kind = (crc, channels as u8, s.frequency);
                Coding::Vorbis { kind, decoder: Some(tools.decoders.take(kind, &tools.setups)?) }
            }
            Codec::FAdpcm => Coding::FAdpcm,
            Codec::Pcm16 => Coding::Pcm { bytes: 2, float: false },
            Codec::Pcm24 => Coding::Pcm { bytes: 3, float: false },
            Codec::Pcm32 => Coding::Pcm { bytes: 4, float: false },
            Codec::PcmFloat => Coding::Pcm { bytes: 4, float: true },
            other => return Err(Fault::Coding(format!("{other:?} samples are not supported"))),
        };
        Ok(SampleDecoder { bank, index, coding, tools: tools.clone(), at: 0, given: 0, channels })
    }

    /// Goes to a place at `frame` or before it, from which it gives the same
    /// as if it had come there by itself.
    fn seek(&mut self, frame: usize) {
        let s = &self.bank.fsb.as_ref().unwrap().samples[self.index];
        (self.given, self.at) = match &mut self.coding {
            Coding::Vorbis { decoder, .. } => {
                if let Some(d) = decoder { d.restart(); }
                crate::vorbis::place_before(self.bank.fsb_bytes(), s, frame)
            }
            Coding::FAdpcm => {
                let blocks = frame / FADPCM_FRAMES;
                (blocks * FADPCM_FRAMES, blocks * FADPCM_BLOCK * self.channels)
            }
            Coding::Pcm { bytes, .. } => (frame, frame * *bytes * self.channels),
        };
    }

    /// The next frames, interleaved, into `out` (cleared first); false at the end.
    fn next(&mut self, out: &mut Vec<f32>) -> bool {
        out.clear();
        let bank = self.bank.clone();
        let s = &bank.fsb.as_ref().unwrap().samples[self.index];
        let data = &bank.fsb_bytes()[s.data.clone()];
        let total = s.frames as usize;
        let channels = self.channels;
        while out.is_empty() && self.given < total {
            match &mut self.coding {
                Coding::Vorbis { decoder, .. } => {
                    let Some(len) = data.get(self.at..self.at + 2) else { return false };
                    let len = u16::from_le_bytes([len[0], len[1]]) as usize;
                    let Some(packet) = data.get(self.at + 2..self.at + 2 + len).filter(|p| !p.is_empty()) else { return false };
                    self.at += 2 + len;
                    // One that cannot be read is a gap, not the end.
                    if let Some(d) = decoder { let _ = d.decode(packet, out); }
                }
                Coding::FAdpcm => {
                    let size = FADPCM_BLOCK * channels;
                    let Some(block) = data.get(self.at..self.at + size) else { return false };
                    self.at += size;
                    out.resize(FADPCM_FRAMES * channels, 0.0);
                    for (c, b) in block.chunks_exact(FADPCM_BLOCK).enumerate() {
                        fadpcm_block(b, |i, v| out[i * channels + c] = f32::from(v) / 32768.0);
                    }
                }
                Coding::Pcm { bytes, float } => {
                    let end = (self.at + 1024 * *bytes * channels).min(data.len());
                    let whole = (end - self.at) / (*bytes * channels) * (*bytes * channels);
                    if whole == 0 {
                        return false;
                    }
                    let block = &data[self.at..self.at + whole];
                    self.at += whole;
                    let float = *float;
                    out.extend(block.chunks_exact(*bytes).map(|v| match v {
                        [a, b] => f32::from(i16::from_le_bytes([*a, *b])) / 32768.0,
                        [a, b, c] => i32::from_le_bytes([0, *a, *b, *c]) as f32 / 2_147_483_648.0,
                        [a, b, c, d] if float => f32::from_le_bytes([*a, *b, *c, *d]),
                        [a, b, c, d] => i32::from_le_bytes([*a, *b, *c, *d]) as f32 / 2_147_483_648.0,
                        _ => 0.0,
                    }));
                }
            }
        }
        let frames = (out.len() / channels).min(total - self.given);
        out.truncate(frames * channels);
        self.given += frames;
        frames > 0
    }
}

fn store(v: f32) -> i16 {
    (v * 32768.0).clamp(-32768.0, 32767.0) as i16
}

/// Brings a sample's frames to the mixer's rate.
struct Resampler {
    step: f64,
    /// Position of the next output frame, in input frames after `last`.
    pos: f64,
    last: Vec<f32>,
}

impl Resampler {
    fn new(rate: u32) -> Self {
        Resampler { step: f64::from(rate.max(1)) / f64::from(SAMPLE_RATE), pos: 1.0, last: Vec::new() }
    }

    fn push(&mut self, input: &[f32], channels: usize, out: &mut Vec<i16>) {
        if self.step == 1.0 {
            out.extend(input.iter().map(|v| store(*v)));
            return;
        }
        let frames = input.len() / channels;
        if frames == 0 {
            return;
        }
        if self.last.len() != channels {
            self.last = input[..channels].to_vec();
        }
        // Input frame 0 is `last`, frame k is `input[k - 1]`.
        while self.pos <= frames as f64 {
            let i = self.pos as usize;
            let t = (self.pos - i as f64) as f32;
            for c in 0..channels {
                let at = |k: usize| if k == 0 { self.last[c] } else { input[(k - 1) * channels + c] };
                let (a, b) = (at(i), if i < frames { at(i + 1) } else { at(i) });
                out.push(store(a + (b - a) * t));
            }
            self.pos += self.step;
        }
        self.pos -= frames as f64;
        self.last.copy_from_slice(&input[(frames - 1) * channels..frames * channels]);
    }
}

/// A sample's decoded audio, or the start of a long one's. It may still be
/// on its way: what there is of it can be played already.
pub struct Clip {
    pub channels: usize,
    /// Length, in frames at the mixer's rate.
    pub frames: usize,
    /// Loop start and end (exclusive), likewise.
    pub loop_points: Option<(usize, usize)>,
    /// Only the start is kept: voices play the rest from a [`Stream`].
    pub long: bool,
    /// Its audio, [`PIECE`] frames in each but the last.
    pieces: Box<[OnceLock<Box<[i16]>>]>,
    /// The frames it has in the end, once that is known.
    whole: OnceLock<usize>,
    /// The most it has been needed, as [`Need`].
    asked: AtomicU8,
    pub(crate) late: Arc<Late>,
}

impl Clip {
    /// The first of it is there, or there is nothing to come.
    pub fn begun(&self) -> bool {
        self.pieces.first().is_none_or(|p| p.get().is_some()) || self.whole.get().is_some()
    }

    /// Whether it turned out to have no audio.
    pub fn is_empty(&self) -> bool {
        self.frames == 0 || self.whole.get() == Some(&0)
    }

    /// Whether the frame `at` is decoded, or never will be.
    pub fn has(&self, at: usize) -> bool {
        !self.from(at).is_empty() || self.whole.get().is_some()
    }

    /// The frames kept at hand once all is decoded.
    pub fn kept(&self) -> usize {
        self.whole.get().copied().unwrap_or(if self.long { HEAD.min(self.frames) } else { self.frames })
    }

    /// The decoded frames from `at` on that lie together, interleaved.
    pub fn from(&self, at: usize) -> &[i16] {
        self.pieces.get(at / PIECE).and_then(OnceLock::get)
            .and_then(|p| p.get(at % PIECE * self.channels..)).unwrap_or(&[])
    }

    /// Its frames, when they are all there.
    #[cfg(test)]
    pub fn audio(&self) -> Option<Vec<i16>> {
        self.whole.get()?;
        Some(self.pieces.iter().filter_map(OnceLock::get).flat_map(|p| p.iter().copied()).collect())
    }

    /// What it takes once made as far as it was asked for.
    fn bytes(&self) -> usize {
        let whole = self.asked.load(Ordering::Relaxed) == Need::Now as u8;
        2 * self.channels * self.kept().min(if whole { usize::MAX } else { PIECE })
    }
}

/// What was asked for before it was decoded, since it was last told.
#[derive(Debug, Default)]
pub struct Late {
    /// Blocks of voices that had to be silent, and the most of them in a row
    /// for one.
    pub holes: AtomicU32,
    pub longest: AtomicU32,
    /// Sounds that waited for their samples, and the blocks the one that did
    /// longest waited.
    pub waits: AtomicU32,
    pub waited: AtomicU32,
}

impl Late {
    /// The numbers so far, which start again.
    pub fn take(&self) -> [u32; 4] {
        [&self.holes, &self.longest, &self.waits, &self.waited].map(|n| n.swap(0, Ordering::Relaxed))
    }

    /// A voice has been silent for `blocks`.
    pub fn hole(&self, blocks: u32) {
        self.holes.fetch_add(1, Ordering::Relaxed);
        self.longest.fetch_max(blocks, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct Ahead {
    blocks: VecDeque<Vec<i16>>,
    /// Samples of the first block already read.
    read: usize,
    frames: usize,
    ended: bool,
}

/// The rest of a long sample for one voice, its loops already unrolled.
pub struct Stream {
    channels: usize,
    ahead: Mutex<Ahead>,
}

impl Stream {
    /// Up to `out.len()` samples; returns how many and whether more will come.
    pub fn read(&self, out: &mut [i16]) -> (usize, bool) {
        let Ok(mut a) = self.ahead.lock() else { return (0, false) };
        let mut n = 0;
        while n < out.len() {
            let at = a.read;
            let Some(block) = a.blocks.front() else { break };
            let take = (block.len() - at).min(out.len() - n);
            out[n..n + take].copy_from_slice(&block[at..at + take]);
            let done = at + take == block.len();
            n += take;
            a.read = if done { 0 } else { at + take };
            if done {
                a.blocks.pop_front();
            }
        }
        a.frames -= n / self.channels;
        (n, !(a.ended && a.blocks.is_empty()))
    }

    fn ahead(&self) -> usize {
        self.ahead.lock().map_or(usize::MAX, |a| a.frames)
    }

    fn end(&self) {
        if let Ok(mut a) = self.ahead.lock() { a.ended = true; }
    }
}

/// Decodes what one [`Stream`] will give.
struct Feeding {
    stream: Arc<Stream>,
    decoder: SampleDecoder,
    resampler: Resampler,
    loops_left: i32,
    /// In frames of the sample.
    loop_points: (usize, usize),
    /// Frames to drop before the next ones count: the clip's start, or up to the loop's.
    skip_out: usize,
    skip_in: usize,
    scratch: Vec<f32>,
}

impl Feeding {
    /// Decode a block; false when there is no more.
    fn feed(&mut self) -> bool {
        let channels = self.decoder.channels;
        let before = self.decoder.given;
        let mut block = std::mem::take(&mut self.scratch);
        let more = self.decoder.next(&mut block);
        let after = self.decoder.given;
        let looping = self.loops_left != 0;
        let end = if looping { after.min(self.loop_points.1) } else { after };
        let from = self.skip_in.max(before);
        if end > from {
            let mut out = Vec::new();
            self.resampler.push(&block[(from - before) * channels..(end - before) * channels], channels, &mut out);
            let drop = self.skip_out.min(out.len() / channels);
            self.skip_out -= drop;
            out.drain(..drop * channels);
            if !out.is_empty() {
                if let Ok(mut a) = self.stream.ahead.lock() {
                    a.frames += out.len() / channels;
                    a.blocks.push_back(out);
                }
            }
        }
        self.scratch = block;
        if looping && (after >= self.loop_points.1 || !more) {
            if self.loops_left > 0 {
                self.loops_left -= 1;
            }
            // A sample that gives nothing would loop for ever.
            if after == 0 {
                return false;
            }
            self.decoder.seek(self.loop_points.0);
            self.skip_in = self.loop_points.0;
            return true;
        }
        more
    }
}

/// A clip being decoded.
struct Making {
    bank: Arc<BankFile>,
    index: usize,
    clip: Arc<Clip>,
    /// Pieces to make.
    due: usize,
    /// Once it has begun.
    tools: Option<(SampleDecoder, Resampler)>,
    /// Made and not yet in a piece.
    audio: Vec<i16>,
    /// Pieces made.
    made: usize,
}

impl Making {
    fn new(bank: Arc<BankFile>, index: usize, clip: Arc<Clip>, need: Need) -> Making {
        let due = if need == Need::Now { clip.pieces.len() } else { 1 };
        Making { bank, index, clip, due, tools: None, audio: Vec::new(), made: 0 }
    }

    /// Makes another piece; false when it has all it is to have.
    fn go_on(&mut self, tools: &Arc<Tools>) -> bool {
        let clip = &self.clip;
        // Another may have made what this was to.
        if clip.whole.get().is_some() || (self.due == 1 && clip.begun()) { return false; }
        if self.tools.is_none() {
            let rate = self.bank.fsb.as_ref().and_then(|f| f.samples.get(self.index)).map_or(SAMPLE_RATE, |s| s.frequency);
            match SampleDecoder::new(self.bank.clone(), self.index, tools) {
                Ok(d) => self.tools = Some((d, Resampler::new(rate))),
                Err(e) => {
                    let _ = clip.whole.set(0);
                    tools.faults.tell(e);
                    return false;
                }
            }
        }
        let Some((decoder, resampler)) = &mut self.tools else { return false };
        let kept = if clip.long { HEAD.min(clip.frames) } else { clip.frames };
        let size = PIECE.min(kept - self.made * PIECE) * clip.channels;
        self.audio.reserve(size);
        let mut block = Vec::new();
        let mut more = true;
        while self.audio.len() < size && more {
            more = decoder.next(&mut block);
            resampler.push(&block, clip.channels, &mut self.audio);
        }
        let rest = self.audio.split_off(self.audio.len().min(size));
        let piece = std::mem::replace(&mut self.audio, rest);
        let last = self.made + 1 == clip.pieces.len() || piece.len() < size;
        let frames = self.made * PIECE + piece.len() / clip.channels;
        if let Some(p) = clip.pieces.get(self.made).filter(|_| !piece.is_empty()) {
            let _ = p.set(piece.into_boxed_slice());
        }
        self.made += 1;
        if last { let _ = clip.whole.set(frames); }
        !last && self.made < self.due
    }
}

fn feeding(bank: Arc<BankFile>, index: usize, stream: Arc<Stream>, loops: i32, from: usize, tools: &Arc<Tools>) -> Option<Feeding> {
    let (rate, points, frames) = {
        let s = bank.fsb.as_ref()?.samples.get(index)?;
        (s.frequency, s.loop_points, s.frames as usize)
    };
    let loop_points = points
        .map(|(a, b)| (a as usize, (b as usize).saturating_add(1)))
        .filter(|&(a, b)| a < b && b <= frames)
        .unwrap_or((0, frames));
    let mut decoder = SampleDecoder::new(bank, index, tools).ok()?;
    let mut skip_out = HEAD.max(from);
    // At another rate the place is right to within a frame: only worth it
    // when it is far.
    if rate == SAMPLE_RATE || skip_out > 4 * HEAD {
        decoder.seek((skip_out as u64 * u64::from(rate) / u64::from(SAMPLE_RATE)) as usize);
        skip_out = skip_out.saturating_sub((decoder.given as u64 * u64::from(SAMPLE_RATE) / u64::from(rate.max(1))) as usize);
    }
    Some(Feeding {
        stream,
        decoder,
        resampler: Resampler::new(rate),
        loops_left: loops,
        loop_points,
        skip_out,
        skip_in: 0,
        scratch: Vec::new(),
    })
}

/// A stream asked for.
struct Asked {
    bank: Arc<BankFile>,
    index: usize,
    stream: Arc<Stream>,
    loops: i32,
    from: usize,
}

enum Job {
    Clip(Making),
    Open(Asked),
    Stream(Box<Feeding>),
}

/// What there is to decode, by how soon it is needed.
#[derive(Default)]
struct Queue {
    /// Clips somebody waits for, that have nothing yet.
    first: VecDeque<Making>,
    opened: VecDeque<Asked>,
    streams: Vec<Box<Feeding>>,
    /// The rest of the clips that play.
    going: VecDeque<Making>,
    /// The start of those that may.
    maybe: VecDeque<Making>,
    closed: bool,
}

impl Queue {
    /// The stream with the least ahead of it, if that is under `frames`.
    fn thirsty(&mut self, frames: usize) -> Option<Job> {
        let (k, ahead) = self.streams.iter().map(|f| f.stream.ahead()).enumerate().min_by_key(|(_, ahead)| *ahead)?;
        (ahead < frames).then(|| Job::Stream(self.streams.swap_remove(k)))
    }

    /// What is most needed.
    fn next(&mut self) -> Option<Job> {
        // Those whose voice is gone.
        self.streams.retain(|f| Arc::strong_count(&f.stream) > 1);
        self.thirsty(SHORT / 2)
            .or_else(|| self.first.pop_front().map(Job::Clip))
            .or_else(|| self.opened.pop_front().map(Job::Open))
            .or_else(|| self.thirsty(SHORT))
            .or_else(|| self.going.pop_front().map(Job::Clip))
            .or_else(|| self.maybe.pop_front().map(Job::Clip))
            .or_else(|| self.thirsty(AHEAD))
    }
}

/// What decoding takes besides the samples.
struct Tools {
    setups: SetupHeaders,
    decoders: Decoders,
    faults: Faults,
}

/// Where the work is left for the decoding threads.
#[derive(Default)]
struct Shop {
    queue: Mutex<Queue>,
    wake: Condvar,
}

impl Shop {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn put(&self, put: impl FnOnce(&mut Queue)) {
        put(&mut self.queue());
        self.wake.notify_one();
    }
}

/// A decoding thread: what is needed soonest first, a little at a time.
fn work(shop: &Shop, tools: &Arc<Tools>) {
    let mut queue = shop.queue();
    loop {
        if queue.closed { return; }
        let Some(job) = queue.next() else {
            // The streams run low by themselves.
            queue = if queue.streams.is_empty() {
                shop.wake.wait(queue).unwrap_or_else(|e| e.into_inner())
            } else {
                shop.wake.wait_timeout(queue, Duration::from_millis(20)).map_or_else(|e| e.into_inner().0, |w| w.0)
            };
            continue;
        };
        drop(queue);
        let back = match job {
            Job::Clip(mut making) => making.go_on(tools).then_some(Job::Clip(making)),
            Job::Open(a) => {
                let made = feeding(a.bank, a.index, a.stream.clone(), a.loops, a.from, tools);
                if made.is_none() { a.stream.end(); }
                made.map(|f| Job::Stream(Box::new(f)))
            }
            Job::Stream(mut f) => {
                let until = (f.stream.ahead() + TURN).min(AHEAD);
                let mut more = true;
                while more && f.stream.ahead() < until && Arc::strong_count(&f.stream) > 1 { more = f.feed(); }
                if !more { f.stream.end(); }
                more.then_some(Job::Stream(f))
            }
        };
        queue = shop.queue();
        match back {
            Some(Job::Clip(m)) => queue.going.push_back(m),
            Some(Job::Stream(f)) => queue.streams.push(f),
            Some(Job::Open(_)) | None => {}
        }
    }
}

/// What went wrong, each thing said once.
#[derive(Default)]
struct Faults(Mutex<HashSet<String>>);

impl Faults {
    fn tell(&self, fault: Fault) {
        let text = fault.to_string();
        if let Ok(mut known) = self.0.lock() {
            if known.len() < 20 && known.insert(text.clone()) {
                eprintln!("audio: a sound cannot be decoded: {text}");
            }
        }
    }
}

struct Kept {
    clip: Arc<Clip>,
    /// When it was last asked for.
    used: u64,
    bytes: usize,
}

/// The samples in use and who decodes them.
pub struct Decoding {
    tools: Arc<Tools>,
    clips: HashMap<(usize, u32), Kept>,
    bytes: usize,
    clock: u64,
    workers: Option<Arc<Shop>>,
    pub late: Arc<Late>,
}

impl Drop for Decoding {
    fn drop(&mut self) {
        if let Some(w) = &self.workers {
            w.queue().closed = true;
            w.wake.notify_all();
        }
    }
}

impl Decoding {
    pub fn new(setups: SetupHeaders) -> Self {
        let tools = Tools { setups, decoders: Default::default(), faults: Default::default() };
        Decoding { tools: Arc::new(tools), clips: HashMap::new(), bytes: 0, clock: 0, workers: None, late: Default::default() }
    }

    /// Change the setup packets (before [`Decoding::start`]).
    pub fn set_setups(&mut self, setups: SetupHeaders) {
        self.tools = Arc::new(Tools { setups, decoders: Default::default(), faults: Default::default() });
    }

    /// Decode on `threads` of its own from now on. Each calls `begin` first.
    pub fn start(&mut self, threads: usize, begin: fn()) -> std::io::Result<()> {
        let shop = Arc::new(Shop::default());
        for k in 0..threads.max(1) {
            let (its, tools) = (shop.clone(), self.tools.clone());
            let made = std::thread::Builder::new().name("audio decode".into()).spawn(move || {
                begin();
                work(&its, &tools);
            });
            // One is enough to go on.
            if k == 0 { made?; }
        }
        self.workers = Some(shop);
        Ok(())
    }

    pub fn in_background(&self) -> bool {
        self.workers.is_some()
    }

    /// Sample `index` of bank number `bank`, decoded or about to be.
    pub fn clip(&mut self, bank: usize, file: &Arc<BankFile>, index: u32, need: Need) -> Option<Arc<Clip>> {
        self.clock += 1;
        let clip = match self.clips.get_mut(&(bank, index)) {
            Some(kept) => {
                kept.used = self.clock;
                kept.clip.clone()
            }
            None => {
                let clip = Arc::new(self.unmade(file, index)?);
                self.clips.insert((bank, index), Kept { clip: clip.clone(), used: self.clock, bytes: 0 });
                clip
            }
        };
        if clip.asked.fetch_max(need as u8, Ordering::Relaxed) < need as u8 {
            let mut making = Making::new(file.clone(), index as usize, clip.clone(), need);
            match &self.workers {
                Some(w) => w.put(|q| match need {
                    Need::Maybe => q.maybe.push_back(making),
                    _ if clip.begun() => q.going.push_back(making),
                    _ => q.first.push_back(making),
                }),
                None => while making.go_on(&self.tools) {},
            }
            if let Some(kept) = self.clips.get_mut(&(bank, index)) {
                self.bytes += clip.bytes() - std::mem::replace(&mut kept.bytes, clip.bytes());
            }
            self.make_room();
        }
        Some(clip)
    }

    /// Sample `index` of `file` with nothing decoded.
    fn unmade(&self, file: &BankFile, index: u32) -> Option<Clip> {
        let s = file.fsb.as_ref()?.samples.get(index as usize)?;
        let scaled = |f: usize| (f as u64 * u64::from(SAMPLE_RATE) / u64::from(s.frequency.max(1))) as usize;
        let frames = scaled(s.frames as usize);
        let loop_points = s
            .loop_points
            .map(|(a, b)| (scaled(a as usize), scaled((b as usize).saturating_add(1))))
            .filter(|&(a, b)| a < b && b <= frames);
        let long = self.workers.is_some() && frames > (LONG_SECONDS * SAMPLE_RATE) as usize;
        Some(Clip {
            channels: s.channels.max(1) as usize,
            frames,
            loop_points,
            long,
            pieces: (0..if long { HEAD } else { frames }.div_ceil(PIECE)).map(|_| OnceLock::new()).collect(),
            whole: OnceLock::new(),
            asked: AtomicU8::new(0),
            late: self.late.clone(),
        })
    }

    /// Forget the samples nobody has played for longest.
    fn make_room(&mut self) {
        while self.bytes > KEPT_BYTES {
            let idle = self.clips.iter().filter(|(_, k)| Arc::strong_count(&k.clip) == 1).min_by_key(|(_, k)| k.used);
            let Some(key) = idle.map(|(k, _)| *k) else { break };
            if let Some(kept) = self.clips.remove(&key) {
                self.bytes -= kept.bytes;
            }
        }
    }

    /// What follows a long clip's start, for one voice that starts `from`
    /// frames into it.
    pub fn stream(&self, file: &Arc<BankFile>, index: u32, clip: &Clip, loops: i32, from: usize) -> Option<Arc<Stream>> {
        let stream = Arc::new(Stream { channels: clip.channels, ahead: Mutex::default() });
        let asked = Asked { bank: file.clone(), index: index as usize, stream: stream.clone(), loops, from };
        self.workers.as_ref()?.put(|q| q.opened.push_back(asked));
        Some(stream)
    }

    /// Which sample a clip is, for tests and tools.
    pub fn sample_of(&self, clip: &Arc<Clip>) -> Option<(usize, u32)> {
        self.clips.iter().find(|(_, k)| Arc::ptr_eq(&k.clip, clip)).map(|(k, _)| *k)
    }
}

/// How much a sample is needed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Need {
    /// It may play later: how it starts, when there is nothing better to do.
    Maybe = 1,
    /// It may be about to: how it starts, at once.
    Soon,
    /// It plays: all of it.
    Now,
}

/// The setup packets the samples of `bank` ask for.
pub fn setups_wanted(bank: &BankFile, wanted: &mut HashSet<u32>) {
    let Some(fsb) = bank.fsb.as_ref().filter(|f| f.codec == Codec::Vorbis) else { return };
    let bytes = bank.fsb_bytes();
    wanted.extend(fsb.samples.iter().filter(|s| s.chunk(bytes, chunk::VORBIS_DATA).is_some()).filter_map(|s| setup_crc(bytes, s)));
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fsb5::{Fsb5, Sample};

    /// A bank holding one sample of `data`.
    pub(crate) fn bank(codec: Codec, channels: u32, frequency: u32, frames: u32, loop_points: Option<(u32, u32)>, data: &[u8]) -> Arc<BankFile> {
        let dir = std::env::temp_dir().join(format!("pz-audio-samples-{}-{:p}", std::process::id(), data.as_ptr()));
        std::fs::write(&dir, data).unwrap();
        let file = std::fs::File::open(&dir).unwrap();
        let sample = Sample { name: None, frequency, channels, frames, data: 0..data.len(), loop_points, chunks: vec![] };
        let bank = BankFile::of_samples(&file, Fsb5 { version: 1, codec, samples: vec![sample] }).unwrap();
        let _ = std::fs::remove_file(&dir);
        Arc::new(bank)
    }

    /// A mono bank whose samples each hold one value for so many frames.
    pub(crate) fn steady_bank(name: &str, samples: &[(i16, usize)]) -> Arc<BankFile> {
        let path = std::env::temp_dir().join(format!("pz-audio-steady-{}-{name}", std::process::id()));
        let mut data = Vec::new();
        let samples = samples.iter().map(|&(value, frames)| {
            let start = data.len();
            data.extend(value.to_le_bytes().repeat(frames));
            Sample { name: None, frequency: 48000, channels: 1, frames: frames as u32, data: start..data.len(), loop_points: None, chunks: vec![] }
        }).collect();
        std::fs::write(&path, &data).unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let bank = BankFile::of_samples(&file, Fsb5 { version: 1, codec: Codec::Pcm16, samples }).unwrap();
        let _ = std::fs::remove_file(&path);
        Arc::new(bank)
    }

    fn ramp(frames: usize) -> Vec<u8> {
        (0..frames).flat_map(|i| ((i % 30000) as i16).to_le_bytes()).collect()
    }

    #[test]
    fn pcm_plays_as_it_is_and_other_rates_are_brought_to_the_mixer_s() {
        let same = bank(Codec::Pcm16, 1, 48000, 5000, Some((100, 4999)), &ramp(5000));
        let mut d = Decoding::new(SetupHeaders::default());
        let clip = d.clip(0, &same, 0, Need::Now).unwrap();
        assert_eq!((clip.frames, clip.loop_points, clip.long), (5000, Some((100, 5000)), false));
        assert_eq!(clip.audio().unwrap()[1234], 1234);
        assert_eq!(d.sample_of(&clip), Some((0, 0)));

        let half = bank(Codec::Pcm16, 1, 24000, 5000, None, &ramp(5000));
        let clip = d.clip(1, &half, 0, Need::Now).unwrap();
        assert_eq!(clip.frames, 10000);
        let audio = clip.audio().unwrap();
        assert!(audio.len() >= 9998, "{}", audio.len());
        for i in (10..9900).step_by(97) {
            assert!((i32::from(audio[i]) - i as i32 / 2).abs() <= 1, "{i}: {}", audio[i]);
        }
    }

    #[test]
    fn fadpcm_blocks_follow_their_predictor() {
        // Predictor 0 with shift 0 in every group: each nibble times 64 >> 6... of 2^10.
        let mut block = vec![0u8; FADPCM_BLOCK];
        block[0x0c] = 0x21; // samples 0 and 1 are nibbles 1 and 2
        let b = bank(Codec::FAdpcm, 1, 48000, 256, None, &block);
        let mut d = Decoding::new(SetupHeaders::default());
        let clip = d.clip(0, &b, 0, Need::Now).unwrap();
        let one = (1i32 << 28 >> 22) >> 6;
        assert_eq!(&clip.audio().unwrap()[..3], [one as i16, 2 * one as i16, 0]);
        // Predictor 1 repeats 60/64 of the last sample.
        let mut block = vec![0u8; FADPCM_BLOCK];
        block[..4].copy_from_slice(&0x1111_1111u32.to_le_bytes());
        block[8..10].copy_from_slice(&6400i16.to_le_bytes());
        let b = bank(Codec::FAdpcm, 1, 48000, 256, None, &block);
        let clip = d.clip(1, &b, 0, Need::Now).unwrap();
        assert_eq!(&clip.audio().unwrap()[..2], [6000, 5625]);
    }

    #[test]
    fn a_long_sample_is_streamed_with_its_loops() {
        let frames = 48000 * 9;
        let b = bank(Codec::Pcm16, 1, 48000, frames, Some((1000, frames - 1)), &ramp(frames as usize));
        let mut d = Decoding::new(SetupHeaders::default());
        d.start(2, || ()).unwrap();
        let clip = d.clip(0, &b, 0, Need::Now).unwrap();
        assert!(clip.long);
        let stream = d.stream(&b, 0, &clip, 1, 0).unwrap();
        let start = std::time::Instant::now();
        while clip.audio().is_none() {
            assert!(start.elapsed().as_secs() < 20);
            std::thread::sleep(Duration::from_millis(1));
        }
        let mut heard: Vec<i16> = clip.audio().unwrap().to_vec();
        assert_eq!(heard.len(), HEAD);
        let mut block = vec![0; 4096];
        loop {
            let (n, more) = stream.read(&mut block);
            heard.extend_from_slice(&block[..n]);
            if !more {
                break;
            }
            assert!(start.elapsed().as_secs() < 20);
            if n == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        let expected: Vec<i16> = (0..frames).chain(1000..frames).map(|i| (i % 30000) as i16).collect();
        assert_eq!(heard.len(), expected.len());
        assert!(heard == expected);
    }

    /// `PZ_GAME_DIR=... cargo test -p pz-audio --release -- --ignored`.
    #[test]
    #[ignore]
    fn a_stream_from_the_middle_of_a_game_sample_is_its_sound_from_there() {
        let Some(dir) = std::env::var_os("PZ_GAME_DIR") else { return };
        let dir = std::path::PathBuf::from(dir);
        let mut tried = 0;
        for path in crate::startup_bank_paths(&dir) {
            let file = Arc::new(BankFile::open(&path).unwrap());
            let Some(fsb) = &file.fsb else { continue };
            let setups = || SetupHeaders::from_game_dir(&dir).unwrap();
            let mut d = Decoding::new(setups());
            d.start(1, || ()).unwrap();
            let known = setups();
            let long = |s: &Sample| s.frequency == SAMPLE_RATE && (20..90).contains(&(s.frames / SAMPLE_RATE));
            for (k, s) in fsb.samples.iter().enumerate().filter(|(_, s)| long(s)).step_by(37) {
                let all = file.decoder(k, &known).unwrap().decode_all().unwrap();
                let clip = d.clip(0, &file, k as u32, Need::Now).unwrap();
                for from in [0, 47_679, 47_680, 300_001, s.frames as usize - 5000] {
                    let stream = d.stream(&file, k as u32, &clip, 0, from).unwrap();
                    let start = from.max(HEAD) * clip.channels;
                    let mut heard = Vec::new();
                    let mut block = vec![0; 4096 * clip.channels];
                    loop {
                        let (n, more) = stream.read(&mut block);
                        heard.extend_from_slice(&block[..n]);
                        if !more { break; }
                        if n == 0 { std::thread::sleep(Duration::from_millis(1)); }
                    }
                    assert_eq!(heard.len(), all.len() - start, "sample {k} from {from}");
                    assert!(heard.iter().zip(&all[start..]).all(|(a, b)| *a == store(*b)), "sample {k} from {from}");
                    tried += 1;
                }
            }
        }
        assert!(tried > 0);
    }

    #[test]
    fn old_samples_make_room_for_new_ones() {
        let data = ramp(48000 * 6);
        let b = bank(Codec::Pcm16, 1, 48000, 48000 * 6, None, &data);
        let mut d = Decoding::new(SetupHeaders::default());
        let held = d.clip(0, &b, 0, Need::Now).unwrap();
        for i in 1..200 {
            d.clip(i, &b, 0, Need::Now).unwrap();
        }
        assert!(d.bytes <= KEPT_BYTES);
        assert!(d.clips.len() < 100);
        assert_eq!(d.sample_of(&held), Some((0, 0)));
    }

    #[test]
    fn a_sample_without_its_setup_packet_is_silent_not_stuck() {
        let mut data = vec![0u8; 64];
        data[0] = 1;
        let dir = std::env::temp_dir().join(format!("pz-audio-setup-{}", std::process::id()));
        std::fs::write(&dir, &data).unwrap();
        let file = std::fs::File::open(&dir).unwrap();
        let sample = Sample { name: None, frequency: 48000, channels: 1, frames: 100, data: 32..64, loop_points: None, chunks: vec![(chunk::VORBIS_DATA, 0..8)] };
        let b = Arc::new(BankFile::of_samples(&file, Fsb5 { version: 1, codec: Codec::Vorbis, samples: vec![sample] }).unwrap());
        let mut wanted = HashSet::new();
        setups_wanted(&b, &mut wanted);
        assert_eq!(wanted.into_iter().collect::<Vec<_>>(), [1]);
        let clip = Decoding::new(SetupHeaders::default()).clip(0, &b, 0, Need::Now).unwrap();
        assert_eq!(clip.audio(), Some(vec![]));
        assert!(clip.begun() && clip.is_empty() && clip.has(50));
        let _ = std::fs::remove_file(&dir);
    }
}
