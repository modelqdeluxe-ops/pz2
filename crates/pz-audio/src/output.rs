//! Live output: a thread mixes stereo blocks of a [`Studio`] ahead of time and
//! the default device plays them through cpal, resampled when it does not run
//! at 48 kHz. The device asks at moments of its own and cannot wait: mixing
//! when it does, with the game holding the studio, is heard as crackle.

use crate::dsp::dynamics::Ceiling;
use crate::studio::{hold, Studio, SAMPLE_RATE};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Frames the studio mixes per call.
const BLOCK: usize = 512;
/// Frames the ring holds, a power of two.
const RING: usize = 16384;
/// Frames kept ready: 43 ms, and up to a sixth of a second on a computer
/// that does not keep up with that. All that is kept is heard late, so it is
/// no more than what is needed for longer than it is needed.
const AHEAD: usize = BLOCK * 4;
const MOST_AHEAD: usize = BLOCK * 16;
/// Frames without trouble after which less is kept; more of them each time
/// that it turns out to have been too soon.
const CALM: usize = SAMPLE_RATE as usize * 2;
const MOST_CALM: usize = SAMPLE_RATE as usize * 60;

/// Mixed frames on their way from the mixing thread to the device's.
struct Ring {
    frames: Vec<[AtomicU32; 2]>,
    /// Frames written and read so far.
    written: AtomicUsize,
    read: AtomicUsize,
    /// How many to keep ready.
    ahead: AtomicUsize,
    gaps: AtomicU32,
    /// The loudest sample, as bits, and the time spent mixing, in
    /// microseconds, since last asked.
    peak: AtomicU32,
    busy: AtomicU32,
    /// Times the device was left without sound because its thread came after
    /// what it had been given was over, and the longest it took, in
    /// microseconds, since last asked.
    late: AtomicU32,
    longest: AtomicU32,
    /// The device is gone, and with it the sound.
    lost: AtomicBool,
    stop: AtomicBool,
}

impl Ring {
    fn new() -> Self {
        Self {
            frames: (0..RING).map(|_| [AtomicU32::new(0), AtomicU32::new(0)]).collect(),
            written: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
            ahead: AtomicUsize::new(AHEAD),
            gaps: AtomicU32::new(0),
            peak: AtomicU32::new(0),
            busy: AtomicU32::new(0),
            late: AtomicU32::new(0),
            longest: AtomicU32::new(0),
            lost: AtomicBool::new(false),
            stop: AtomicBool::new(false),
        }
    }

    fn ready(&self) -> usize {
        self.written.load(Ordering::Acquire).wrapping_sub(self.read.load(Ordering::Acquire))
    }

    /// Only the mixing thread, and only with room for it.
    fn push(&self, block: &[f32]) {
        let at = self.written.load(Ordering::Relaxed);
        for (i, frame) in block.chunks_exact(2).enumerate() {
            let slot = &self.frames[at.wrapping_add(i) % RING];
            slot[0].store(frame[0].to_bits(), Ordering::Relaxed);
            slot[1].store(frame[1].to_bits(), Ordering::Relaxed);
        }
        self.written.store(at.wrapping_add(block.len() / 2), Ordering::Release);
    }

    /// Only the device's thread.
    fn pop(&self) -> Option<[f32; 2]> {
        let at = self.read.load(Ordering::Relaxed);
        if at == self.written.load(Ordering::Acquire) { return None; }
        let slot = &self.frames[at % RING];
        let frame = [0, 1].map(|k| f32::from_bits(slot[k].load(Ordering::Relaxed)));
        self.read.store(at.wrapping_add(1), Ordering::Release);
        Some(frame)
    }
}

