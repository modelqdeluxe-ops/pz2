//! `zombie.LootRespawn`: what was taken from the containers of the towns is
//! found again after so many hours (`HoursForLootRespawn`), where nobody has
//! built and nobody has been for a while.

use crate::bind_world::{look_at_world, with_world};
use crate::expose::expose_class;
use pz_inventory::shared::ContainerRef;
use pz_inventory::ItemKind;
use pz_kahlua::{Thread, Value};
use pz_world::{IsoObjectRef, ObjectKind};
use std::cell::Cell;
use std::rc::Rc;

pub const LOOT_RESPAWN_CLASS: &str = "zombie.LootRespawn";
const TOWN: [&str; 3] = ["TownZone", "TownZones", "TrailerPark"];

/// What the sandbox says of it, and the hour of the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LootRespawn {
    /// `HoursForLootRespawn`: never when it is 0.
    pub every: i32,
    /// `SeenHoursPreventLootRespawn`: whoever was there less than this ago
    /// keeps it from happening.
    pub seen_hours: i32,
    /// `MaxItemsForLootRespawn`: only in containers with fewer.
    pub max_items: i32,
    /// `ConstructionPreventsLootRespawn`.
    pub not_where_built: bool,
    pub world_age_hours: f64,
}

impl LootRespawn {
    /// As the options and the clock are now.
    pub fn current() -> Self {
        use crate::bind_sandbox::{current_bool, current_int};
        LootRespawn {
            every: current_int("HoursForLootRespawn").unwrap_or(0),
            seen_hours: current_int("SeenHoursPreventLootRespawn").unwrap_or(0),
            max_items: current_int("MaxItemsForLootRespawn").unwrap_or(5),
            not_where_built: current_bool("ConstructionPreventsLootRespawn").unwrap_or(true),
            world_age_hours: crate::bind_climate::shared_game_time().borrow().world_age_hours(),
        }
    }

    /// The last hour at which there was new loot, at seven in the morning
    /// for whole days. `None`: it does not happen, or not yet.
    fn last_hour(&self) -> Option<i32> {
        let times = (self.every > 0).then(|| (self.world_age_hours / f64::from(self.every)) as i32)?;
        Some(7 + times * self.every)
    }
}

thread_local! {
    static LAST: Cell<i32> = const { Cell::new(-1) };
}

/// `LootRespawn.Reset()`.
pub fn reset() {
    LAST.with(|l| l.set(-1));
}

/// A container that somebody has looked into and taken from.
struct Looted {
    object: IsoObjectRef,
    container: ContainerRef,
    at: (i32, i32, i32),
    room: Option<String>,
}

/// `checkChunk` and `respawnInChunk`: fills again what was looted in a chunk
/// when it is its hour, and says how many containers got something.
pub fn check_chunk(thread: &mut Thread, chunk: (i32, i32), rules: &LootRespawn) -> usize {
    let Some(hour) = rules.last_hour().filter(|_| rules.world_age_hours >= f64::from(rules.every)) else {
        return 0;
    };
    let looted = with_world(|w| {
        let Some(chunk) = w.cell.as_mut().and_then(|c| c.chunks.get_mut(&chunk)) else { return Vec::new() };
        let before = chunk.saved.loot_respawn_hour;
        chunk.saved.loot_respawn_hour = hour;
        if before >= hour {
            return Vec::new();
        }
        let Some(meta) = w.meta_grid.as_mut() else { return Vec::new() };
        let mut looted = Vec::new();
        for square in chunk.squares() {
            let Ok(sq) = square.try_borrow() else { continue };
            // It is the ground that counts for all the floors above it.
            let zone = meta.get_zone_at(sq.x, sq.y, 0).map(|z| &meta.zone_defs[z.0 as usize]);
            let there = zone.is_some_and(|z| {
                TOWN.contains(&z.zone_type.as_str())
                    && !(rules.not_where_built && z.have_construction)
                    && (rules.seen_hours <= 0
                        || rules.world_age_hours as f32 - z.hour_last_seen as f32 > rules.seen_hours as f32)
            });
            if !there {
                continue;
            }
            let room = sq.room_def(meta).map(|r| (r.name.to_string(), r.building));
            if let Some(building) = room.as_ref().and_then(|r| r.1).filter(|_| sq.z == 0) {
                let def = &mut meta.building_defs[building.0 as usize];
                def.loot_respawn_hour = def.loot_respawn_hour.min(rules.world_age_hours as i32);
                if def.loot_respawn_hour < hour {
                    def.key_spawned = 0;
                    def.loot_respawn_hour = hour;
                }
            }
            for slot in &sq.objects {
                let Ok(body) = slot.try_borrow() else { continue };
                if matches!(body.kind, ObjectKind::Thumpable(_) | ObjectKind::Compost(_)) {
                    continue;
                }
                let Some(all) = &body.runtime_containers else { continue };
                for container in all.iter() {
                    let Ok(c) = container.try_borrow() else { continue };
                    if c.explored && c.has_been_looted && (c.items.len() as i32) < rules.max_items {
                        looted.push(Looted {
                            object: Rc::clone(slot.owner_slot()),
                            container: Rc::clone(container),
                            at: (sq.x, sq.y, sq.z),
                            room: room.as_ref().map(|r| r.0.clone()),
                        });
                    }
                }
            }
        }
        looted
    });
    let mut filled = 0;
    for l in looted {
        match fill_again(thread, &l) {
            Ok(got) => filled += usize::from(got),
            Err(e) => eprintln!("ERROR: LootRespawn.respawnInContainer: {e}"),
        }
    }
    filled
}

