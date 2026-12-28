//! The houses that an annotated map leads to: what somebody hid there, and
//! what they left to look after it (`StashSystem.doBuildingStash`).

use std::cell::Cell;

use pz_kahlua::{LuaResult, Thread};

use super::stage::*;
use crate::bind_items::item_value;
use crate::bind_stash::{self, Stash, StashContainer};
use crate::bind_world::look_at_world;
use crate::{bind_item_picker, item_picker};

const TRAPS: &[&str] = &[
    "Base.FlameTrapSensorV1",
    "Base.SmokeBombSensorV1",
    "Base.NoiseTrapSensorV1",
    "Base.NoiseTrapSensorV2",
    "Base.AerosolbombSensorV1",
];

thread_local! {
    /// Something has come that may let one of them be prepared.
    static LOOK: Cell<bool> = const { Cell::new(true) };
}

pub(super) fn look_again() {
    LOOK.with(|l| l.set(true));
}

/// Prepares the next of those houses that is all on the map. `false` when
/// there is none.
pub(super) fn next(t: &mut Thread) -> bool {
    if !LOOK.with(|l| l.replace(false)) {
        return false;
    }
    let ready = bind_stash::to_prepare().into_iter().find_map(|(name, x, y)| {
        let id = look_at_world(|w| {
            let meta = w.meta_grid.as_ref()?;
            let mut near = Vec::new();
            meta.get_buildings_intersecting(x, y, 1, 1, &mut near);
            near.into_iter().map(|b| b.0 as usize).find(|&b| {
                let d = &meta.building_defs[b];
                x > d.x && x < d.x2 && y > d.y && y < d.y2
            })
        })?;
        super::choose::is_whole(id).then_some((name, id))
    });
    let Some((name, id)) = ready else { return false };
    look_again();
    bind_stash::prepared(&name);
    let (Some(stash), Some(house)) = (bind_stash::get_stash(&name), House::of(id)) else { return true };
    if house.def(|d| d.has_been_visited) == Some(true) {
        return true;
    }
    super::note("Stash", house.middle());
    if let Err(e) = prepare(&mut Stage::new(t), &stash, &house) {
        eprintln!("The stash {name}: {e}");
    }
    true
}

fn prepare(s: &mut Stage<'_>, stash: &Stash, house: &House) -> LuaResult<()> {
    house.all_seen();
    let place = stash.spawn_table.as_deref().unwrap_or_default();
    for box_ in &stash.containers {
        hide(s, house, box_, place)?;
    }
    for _ in stash.min_trap_to_spawn.max(0)..stash.max_trap_to_spawn {
        if let Some(at) = s.free_in_house(house)? {
            s.trap(at)?;
        }
    }
    if stash.zombies > -1 && !nobody() {
        for room in &house.rooms {
            let some = (0..room.area).filter(|_| percent(stash.zombies)).count() as i32;
            let more = match population() {
                1 => 4,
                2 => 3,
                3 => 2,
                5 => -4,
                _ => 0,
            };
            s.zombies_in(house, (some + more).min(room.area / 2).max(1), None, None, Some(room))?;
        }
    }
    for at in house.squares() {
        for thing in things(at)? {
            if let Some(name) = house.room_at(at).map(|r| r.name.clone()).filter(|n| !n.is_empty()) {
                s.also_holds(&thing, place, &name)?;
            }
            if matches!(thing.what, What::Door | What::Window) && stash.barricades > -1 && percent(stash.barricades) {
                s.of(&thing, "addRandomBarricades", &[])?;
            }
        }
    }
    Ok(())
}

/// A box, or a bag, with the best of it.
fn hide(s: &mut Stage<'_>, house: &House, c: &StashContainer, place: &str) -> LuaResult<()> {
    let at = match c.room.as_deref() {
        Some("all") | None if c.cont_x > -1 && c.cont_y > -1 && c.cont_z > -1 => Some((c.cont_x, c.cont_y, c.cont_z)),
        Some("all") | None => s.free_in_house(house)?,
        Some(name) => {
            let rooms: Vec<_> = house.rooms.iter().filter(|r| r.is(name)).collect();
            if rooms.is_empty() { None } else { s.free_in(pick(&rooms))? }
        }
    };
    let Some(at) = at.filter(|at| there(*at)) else { return Ok(()) };
    let kind = c.container_type.as_deref().unwrap_or_default();
    let Some(item) = c.container_item.as_deref().filter(|i| !i.is_empty()) else {
        return s.build_box(at, c.container_sprite.as_deref().unwrap_or_default(), kind);
    };
    let Some(bag) = s.make(item)? else { return Ok(()) };
    let d = item_picker::shared();
    let name = bag.borrow().get_type().to_string();
    let list = d.rooms.get(place).and_then(|r| r.containers.get(&name).or_else(|| r.containers.get(kind)));
    if let Some(list) = list {
        bind_item_picker::after::fill_bag(s.t, &d, &bag, list)?;
    }
    s.lay(&bag, at, (0.0, 0.0, 0.0), false)
}

impl Stage<'_> {
    /// Adds what the hiding place has for its kind of container. One that has
    /// nothing of its own in that room has only this.
    fn also_holds(&mut self, thing: &Thing, place: &str, room: &str) -> LuaResult<()> {
        let d = item_picker::shared();
        let has = |place: &str, kind: &str| d.rooms.get(place).is_some_and(|r| r.containers.contains_key(kind));
        if !thing.holds.as_deref().is_some_and(|kind| has(place, kind)) {
            return Ok(());
        }
        let Some(inside) = thing.inside()? else { return Ok(()) };
        let kind = inside.borrow().kind.clone();
        let of_its_own = has(room, &kind);
        if !of_its_own {
            inside.borrow_mut().items.clear();
        }
        bind_item_picker::add_more(self.t, &inside, place)?;
        if !of_its_own {
            inside.borrow_mut().explored = true;
        }
        self.shows_contents(thing)
    }

    fn trap(&mut self, at: At) -> LuaResult<()> {
        let Some(item) = self.make(pick(TRAPS))? else { return Ok(()) };
        let here = crate::bind_world::square_value(at.0, at.1, at.2);
        let made = self.new_of("IsoTrap", &[item_value(&item), crate::bind_world::current_cell(), here])?;
        if !made.is_nil() {
            self.square(at, "AddTileObject", &[made])?;
        }
        Ok(())
    }
}
