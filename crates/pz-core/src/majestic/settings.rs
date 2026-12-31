//! The engine's own settings: what the original's menu has not. The launcher
//! and the game's menu write them in the same file, and the engine follows
//! them while it plays.
//!
//! Each one is a choice among a few. The profiles are the usual choices for a
//! kind of computer, of these and of the game's own options for what is seen.
//!
//! The launcher has this very file among its own.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

pub const FILE: &str = "majestic.ini";

/// A setting's name, what it can be, and what it is until somebody chooses.
pub type Setting = (&'static str, &'static [&'static str], &'static str);

const ON_OFF: &[&str] = &["off", "on"];

pub const SETTINGS: &[Setting] = &[
    ("profile", &["custom", "low", "smooth", "balanced", "quality", "ultra"], "custom"),
    // A profile chosen in the launcher, that sets there all but the game's own
    // options: the engine has still to set those.
    ("pending", &["off", "low", "smooth", "balanced", "quality", "ultra"], "off"),
    // How edges are drawn: as they are, softened, or with the images before.
    ("smoothing", &["off", "fxaa", "taa"], "off"),
    // The world drawn small and enlarged by DLSS or FSR 3.1.
    ("upscale", &["off", "quality", "balanced", "performance", "ultra"], "off"),
    // Images shown for each one drawn.
    ("images", &["1", "2", "3", "4", "auto"], "1"),
    ("world_scale", &["100", "83", "67", "50"], "100"),
    ("dynamic_scale", ON_OFF, "on"),
    ("max_fps", &["screen", "30", "45", "60", "75", "90", "120", "144", "165", "240", "none"], "screen"),
    // The same while another window has the keyboard.
    ("idle_fps", &["none", "60", "30", "15", "5"], "30"),
    ("vsync", ON_OFF, "off"),
    // What the card is driven through, from the next start on.
    ("graphics", &["auto", "vulkan", "dx12", "opengl"], "auto"),
    ("fullscreen", ON_OFF, "on"),
    // Of the whole screen: the one Windows has, or another of those the
    // monitor can be put in, with its hertz.
    ("resolution", RESOLUTIONS, "screen"),
    // Of the window, when it is not the whole screen.
    ("size", SIZES, "1600x900"),
    ("view", &["cone", "all"], "cone"),
    ("show_fps", ON_OFF, "off"),
    // The shadows at the characters' feet.
    ("shadows", &["off", "near", "all"], "all"),
];

/// Besides these, whatever the monitor has: [`size_of`].
const RESOLUTIONS: &[&str] = &["screen"];
const SIZES: &[&str] = &["1280x720", "1600x900"];

/// Width, height and hertz (0: any) of a size as it is written, `1440x900` or
/// `1440x900@75`.
pub fn size_of(value: &str) -> Option<[u32; 3]> {
    let (size, hertz) = value.split_once('@').unwrap_or((value, "0"));
    let (w, h) = size.split_once('x')?;
    let size = [w.parse().ok()?, h.parse().ok()?, hertz.parse().ok()?];
    (size[0] >= 640 && size[1] >= 480 && size[0] <= 16384 && size[1] <= 16384 && size[2] <= 1000).then_some(size)
}

/// What to offer of all that a monitor can be put in: each size once, with the
/// most hertz it has, the largest first. Those of another shape than `now`
/// would be stretched: only if there is nothing else.
pub fn worth_offering(modes: &[[u32; 3]], now: [u32; 3]) -> Vec<[u32; 3]> {
    let shape = |s: &[u32; 3]| f64::from(s[0]) / f64::from(s[1].max(1));
    let mut all: Vec<[u32; 3]> = modes.iter().copied().filter(|s| s[0] >= 800 && s[1] >= 600).collect();
    all.sort_unstable_by(|a, b| b.cmp(a));
    all.dedup_by_key(|s| (s[0], s[1]));
    let same: Vec<[u32; 3]> = all.iter().copied().filter(|s| (shape(s) / shape(&now) - 1.0).abs() < 0.03).collect();
    if same.iter().any(|s| s[..2] != now[..2]) { same } else { all }
}

const PROFILES: &str = include_str!("../profiles.txt");

struct State {
    /// Of each one of [`SETTINGS`], which of its values.
    values: Vec<&'static str>,
    file: Option<PathBuf>,
    changes: u32,
}

impl State {
    fn new() -> State {
        State { values: SETTINGS.iter().map(|s| s.2).collect(), file: None, changes: 0 }
    }

    fn set(&mut self, key: &str, value: &str) -> bool {
        let Some(at) = SETTINGS.iter().position(|s| s.0 == key) else { return false };
        let ones = SETTINGS[at].1;
        let value = match ones.iter().find(|v| **v == value) {
            Some(value) => value,
            None if self.values[at] == value => return true,
            // One of these is chosen a few times in a session at the most.
            None if (ones == RESOLUTIONS || ones == SIZES) && size_of(value).is_some() => &*Box::leak(value.to_string().into_boxed_str()),
            None => return false,
        };
        if self.values[at] != value {
            self.values[at] = value;
            self.changes += 1;
        }
        true
    }

    fn read(&mut self, text: &str) {
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            self.set(key.trim(), value.trim());
        }
    }

    fn text(&self) -> String {
        let mut out = String::new();
        for (setting, value) in SETTINGS.iter().zip(&self.values) {
            let _ = writeln!(out, "{}={value}", setting.0);
        }
        out
    }
}

