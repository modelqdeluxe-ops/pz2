//! What each mod takes and whether it is what makes the game jerk, for who
//! plays or keeps a server to see which one to leave out. It is told to who
//! opened this ([`tell`]) and to the log.
use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::io::Write as _;

/// Seconds between two times it is told.
const EACH: f64 = 5.0;
/// How many of those are the last minute.
const MINUTE: usize = 12;
/// Over its usual, what a mod has to take for a jerk to be its own.
const FELT: f32 = 3.0;

/// From these milliseconds in each frame a mod is felt, and from these it is
/// too much. A server has the fiftieth of a second for each of its turns.
const FRAME: [f32; 2] = [0.7, 2.0];
const TURN: [f32; 2] = [4.0, 10.0];

#[derive(Default)]
struct OfMod {
    name: String,
    /// What it usually takes in a frame, in ms.
    usual: f32,
    /// All it has taken in the last times it was told, the last first.
    ms: [f32; 2],
    worst: f32,
    jerks: u32,
    /// Those of the last minute.
    recent: [u32; MINUTE],
    /// Since the log was told: ms and jerks.
    log: (f32, u32),
    whole: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Well,
    Felt,
    Lag,
}

impl State {
    /// As who listens knows it.
    fn word(self) -> &'static str {
        match self {
            Self::Well => "bien",
            Self::Felt => "regular",
            Self::Lag => "lag",
        }
    }
}

#[derive(Default)]
struct Mods {
    all: Vec<OfMod>,
    /// How many frames there were in the last times it was told, and since
    /// the log was.
    frames: [u32; 2],
    logged: u32,
    whole: u32,
    told: f64,
    /// Times it has been told while playing. The first one is of the world
    /// that has just been loaded: nothing in it is a jerk.
    times: u32,
}

impl Mods {
    fn frame(&mut self, spent: &[f32], jerks: bool) {
        self.frames[0] += 1;
        self.logged += 1;
        self.whole += 1;
        for (m, &ms) in self.all.iter_mut().zip(spent) {
            m.ms[0] += ms;
            m.log.0 += ms;
            m.whole += f64::from(ms);
            if self.times > 0 {
                m.worst = m.worst.max(ms);
                if jerks && ms > m.usual + FELT {
                    m.jerks += 1;
                    m.recent[0] += 1;
                    m.log.1 += 1;
                }
            }
            m.usual += (ms - m.usual) * 0.02;
        }
    }

    /// One line for each, `@mod`, its name, ms in each frame, the most in
    /// one, jerks, those of the last minute and how it goes; and `@mods`.
    fn lines(&self, limits: [f32; 2]) -> String {
        let mut out = String::new();
        for m in &self.all {
            let (ms, recent) = (self.each(m), m.recent.iter().sum::<u32>());
            let _ = writeln!(out, "@mod\t{}\t{ms:.2}\t{:.1}\t{}\t{recent}\t{}", m.name, m.worst, m.jerks, state(ms, recent, limits).word());
        }
        out + "@mods\n"
    }

    fn each(&self, m: &OfMod) -> f32 {
        (m.ms[0] + m.ms[1]) / (self.frames[0] + self.frames[1]).max(1) as f32
    }

    fn next(&mut self) {
        self.frames = [0, self.frames[0]];
        self.times += 1;
        for m in &mut self.all {
            m.ms = [0.0, m.ms[0]];
            m.recent.rotate_right(1);
            m.recent[0] = 0;
        }
    }

    fn list(all: impl Iterator<Item = (String, f32, u32)>, most: usize) -> Option<String> {
        let mut dear: Vec<_> = all.filter(|m| m.1 >= 0.05 || m.2 > 0).collect();
        dear.sort_by(|a, b| b.2.cmp(&a.2).then(b.1.total_cmp(&a.1)));
        let said: Vec<String> = dear.iter().take(most).map(|(name, ms, jerks)| format!("{name} {ms:.2} ms{}", if *jerks > 0 { format!(" y {jerks} tirones") } else { String::new() })).collect();
        (!said.is_empty()).then(|| format!("mods: {}", said.join(", ")))
    }
}

fn state(ms: f32, recent: u32, [felt, much]: [f32; 2]) -> State {
    if ms >= much || recent >= 3 {
        State::Lag
    } else if ms >= felt || recent > 0 {
        State::Felt
    } else {
        State::Well
    }
}

thread_local! {
    static MODS: RefCell<Mods> = RefCell::default();
    static TELLS: Cell<bool> = const { Cell::new(false) };
}

/// Whoever opened this wants to know what the mods take: it reads the lines
/// that begin with `@`.
pub fn tell(wants: bool) {
    TELLS.set(wants);
}