/// Keeps the ring full until told to stop.
fn mix_ahead(studio: &Mutex<Studio>, ring: &Ring) {
    let mut block = vec![0f32; BLOCK * 2];
    // Sounds of every kind add up: too many at once are turned down, not cut.
    let mut limiter = Ceiling::default();
    let mut faults = 0;
    while !ring.stop.load(Ordering::Acquire) {
        if ring.ready() + BLOCK > ring.ahead.load(Ordering::Relaxed).max(BLOCK) {
            // The device's thread wakes it as it takes frames.
            std::thread::park_timeout(Duration::from_millis(5));
            continue;
        }
        block.fill(0.0);
        let begun = Instant::now();
        // A fault while the game held it leaves the sounds as they were, and
        // one here costs what was playing: this thread never ends, nor
        // leaves the studio locked for the game.
        let mixed = std::panic::catch_unwind(AssertUnwindSafe(|| hold(studio).mix(&mut block)));
        if mixed.is_err() {
            hold(studio).recover();
            block.fill(0.0);
            faults += 1;
            // A second fault right after the first would never stop.
            if faults > 200 { return; }
        }
        limiter.process(&mut block);
        ring.busy.fetch_add(begun.elapsed().as_micros() as u32, Ordering::Relaxed);
        // One bad sample would stay in the limiter for good.
        if block.iter().any(|s| !s.is_finite()) {
            block.fill(0.0);
            limiter = Ceiling::default();
        }
        let peak = block.iter().fold(0f32, |p, s| p.max(s.abs()));
        if peak > f32::from_bits(ring.peak.load(Ordering::Relaxed)) { ring.peak.store(peak.to_bits(), Ordering::Relaxed); }
        ring.push(&block);
    }
}

/// The mix written in a `.wav` as the game goes on, without a device: what
/// would be heard, to look at it. Next to it, in a `.txt`, what plays every
/// second and how loud all of it is before the limiter.
pub struct Recorder {
    studio: Arc<Mutex<Studio>>,
    limiter: Ceiling,
    file: std::io::BufWriter<std::fs::File>,
    notes: std::fs::File,
    /// The loudest sample and the sum of the squares since the last note.
    loud: (f32, f64),
    /// Seconds asked for and not mixed yet.
    owed: f64,
    frames: u32,
}

impl Recorder {
    pub fn start(studio: Arc<Mutex<Studio>>, path: &std::path::Path) -> std::io::Result<Recorder> {
        let mut r = Recorder {
            studio,
            limiter: Ceiling::default(),
            file: std::io::BufWriter::new(std::fs::File::create(path)?),
            notes: std::fs::File::create(path.with_extension("txt"))?,
            loud: (0.0, 0.0),
            owed: 0.0,
            frames: 0,
        };
        r.header()?;
        Ok(r)
    }

    /// 48 kHz stereo in 32-bit floats: nothing is cut on its way.
    fn header(&mut self) -> std::io::Result<()> {
        use std::io::{Seek, SeekFrom, Write};
        let data = self.frames.saturating_mul(8);
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(b"RIFF")?;
        self.file.write_all(&data.saturating_add(36).to_le_bytes())?;
        self.file.write_all(b"WAVEfmt ")?;
        self.file.write_all(&16u32.to_le_bytes())?;
        self.file.write_all(&3u16.to_le_bytes())?;
        self.file.write_all(&2u16.to_le_bytes())?;
        self.file.write_all(&SAMPLE_RATE.to_le_bytes())?;
        self.file.write_all(&(SAMPLE_RATE * 8).to_le_bytes())?;
        self.file.write_all(&8u16.to_le_bytes())?;
        self.file.write_all(&32u16.to_le_bytes())?;
        self.file.write_all(b"data")?;
        self.file.write_all(&data.to_le_bytes())?;
        self.file.seek(SeekFrom::End(0))?;
        Ok(())
    }

    /// Mixes what is heard in the next `seconds`.
    pub fn advance(&mut self, seconds: f64) -> std::io::Result<()> {
        use std::io::Write;
        self.owed += seconds.clamp(0.0, 1.0);
        let block_seconds = BLOCK as f64 / f64::from(SAMPLE_RATE);
        let mut block = vec![0f32; BLOCK * 2];
        while self.owed >= block_seconds {
            self.owed -= block_seconds;
            block.fill(0.0);
            hold(&self.studio).mix(&mut block);
            for s in &block { self.loud = (self.loud.0.max(s.abs()), self.loud.1 + f64::from(s * s)); }
            self.limiter.process(&mut block);
            for s in &block { self.file.write_all(&s.to_le_bytes())?; }
            let second = self.frames / SAMPLE_RATE;
            self.frames += BLOCK as u32;
            if self.frames / SAMPLE_RATE != second {
                let (peak, squares) = std::mem::take(&mut self.loud);
                let db = |v: f64| 20.0 * v.max(1e-6).log10();
                let mean = (squares / f64::from(SAMPLE_RATE * 2)).sqrt();
                writeln!(self.notes, "{} s: peak {:.1} dB, {:.1} dB on average", second + 1, db(f64::from(peak)), db(mean))?;
                for line in hold(&self.studio).now_playing() { writeln!(self.notes, "  {line}")?; }
            }
        }
        // The file is good at any moment, however the game ends.
        self.header()
    }
}

