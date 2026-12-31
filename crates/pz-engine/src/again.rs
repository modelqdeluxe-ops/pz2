//! `Core.ResetLua`: with other mods, another language or another size of
//! letter, the original throws away all it had read of the game and reads it
//! again, in the same program. Here a new copy of the program takes the place
//! of this one: it is given the lists of mods and the game that was going to
//! be opened, and its menu goes on where this one was.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use pz_lua_api::{bind_core::shared_core, bind_mods, LuaManager};

use crate::net::{self, Plan};

/// Where the new copy finds what it is to go on with.
pub const VARIABLE: &str = "PZ_AGAIN";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Again {
    /// Which list of mods is loaded: `default` or `currentGame`.
    list: String,
    /// What the menu's Lua is told (`OnResetLua`).
    reason: String,
    mode: String,
    world: String,
    map: String,
    /// `currentGame`'s.
    mods: Vec<String>,
    maps: Vec<String>,
    plan: Option<Plan>,
}

thread_local! {
    static ASKED: RefCell<Option<Again>> = const { RefCell::new(None) };
    static CAME: RefCell<Option<Again>> = const { RefCell::new(None) };
}

impl Again {
    fn text(&self) -> String {
        let mut out = String::new();
        let mut line = |key: &str, value: &str| {
            let _ = writeln!(out, "{key}={}", value.replace(['\n', '\r'], " "));
        };
        for (key, value) in [("list", &self.list), ("reason", &self.reason), ("mode", &self.mode), ("world", &self.world), ("map", &self.map)] {
            line(key, value);
        }
        self.mods.iter().for_each(|m| line("mod", m));
        self.maps.iter().for_each(|m| line("order", m));
        match &self.plan {
            Some(Plan::Host { port, password, name }) => {
                line("host", &port.to_string());
                line("password", password);
                line("name", name);
            }
            Some(Plan::Join { address, password, name }) => {
                line("join", address);
                line("password", password);
                line("name", name);
            }
            None => {}
        }
        out
    }

    fn read(text: &str) -> Self {
        let mut out = Self::default();
        let (mut host, mut join, mut password, mut name) = (None, None, String::new(), String::new());
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            let value = value.to_string();
            match key {
                "list" => out.list = value,
                "reason" => out.reason = value,
                "mode" => out.mode = value,
                "world" => out.world = value,
                "map" => out.map = value,
                "mod" => out.mods.push(value),
                "order" => out.maps.push(value),
                "host" => host = value.parse().ok(),
                "join" => join = Some(value),
                "password" => password = value,
                "name" => name = value,
                _ => {}
            }
        }
        out.plan = match (host, join) {
            (Some(port), _) => Some(Plan::Host { port, password, name }),
            (None, Some(address)) => Some(Plan::Join { address, password, name }),
            (None, None) => None,
        };
        out
    }
}

/// The menu asked for it in this frame: the program is to close.
pub(crate) fn asked(list: String, reason: String) {
    let (mode, world, map) = {
        let core = shared_core();
        let core = core.borrow();
        (core.game_mode_name().unwrap_or_default().to_string(), core.game_save_world.clone(), core.game_map.clone())
    };
    let (mods, maps) = bind_mods::get_by_id("currentGame").map(|m| (m.mod_ids(), m.map_order_names())).unwrap_or_default();
    let plan = net::lobby::was_joining().or_else(net::plan);
    ASKED.with(|a| *a.borrow_mut() = Some(Again { list, reason, mode, world, map, mods, maps, plan }));
}

pub(crate) fn is_asked() -> bool {
    ASKED.with(|a| a.borrow().is_some())
}

/// Once this copy has closed: starts the one that takes its place, and waits
/// for it, as whoever started this one waits. `None` when nobody asked.
pub fn go_on(cache_dir: &Path) -> Option<i32> {
    let again = ASKED.with(|a| a.borrow_mut().take())?;
    let start = || -> std::io::Result<i32> {
        let file = cache_dir.join("reinicio.txt");
        std::fs::write(&file, again.text())?;
        println!("El juego se vuelve a cargar ({})", again.reason);
        let status = std::process::Command::new(std::env::current_exe()?)
            .args(std::env::args_os().skip(1))
            .env(VARIABLE, &file)
            .status()?;
        Ok(status.code().unwrap_or(1))
    };
    Some(start().unwrap_or_else(|e| {
        eprintln!("El juego no se ha podido volver a cargar: {e}");
        1
    }))
}

/// Whether this copy takes the place of another; what it left is read.
pub fn comes_back() -> bool {
    let Some(file) = std::env::var_os(VARIABLE).map(PathBuf::from) else { return false };
    std::env::remove_var(VARIABLE);
    let Ok(text) = std::fs::read_to_string(&file) else { return false };
    let _ = std::fs::remove_file(&file);
    let again = Again::read(&text);
    net::set_plan(again.plan.clone());
    CAME.with(|c| *c.borrow_mut() = Some(again));
    true
}

/// Who joins from the launcher begins with the mods of the server, that are
/// known already: `file` has them as a save has its own. Without it the game
/// would be loaded with those that are on, and then again.
pub fn begins_with(file: &Path) {
    let Some(list) = pz_fs::mods::read_active_mods(file) else {
        return eprintln!("{} no se puede leer", file.display());
    };
    let again = Again { list: "currentGame".into(), mods: list.mods, maps: list.map_order, plan: net::plan(), ..Again::default() };
    CAME.with(|c| *c.borrow_mut() = Some(again));
}

/// `ZomboidFileSystem.loadMods(activeMods)`'s list, when it is not the usual.
pub(crate) fn mods_to_load(fs: &mut pz_fs::GameFs) -> Option<Vec<String>> {
    CAME.with(|c| {
        let c = c.borrow();
        let again = c.as_ref()?;
        let list = bind_mods::get_by_id("currentGame").ok()?;
        list.set_from(&pz_fs::ActiveMods { mods: again.mods.clone(), map_order: again.maps.clone() });
        if !again.list.eq_ignore_ascii_case("currentGame") {
            return None;
        }
        list.check_missing_mods(fs);
        list.check_missing_maps(fs);
        bind_mods::set_loaded_mods(&list);
        Some(list.mod_ids())
    })
}

/// The menu is there: it goes on where the other was (`OnResetLua`).
pub(crate) fn goes_on(lua: &mut LuaManager) {
    let Some(again) = CAME.with(|c| c.borrow_mut().take()) else { return };
    {
        let core = shared_core();
        let mut core = core.borrow_mut();
        if !again.mode.is_empty() {
            let _ = core.set_game_mode(&again.mode).map_err(|e| eprintln!("set game mode: {e}"));
        }
        core.game_save_world = again.world;
        core.game_map = again.map;
    }
    // Who was joining begins again, and there is nothing else to go on with.
    if !matches!(again.plan, Some(Plan::Join { .. })) {
        lua.trigger_event("OnResetLua", &[pz_kahlua::Value::str(&again.reason)]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_left_is_read_back() {
        let again = Again {
            list: "currentGame".into(),
            reason: "continueSave".into(),
            mode: "Apocalypse".into(),
            world: "a = b".into(),
            map: "Muldraugh, KY".into(),
            mods: vec!["uno".into(), "dos;tres".into()],
            maps: vec!["Mapa".into()],
            plan: Some(Plan::Join { address: "10.0.0.2".into(), password: String::new(), name: "Ana".into() }),
        };
        assert_eq!(Again::read(&again.text()), again);
    }
}
