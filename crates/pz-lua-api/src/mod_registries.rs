//! `ModRegistries.init()`: the `media/registries.lua` of each mod, with the
//! tags, body locations, traits, professions… of theirs.
//!
//! The original runs them once, between `LuaManager.init` and
//! `ScriptManager.Load`. Here the scripts are loaded before the Lua they are
//! used from is made, so they are run twice: by a manager that is only for
//! that ([`declare`]), and by the one that stays, where the names they leave
//! are looked for. Registering what already is gives it.

use crate::lua_manager::{run_lua, LuaManager};
use pz_fs::GameFs;
use pz_kahlua::LuaError;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

thread_local! {
    static RUNNING: Cell<bool> = const { Cell::new(false) };
}

/// The file of each mod that has one: of its two folders, the one for this
/// version first.
fn files(fs: &mut GameFs) -> Vec<PathBuf> {
    let of = |folders: &[PathBuf]| folders.iter().rev().map(|f| f.join("media/registries.lua")).find(|f| f.is_file());
    fs.mod_roots().chunks(2).filter_map(of).collect()
}

/// Whether what is registered now is of a mod's file.
pub(crate) fn running() -> bool {
    RUNNING.with(Cell::get)
}

/// Runs them on `lua`.
pub(crate) fn run(lua: &mut LuaManager) {
    let files = files(&mut lua.fs.borrow_mut());
    if files.is_empty() {
        return;
    }
    RUNNING.with(|r| r.set(true));
    for file in files {
        run_lua(&mut lua.thread, &lua.loader, &file.to_string_lossy());
    }
    RUNNING.with(|r| r.set(false));
}

/// Leaves in the script manager that is installed what the mods register,
/// for the scripts that are about to be loaded.
pub fn declare(fs: &Rc<RefCell<GameFs>>) -> Result<(), LuaError> {
    if files(&mut fs.borrow_mut()).is_empty() {
        return Ok(());
    }
    drop(LuaManager::init(fs.clone())?);
    crate::session_reset::reset_session_bindings();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pz_kahlua::Value;

    #[test]
    fn what_a_mod_registers_is_there_for_the_scripts_and_for_lua() {
        let dir = std::env::temp_dir().join(format!("pz-registries-{}", std::process::id()));
        for (folder, name) in [("common", "Old"), ("42", "New")] {
            let media = dir.join("user/mods/Sheaths").join(folder).join("media");
            std::fs::create_dir_all(&media).unwrap();
            std::fs::write(media.join("registries.lua"), format!("Sheaths = {{ side = ItemBodyLocation.register(\"Sheaths:{name}\") }}\n")).unwrap();
        }
        std::fs::write(dir.join("user/mods/Sheaths/42/mod.info"), "name=Sheaths\nid=Sheaths\n").unwrap();
        std::fs::create_dir_all(dir.join("game/media/lua")).unwrap();
        let mut fs = GameFs::new(dir.join("game"));
        fs.set_cache_dir(dir.join("user"));
        fs.load_mods(&["Sheaths".to_string()]);
        let fs = Rc::new(RefCell::new(fs));
        let sm = Rc::new(pz_scripts::ScriptManager::new());
        crate::bind_registry::install_script_manager(sm.clone());
        declare(&fs).unwrap();
        let is = |id: &str| {
            let place = pz_scripts::registry::ResourceLocation::of(id).unwrap();
            sm.registries.get("item_body_location").unwrap().borrow().get(&place)
        };
        let side = is("Sheaths:New").expect("registered before the scripts");
        assert!(is("Sheaths:Old").is_none());
        let lua = LuaManager::init(fs).unwrap();
        let Value::Table(sheaths) = lua.thread.globals().get_str("Sheaths") else { panic!("the mod's table") };
        let Value::Object(key) = sheaths.get_str("side") else { panic!("the mod's place") };
        assert_eq!(key.to_lua_string(), side.location.id());
        assert!(Rc::ptr_eq(&side, &is("Sheaths:New").unwrap()), "it is still the same one");
        let _ = std::fs::remove_dir_all(dir);
    }
}