/// These are the mods, with their folders.
pub(crate) fn these(mods: Vec<(String, Vec<String>)>) {
    let folders: Vec<(String, usize)> = mods.iter().enumerate().flat_map(|(i, m)| m.1.iter().map(move |f| (f.clone(), i))).collect();
    if !folders.is_empty() {
        pz_kahlua::profile::share_out(&folders);
    }
    let named = |(name, _): (String, _)| OfMod { name: plain(&name), ..Default::default() };
    MODS.with(|m| *m.borrow_mut() = Mods { all: mods.into_iter().map(named).collect(), ..Default::default() });
}

/// A name without its colours, nor anything that would break the line.
fn plain(name: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in name.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            _ if tag => {}
            c => out.push(if c.is_control() { ' ' } else { c }),
        }
    }
    out.trim().chars().take(80).collect()
}

/// A frame ended `at` seconds from the start, or a turn of a server.
/// `playing`: in the world; `jerks`: it was felt.
pub(crate) fn end_of_frame(at: f64, playing: bool, jerks: bool, server: bool) {
    let told = MODS.with(|m| {
        let m = &mut *m.borrow_mut();
        if m.all.is_empty() {
            return None;
        }
        pz_kahlua::profile::shares(|spent| if playing { m.frame(spent, jerks) });
        if !playing || at - m.told < EACH {
            return None;
        }
        m.told = at;
        let lines = TELLS.get().then(|| m.lines(if server { TURN } else { FRAME }));
        m.next();
        lines
    });
    if let Some(lines) = told {
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(lines.as_bytes()).and_then(|()| out.flush());
    }
}

/// The dearest since it was last asked, for the log.
pub(crate) fn for_the_log() -> Option<String> {
    MODS.with(|m| {
        let m = &mut *m.borrow_mut();
        let frames = std::mem::take(&mut m.logged).max(1) as f32;
        Mods::list(m.all.iter_mut().map(|m| (m.name.clone(), std::mem::take(&mut m.log.0) / frames, std::mem::take(&mut m.log.1))), 5)
    })
}

/// The dearest of the whole session.
pub(crate) fn summary() -> Option<String> {
    MODS.with(|m| {
        let m = &*m.borrow();
        Mods::list(m.all.iter().map(|o| (o.name.clone(), (o.whole / f64::from(m.whole.max(1))) as f32, o.jerks)), 20)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two() -> Mods {
        let named = |n: &str| OfMod { name: n.into(), ..Default::default() };
        Mods { all: vec![named("Uno"), named("Dos")], ..Default::default() }
    }

    #[test]
    fn a_mod_that_jerks_is_told_from_one_that_goes_well() {
        let mut m = two();
        // The world has just been loaded: that is nobody's fault.
        m.frame(&[90.0, 0.0], true);
        m.next();
        for n in 0..300 {
            let long = n % 100 == 50;
            m.frame(&[if long { 12.0 } else { 0.2 }, 0.1], long);
        }
        assert_eq!(m.lines(FRAME).lines().collect::<Vec<_>>()[1..], ["@mod\tDos\t0.10\t0.1\t0\t0\tbien", "@mods"]);
        assert!(m.lines(FRAME).starts_with("@mod\tUno\t0.62\t12.0\t3\t3\tlag\n"), "{}", m.lines(FRAME));
        // A minute later it is well again, and what it did is still there.
        for _ in 0..MINUTE {
            m.next();
            m.frame(&[0.2, 0.1], false);
        }
        assert!(m.lines(FRAME).starts_with("@mod\tUno\t0.20\t12.0\t3\t0\tbien\n"), "{}", m.lines(FRAME));
    }

    #[test]
    fn a_frame_that_jerks_for_another_reason_is_not_its_fault() {
        let mut m = two();
        m.next();
        for n in 0..100 {
            m.frame(&[2.5, 0.0], n % 10 == 0);
        }
        assert!(m.lines(FRAME).starts_with("@mod\tUno\t2.50\t2.5\t0\t0\tlag\n"));
        assert!(m.lines(TURN).starts_with("@mod\tUno\t2.50\t2.5\t0\t0\tbien\n"));
        assert_eq!(Mods::list([("Uno".into(), 2.5, 0), ("Dos".into(), 0.0, 0), ("Tres".into(), 0.1, 2)].into_iter(), 5).unwrap(), "mods: Tres 0.10 ms y 2 tirones, Uno 2.50 ms");
    }

    #[test]
    fn a_name_is_only_its_letters() {
        assert_eq!(plain("<RGB:1,0,0> Sierra\tde <B>mano "), "Sierra de mano");
    }
}
