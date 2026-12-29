//! Every binding registered together, as the game has them: one module
//! must not take over the methods of another one's objects.
use crate::lua_manager::LuaManager;
use pz_fs::GameFs;
use pz_erosion::season::ErosionSeason;
use pz_kahlua::{stdlib, Value};
use std::cell::RefCell;
use std::rc::Rc;

pub(crate) fn all_bindings() -> LuaManager {
    let dir = std::env::temp_dir().join(format!("pz-expose-clash-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    LuaManager::init(Rc::new(RefCell::new(GameFs::new(&dir)))).unwrap()
}

fn run(lua: &mut LuaManager, code: &str) -> Vec<Value> {
    let env = lua.thread.globals().clone();
    let f = stdlib::load_string(code, Some("clash_test"), env).unwrap();
    lua.thread.pcall(&f, &[]).unwrap_or_else(|e| panic!("{e:?}"))
}

#[test]
fn game_options_keep_their_name_type_and_default() {
    let mut lua = all_bindings();
    let r = run(
        &mut lua,
        r#"
        local o = getCore():getOptionByIndex(0)
        local before = o:getValueAsString()
        o:parse("1")
        o:resetToDefault()
        local m = WorldMapSettings.getInstance():getOptionByName("WorldMap.Isometric")
        return o:getName(), o:getType(), o:getValueAsString() == before, m:getName(), m:getType()
        "#,
    );
    let text: Vec<_> = [0, 1, 3, 4].iter().map(|&i| r[i].as_str().unwrap_or("").to_string()).collect();
    assert_eq!(text, ["reticleMode", "integer", "WorldMap.Isometric", "boolean"]);
    assert!(matches!(r[2], Value::Bool(true)));
}

#[test]
fn the_erosion_season_answers_beside_the_climate_one() {
    let mut lua = all_bindings();
    let perm: std::sync::Arc<[i32]> = (0..256).map(|i| (i * 37 + 11) % 256).collect::<Vec<i32>>().into();
    let names = (0..6).map(|i| format!("n{i}")).collect();
    let season = crate::bind_erosion::SeasonRef::Own(Rc::new(RefCell::new(ErosionSeason::new(perm, names, None))));
    lua.thread.globals().set_str("S", Value::Object(Rc::new(crate::bind_erosion::LuaErosionSeason(season))));
    let r = run(
        &mut lua,
        "S:init(50, 20, -10, 7, 0, 12.5, 1, 2, 3)
         S:setDay(15, 0, 1994)
         return S:getLat(), S:isSeason(S:getSeason())",
    );
    assert_eq!(r[0].as_num(), Some(50.0));
    assert!(matches!(r[1], Value::Bool(true)));
}

/// A class is known by its whole name: by its short one alone it would be
/// another class, with the global of the real one.
#[test]
fn a_class_is_registered_by_its_whole_name() {
    let lua = all_bindings();
    let short: Vec<_> = lua
        .thread
        .class_metatables
        .keys()
        .iter()
        .filter_map(|k| k.as_str().map(str::to_string))
        .filter(|k| !k.contains('.'))
        .collect();
    assert!(short.is_empty(), "{short:?}");
}

/// What our own code asks of an object by name is there to be asked: a name
/// nobody answers to is passed over in silence, and the dead of the stories
/// had nothing in their pockets.
#[test]
fn what_the_engine_calls_by_name_exists() {
    let lua = all_bindings();
    let mut known = std::collections::HashSet::new();
    let mut learn = |t: &pz_kahlua::TableRef| {
        for k in t.keys() {
            known.extend(k.as_str().map(str::to_string));
        }
    };
    learn(lua.thread.globals());
    for k in lua.thread.class_metatables.keys() {
        let Value::Table(meta) = lua.thread.class_metatables.get_own(&k) else { continue };
        if let Value::Table(methods) = meta.get_str("__index") {
            learn(&methods);
        }
        let mut statics = lua.thread.globals().clone();
        for part in k.as_str().unwrap_or_default().replace('$', ".").split('.') {
            match statics.get_own(&Value::str(part)) {
                Value::Table(t) => statics = t,
                _ => break,
            }
        }
        learn(&statics);
    }
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    let mut folders = vec![src.clone()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if !path.file_stem().is_some_and(|n| n.to_string_lossy().contains("tests")) && !path.components().any(|c| c.as_os_str() == "tests") {
                files.push(path);
            }
        }
    }
    // What a food or a tool is asked, an item has to answer: that a fluid
    // does is no use.
    let mut of_items = std::collections::HashSet::new();
    for k in lua.thread.class_metatables.keys() {
        if !k.as_str().unwrap_or_default().starts_with("zombie.inventory.") {
            continue;
        }
        let Value::Table(meta) = lua.thread.class_metatables.get_own(&k) else { continue };
        if let Value::Table(methods) = meta.get_str("__index") {
            of_items.extend(methods.keys().iter().filter_map(|k| k.as_str().map(str::to_string)));
        }
    }
    let mut missing = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        // Not what its own tests make up.
        let text = text.split("#[cfg(test)]\nmod ").next().unwrap_or_default();
        for call in ["call(", "call_or(", "square(", "square_is(", ".of(", "statics(", "global(", ".num(", ".is("] {
            for (at, _) in text.match_indices(call) {
                // `..of(` is not a call of a method, nor `square_of(` one of `of`.
                let before = text[..at].chars().next_back().unwrap_or(' ');
                let part_of_another = before.is_alphanumeric() || "_:".contains(before);
                if (part_of_another && !call.starts_with('.')) || (before == '.' && call.starts_with('.')) {
                    continue;
                }
                // The first text among the arguments that come before a list.
                let args: String = text[at + call.len()..].chars().take(160).collect();
                let Some(args) = args.split(['[', ';', '{', '|']).next() else { continue };
                let Some(name) = args.split('"').nth(1) else { continue };
                let is_name = name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.chars().all(char::is_alphanumeric);
                // The menus are tables of Lua's, the cheats come from the
                // game's files, and one is a room.
                let known_to_be = ["addSubMenu", "removeLastOption", "playerAllowed", "getCheatTypes", "kitchen"].contains(&name);
                let of_an_item = [".num(", ".of("].contains(&call) && args.starts_with("item,");
                let known = if of_an_item { &of_items } else { &known };
                if is_name && !known_to_be && args.matches('"').count() % 2 == 0 && !known.contains(name) {
                    missing.push(format!("{}: {name}", file.strip_prefix(&src).unwrap().display()));
                }
            }
        }
    }
    missing.sort();
    missing.dedup();
    assert!(missing.is_empty(), "nobody answers to:\n{}", missing.join("\n"));
}

