//! What there is where nobody drew the map: the kind of the woods, which is
//! what searching the ground goes by, and the trails of the wild animals.

use std::collections::HashSet;

use pz_lua_api::bind_world::with_world;
use pz_world::{IsoMetaGrid, IsoSpriteManager};
use pz_worldgen::WorldGenHook;

use crate::iso_world::IsoWorld;

impl IsoWorld {
    /// `ZoneGenerator.genForaging` for the cells the chunks around a chunk
    /// are in, some chunks before they are needed: the one the player goes
    /// into, or `all` of them.
    pub(crate) fn woods_around(&mut self, wx: i32, wy: i32, all: bool) {
        let Some(reach) = self.streamer.as_ref().map(|s| s.width / 2 + 3) else { return };
        let cell = |c: i32| c.div_euclid(32);
        let here = (cell(wx), cell(wy));
        for x in cell(wx - reach)..=cell(wx + reach) {
            for y in cell(wy - reach)..=cell(wy + reach) {
                if self.wilds.contains(&(x, y)) || !self.woods_of(x, y) {
                    continue;
                }
                if !all && here != (x, y) {
                    return;
                }
            }
        }
    }

    /// Whether the cell had none yet.
    fn woods_of(&mut self, x: i32, y: i32) -> bool {
        let Some(w) = self.world_gen.as_ref() else { return false };
        if !self.wilds.insert((x, y)) {
            return false;
        }
        with_world(|world| world.meta_grid.as_mut().map(|meta| w.gen.gen_foraging(meta, x, y)));
        true
    }

    /// `ZoneGenerator.genAnimalsPath(chunkX, chunkY)`, for the world the
    /// animals are of.
    pub(crate) fn trails_of(&mut self, wx: i32, wy: i32) {
        let (x, y) = (wx.div_euclid(32), wy.div_euclid(32));
        if crate::net::is_guest() {
            self.woods_of(x, y);
            return;
        }
        let IsoWorld { wilds, world_gen, sprites, .. } = self;
        let (Some(w), Some(sprites)) = (world_gen.as_ref(), sprites.as_ref()) else { return };
        let sprites = sprites.borrow();
        with_world(|world| world.meta_grid.as_mut().map(|meta| lay_trails(w, wilds, meta, &sprites, (x, y))));
    }
}

/// The trails of a cell, through its woods.
pub(crate) fn lay_trails(w: &WorldGenHook, wilds: &mut HashSet<(i32, i32)>, meta: &mut IsoMetaGrid, sprites: &IsoSpriteManager, (x, y): (i32, i32)) {
    if wilds.insert((x, y)) {
        w.gen.gen_foraging(meta, x, y);
    }
    let chance = pz_lua_api::bind_sandbox::current_int("AnimalPathChance").unwrap_or(4);
    w.gen.gen_animals_path(meta, sprites, chance, x, y);
}
