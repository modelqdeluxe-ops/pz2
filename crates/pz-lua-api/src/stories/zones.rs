//! What there is in the clearings of the woods, on the beaches and at the
//! places of the map where something was going on: camps, parties, a grave
//! half dug (`randomizedZoneStory`).
//!
//! The map marks where one may be. Whether there is one, and where within
//! that place, is decided when the first stretch of it is loaded; it is told
//! once the ground it needs is all there.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

use pz_inventory::shared::{inventory_of, ItemRef};
use pz_kahlua::{LuaResult, Thread, Value};
use pz_world::save::visual::DeadBodyRef;
use pz_world::zones::Zone;
use pz_world::ZoneId;

use super::ground::Fire;
use super::stage::*;
use crate::bind_character_sim::LuaGameCharacterRef;
use crate::bind_items::item_value;
use crate::bind_world::{look_at_world, with_world};
use crate::new_chunk::ranch;

mod camps;
mod people;
mod places;

/// Something that may have happened out there.
pub(super) struct Clearing {
    name: &'static str,
    weight: i32,
    /// The names of the places it can be in.
    places: &'static [&'static str],
    wide: i32,
    long: i32,
    from: i32,
    /// Always, where it can be.
    always: bool,
    tell: fn(&mut Stage<'_>, &Spot) -> LuaResult<()>,
}

const FOREST: &[&str] = &["Forest"];
const SHORE: &[&str] = &["Beach", "Lake"];

const fn wild(name: &'static str, weight: i32, size: i32, tell: fn(&mut Stage<'_>, &Spot) -> LuaResult<()>) -> Clearing {
    Clearing { name, weight, places: FOREST, wide: size, long: size, from: 0, always: false, tell }
}

const fn only(name: &'static str, place: &'static [&'static str], tell: fn(&mut Stage<'_>, &Spot) -> LuaResult<()>) -> Clearing {
    Clearing { name, weight: 100, places: place, wide: 0, long: 0, from: 0, always: true, tell }
}

const STORIES: [Clearing; 41] = [
    Clearing { from: 30, ..wild("Attached Animal", 5, 8, places::tied) },
    Clearing { places: SHORE, ..wild("BBQ Party", 10, 12, places::barbecue) },
    Clearing { wide: 20, long: 20, ..only("Baseball", &["Baseball"], places::baseball) },
    Clearing { places: SHORE, ..wild("Beach Party", 10, 13, places::beach) },
    wild("Burnt Wreck", 5, 4, places::wreck),
    Clearing { from: 20, ..wild("Burying Camp", 7, 6, places::graves) },
    wild("Campsite", 5, 9, camps::campsite),
    wild("Charcoal Burner", 1, 9, camps::charcoal),
    wild("Dean", 1, 10, people::dean),
    only("Duke", &["Duke"], people::duke),
    Clearing { from: 30, ..wild("Escaped Animal", 10, 2, places::escaped) },
    Clearing { from: 30, ..wild("Escaped Herd", 5, 8, places::herd) },
    Clearing { places: SHORE, ..wild("Fishing Trip", 10, 8, places::fishing) },
    wild("Basic Forest Camp", 10, 6, camps::forest),
    Clearing { from: 30, wide: 10, ..wild("Forest Camp Eaten", 10, 6, camps::eaten) },
    only("Frank Hemingway", &["FrankHemingway"], people::frank),
    wild("Hermit Campsite", 2, 4, camps::hermit),
    wild("Hillbilly Hoedown", 10, 6, camps::hoedown),
    wild("Hog Wild", 1, 2, places::hogs),
    wild("Hunter Forest Camp", 5, 6, camps::hunters),
    only("JackieJaye", &["JackieJaye"], people::jackie),
    only("Kirsty Cormick", &["KirstyKormick"], people::kirsty),
    wild("Murder Scene", 1, 4, places::murder),
    only("Music Festival", &["MusicFest"], places::festival),
    only("Music Festival Stage", &["MusicFestStage"], places::stage),
    wild("Nasty Mattress", 3, 4, camps::mattress),
    wild("Occult Activity", 1, 6, places::occult),
    wild("Old Firepit", 10, 5, camps::old_fire),
    wild("OldShelter", 5, 4, camps::old_shelter),
    wild("Orphaned Fawn", 2, 8, places::fawn),
    wild("Ranger Smith", 1, 4, people::ranger),
    Clearing { places: &["Forest", "Beach", "Lake"], ..wild("Rocker Kids Partying", 5, 6, camps::rockers) },
    wild("Sad Campsite", 5, 4, camps::sad),
    Clearing { places: &["Beach", "Forest", "Lake"], ..wild("Sexy Time", 5, 5, places::ambulance) },
    only("SirTwiggy", &["SirTwiggy"], people::twiggy),
    wild("Survivalist Campsite", 2, 4, camps::survivalist),
    wild("Tragic Picnic", 2, 6, places::picnic),
    wild("Trappers Forest Camp", 7, 6, camps::trappers),
    Clearing { places: &["Lake"], ..wild("Van Camp", 2, 6, camps::van) },
    wild("Waste Dump", 1, 6, places::dump),
    wild("Water Pump", 5, 5, places::pump),
];