/// How the output has done since it was last asked.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Health {
    /// Times the device found nothing ready.
    pub gaps: u32,
    /// The loudest sample.
    pub peak: f32,
    /// Seconds spent mixing.
    pub mixing: f32,
    /// Milliseconds kept ready.
    pub ahead: u32,
    /// Times the device's own thread came too late, and the longest it was
    /// away, in milliseconds.
    pub late: u32,
    pub longest: f32,
}

/// When the device's thread comes, and whether it was in time.
struct Watch {
    ring: Arc<Ring>,
    rate: u32,
    last: Option<Instant>,
    /// Frames the device holds: the most it has asked for.
    holds: usize,
}

impl Watch {
    fn came(&mut self, now: Instant, frames: usize) {
        if let Some(last) = self.last.replace(now) {
            let away = now.saturating_duration_since(last);
            self.ring.longest.fetch_max(away.as_micros().min(u128::from(u32::MAX)) as u32, Ordering::Relaxed);
            let held = Duration::from_secs_f64(self.holds as f64 / f64::from(self.rate.max(1)));
            if away > held { self.ring.late.fetch_add(1, Ordering::Relaxed); }
        }
        self.holds = self.holds.max(frames);
    }
}

/// Keeps the device stream alive; dropping it stops playback.
pub struct Output {
    stream: Option<cpal::Stream>,
    ring: Arc<Ring>,
    mixer: Option<std::thread::JoinHandle<()>>,
    pub device_rate: u32,
    pub device_channels: u16,
    pub device_name: String,
    pub device_format: cpal::SampleFormat,
}

impl Drop for Output {
    fn drop(&mut self) {
        self.ring.stop.store(true, Ordering::Release);
        if let Some(mixer) = self.mixer.take() {
            mixer.thread().unpark();
            let _ = mixer.join();
        }
    }
}

/// Takes 48 kHz stereo from the ring and converts it to the device rate.
struct Feeder {
    ring: Arc<Ring>,
    /// The two frames being played between, and how far.
    from: [f32; 2],
    to: [f32; 2],
    at: f64,
    step: f64,
    /// Whether the last frame was missing.
    dry: bool,
    /// Frames played since the last gap or change, and the fewest that were
    /// ready meanwhile.
    calm: usize,
    fewest: usize,
    /// How long it has to be calm for less to be kept.
    patience: usize,
    /// Less has been kept since the last gap.
    lowered: bool,
}

impl Feeder {
    fn new(ring: Arc<Ring>, device_rate: u32) -> Self {
        Self { ring, from: [0.0; 2], to: [0.0; 2], at: 1.0, step: f64::from(SAMPLE_RATE) / f64::from(device_rate.max(1)), dry: true,
            calm: 0, fewest: usize::MAX, patience: CALM, lowered: false }
    }

    fn next(&mut self) -> [f32; 2] {
        // After a gap, only with the whole margin again: one at a time they
        // would all be late.
        let ahead = self.ring.ahead.load(Ordering::Relaxed);
        if self.dry && self.ring.ready() + BLOCK <= ahead { return self.to.map(|v| v * 0.99); }
        if let Some(frame) = self.ring.pop() {
            self.dry = false;
            self.settle(ahead);
            return frame;
        }
        self.dry = true;
        if std::mem::take(&mut self.lowered) {
            self.patience = (self.patience * 2).min(MOST_CALM);
        }
        (self.calm, self.fewest) = (0, usize::MAX);
        self.ring.gaps.fetch_add(1, Ordering::Relaxed);
        self.ring.ahead.store((ahead + BLOCK).min(MOST_AHEAD), Ordering::Relaxed);
        self.to.map(|v| v * 0.99)
    }

    /// One hitch must not leave everything late for the rest of the game:
    /// when a good part of what is kept has not been needed for a while, a
    /// block less is. The mixer skips one, and nothing is cut.
    fn settle(&mut self, ahead: usize) {
        self.calm += 1;
        self.fewest = self.fewest.min(self.ring.ready());
        if self.calm < self.patience {
            return;
        }
        if ahead > AHEAD && self.fewest > BLOCK * 2 {
            self.ring.ahead.store(ahead - BLOCK, Ordering::Relaxed);
            self.lowered = true;
        }
        (self.calm, self.fewest) = (0, usize::MAX);
    }

