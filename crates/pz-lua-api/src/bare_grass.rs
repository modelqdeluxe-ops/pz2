//! The grass of a square: animals graze it and people cut it, which leaves
//! the ground bare (one more sprite over the floor) until it has grown again
//! `AnimalGrassRegrowTime` hours later (`IsoGridSquare.checkHaveGrass`,
//! `removeGrass`, `IsoChunk.CheckGrassRegrowth`).

use crate::bind_world::with_world;
use crate::bind_world_object::borrowed;
use pz_kahlua::{LuaResult, Thread};
use pz_world::zones::ZoneId;
use pz_world::{IsoGridSquare, IsoObject, IsoSpriteManager};

/// What is drawn over a floor whose grass is gone.
const BARE: &str = "blends_natural_01_87";
/// The zone that remembers when.
const ZONE: &str = "GrassRegrowth";

fn bare(floor: &IsoObject, sprites: &IsoSpriteManager) -> Option<usize> {
    let over = floor.attached_anim_sprite.as_ref()?;
    over.iter().position(|s| sprites.sprites.get(s.sprite).is_some_and(|s| s.name.as_deref() == Some(BARE)))
}

/// The floor of the square, if it has grass on it.
pub fn floor_with_grass(square: &IsoGridSquare, sprites: &IsoSpriteManager) -> Option<usize> {
    let i = square.try_floor_index(sprites).ok().flatten()?;
    let floor = square.objects[i].try_borrow().ok()?;
    let sprite = floor.sprite.try_read(sprites).ok().flatten()?;
    (sprite.properties.has_name(&sprites.alias, "grassFloor") && bare(&floor, sprites).is_none()).then_some(i)
}

fn now() -> i32 {
    (crate::bind_climate::shared_game_time().borrow().calendar_time_in_millis() / 1000) as i32
}

/// `square.removeGrass()`: whether there was any out of doors.
pub(crate) fn remove(t: &mut Thread, (x, y, z): (i32, i32, i32)) -> LuaResult<bool> {
    let manager = crate::bind_sprites::manager()?;
    let there = {
        let mut sprites = manager.try_borrow_mut().map_err(|_| borrowed("IsoSpriteManager"))?;
        let bare = sprites.named_map.get(BARE).copied().unwrap_or_else(|| sprites.add_sprite_named(BARE));
        let loose = sprites.tables.flag_from_string("canBeRemoved");
        with_world(|w| {
            let square = w.cell.as_ref()?.get_grid_square(x, y, z)?;
            let square = square.try_borrow().ok()?;
            let floor = floor_with_grass(&square, &sprites)?;
            square.objects[floor].owner_slot().try_borrow_mut().ok()?.attach_anim_sprite(bare);
            let _ = pz_world::square_mutation::try_flag_object_for_hot_save(square.objects[floor].owner_slot());
            let tufts = square.objects.iter().filter(|o| {
                let Ok(o) = o.try_borrow() else { return false };
                let sprite = o.sprite.try_read(&sprites).ok().flatten();
                loose.zip(sprite).is_some_and(|(flag, s)| s.properties.has(flag))
            });
            Some(tufts.map(|o| o.ref_handle()).collect::<Vec<_>>())
        })
    };
    let Some(tufts) = there else { return Ok(false) };
    for object in tufts {
        let gone = crate::bind_map_objects::PlacedTile::Remove { object, transmit: false, safe: Some(false) };
        crate::bind_map_objects::apply_tile(t, (x, y, z), gone)?;
    }
    crate::world_actions::act(t, None, |w| w.square_refreshed((x, y, z)))?;
    if !crate::bind_world::square_queries::square_is_outside(x, y, z)? {
        return Ok(false);
    }
    with_world(|w| {
        let Some(meta) = w.meta_grid.as_mut() else { return };
        let known = meta.get_zones_at(x, y, z).into_iter().find(|id| meta.zone(*id).zone_type == ZONE);
        let zone = known.unwrap_or_else(|| meta.register_zone("", ZONE, x - 20, y - 20, z, 40, 40));
        meta.zone_mut(zone).last_action_timestamp = now();
    });
    Ok(true)
}

/// The chunk comes to the map: what was left bare long enough ago is green.
pub(crate) fn grow_again(chunk: (i32, i32)) -> LuaResult<()> {
    let Some(hours) = crate::bind_sandbox::current_int("AnimalGrassRegrowTime") else { return Ok(()) };
    let now = now();
    let sprites = crate::bind_sprites::manager()?;
    let sprites = sprites.try_borrow().map_err(|_| borrowed("IsoSpriteManager"))?;
    with_world(|w| {
        let (Some(cell), Some(meta)) = (w.cell.as_ref(), w.meta_grid.as_mut()) else { return };
        let zones: Vec<ZoneId> = meta.get_chunk_data(chunk.0, chunk.1).map_or_else(Vec::new, |c| c.zones().to_vec());
        for id in zones {
            let zone = meta.zone(id);
            let since = zone.last_action_timestamp;
            if zone.zone_type != ZONE || since <= 0 || (now - since) / 3600 < hours {
                continue;
            }
            let (x, y, z, w, h) = (zone.x, zone.y, zone.z, zone.w, zone.h);
            // Not until all of it is on the map.
            if cell.get_grid_square(x, y, z).is_none() || cell.get_grid_square(x + w, y + h, z).is_none() {
                continue;
            }
            meta.zone_mut(id).last_action_timestamp = 0;
            for (x, y) in (x..x + w).flat_map(|x| (y..y + h).map(move |y| (x, y))) {
                let Some(square) = cell.get_grid_square(x, y, z) else { continue };
                let Ok(square) = square.try_borrow() else { continue };
                let Ok(Some(i)) = square.try_floor_index(&sprites) else { continue };
                let Ok(mut floor) = square.objects[i].owner_slot().try_borrow_mut() else { continue };
                if let Some(at) = bare(&floor, &sprites) {
                    floor.attached_anim_sprite.as_mut().unwrap().remove(at);
                }
            }
        }
    });
    Ok(())
}