/// Where one is told.
pub(super) struct Spot {
    /// Its middle.
    x: i32,
    y: i32,
    z: i32,
    wide: i32,
    long: i32,
    /// The whole place the map marks.
    place: (i32, i32, i32, i32),
}

// ---- where and when ----

#[derive(Default)]
struct Waiting {
    new: VecDeque<(i32, i32)>,
    pending: HashMap<u32, (&'static str, Spot)>,
    any_came: bool,
}

thread_local! {
    static WAITING: RefCell<Waiting> = RefCell::default();
}

pub(super) fn reset() {
    WAITING.with(|w| *w.borrow_mut() = Waiting::default());
}

pub(super) fn chunk_arrives(chunk: (i32, i32), new: bool) {
    WAITING.with(|w| {
        let mut w = w.borrow_mut();
        w.any_came = true;
        if new {
            w.new.push_back(chunk);
        }
    });
}

/// Decides about a new stretch of the map or tells one of the stories that
/// have all their ground. `false` when there is nothing to do.
pub(super) fn next(t: &mut Thread) -> bool {
    if let Some(chunk) = WAITING.with(|w| w.borrow_mut().new.pop_front()) {
        decide(chunk);
        return true;
    }
    let ready = WAITING.with(|w| {
        let w = &mut *w.borrow_mut();
        if !w.any_came {
            return None;
        }
        let id = w.pending.iter().find(|(_, (_, spot))| spot.is_loaded()).map(|(id, _)| *id);
        w.any_came = id.is_some();
        w.pending.remove(&id?)
    });
    let Some((name, spot)) = ready else { return false };
    if let Some(story) = STORIES.iter().find(|s| s.name == name) {
        super::note(name, (spot.x, spot.y));
        if let Err(e) = (story.tell)(&mut Stage::new(t), &spot) {
            eprintln!("{name} at {},{}: {e}", spot.x, spot.y);
        }
    }
    true
}

/// How many of a hundred places have a story.
fn chance(option: i32) -> Option<i32> {
    match option {
        1 => None,
        2 => Some(2),
        4 => Some(12),
        5 => Some(20),
        6 => Some(40),
        7 => Some(100),
        _ => Some(6),
    }
}

/// `RandomizedZoneStoryBase.isValidForStory` for the places of a new chunk.
fn decide(chunk: (i32, i32)) {
    let asked = super::asked();
    let option = if asked.is_some() { 7 } else { crate::bind_sandbox::current_int("ZoneStoryChance").unwrap_or(3) };
    let places: Vec<(ZoneId, Zone)> = look_at_world(|w| {
        let Some(meta) = w.meta_grid.as_ref() else { return Vec::new() };
        let zones = meta.get_chunk_data(chunk.0, chunk.1).map_or_else(Vec::new, |c| c.zones().to_vec());
        let free = |z: &Zone| z.zone_type == "ZoneStory" && z.hour_last_seen == 0 && !z.have_construction;
        zones.into_iter().map(|id| (id, meta.zone(id))).filter(|(_, z)| free(z)).map(|(id, z)| (id, z.clone())).collect()
    });
    for (id, zone) in places {
        with_world(|w| {
            if let Some(meta) = w.meta_grid.as_mut() {
                meta.zone_mut(id).hour_last_seen += 1;
            }
        });
        let Some(chance) = chance(option) else { continue };
        let day = days();
        let fits: Vec<&Clearing> = STORIES
            .iter()
            .filter(|s| asked.map_or(day >= s.from as f32, |name| name == s.name) && s.fits(&zone))
            .collect();
        if fits.is_empty() || has_water(&zone) {
            continue;
        }
        let story = match fits.iter().rev().find(|s| s.always) {
            Some(story) => *story,
            None if roll(100) < chance => {
                let mut n = roll(fits.iter().map(|s| s.weight).sum());
                let story = fits.iter().find(|s| {
                    n -= s.weight;
                    n < 0
                });
                let Some(story) = story else { continue };
                *story
            }
            None => continue,
        };
        let spot = Spot {
            x: between(zone.x, zone.x + zone.w - story.wide / 2 + 1),
            y: between(zone.y, zone.y + zone.h - story.long / 2 + 1),
            z: zone.z,
            wide: story.wide,
            long: story.long,
            place: (zone.x, zone.y, zone.w, zone.h),
        };
        WAITING.with(|w| {
            let w = &mut *w.borrow_mut();
            w.pending.insert(id.0, (story.name, spot));
            w.any_came = true;
        });
    }
}

fn has_water(zone: &Zone) -> bool {
    crate::bind_climb::with_query_world(|w| {
        Ok((zone.x..zone.x + zone.w).any(|x| {
            (zone.y..zone.y + zone.h)
                .any(|y| w.cell.get_grid_square(x, y, zone.z).is_some_and(|s| w.env().sq_has(&s.borrow(), "water")))
        }))
    })
    .unwrap_or(true)
}

impl Clearing {
    fn fits(&self, zone: &Zone) -> bool {
        self.places.contains(&zone.name.as_str()) && zone.w >= self.wide && zone.h >= self.long
    }
}

impl Spot {
    fn is_loaded(&self) -> bool {
        let chunks = |middle: i32, size: i32| (middle - size / 2 - 2).div_euclid(8)..=(middle + size / 2 + 2).div_euclid(8);
        look_at_world(|w| {
            let Some(cell) = w.cell.as_ref() else { return false };
            let here = |c: (i32, i32)| cell.chunks.contains_key(&c) && super::choose::has_arrived(c);
            chunks(self.x, self.wide).all(|x| chunks(self.y, self.long).all(|y| here((x, y))))
        })
    }