/// Writes everything Lua can reach to the file named by `PZ_API_DUMP`:
/// `global NAME`, `class FQN SUPER`, `method FQN NAME`, `static FQN NAME`.
/// Compared by hand with a public listing of the game's API to find what
/// is still missing.
#[test]
#[ignore = "a listing, not a check"]
fn list_the_exposed_api() {
    let Ok(path) = std::env::var("PZ_API_DUMP") else { return };
    let lua = all_bindings();
    let mut out = String::new();
    let keys = |t: &pz_kahlua::TableRef| {
        let mut names: Vec<(String, Value)> =
            t.keys().iter().filter_map(|k| Some((k.as_str()?.to_string(), t.get_own(k)))).collect();
        names.sort_by(|a, b| a.0.cmp(&b.0));
        names
    };
    let is_function = |v: &Value| matches!(v, Value::Native(_) | Value::Closure(_));
    for (name, v) in keys(lua.thread.globals()) {
        if is_function(&v) {
            out += &format!("global {name}\n");
        }
    }
    for (fqn, meta) in keys(&lua.thread.class_metatables) {
        let Value::Table(meta) = meta else { continue };
        let Value::Table(methods) = meta.get_str("__index") else { continue };
        let superclass = methods
            .metatable()
            .and_then(|s| keys(&lua.thread.class_metatables).into_iter().find(|(_, m)| matches!(m, Value::Table(m) if m.ptr_eq(&s))))
            .map_or(String::from("-"), |(n, _)| n);
        out += &format!("class {fqn} {superclass}\n");
        for (name, v) in keys(&methods) {
            if is_function(&v) {
                out += &format!("method {fqn} {name}\n");
            }
        }
        let mut statics = lua.thread.globals().clone();
        for part in fqn.replace('$', ".").split('.') {
            match statics.get_own(&Value::str(part)) {
                Value::Table(t) => statics = t,
                _ => break,
            }
        }
        for (name, v) in keys(&statics) {
            if !matches!(v, Value::Table(_)) {
                out += &format!("static {fqn} {name}\n");
            }
        }
    }
    std::fs::write(path, out).unwrap();
}
