//! The options screen in sections, with the engine's own settings among the
//! game's.
//!
//! The screen is still the installed game's: `settings_menu.txt` moves what
//! it makes to where it is easier to find, and makes the rows of what it does
//! not know. If that fails, or another version of the game has other things,
//! the original's stays.

use std::cell::{Cell, RefCell};

use pz_core::core::Core;
use pz_core::majestic;
use pz_kahlua::{TableRef, Value};
use pz_lua_api::expose::{global, str_arg};
use pz_lua_api::LuaManager;

const MENU: &str = include_str!("settings_menu.txt");

/// What the menu offers of what the card can do.
#[derive(Clone, Copy)]
struct Offers {
    dlss: bool,
    fsr: bool,
    images: u32,
}

thread_local! {
    static OFFERS: Cell<Offers> = const { Cell::new(Offers { dlss: false, fsr: false, images: 1 }) };
    /// What the monitor was in when the window opened, and what else it can be
    /// put in.
    static SCREEN: RefCell<([u32; 3], Vec<[u32; 3]>)> = const { RefCell::new(([0; 3], Vec::new())) };
    /// What there was before a profile was tried.
    static BEFORE: RefCell<Vec<(&'static str, String)>> = const { RefCell::new(Vec::new()) };
}

/// The game is drawn with `card`.
pub(crate) fn drawn_with(card: &pz_gpu::card::Card) {
    OFFERS.set(Offers { dlss: card.dlss(), fsr: card.fsr(), images: card.most_images() });
}

/// The window is on a monitor that can be put in `modes`, and is in `now`.
pub(crate) fn shown_on(modes: &[[u32; 3]], now: [u32; 3]) {
    SCREEN.with(|s| *s.borrow_mut() = (now, majestic::worth_offering(modes, now)));
}

/// What `key`, the resolution or the window's size, can be here: how it is
/// kept and how it is said (nothing for the screen as it is).
fn sizes(key: &str) -> Vec<(String, String)> {
    let (now, others) = SCREEN.with(|s| s.borrow().clone());
    let mut all: Vec<(String, String)> = Vec::new();
    if key == "resolution" {
        all.push(("screen".into(), match now { [0, ..] => String::new(), [w, h, 0] => format!("{w} x {h}"), [w, h, hz] => format!("{w} x {h}, {hz} Hz") }));
        all.extend(others.iter().filter(|s| **s != now).map(|[w, h, hz]| (format!("{w}x{h}@{hz}"), format!("{w} x {h}, {hz} Hz"))));
    } else {
        let usual = majestic::SETTINGS.iter().find(|s| s.0 == key).map_or(&[][..], |s| s.1);
        let fits = |s: &[u32; 3]| now[0] == 0 || (s[0] <= now[0] && s[1] <= now[1]);
        let mut every: Vec<[u32; 3]> = usual.iter().filter_map(|s| majestic::size_of(s)).chain(others).filter(fits).collect();
        every.sort_unstable();
        every.dedup_by_key(|s| (s[0], s[1]));
        all.extend(every.iter().map(|[w, h, _]| (format!("{w}x{h}"), format!("{w} x {h}"))));
    }
    // What was chosen for another monitor stays chosen until it is changed.
    if let Some(value) = majestic::get(key).filter(|v| all.iter().all(|a| a.0 != *v)) {
        all.push((value.into(), value.replace('x', " x ").replace('@', ", ") + if value.contains('@') { " Hz" } else { "" }));
    }
    all
}

/// `profile` as it would be, until [`put_back`].
fn try_profile(core: &mut Core, profile: &str) {
    put_back(core);
    let kept = majestic::kept_by(core, profile);
    BEFORE.with(|b| *b.borrow_mut() = kept);
    majestic::choose_profile(core, profile);
}

fn put_back(core: &mut Core) {
    for (key, value) in BEFORE.with(|b| std::mem::take(&mut *b.borrow_mut())) {
        majestic::put(core, key, &value);
    }
}

/// The player has accepted what the screen says.
fn done(core: &Core) {
    let profile = majestic::get("profile").unwrap_or_default();
    if !majestic::follows_profile(core, profile) {
        majestic::set("profile", "custom");
    }
    majestic::save();
}

/// The game's own Lua has just been read: its options screen will be ours.
pub(crate) fn install(lua: &mut LuaManager) {
    let core = pz_lua_api::bind_core::shared_core;
    let thread = &mut lua.thread;
    global(thread, "majesticCard", |c| {
        let t = TableRef::new();
        let offers = OFFERS.get();
        t.set_str("dlss", Value::Bool(offers.dlss));
        t.set_str("fsr", Value::Bool(offers.fsr));
        t.set_str("images", Value::from(f64::from(offers.images)));
        t.set_str("spanish", Value::Bool(crate::net::talk::in_spanish()));
        Ok(c.push(t))
    });
    // The values of a setting that is a size, and then their names.
    global(thread, "majesticSizes", |c| {
        let (values, names) = (TableRef::new(), TableRef::new());
        for (i, (value, name)) in sizes(&str_arg(c, 0).unwrap_or_default()).iter().enumerate() {
            values.rawset(Value::from(i as f64 + 1.0), Value::str(value));
            names.rawset(Value::from(i as f64 + 1.0), Value::str(name));
        }
        c.push(values);
        Ok(1 + c.push(names))
    });
    global(thread, "majesticGet", |c| {
        let value = str_arg(c, 0).and_then(|key| majestic::get(&key));
        Ok(match value {
            Some(value) => c.push(Value::str(value)),
            None => c.push(Value::Nil),
        })
    });
    global(thread, "majesticSet", |c| {
        if let (Some(key), Some(value)) = (str_arg(c, 0), str_arg(c, 1)) {
            if !majestic::set(&key, &value) {
                eprintln!("ERROR: majestic: {key} = {value}");
            }
        }
        Ok(0)
    });
    global(thread, "majesticTry", move |c| {
        try_profile(&mut core().borrow_mut(), &str_arg(c, 0).unwrap_or_default());
        Ok(0)
    });
    global(thread, "majesticBack", move |_| {
        put_back(&mut core().borrow_mut());
        Ok(0)
    });
    global(thread, "majesticDone", move |_| {
        done(&core().borrow());
        Ok(0)
    });
    // Development harness: `PZ_HEADLESS_MENU=<file>` is read in its place.
    let other = std::env::var_os("PZ_HEADLESS_MENU").and_then(|file| std::fs::read_to_string(file).ok());
    if let Err(e) = crate::net::lobby::run(lua, other.as_deref().unwrap_or(MENU), &[]) {
        eprintln!("ERROR: el menú de opciones se queda como el original: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Without the game there is nothing to change, and it is not an error.
    #[test]
    fn our_own_lua_is_well_written() {
        for source in [MENU, include_str!("lies_down.txt"), include_str!("crops.txt")] {
            let text: String = source.chars().filter(char::is_ascii).collect();
            pz_kahlua::stdlib::load_string(&text, Some("ours"), TableRef::new()).expect("compiles");
        }
    }

    #[test]
    fn the_sizes_are_those_of_the_monitor() {
        shown_on(&[[1440, 900, 60], [1440, 900, 75], [1280, 800, 75], [1024, 768, 75]], [1440, 900, 60]);
        let values = |key| sizes(key).into_iter().map(|s| s.0).collect::<Vec<_>>();
        assert_eq!(sizes("resolution")[0], ("screen".into(), "1440 x 900, 60 Hz".into()));
        assert_eq!(values("resolution"), ["screen", "1440x900@75", "1280x800@75"]);
        // The one chosen before does not fit this monitor, and is still said.
        assert_eq!(values("size"), ["1280x720", "1280x800", "1440x900", "1600x900"]);
        majestic::set("resolution", "1920x1080@240");
        assert_eq!(sizes("resolution").last().unwrap().1, "1920 x 1080, 240 Hz");
        majestic::set("resolution", "screen");
        assert!(majestic::SETTINGS.iter().any(|s| s.0 == "resolution") && MENU.contains("\"majestic.resolution\", \"majestic.size\""));
    }

    #[test]
    fn a_profile_is_tried_and_left() {
        let mut core = Core::new();
        core.set_option_blood_decals(6);
        majestic::set("world_scale", "83");
        for profile in ["low", "ultra"] {
            try_profile(&mut core, profile);
            assert!(majestic::follows_profile(&core, profile));
        }
        put_back(&mut core);
        assert_eq!((core.get_option_blood_decals(), majestic::get("world_scale"), majestic::get("profile")), (6, Some("83"), Some("custom")));
        // What is left as the profile says is that profile; anything else is not.
        majestic::choose_profile(&mut core, "smooth");
        done(&core);
        assert_eq!(majestic::get("profile"), Some("smooth"));
        core.set_option_blood_decals(1);
        done(&core);
        assert_eq!(majestic::get("profile"), Some("custom"));
    }
}