    /// A square by its place from the middle.
    fn at(&self, dx: i32, dy: i32) -> At {
        (self.x + dx, self.y + dy, self.z)
    }

    fn middle(&self) -> At {
        self.at(0, 0)
    }

    /// One of the corners of the whole place, where a car may have come in.
    fn corner(&self) -> At {
        let (x, y, w, h) = self.place;
        (x + if one_in(2) { w } else { 0 }, y + if one_in(2) { h } else { 0 }, self.z)
    }

    /// Takes the bushes, the trees and all else out of the way
    /// (`cleanAreaForStory`).
    fn cleared(&self, s: &mut Stage<'_>) -> LuaResult<()> {
        let (dx, dy) = (self.wide / 2 + 1, self.long / 2 + 1);
        for x in -dx..dx {
            for y in -dy..dy {
                s.weed(self.at(x, y))?;
            }
        }
        Ok(())
    }

    /// Up to a thousand draws, as many as it takes to find somewhere good.
    fn find(&self, s: &mut Stage<'_>, alone: bool, bare: bool) -> LuaResult<Option<At>> {
        let (dx, dy) = (self.wide / 2, self.long / 2);
        for _ in 0..1000 {
            let at = (between(self.x - dx, self.x + dx), between(self.y - dy, self.y + dy), self.z);
            if there(at)
                && (!bare || objects_on(at) < 2)
                && s.square(at, "isFree", &[Value::Bool(alone)])?.truthy()
                && !s.square_is(at, "isVehicleIntersecting")?
            {
                return Ok(Some(at));
            }
            if dx == 0 && dy == 0 {
                break;
            }
        }
        Ok(None)
    }

    /// Where one can stand.
    fn free(&self, s: &mut Stage<'_>) -> LuaResult<Option<At>> {
        self.find(s, false, false)
    }

    /// With nothing but its floor.
    fn bare(&self, s: &mut Stage<'_>) -> LuaResult<Option<At>> {
        self.find(s, false, true)
    }

    /// And nobody on it.
    fn empty(&self, s: &mut Stage<'_>) -> LuaResult<Option<At>> {
        self.find(s, true, true)
    }

    /// Anywhere in the whole place.
    fn anywhere(&self, s: &mut Stage<'_>) -> LuaResult<Option<At>> {
        let (x, y, w, h) = self.place;
        for _ in 0..1000 {
            let at = (between(x, x + w), between(y, y + h), self.z);
            if there(at) && s.square(at, "isFree", &[Value::Bool(false)])?.truthy() {
                return Ok(Some(at));
            }
        }
        Ok(None)
    }

    // ---- things ----

    /// Some of these here and there.
    fn strewn(&self, s: &mut Stage<'_>, n: i32, kinds: &[&str]) -> LuaResult<()> {
        for _ in 0..n {
            if let Some(at) = self.bare(s)? {
                s.drop(at, pick(kinds))?;
            }
        }
        Ok(())
    }

