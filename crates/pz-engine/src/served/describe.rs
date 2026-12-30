//! All that can be asked of a world, for who makes one from the launcher:
//! `--describe-server FOLDER` writes [`plan::OFFERS`] in it. The options, how
//! they are grouped, their names, what they do and what each way to play
//! sets come from the player's own copy of the game and from the mods of that
//! server, in its language.
//!
//! A line for each thing, its words between tabs:
//!
//! - `pagina` name; `titulo` text: what follows is under it.
//! - `ajuste` key, kind (`si_no`, `entero`, `decimal`, `lista`, `texto`),
//!   name, what it does, what it is if nobody says, least, most.
//! - `valor` value, name: of the option before. An option that is not a
//!   `lista` may have them too: those with a name, among others.
//! - `modo` key, name; `da` key, value: what that way to play sets.
//! - `mapa` folder, name.

use std::path::Path;

use pz_core::config::OptionKind;
use pz_kahlua::Value;
use pz_lua_api::LuaManager;
use pz_sandbox::SandboxOptions;

use super::plan;

/// The ways to play that are only rules.
const MODES: [(&str, &str); 5] = [
    ("Apocalypse", "UI_NewGame_Apocalypse"),
    ("Outbreak", "UI_NewGame_Outbreak"),
    ("Rising", "UI_NewGame_Rising"),
    ("Extinction", "UI_NewGame_Extinction"),
    ("SixMonthsLater", "UI_NewGame_SixMonths"),
];

/// The map of the game.
const USUAL: &str = "Muldraugh, KY";
const MAPS: &str = "local out, all = {}, getLotDirectories()
for i = 1, all and all:size() or 0 do
    local info = getMapInfo(all:get(i - 1))
    out[#out + 1] = {all:get(i - 1), info and info.title or ''}
end
return out";

struct Lines(String);

impl Lines {
    fn line(&mut self, words: &[&str]) {
        for (i, word) in words.iter().enumerate() {
            if i > 0 {
                self.0.push('\t');
            }
            // The game writes its line breaks in many ways.
            let word = word.replace("<br>", "\n").replace("<LINE>", "\n").replace("\\n", "\n");
            self.0.push_str(&word.trim().replace(['\t', '\r', '\\'], " ").replace('\n', "\\n"));
        }
        self.0.push('\n');
    }
}

fn text(v: &Value) -> String {
    match v {
        Value::Nil => String::new(),
        Value::Bool(b) => b.to_string(),
        v => pz_kahlua::exec::raw_tostring(v).map_or_else(String::new, |s| s.to_string()),
    }
}

fn items(v: &Value) -> Vec<Value> {
    v.as_table().map_or_else(Vec::new, |t| (1..=t.len()).map(|i| t.get_int(i)).collect())
}

fn call(lua: &mut LuaManager, source: &str, args: &[Value]) -> Result<Vec<Value>, String> {
    let f = pz_kahlua::stdlib::load_string(source, Some("ajustes"), lua.thread.globals().clone()).map_err(|e| e.to_string())?;
    lua.thread.pcall_ex(&f, args).map_err(|(_, _, e)| e.to_string())
}

pub(crate) fn write(lua: &mut LuaManager, folder: &Path, game_dir: &Path) -> Result<(), String> {
    let mut out = Lines(String::new());
    // The game's own screen knows what goes with what, and adds the pages of
    // the mods.
    let pages = call(lua, "require('OptionScreens/ServerSettingsScreen') return ServerSettingsScreen.getSandboxSettingsTable()", &[])?;
    let sandbox = crate::iso_world::sandbox(lua).ok_or("no hay reglas")?;
    let pages = items(pages.first().unwrap_or(&Value::Nil));
    if pages.is_empty() {
        return Err("la copia del juego no dice qué reglas hay".into());
    }
    let mut keys = Vec::new();
    for page in &pages {
        let Some(page) = page.as_table() else { continue };
        out.line(&["pagina", &text(&page.get_str("name"))]);
        for setting in items(&page.get_str("settings")) {
            let Some(setting) = setting.as_table() else { continue };
            let title = text(&setting.get_str("title"));
            if !title.is_empty() {
                let title = call(lua, "return getText(...)", &[Value::str(&format!("Sandbox_Title_{title}"))])?;
                out.line(&["titulo", &text(title.first().unwrap_or(&Value::Nil))]);
            }
            let key = text(&setting.get_str("name"));
            let sandbox = sandbox.borrow();
            let Some(option) = sandbox.option_by_name(&key) else { continue };
            let names = items(&setting.get_str("values"));
            let (kind, usual, least, most) = match &option.config.kind {
                OptionKind::Boolean(b) => ("si_no", b.default_value.to_string(), String::new(), String::new()),
                OptionKind::Integer(i) if !names.is_empty() => ("lista", i.default_value.to_string(), "1".into(), names.len().to_string()),
                OptionKind::Integer(i) => ("entero", i.default_value.to_string(), i.min.to_string(), i.max.to_string()),
                OptionKind::Double(d) => ("decimal", d.default_value.to_string(), d.min.to_string(), d.max.to_string()),
                OptionKind::String(s) => ("texto", s.default_value.clone(), String::new(), s.max_length.to_string()),
                OptionKind::Array(_) => continue,
            };
            out.line(&["ajuste", &key, kind, &text(&setting.get_str("translatedName")), &text(&setting.get_str("tooltip")), &usual, &least, &most]);
            for (i, name) in names.iter().enumerate() {
                out.line(&["valor", &(i + 1).to_string(), &text(name)]);
            }
            if let Some(quick) = setting.get_str("advancedCombo").as_table() {
                for value in items(&quick.get_str("values")) {
                    let Some(value) = value.as_table() else { continue };
                    let name = call(lua, "return getText(...)", &[value.get_str("name")])?;
                    out.line(&["valor", &text(&value.get_str("text")), &text(name.first().unwrap_or(&Value::Nil))]);
                }
            }
            keys.push(key);
        }
    }
    for (mode, name) in MODES {
        let made = call(lua, "local mode, name = ... local o = SandboxOptions.new() o:loadGameFile(mode) return o, getText(name)", &[Value::str(mode), Value::str(name)])?;
        let (Some(Value::Object(options)), Some(name)) = (made.first(), made.get(1)) else { continue };
        let Some(options) = options.as_any().downcast_ref::<pz_lua_api::bind_sandbox::SandboxObj>() else { continue };
        out.line(&["modo", mode, &text(name)]);
        rules(&mut out, &options.0.borrow(), &keys);
    }
    for map in call(lua, MAPS, &[])?.first().map(items).unwrap_or_default() {
        let map = items(&map);
        if let [folder, name] = map.as_slice() {
            let (folder, name) = (text(folder), text(name));
            // The towns of the game are parts of its map, not maps to add.
            if folder == USUAL || !game_dir.join("media/maps").join(&folder).is_dir() {
                out.line(&["mapa", &folder, &name]);
            }
        }
    }
    plan::whole(&folder.join(plan::OFFERS), out.0.as_bytes()).map_err(|e| e.to_string())
}

fn rules(out: &mut Lines, options: &SandboxOptions, keys: &[String]) {
    for key in keys {
        if let Some(option) = options.option_by_name(key) {
            out.line(&["da", key, &option.config.get_value_as_string()]);
        }
    }
}