/// `respawnInContainer`: whether it got anything new, which is fresh.
fn fill_again(thread: &mut Thread, l: &Looted) -> pz_kahlua::LuaResult<bool> {
    let before = l.container.borrow().items.clone();
    crate::bind_item_picker::fill_container(thread, &crate::item_picker::shared(), &l.container, &Value::Nil)?;
    let after = l.container.borrow().items.clone();
    if after.len() == before.len() {
        return Ok(false);
    }
    l.container.borrow_mut().has_been_looted = false;
    for item in after.iter().filter(|i| !before.iter().any(|b| Rc::ptr_eq(b, i))) {
        if let Ok(mut item) = item.try_borrow_mut() {
            if let ItemKind::Food(food) = &mut item.kind {
                food.age = 0.0;
            }
        }
    }
    if crate::bind_sprites::manager().is_ok() {
        let (x, y, z) = l.at;
        let sq = pz_world::tile_overlays::OverlaySquare { x, y, z, room: l.room.as_deref() };
        crate::bind_tile_overlays::update_container_overlay_sprite(&l.object, sq)?;
    }
    Ok(true)
}

/// `LootRespawn.update()`: once for every chunk of the map when the hour
/// comes.
pub fn update(thread: &mut Thread, rules: &LootRespawn) -> usize {
    let Some(hour) = rules.last_hour().filter(|h| LAST.with(|l| l.get()) < *h) else { return 0 };
    LAST.with(|l| l.set(hour));
    let chunks: Vec<(i32, i32)> =
        look_at_world(|w| w.cell.as_ref().map(|c| c.chunks.keys().copied().collect()).unwrap_or_default());
    chunks.into_iter().map(|c| check_chunk(thread, c, rules)).sum()
}

pub fn register(thread: &mut Thread) {
    let b = expose_class(thread, LOOT_RESPAWN_CLASS, None);
    b.static_fn("Reset", |_| {
        reset();
        Ok(0)
    });
    b.static_fn("update", |c| {
        update(c.thread, &LootRespawn::current());
        Ok(0)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use pz_inventory::shared::SharedContainer;
    use pz_kahlua::TableRef;
    use pz_world::object_containers::RuntimeContainers;
    use pz_world::{IsoCell, IsoChunk, IsoGridSquare, IsoObject};
    use std::cell::RefCell;

    #[test]
    fn it_happens_every_so_many_hours() {
        let at = |every, world_age_hours| LootRespawn {
            every,
            seen_hours: 0,
            max_items: 5,
            not_where_built: true,
            world_age_hours,
        };
        assert_eq!(at(0, 500.0).last_hour(), None);
        assert_eq!(at(168, 100.0).last_hour(), Some(7));
        assert_eq!(at(168, 168.0).last_hour(), Some(175));
        assert_eq!(at(168, 400.0).last_hour(), Some(343));
    }

    #[test]
    fn a_chunk_is_looked_over_once_for_every_hour() {
        reset();
        let mut t = Thread::new(TableRef::new());
        pz_kahlua::stdlib::install(&mut t, None).unwrap();
        let container = Rc::new(RefCell::new(SharedContainer {
            kind: "crate".into(),
            explored: true,
            has_been_looted: true,
            ..SharedContainer::default()
        }));
        let mut crate_ = IsoObject::new(1, ObjectKind::Object, None);
        crate_.runtime_containers = Some(RuntimeContainers { main: Some(container.clone()), secondary: Vec::new() });
        let mut square = IsoGridSquare::new(2, 2, 0);
        square.objects.push(crate_.into());
        let mut chunk = IsoChunk::new(0, 0);
        chunk.set_square(2, 2, 0, Some(square.into()));
        let mut cell = IsoCell::default();
        cell.chunks.insert((0, 0), chunk);
        crate::bind_world::set_cell(Some(cell));
        let rules = LootRespawn { every: 24, seen_hours: 0, max_items: 5, not_where_built: true, world_age_hours: 30.0 };
        let hour = || look_at_world(|w| w.cell.as_ref().unwrap().chunks[&(0, 0)].saved.loot_respawn_hour);
        // Nothing before the first period is over, nor out of the towns.
        assert_eq!(check_chunk(&mut t, (0, 0), &LootRespawn { world_age_hours: 10.0, ..rules }), 0);
        assert_eq!(hour(), -1);
        assert_eq!(update(&mut t, &rules), 0);
        assert_eq!(hour(), 31);
        assert!(container.borrow().has_been_looted, "it is in no town");
        assert_eq!(update(&mut t, &LootRespawn { world_age_hours: 50.0, ..rules }), 0);
        assert_eq!(hour(), 55);
        crate::bind_world::set_cell(None);
        reset();
    }
}
