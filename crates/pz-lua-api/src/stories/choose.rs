//! Which building has which story, the first time it is all on the map
//! (`RandomizedBuildingBase.ChunkLoaded`).

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::time::Instant;

use pz_kahlua::{LuaResult, Thread};

use super::buildings::{self, Building};
use super::rooms;
use super::stage::*;
use crate::bind_world::look_at_world;

#[derive(Default)]
struct Waiting {
    /// The chunks that have come with all they have, and whether they were
    /// new.
    arrived: HashMap<(i32, i32), bool>,
    buildings: VecDeque<usize>,
    /// The one whose story is half told.
    begun: Option<(usize, rooms::Usual)>,
}

thread_local! {
    static WAITING: RefCell<Waiting> = RefCell::default();
}

pub(super) fn reset() {
    WAITING.with(|w| *w.borrow_mut() = Waiting::default());
}

/// A chunk has come: perhaps some building is now whole.
pub(super) fn chunk_arrives(chunk: (i32, i32), new: bool) {
    WAITING.with(|w| w.borrow_mut().arrived.insert(chunk, new));
    let whole = look_at_world(|w| {
        let (Some(meta), Some(cell)) = (w.meta_grid.as_ref(), w.cell.as_ref()) else { return Vec::new() };
        let mut near = Vec::new();
        meta.get_buildings_intersecting(chunk.0 * 8 - 1, chunk.1 * 8 - 1, 9, 9, &mut near);
        WAITING.with(|w| {
            let arrived = &w.borrow().arrived;
            let here = |at: (i32, i32)| arrived.contains_key(&at) && cell.chunks.contains_key(&at);
            near.into_iter()
                .map(|b| b.0 as usize)
                .filter(|&b| {
                    let def = &meta.building_defs[b];
                    !def.seen && chunks_of(def).all(here)
                })
                .collect()
        })
    });
    WAITING.with(|w| {
        let mut w = w.borrow_mut();
        for b in whole {
            if !w.buildings.contains(&b) {
                w.buildings.push_back(b);
            }
        }
    });
}

/// Whether all of a building is on the map (`isFullyStreamedIn`).
pub(super) fn is_whole(id: usize) -> bool {
    look_at_world(|w| {
        let (Some(meta), Some(cell)) = (w.meta_grid.as_ref(), w.cell.as_ref()) else { return false };
        meta.building_defs.get(id).is_some_and(|d| chunks_of(d).all(|c| has_arrived(c) && cell.chunks.contains_key(&c)))
    })
}

/// Whether a chunk has come with all it has.
pub(super) fn has_arrived(chunk: (i32, i32)) -> bool {
    WAITING.with(|w| w.borrow().arrived.contains_key(&chunk))
}

fn chunks_of(def: &pz_world::defs::BuildingDef) -> impl Iterator<Item = (i32, i32)> + '_ {
    def.overlapped_chunks.iter().flat_map(|all| all.chunks_exact(2).map(|c| (i32::from(c[0]), i32::from(c[1]))))
}

/// Tells the story of the next building that waits for its own, or as much of
/// it as there is time for. `false` when there is none.
pub(super) fn next(t: &mut Thread, until: Option<Instant>) -> bool {
    let begun = WAITING.with(|w| w.borrow_mut().begun.take());
    let next = begun.or_else(|| {
        let id = WAITING.with(|w| w.borrow_mut().buildings.pop_front())?;
        let usual = told(t, id).unwrap_or_else(|e| {
            eprintln!("The story of the building {id}: {e}");
            None
        });
        Some((id, usual?))
    });
    let Some((id, mut usual)) = next else { return WAITING.with(|w| !w.borrow().buildings.is_empty()) };
    match usual.go_on(&mut Stage::new(t), until) {
        Ok(true) => {}
        Ok(false) => WAITING.with(|w| w.borrow_mut().begun = Some((id, usual))),
        Err(e) => eprintln!("The story of the building {id}: {e}"),
    }
    true
}

/// `None` when it is told; the usual one is still to be.
fn told(t: &mut Thread, id: usize) -> LuaResult<Option<rooms::Usual>> {
    let Some(house) = House::of(id) else { return Ok(None) };
    if house.rooms.iter().any(|r| r.explored) {
        return Ok(None);
    }
    let new = look_at_world(|w| {
        let def = &w.meta_grid.as_ref()?.building_defs[id];
        WAITING.with(|w| {
            let arrived = &w.borrow().arrived;
            Some(!def.seen && chunks_of(def).any(|c| arrived.get(&c) == Some(&true)))
        })
    });
    house.def(|d| d.seen = true);
    if new != Some(true) || house.rooms.len() > MANY_ROOMS {
        return Ok(None);
    }
    let s = &mut Stage::new(t);
    buildings::of_their_own(s, &house)?;
    if s.is_a_start(&house) || crate::bind_core::shared_core().borrow().tutorial {
        return Ok(None);
    }
    // `Kate and Baldspot`, where they lived.
    if (house.x, house.y) == (10744, 9409) && percent(31) {
        return buildings::kate_and_baldspot(s, &house).map(|()| None);
    }
    if let Some(story) = super::asked().and_then(|name| buildings::STORIES.iter().find(|b| b.name == name)) {
        if (story.fits)(s, &house) {
            super::note(story.name, house.middle());
            (story.tell)(s, &house)?;
        }
        return Ok(None);
    }
    let option = crate::bind_sandbox::current_int("SurvivorHouseChance").unwrap_or(3);
    let Some(chance) = chance(option) else { return Ok(None) };
    if roll(100) > chance {
        return if rooms::fits(s, &house) { rooms::Usual::begin(s, house).map(Some) } else { Ok(None) };
    }
    let Some(story) = pick_one(&house) else { return Ok(None) };
    if (story.fits)(s, &house) {
        super::note(story.name, house.middle());
        (story.tell)(s, &house)?;
    }
    Ok(None)
}

/// How many of a hundred have a story that is not the usual one.
fn chance(option: i32) -> Option<i32> {
    match option {
        1 => None,
        2 => Some(5),
        4 => Some(15),
        5 => Some(20),
        6 => Some(30),
        7 => Some(100),
        _ => Some(10),
    }
}

/// Any of them, whether or not it can happen there: most of the time it
/// cannot.
fn pick_one(house: &House) -> Option<&'static Building> {
    let weights: Vec<i32> = buildings::STORIES.iter().map(|b| (b.weight)(house)).collect();
    let mut n = roll(weights.iter().sum::<i32>().max(1));
    buildings::STORIES.iter().zip(weights).find_map(|(story, weight)| {
        n -= weight;
        (n < 0).then_some(story)
    })
}
