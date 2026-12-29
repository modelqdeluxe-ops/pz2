//! A new character in a world that goes on, after the last one died
//! (`LuaManager.setPlayerMouse(null)`, `zombie.util.AddCoopPlayer`).
//!
//! The dead one keeps its place until there is ground where the new one is
//! to stand: meanwhile the map already loads around there.

use pz_lua_api::bind_players;
use pz_lua_api::bind_world::{look_at_world, lua_world};
use pz_lua_api::LuaManager;

use crate::iso_world::IsoWorld;

/// Seconds the map has to come before the new one is given up.
const PATIENCE: f32 = 60.0;

/// Who is to come, and since when.
pub(crate) struct Newcomer {
    pub at: (i32, i32, i32),
    waited: std::time::Instant,
    /// The body of the last one is there before the map goes, for the others
    /// to be told.
    stays: std::time::Duration,
}

impl IsoWorld {
    /// Where the map of the first player is to be instead of around them.
    pub(crate) fn newcomer_at(&self) -> Option<(f32, f32)> {
        self.newcomer.as_ref().filter(|n| n.waited.elapsed() >= n.stays).map(|n| (n.at.0 as f32 + 0.5, n.at.1 as f32 + 0.5))
    }

    pub(crate) fn newcomer_comes(&mut self, lua: &mut LuaManager) {
        if lua_world::take_newcomer() {
            let at = lua_world::lua_world_fields().lua_pos;
            println!("Un personaje nuevo va a {},{},{}", at.0, at.1, at.2);
            // Whoever is still falling leaves a body before the map goes.
            let falling = bind_players::player(0).filter(|p| p.try_borrow().is_ok_and(|p| p.is_dead() && !p.vars.died_body));
            let stays = std::time::Duration::from_millis(if falling.is_some() { 500 } else { 0 });
            if let Some(old) = falling {
                self.player_becomes_corpse(lua, &crate::sim::FrameSim::capture(), &old);
            }
            self.newcomer = Some(Newcomer { at, waited: std::time::Instant::now(), stays });
        }
        let Some(newcomer) = self.newcomer.as_ref().filter(|n| n.waited.elapsed() >= n.stays) else { return };
        let (at, late) = (newcomer.at, newcomer.waited.elapsed().as_secs_f32() > PATIENCE);
        let ground = look_at_world(|w| w.cell.as_ref().is_some_and(|c| c.get_grid_square(at.0, at.1, at.2).is_some()));
        if !ground && !late {
            return;
        }
        self.newcomer = None;
        if let Err(e) = self.newcomer_is_here(lua, at) {
            self.log_error(format!("El personaje nuevo no ha podido entrar: {e}"));
        }
    }

    fn newcomer_is_here(&mut self, lua: &mut LuaManager, at: (i32, i32, i32)) -> Result<(), String> {
        let old = bind_players::player(0);
        if let Some(old) = &old {
            pz_lua_api::bind_eat::player_sounds::leaves(old);
        }
        self.world_xa = at;
        self.lua_player_desc = lua_world::lua_player_desc();
        self.lua_traits = lua_world::lua_traits();
        self.lua_pos = at;
        let sm = pz_lua_api::bind_registry::shared_script_manager();
        // Its row takes the dead one's.
        self.create_new_player(lua, &sm)?;
        let chr = bind_players::player(0).ok_or("there is no player")?;
        {
            let mut c = chr.borrow_mut();
            pz_lua_api::bind_scripts::check_auto_learn(&sm, &mut c);
            pz_lua_api::bind_scripts::check_meta_recipes(&sm, &mut c);
            let floor = pz_world::java::fastfloor;
            c.path.current_square = Some((floor(c.vars.x), floor(c.vars.y), floor(c.vars.z)));
        }
        let inventory = chr.borrow().items.inventory.clone();
        if let Err(e) = pz_lua_api::bind_process_items::add_container_items(&inventory) {
            self.log_error(format!("addItemsToProcessItems: {e}"));
        }
        let value = pz_lua_api::bind_character_sim::character_value(&chr);
        lua.trigger_event("OnCreatePlayer", &[0.0.into(), value]);
        pz_lua_api::bind_audio::sound_system().borrow_mut().with(|m, ctx| {
            m.stop_music(Some("PlayerDied"), ctx.backend);
            m.set_music_state("InGame");
        });
        Ok(())
    }
}