    /// Some things of a list of clutter here and there.
    fn littered(&self, s: &mut Stage<'_>, n: i32, list: &str) -> LuaResult<()> {
        for _ in 0..n {
            if let Some(at) = self.bare(s)? {
                s.litter(at, list)?;
            }
        }
        Ok(())
    }

    /// A bag or a box with `n` of these in it.
    fn packed(&self, s: &mut Stage<'_>, bag: &str, n: i32, kinds: &[&str]) -> LuaResult<()> {
        if let (Some(bag), Some(at)) = (s.holding(bag, n, kinds)?, self.bare(s)?) {
            s.drop_item(at, &bag, false)?;
        }
        Ok(())
    }

    fn chairs(&self, s: &mut Stage<'_>, n: i32) -> LuaResult<()> {
        for _ in 0..n {
            if let Some(at) = self.bare(s)? {
                s.tile(at, &format!("furniture_seating_outdoor_01_{}", between(16, 20)), false)?;
            }
        }
        Ok(())
    }

    /// People, each on their own square.
    fn people(&self, s: &mut Stage<'_>, n: i32, outfit: &str, female: Option<i32>) -> LuaResult<()> {
        for _ in 0..n {
            self.group(s, 1, Some(outfit), female)?;
        }
        Ok(())
    }

    /// People together.
    fn group(&self, s: &mut Stage<'_>, n: i32, outfit: Option<&str>, female: Option<i32>) -> LuaResult<Vec<LuaGameCharacterRef>> {
        match self.bare(s)? {
            Some(at) => s.zombies_at(at, n, outfit, female),
            None => Ok(Vec::new()),
        }
    }

    /// A tent or two beside the fire.
    fn tents(&self, s: &mut Stage<'_>) -> LuaResult<(i32, i32)> {
        let (x, y) = (between(-1, 2), between(-1, 2));
        s.tent(self.at(x - 2, y), false)?;
        if percent(70) {
            s.tent(self.at(x, y - 2), true)?;
        }
        Ok((x, y))
    }

    /// Something to sleep under, one way or the other.
    fn bed(&self, s: &mut Stage<'_>, made: fn(&mut Stage<'_>, At, bool) -> LuaResult<()>) -> LuaResult<()> {
        if one_in(2) {
            made(s, self.at(-2, 0), false)
        } else {
            made(s, self.at(0, -2), true)
        }
    }
}

impl Stage<'_> {
    /// Takes the plants, whatever was built there and the dead off a square.
    fn weed(&mut self, at: At) -> LuaResult<()> {
        if !there(at) {
            return Ok(());
        }
        self.square(at, "removeBlood", &[Value::Bool(false), Value::Bool(false)])?;
        for o in things(at)?.into_iter().rev() {
            let plant = o.sprite.contains("vegetation") || o.prop("tree").is_some();
            if o.special || plant {
                self.take_away(&o)?;
            }
        }
        self.no_dead(at)?;
        self.settled(at)
    }

    /// Something with `n` of these in it.
    fn holding(&mut self, bag: &str, n: i32, kinds: &[&str]) -> LuaResult<Option<ItemRef>> {
        let Some(bag) = self.make(bag)? else { return Ok(None) };
        let inside = inventory_of(&bag.borrow());
        if let Some(inside) = inside {
            for _ in 0..n {
                if let Some(item) = self.make(pick(kinds))? {
                    self.into(&inside, &item)?;
                }
            }
        }
        Ok(Some(bag))
    }

    /// One that is eating a body, right beside it.
    fn feeds(&mut self, who: &LuaGameCharacterRef, body: &DeadBodyRef) {
        let (x, y, z) = {
            let b = body.borrow();
            (b.base.x, b.base.y, b.base.z)
        };
        let at = (x.floor() as i32, y.floor() as i32, z.floor() as i32);
        {
            let mut who = who.borrow_mut();
            who.pop_set_position(x + 1.0, y);
            who.set_forward_direction(-1.0, 0.0);
        }
        if let Some(corpse) = crate::new_chunk::corpse_on(at, body) {
            crate::lua_zombies::eats(who, corpse);
        }
    }

    /// Its door can be opened.
    fn unlocked(&mut self, v: &pz_vehicles::vehicle::VehicleRef) -> LuaResult<()> {
        if let Some(door) = v.passenger_door(0) {
            let door = self.call(&pz_vehicles::lua::part_value(&door), "getDoor", &[])?;
            if !door.is_nil() {
                self.call(&door, "setLocked", &[Value::Bool(false)])?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
pub(super) fn fitting(zone: &Zone) -> Vec<&'static str> {
    STORIES.iter().filter(|s| s.fits(zone)).map(|s| s.name).collect()
}