thread_local! {
    static NOW: RefCell<State> = RefCell::new(State::new());
}

/// Whether there are settings in `cache_dir`: somebody has chosen already.
pub fn chosen(cache_dir: &Path) -> bool {
    cache_dir.join(FILE).is_file()
}

/// Reads the settings of `cache_dir`, that later ones are kept in.
pub fn open(cache_dir: &Path) {
    let file = cache_dir.join(FILE);
    NOW.with(|n| {
        let mut n = n.borrow_mut();
        *n = State::new();
        if let Ok(text) = std::fs::read_to_string(&file) {
            n.read(&text);
        }
        n.file = Some(file);
    });
}

/// Writes them in their file, if there is one ([`open`]).
pub fn save() {
    let (file, text) = NOW.with(|n| {
        let n = n.borrow();
        (n.file.clone(), n.text())
    });
    let Some(file) = file else { return };
    // Another program may read it meanwhile.
    let whole = file.with_extension("ini.new");
    if let Err(e) = std::fs::write(&whole, text).and_then(|()| std::fs::rename(&whole, &file)) {
        eprintln!("{}: {e}", file.display());
    }
}

/// What `key` is; nothing if there is no such setting.
pub fn get(key: &str) -> Option<&'static str> {
    let at = SETTINGS.iter().position(|s| s.0 == key)?;
    Some(NOW.with(|n| n.borrow().values[at]))
}

pub fn is_on(key: &str) -> bool {
    get(key) == Some("on")
}

pub fn number(key: &str) -> Option<u32> {
    get(key)?.parse().ok()
}

/// Whether `key` can be `value`; it is from now on if so.
pub fn set(key: &str, value: &str) -> bool {
    NOW.with(|n| n.borrow_mut().set(key, value))
}

/// How many times something has changed.
pub fn changes() -> u32 {
    NOW.with(|n| n.borrow().changes)
}

/// Each thing `profile` sets and to what; nothing if there is none so called.
pub fn of_profile(profile: &str) -> Vec<(&'static str, &'static str)> {
    let mut rows = PROFILES.lines().filter(|l| !l.starts_with('#')).map(|l| l.split_whitespace().collect::<Vec<_>>());
    let column = rows.next().and_then(|names| names.iter().skip(1).position(|n| *n == profile));
    let Some(column) = column else { return Vec::new() };
    rows.filter_map(|row| Some((*row.first()?, *row.get(column + 1)?))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_monitor_offers_its_own_sizes() {
        // One of 16:10 that Windows left at 60 hertz.
        let modes = [[800, 600, 60], [1024, 768, 75], [1280, 800, 60], [1440, 900, 60], [1440, 900, 75], [1280, 720, 60], [1280, 800, 75]];
        assert_eq!(worth_offering(&modes, [1440, 900, 60]), [[1440, 900, 75], [1280, 800, 75]]);
        // Nothing else of its shape: all there is.
        assert_eq!(worth_offering(&modes[..2], [1440, 900, 60]), [[1024, 768, 75], [800, 600, 60]]);
        assert_eq!(worth_offering(&[], [1440, 900, 60]), [[0; 3]; 0]);
        assert_eq!((size_of("1440x900@75"), size_of("1440x900"), size_of("screen"), size_of("9x9")), (Some([1440, 900, 75]), Some([1440, 900, 0]), None, None));
        assert!(set("resolution", "1440x900@75") && set("resolution", "1440x900@75") && !set("resolution", "wide") && !set("view", "1440x900"));
        assert_eq!((get("resolution"), set("resolution", "screen"), get("resolution")), (Some("1440x900@75"), true, Some("screen")));
        assert!(set("size", "1920x1080") && get("size") == Some("1920x1080"));
    }

    #[test]
    fn they_come_back_from_their_file() {
        let dir = std::env::temp_dir().join(format!("majestic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FILE), "world_scale = 67\nshow_fps=a lot\nhorde = most\nview=all\n").unwrap();
        open(&dir);
        let before = changes();
        assert_eq!((number("world_scale"), get("show_fps"), get("view"), get("horde")), (Some(67), Some("off"), Some("all"), None));
        assert!(set("shadows", "near") && set("shadows", "near") && !set("shadows", "blue"));
        assert_eq!(changes(), before + 1);
        save();
        open(&dir);
        assert_eq!((get("shadows"), get("world_scale")), (Some("near"), Some("67")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