    fn frame(&mut self) -> [f32; 2] {
        while self.at >= 1.0 {
            self.at -= 1.0;
            self.from = self.to;
            self.to = self.next();
        }
        let t = self.at as f32;
        self.at += self.step;
        [0, 1].map(|k| self.from[k] + (self.to[k] - self.from[k]) * t)
    }
}

impl Output {
    /// How it has done since the last call.
    pub fn health(&self) -> Health {
        let ring = &self.ring;
        Health {
            gaps: ring.gaps.swap(0, Ordering::Relaxed),
            peak: f32::from_bits(ring.peak.swap(0, Ordering::Relaxed)),
            mixing: ring.busy.swap(0, Ordering::Relaxed) as f32 / 1e6,
            ahead: (ring.ahead.load(Ordering::Relaxed) * 1000 / SAMPLE_RATE as usize) as u32,
            late: ring.late.swap(0, Ordering::Relaxed),
            longest: ring.longest.swap(0, Ordering::Relaxed) as f32 / 1000.0,
        }
    }

    /// The device went away: nothing is heard until it is started again.
    pub fn lost(&self) -> bool {
        self.ring.lost.load(Ordering::Relaxed)
    }

    /// Plays `studio` from here on. The mixing thread calls `begin` first,
    /// and so does the device's (for their priority): cpal asks for its own,
    /// but gives the thread's number where Windows wants its handle, and
    /// it stays like any other.
    pub fn start(studio: Arc<Mutex<Studio>>, begin: fn()) -> Result<Output, String> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or("no audio output device")?;
        let config = device.default_output_config().map_err(|e| e.to_string())?;
        let device_rate = config.sample_rate().0;
        let device_channels = config.channels();
        let device_format = config.sample_format();
        let device_name = device.name().unwrap_or_default();
        let ring = Arc::new(Ring::new());
        let mixer = {
            let ring = ring.clone();
            std::thread::Builder::new().name("sound mixer".into()).spawn(move || {
                begin();
                mix_ahead(&studio, &ring);
            }).map_err(|e| e.to_string())?
        };
        let waker = mixer.thread().clone();
        let mut feeder = Feeder::new(ring.clone(), device_rate);
        let mut watch = Watch { ring: ring.clone(), rate: device_rate, last: None, holds: 0 };
        let gone = ring.clone();
        // From here on dropping it ends the thread.
        let mut output = Output { stream: None, ring, mixer: Some(mixer), device_rate, device_channels, device_name, device_format };
        let ch = device_channels.max(1) as usize;
        let err = move |e| {
            eprintln!("pz-audio: output stream error: {e}");
            if matches!(e, cpal::StreamError::DeviceNotAvailable) { gone.lost.store(true, Ordering::Relaxed); }
        };
        macro_rules! stream {
            ($t:ty, $convert:expr) => {
                device.build_output_stream(
                    &config.into(),
                    move |data: &mut [$t], _: &cpal::OutputCallbackInfo| {
                        if watch.last.is_none() { begin(); }
                        watch.came(Instant::now(), data.len() / ch);
                        for frame in data.chunks_mut(ch) {
                            let [l, r] = feeder.frame();
                            for (k, s) in frame.iter_mut().enumerate() {
                                // A single speaker plays both sides.
                                let v = match k {
                                    0 if ch == 1 => (l + r) * 0.5,
                                    0 => l,
                                    1 => r,
                                    _ => 0.0,
                                };
                                *s = $convert(v.clamp(-1.0, 1.0));
                            }
                        }
                        waker.unpark();
                    },
                    err,
                    None,
                )
            };
        }
        let stream = match device_format {
            cpal::SampleFormat::F32 => stream!(f32, |v: f32| v),
            cpal::SampleFormat::F64 => stream!(f64, |v: f32| f64::from(v)),
            cpal::SampleFormat::I16 => stream!(i16, |v: f32| (v * 32767.0) as i16),
            cpal::SampleFormat::I32 => stream!(i32, |v: f32| (f64::from(v) * 2_147_483_647.0) as i32),
            cpal::SampleFormat::U16 => stream!(u16, |v: f32| ((v + 1.0) * 32767.5) as u16),
            cpal::SampleFormat::U8 => stream!(u8, |v: f32| ((v + 1.0) * 127.5) as u8),
            other => return Err(format!("unsupported sample format {other:?}")),
        }
        .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        output.stream = Some(stream);
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(feeder: &mut Feeder, frames: usize) -> Vec<f32> {
        (0..frames).map(|_| feeder.frame()[0]).collect()
    }

