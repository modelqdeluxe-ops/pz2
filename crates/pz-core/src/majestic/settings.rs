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
    ("fullscreen", ON_OFF, "on"),
    ("size", &["1280x720", "1600x900", "1920x1080", "2560x1440", "3840x2160"], "1600x900"),
    ("view", &["cone", "all"], "cone"),
    ("show_fps", ON_OFF, "off"),
    // How soon what nobody would miss of a horde is left out.
    ("horde", &["auto", "high", "most"], "auto"),
    // The shadows at the characters' feet.
    ("shadows", &["off", "near", "all"], "all"),
];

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
        let Some(value) = SETTINGS[at].1.iter().find(|v| **v == value) else { return false };
        if self.values[at] != *value {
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
    fn they_come_back_from_their_file() {
        let dir = std::env::temp_dir().join(format!("majestic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FILE), "world_scale = 67\nhorde=a lot\nsomething=else\nview=all\n").unwrap();
        open(&dir);
        let before = changes();
        assert_eq!((number("world_scale"), get("horde"), get("view"), get("something")), (Some(67), Some("auto"), Some("all"), None));
        assert!(set("shadows", "near") && set("shadows", "near") && !set("shadows", "blue"));
        assert_eq!(changes(), before + 1);
        save();
        open(&dir);
        assert_eq!((get("shadows"), get("world_scale")), (Some("near"), Some("67")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
