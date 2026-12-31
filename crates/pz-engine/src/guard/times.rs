//! What each part of a frame costs the processor. The log of a session says
//! it at the end, so a slow computer tells where its time goes.
use std::cell::{Cell, RefCell};
use std::time::Instant;

struct Spent {
    name: &'static str,
    ms: f64,
    /// The dearest single time.
    worst: f64,
    /// Since the last [`end_of_frame`].
    now: f64,
}

/// A frame that takes this long is seen: the log says what it was.
const LONG: f64 = 200.0;

/// [`LONG`], or what `PZ_HEADLESS_LONG` says.
fn long() -> f64 {
    static ASKED: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *ASKED.get_or_init(|| std::env::var("PZ_HEADLESS_LONG").ok().and_then(|v| v.parse().ok()).unwrap_or(LONG))
}
/// How many of them are told.
const TOLD: u32 = 200;
/// The pace is told every this many seconds.
const EACH: f64 = 30.0;
/// A frame jerks when it takes this many times what the last ones did, and
/// at least [`FELT`] ms more.
const JERK: f64 = 1.8;
const FELT: f64 = 3.0;

/// How even the frames have been since it was last told.
#[derive(Default)]
struct Pace {
    /// Seconds since [`start`] when it was last told.
    told: f64,
    /// When the last frame ended, likewise.
    ended: f64,
    /// What each frame took, in ms, and what of it the processor did.
    frames: Vec<f32>,
    busy: Vec<f32>,
    /// What a frame takes these days, and each part of it.
    usual: f64,
    parts: Vec<(&'static str, f64)>,
    /// How many frames jerked and what each part took over its usual.
    jerks: u32,
    blame: Vec<(&'static str, f64)>,
}

impl Pace {
    /// A frame that ended at `at`, whose parts took `now`: the rest of it
    /// went by waiting for the graphics card or for the screen.
    /// Says whether it jerked.
    fn frame(&mut self, at: f64, now: &mut Vec<(&'static str, f64)>) -> bool {
        let busy: f64 = now.iter().map(|p| p.1).sum();
        let total = busy.max((at - self.ended) * 1000.0);
        self.ended = at;
        now.push(("esperar a la grafica o a la pantalla", total - busy));
        self.frames.push(total as f32);
        self.busy.push(busy as f32);
        let jerks = self.usual > 0.0 && total > self.usual * JERK && total > self.usual + FELT;
        self.jerks += u32::from(jerks);
        // A jerk is not what a frame usually takes; the first one is all that
        // is known.
        let learns = if self.usual == 0.0 { 1.0 } else if jerks { 0.01 } else { 0.05 };
        for (name, ms) in now.iter() {
            let usual = match self.parts.iter_mut().find(|p| p.0 == *name) {
                Some(p) => &mut p.1,
                None => {
                    self.parts.push((name, 0.0));
                    &mut self.parts.last_mut().unwrap().1
                }
            };
            if jerks && ms - *usual > 0.5 {
                match self.blame.iter_mut().find(|p| p.0 == *name) {
                    Some(p) => p.1 += ms - *usual,
                    None => self.blame.push((name, ms - *usual)),
                }
            }
            *usual += (ms - *usual) * learns;
        }
        self.usual += (total - self.usual) * learns;
        jerks
    }

    /// Half of the frames took less than the first number, all but one of a
    /// hundred less than the second, and the longest the third.
    fn spread(all: &mut Vec<f32>) -> Option<[f32; 3]> {
        all.sort_by(f32::total_cmp);
        let n = all.len();
        let told = (n > 0).then(|| [all[n / 2], all[(n * 99 / 100).min(n - 1)], all[n - 1]]);
        all.clear();
        told
    }

    /// The line for the log, and starts again.
    fn tell(&mut self, at: f64) -> Option<String> {
        let count = self.frames.len();
        let [half, most, longest] = Self::spread(&mut self.frames)?;
        let [busy, busiest, _] = Self::spread(&mut self.busy)?;
        self.blame.sort_by(|a, b| b.1.total_cmp(&a.1));
        let whole: f64 = self.blame.iter().map(|b| b.1).sum::<f64>().max(1e-9);
        let list: Vec<String> = self.blame.iter().take(5).map(|(name, ms)| format!("{name} {:.0} %", ms * 100.0 / whole)).collect();
        let line = format!(
            "ritmo: {count} fotogramas en {:.0} s, {half:.1} ms cada uno, uno de cada cien {most:.1}, el peor {longest:.0}; el procesador {busy:.1} y {busiest:.1}; {} tirones{}{}",
            at - self.told,
            self.jerks,
            if list.is_empty() { "" } else { ": " },
            list.join(", "),
        );
        self.told = at;
        self.jerks = 0;
        self.blame.clear();
        Some(line)
    }
}

/// Frames that show as a jerk at 30 and at 20 pictures a second.
const JERKS: [f64; 2] = [33.4, 50.0];

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
    /// What the parts inside the running one have taken.
    static INSIDE: Cell<f64> = const { Cell::new(0.0) };
    static LONG_ONES: Cell<u32> = const { Cell::new(0) };
    /// How many took longer than each of [`JERKS`], and the longest.
    static JERKY: Cell<([u32; 2], f64)> = const { Cell::new(([0; 2], 0.0)) };
    static BEGUN: Cell<Option<Instant>> = const { Cell::new(None) };
    static SPENT: RefCell<(u32, Vec<Spent>)> = const { RefCell::new((0, Vec::new())) };
    static PACE: RefCell<Pace> = RefCell::default();
    /// This frame is of the world, not of the menus.
    static PLAYING: Cell<bool> = const { Cell::new(false) };
    /// How many of each thing there were, over all the frames.
    static COUNTED: RefCell<Vec<(&'static str, u64)>> = const { RefCell::new(Vec::new()) };
}

/// Starts counting, from nothing.
pub fn start() {
    pz_kahlua::profile::begin();
    ON.set(true);
    // A wait is time of nobody, whoever was at it when it came.
    pz_gpu::cost::tell_waits(|ms| INSIDE.set(INSIDE.get() + ms));
    INSIDE.set(0.0);
    LONG_ONES.set(0);
    JERKY.set(([0; 2], 0.0));
    BEGUN.set(Some(Instant::now()));
    SPENT.with(|s| *s.borrow_mut() = (0, Vec::new()));
    COUNTED.with(|c| c.borrow_mut().clear());
    PACE.with(|p| *p.borrow_mut() = Pace::default());
}

/// Whether anybody counts.
pub fn counting() -> bool {
    ON.get()
}

/// This frame had `n` of the things called `name`.
pub fn count(name: &'static str, n: usize) {
    if !ON.get() || n == 0 {
        return;
    }
    COUNTED.with(|c| {
        let c = &mut *c.borrow_mut();
        match c.iter_mut().find(|(k, _)| *k == name) {
            Some((_, sum)) => *sum += n as u64,
            None => c.push((name, n as u64)),
        }
    });
}

/// The frame ended. One that kept the player waiting is told, with the parts
/// that took the time.
pub fn end_of_frame() {
    if !ON.get() { return; }
    let line = SPENT.with(|s| {
        let parts = &mut s.borrow_mut().1;
        let total: f64 = parts.iter().map(|p| p.now).sum();
        let (mut jerky, worst) = JERKY.get();
        jerky.iter_mut().zip(JERKS).for_each(|(n, at)| *n += u32::from(total > at));
        JERKY.set((jerky, worst.max(total)));
        let mut now: Vec<(&'static str, f64)> = parts.iter().map(|p| (p.name, p.now)).collect();
        let at = BEGUN.get().map_or(0.0, |b| b.elapsed().as_secs_f64());
        let (jerks, pace) = PACE.with(|p| {
            let p = &mut *p.borrow_mut();
            let jerks = p.frame(at, &mut now);
            let frames = p.frames.len() as u64;
            (jerks, (at - p.told >= EACH).then(|| p.tell(at)).flatten().map(|line| (line, frames)))
        });
        super::mods::end_of_frame(at, PLAYING.replace(false), jerks, false);
        if let Some(pace) = pace {
            println!("{}", pace.0);
            if let Some(mods) = super::mods::for_the_log() {
                println!("{mods}");
            }
            if let Some(card) = pz_gpu::cost::told_of(pace.1) {
                println!("{card}");
            }
        }
        let mut line = None;
        if total >= long() && LONG_ONES.get() < TOLD {
            LONG_ONES.set(LONG_ONES.get() + 1);
            let mut dear: Vec<(&str, f64)> = parts.iter().filter(|p| p.now >= (long() / 20.0).min(10.0)).map(|p| (p.name, p.now)).collect();
            dear.sort_by(|a, b| b.1.total_cmp(&a.1));
            let list: Vec<String> = dear.iter().map(|(name, ms)| format!("{name} {ms:.0}")).collect();
            line = Some(format!("a frame took {total:.0} ms, {at:.1} s into the game: {}", list.join(", ")));
        }
        parts.iter_mut().for_each(|p| p.now = 0.0);
        line
    });
    if let Some(line) = line { println!("{line}"); }
}

/// A turn of a server ended: what took it `long` ms or more, by its parts.
pub fn end_of_turn(long: f64) -> Option<String> {
    SPENT.with(|s| {
        if let Some(begun) = BEGUN.get() {
            let total: f64 = s.borrow().1.iter().map(|p| p.now).sum();
            super::mods::end_of_frame(begun.elapsed().as_secs_f64(), true, total >= long, true);
        }
        let parts = &mut s.borrow_mut().1;
        let total: f64 = parts.iter().map(|p| p.now).sum();
        let line = (total >= long).then(|| {
            let mut dear: Vec<(&str, f64)> = parts.iter().filter(|p| p.now >= long / 20.0).map(|p| (p.name, p.now)).collect();
            dear.sort_by(|a, b| b.1.total_cmp(&a.1));
            let list: Vec<String> = dear.iter().map(|(name, ms)| format!("{name} {ms:.0}")).collect();
            format!("{total:.0} ms: {}", list.join(", "))
        });
        parts.iter_mut().for_each(|p| p.now = 0.0);
        line
    })
}

/// A frame of play went by.
pub fn frame() {
    if ON.get() {
        PLAYING.set(true);
        SPENT.with(|s| s.borrow_mut().0 += 1);
    }
}

/// Runs `f`; its time counts for `name`, without that of the parts in it.
pub fn of<R>(name: &'static str, f: impl FnOnce() -> R) -> R {
    if !ON.get() {
        return f();
    }
    let outer = INSIDE.replace(0.0);
    let start = Instant::now();
    let result = f();
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    let own = (ms - INSIDE.get()).max(0.0);
    INSIDE.set(outer + ms);
    SPENT.with(|s| {
        let parts = &mut s.borrow_mut().1;
        match parts.iter_mut().find(|p| p.name == name) {
            Some(p) => {
                p.ms += own;
                p.now += own;
                p.worst = p.worst.max(own);
            }
            None => parts.push(Spent { name, ms: own, worst: own, now: own }),
        }
    });
    result
}

/// Runs `f`, whose time counts for nobody.
pub fn apart<R>(f: impl FnOnce() -> R) -> R {
    let outer = INSIDE.get();
    let start = Instant::now();
    let result = f();
    INSIDE.set(outer + start.elapsed().as_secs_f64() * 1000.0);
    result
}

/// `name mean (worst)` in milliseconds per frame, the dearest first.
pub fn summary() -> Option<String> {
    SPENT.with(|s| {
        let (frames, parts) = &mut *s.borrow_mut();
        if *frames == 0 {
            return None;
        }
        parts.sort_by(|a, b| b.ms.total_cmp(&a.ms));
        let each = f64::from(*frames);
        let total: f64 = parts.iter().map(|p| p.ms).sum::<f64>() / each;
        let list: Vec<String> = parts
            .iter()
            .filter(|p| p.ms / each >= 0.005 || p.worst >= 5.0)
            .map(|p| format!("{} {:.2} ({:.1})", p.name, p.ms / each, p.worst))
            .collect();
        let counted: Vec<String> =
            COUNTED.with(|c| c.borrow().iter().map(|(name, n)| format!("{name} {:.0}", *n as f64 / each)).collect());
        let counted = if counted.is_empty() { String::new() } else { format!("; {}", counted.join(", ")) };
        let ([slow, slower], worst) = JERKY.get();
        Some(format!("{total:.2} ms per frame in {frames} frames ({slow} over 33 ms, {slower} over 50, the longest {worst:.0}): {}{counted}", list.join(", ")))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pace_blames_what_makes_the_jerks() {
        let mut p = Pace::default();
        let mut at = 0.0;
        for n in 0..1000 {
            let map = if n % 100 == 99 { 12.0 } else { 0.1 };
            at += (6.0 + map) / 1000.0;
            p.frame(at, &mut vec![("el mapa", map), ("los menus", 2.0)]);
        }
        let told = p.tell(at).unwrap();
        assert!(told.starts_with("ritmo: 1000 fotogramas en 6 s, 6.1 ms cada uno, uno de cada cien 18.0, el peor 18; el procesador 2.1 y 14.0; 10 tirones: el mapa 100 %"), "{told}");
        assert_eq!(p.tell(at), None);
    }

    #[test]
    fn a_part_does_not_count_what_is_inside_it() {
        start();
        let wait = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
        of("fuera", || {
            wait(4);
            of("dentro", || wait(30));
        });
        count("zombis", 30);
        frame();
        let told = summary().expect("one frame went by");
        assert!(told.find("dentro") < told.find("fuera"), "{told}");
        assert!(told.ends_with("; zombis 30"), "{told}");
        ON.set(false);
        of("nada", || ());
        assert!(!summary().unwrap_or_default().contains("nada"));
    }
}