    #[test]
    fn what_was_mixed_comes_out_in_order_and_whole() {
        let ring = Arc::new(Ring::new());
        let mut feeder = Feeder::new(ring.clone(), SAMPLE_RATE);
        let mut sent = 0;
        let mut heard = Vec::new();
        for _ in 0..200 {
            while ring.ready() + BLOCK <= AHEAD {
                let block: Vec<f32> = (0..BLOCK).flat_map(|i| [((sent + i) % 1000) as f32; 2]).collect();
                ring.push(&block);
                sent += BLOCK;
            }
            heard.extend(play(&mut feeder, 480));
        }
        let first = heard.iter().position(|&v| v == 1.0).unwrap();
        assert!(first <= 3, "{first}");
        for (i, &v) in heard[first..].iter().enumerate() { assert_eq!(v, ((i + 1) % 1000) as f32); }
        assert_eq!(ring.gaps.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_device_left_without_sound_is_told() {
        let ring = Arc::new(Ring::new());
        let mut watch = Watch { ring: ring.clone(), rate: 48_000, last: None, holds: 0 };
        let begun = Instant::now();
        // 20 ms the first time, then 10 ms every 10 ms.
        for i in 0..50u64 { watch.came(begun + Duration::from_millis(i * 10), if i == 0 { 960 } else { 480 }); }
        assert_eq!(ring.late.load(Ordering::Relaxed), 0);
        watch.came(begun + Duration::from_millis(990), 960);
        assert_eq!(ring.late.load(Ordering::Relaxed), 1);
        assert_eq!(ring.longest.load(Ordering::Relaxed), 500_000);
    }

    #[test]
    fn a_late_mixer_gets_more_margin() {
        let ring = Arc::new(Ring::new());
        let mut feeder = Feeder::new(ring.clone(), 44_100);
        let block = [0.5f32; BLOCK * 2];
        for _ in 0..4 { ring.push(&block); }
        let heard = play(&mut feeder, BLOCK * 5);
        assert_eq!(ring.gaps.load(Ordering::Relaxed), 1);
        assert_eq!(ring.ahead.load(Ordering::Relaxed), AHEAD + BLOCK);
        // It dies away instead of being cut.
        assert!(heard.windows(2).all(|w| (w[1] - w[0]).abs() <= 0.5 + 1e-6) && heard.last().unwrap().abs() < 0.3);
        // And waits for the whole margin before it goes on.
        ring.push(&block);
        play(&mut feeder, 100);
        assert_eq!(ring.ready(), BLOCK);
    }

    #[test]
    fn a_hitch_does_not_leave_everything_late_for_good() {
        let ring = Arc::new(Ring::new());
        let mut feeder = Feeder::new(ring.clone(), SAMPLE_RATE);
        let block = [0.5f32; BLOCK * 2];
        let fill = || while ring.ready() + BLOCK <= ring.ahead.load(Ordering::Relaxed) { ring.push(&block) };
        // Six times nobody mixed for a while.
        for _ in 0..6 {
            fill();
            play(&mut feeder, MOST_AHEAD + BLOCK);
        }
        let late = ring.ahead.load(Ordering::Relaxed);
        assert_eq!(late, AHEAD + BLOCK * 6);
        let gaps = ring.gaps.load(Ordering::Relaxed);
        let mut seconds = 0;
        while ring.ahead.load(Ordering::Relaxed) > AHEAD {
            for _ in 0..100 {
                fill();
                play(&mut feeder, 480);
            }
            seconds += 1;
            assert!(seconds < 20, "still {} late", ring.ahead.load(Ordering::Relaxed));
        }
        assert_eq!(ring.gaps.load(Ordering::Relaxed), gaps, "and nothing was cut on the way");
        // One that cannot do with so little is asked again later each time.
        play(&mut feeder, MOST_AHEAD + BLOCK);
        assert_eq!(feeder.patience, CALM * 2);
    }
}
