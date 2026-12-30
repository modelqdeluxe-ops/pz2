//! A house as its people left it: things on the counters, the sinks and the
//! tables, a pillow on the bed, doors ajar, now and then a story.

use pz_kahlua::{LuaResult, Value};

use super::stage::*;
use super::{dead, tables};
use crate::bind_items::as_loot;
use crate::bind_randomized_world::clutter;

/// Whether it is a house like any other.
pub(super) fn fits(s: &Stage<'_>, house: &House) -> bool {
    let has = |name| house.rooms.iter().any(|r| r.name == name);
    has("bedroom") && has("bathroom") && (has("kitchen") || has("livingroom")) && !s.is_a_stash(house) && !house.all_explored() && !s.is_taken(house)
}

/// Any house (`RBBasic.randomizeBuilding`), a square after another: a large
/// one takes more than what a frame can give.
pub(super) struct Usual {
    house: House,
    squares: std::vec::IntoIter<At>,
    /// The room of each square, by its place among those of the house.
    rooms: std::collections::HashMap<At, usize>,
    kids: Vec<usize>,
    lived_in: bool,
    hiding_place: bool,
    fire_irons: bool,
    laid: bool,
}

impl Usual {
    pub fn begin(s: &mut Stage<'_>, house: House) -> LuaResult<Self> {
        let lived_in = crate::bind_sandbox::current_int("SurvivorHouseChance") != Some(1);
        pets(s, &house)?;
        let hiding_place = one_in(100);
        let kids = house
            .rooms
            .iter()
            .filter(|r| r.name == "kidsbedroom" || r.name == "bedroom" && s.for_kids(&house, r))
            .map(|r| r.id)
            .collect();
        let rooms = house.rooms.iter().enumerate().flat_map(|(i, room)| room.squares().map(move |at| (at, i))).collect();
        let squares = house.squares().into_iter();
        Ok(Self { squares, rooms, kids, lived_in, hiding_place, fire_irons: false, laid: false, house })
    }

    /// Goes on until it is told or the time comes. Whether it is told.
    pub fn go_on(&mut self, s: &mut Stage<'_>, until: Option<std::time::Instant>) -> LuaResult<bool> {
        while let Some(at) = self.squares.next() {
            self.square(s, at)?;
            if until.is_some_and(|until| std::time::Instant::now() >= until) {
                return Ok(false);
            }
        }
        if percent(25) || super::asked().is_some() {
            dead::any(s, &self.house)?;
            self.house.all_seen();
            self.house.no_alarm();
        }
        Ok(true)
    }

    fn square(&mut self, s: &mut Stage<'_>, at: At) -> LuaResult<()> {
        let here = things(at)?;
        let room = self.rooms.get(&at).map(|&i| &self.house.rooms[i]);
        if self.hiding_place {
            if let Some(cover) = here.first().and_then(|floor| under_the_boards(&floor.sprite)) {
                s.build_box(at, &cover, "plankstash")?;
                self.hiding_place = false;
            }
        }
        if !self.fire_irons && here.iter().any(|o| o.holds("fireplace")) {
            for iron in ["Base.Tongs", "Base.Bellows", "Base.FireplacePoker"] {
                if one_in(4) {
                    s.drop(at, iron)?;
                    self.fire_irons = true;
                }
            }
        }
        for thing in &here {
            openings(s, &self.house, thing)?;
            if !self.lived_in {
                continue;
            }
            if thing.holds("stove") && percent(15) {
                forgotten_in_the_oven(s, thing)?;
            }
            if !self.laid && thing.table && thing.holds.is_none() && s.reachable(at)? && one_in(10) {
                self.laid = tables::lay(s, thing, room.map(|r| r.name.as_str()))?;
            }
        }
        if let Some(room) = room.filter(|_| self.lived_in) {
            let name = if self.kids.contains(&room.id) { "kidsbedroom" } else { room.name.as_str() };
            clutter_in(s, at, name)?;
        }
        Ok(())
    }
}

/// The bowl of a cat or a dog and something of theirs.
fn pets(s: &mut Stage<'_>, house: &House) -> LuaResult<()> {
    let (kitchen, hall) = (house.room("kitchen"), house.room("hall"));
    // Where there are both, nobody keeps an animal.
    if kitchen.is_some() && hall.is_some() || !one_in(20) {
        return Ok(());
    }
    let Some(room) = hall.or(kitchen) else { return Ok(()) };
    let Some(at) = s.bare_in(room)? else { return Ok(()) };
    s.drop(at, "Base.WaterDish")?;
    if one_in(3) {
        if let Some(at) = s.bare_in(room)? {
            let of_theirs =
                ["Base.CatToy", "Base.CatFoodBag", "Base.CatTreats", "Base.DogChew", "Base.DogFoodBag", "Base.Leash"];
            s.drop(at, pick(&of_theirs))?;
        }
    }
    Ok(())
}

/// Doors inside are left open or shut; seldom a window, and curtains.
fn openings(s: &mut Stage<'_>, house: &House, thing: &Thing) -> LuaResult<()> {
    match thing.what {
        What::Door if percent(66) => {
            let wide = thing.prop("DoubleDoor").is_some() || thing.prop("GarageDoor").is_some();
            if !wide && !s.of(thing, "isExterior", &[])?.truthy() {
                s.of(thing, "ToggleDoorSilent", &[])?;
            }
        }
        What::Window => {
            if one_in(80) {
                house.no_alarm();
                s.of(thing, "ToggleWindow", &[Value::Nil])?;
            }
            if one_in(15) {
                let curtain = s.of(thing, "HasCurtains", &[])?;
                s.call(&curtain, "ToggleDoorSilent", &[])?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Floor boards that come off, and what they look like with a hole beneath.
fn under_the_boards(floor: &str) -> Option<String> {
    let n: i32 = floor.strip_prefix("floors_interior_tilesandwood_01_")?.parse().ok()?;
    ((40..=47).contains(&n) || n == 52).then(|| format!("floors_interior_tilesandwood_01_{}", n + 16))
}

fn forgotten_in_the_oven(s: &mut Stage<'_>, stove: &Thing) -> LuaResult<()> {
    let (Some(food), Some(oven)) = (some("ovenFoodClutter"), stove.inside()?) else { return Ok(()) };
    if let Some(food) = s.make(&food)? {
        s.into(&oven, &food)?;
        as_loot::cook(&food);
        as_loot::auto_age(s.t, &food)?;
    }
    Ok(())
}

/// What there is on the furniture of a square of a room.
pub(super) fn clutter_in(s: &mut Stage<'_>, at: At, room: &str) -> LuaResult<()> {
    let desk = |o: &Thing| o.table && !o.bed && o.bare_or("desk");
    match room {
        "kidsbedroom" => bedroom(s, at, true),
        "bedroom" => bedroom(s, at, false),
        "kitchen" => kitchen(s, at),
        "bathroom" => bathroom(s, at),
        "livingroom" => living_room(s, at, "livingRoomClutter"),
        "laundry" => laundry(s, at),
        "hall" => anywhere(s, at, "hallClutter"),
        "garage" | "garageStorage" => anywhere(s, at, "garageStorageClutter"),
        "office" | "jackiejayestudio" | "mayorwestpointoffice" => office(s, at),
        "cafe" => cafe(s, at),
        "gigamart" | "grocery" => shelves(s, at, "groceryClutter", 20),
        "nolansoffice" => pile(s, at, "officeCarDealerClutter", 80, desk),
        "judgematthassset" => pile(s, at, "judgeClutter", 80, desk),
        "woodcraftset" => pile(s, at, "woodcraftClutter", 80, desk),
        "barcountertwiggy" => {
            for o in things(at)?.iter().filter(|o| o.table && !o.bed && o.bare_or("counter")) {
                if percent(50) {
                    s.spread("twiggyClutter", o, if percent(30) { 2 } else { 1 })?;
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// One thing of the list on the tables, or three.
pub(super) fn pile(s: &mut Stage<'_>, at: At, list: &str, chance: i32, on: impl Fn(&Thing) -> bool) -> LuaResult<()> {
    for o in things(at)?.iter().filter(|o| on(o)) {
        if percent(chance) {
            s.spread(list, o, if percent(50) { 3 } else { 1 })?;
        }
    }
    Ok(())
}

/// One thing of the list on a table with little else on its square.
pub(super) fn anywhere(s: &mut Stage<'_>, at: At, list: &str) -> LuaResult<()> {
    let here = things(at)?;
    for o in here.iter().filter(|o| o.table && here.len() <= 3) {
        if one_in(3) {
            s.some_on(list, o)?;
        }
    }
    Ok(())
}

/// What somebody left on the shelves of a shop.
pub(super) fn shelves(s: &mut Stage<'_>, at: At, list: &str, chance: i32) -> LuaResult<()> {
    let here = things(at)?;
    for o in here.iter().filter(|o| o.table && here.len() == 2 && o.holds.is_some()) {
        if percent(chance) {
            s.spread(list, o, if percent(40) { 2 } else { 1 })?;
        }
    }
    Ok(())
}

pub(super) fn office(s: &mut Stage<'_>, at: At) -> LuaResult<()> {
    let here = things(at)?;
    for o in here.iter().filter(|o| o.table && !o.bed && here.len() == 2 && o.bare_or("desk")) {
        if !one_in(2) {
            continue;
        }
        let lists = [("officePenClutter", 66), ("officePaperworkClutter", 66), ("officeOtherClutter", 66), ("officeTreatClutter", 20)];
        for (list, chance) in lists {
            if percent(chance) {
                s.spread(list, o, 1)?;
            }
        }
    }
    Ok(())
}

pub(super) fn cafe(s: &mut Stage<'_>, at: At) -> LuaResult<()> {
    let here = things(at)?;
    for o in here.iter().filter(|o| o.table) {
        if one_in(3) {
            s.put("Base.MugWhite", at, (float(0.4, 0.8), float(0.4, 0.8), o.top))?;
        }
        if percent(40) && here.len() == 2 && !o.bed && o.bare_or("desk") {
            s.spread("cafeClutter", o, if percent(40) { 2 } else { 1 })?;
        }
    }
    Ok(())
}

pub(super) fn living_room(s: &mut Stage<'_>, at: At, list: &str) -> LuaResult<()> {
    let here = things(at)?;
    if here.iter().any(|o| o.what == What::Radio) || !here.iter().any(is_low) || !s.reachable(at)? {
        return Ok(());
    }
    // The last of those that are chosen.
    let mut chosen = None;
    for o in here.iter().filter(|o| is_low(o)) {
        if one_in(5) {
            chosen = Some(o);
        }
    }
    chosen.map_or(Ok(()), |o| s.some_on(list, o))
}

/// Low enough to leave things on it.
fn is_low(o: &Thing) -> bool {
    !o.bed && o.top > 0.0 && o.top < 30.0 / 96.0
}

pub(super) fn bedroom(s: &mut Stage<'_>, at: At, kids: bool) -> LuaResult<()> {
    for o in &things(at)? {
        let bed = o.bed && o.sprite.contains("bedding");
        let head = bed && is_head(o);
        if bed && one_in(if head { 3 } else { 7 }) {
            let list = if kids && (head || one_in(3)) { "kidClutter" } else if head { "pillowClutter" } else { "bedClutter" };
            if !head {
                return s.some_on(list, o);
            }
            // Instead of the pillow, a toy or something of the sort.
            let other = one_in(if kids { 20 } else { 100 });
            let what = if other { some(list) } else { Some("Base.Pillow".into()) };
            let (Some(what), Some(facing)) = (what, o.facing) else { return Ok(()) };
            let across = if kids { float(0.34, 0.74) } else { float(0.19, 0.34) };
            let (x, y, turn) = match facing {
                E => (0.42, across, 90),
                W => (0.64, across, 270),
                N => (float(0.44, 0.64), 0.67, 0),
                _ => (float(0.44, 0.64), 0.42, 180),
            };
            return s.set(&what, at, (x, y, o.top), turn + between(-5, 5)).map(|_| ());
        }
        if o.holds("sidetable") && one_in(7) {
            if o.facing.is_some() {
                s.some_on(if kids { "kidClutter" } else { "sidetableClutter" }, o)?;
            }
            return Ok(());
        }
    }
    Ok(())
}

/// The piece of a bed the pillow goes on.
fn is_head(o: &Thing) -> bool {
    match (o.facing, o.piece) {
        (Some(E), Some((0, y))) | (Some(W), Some((1, y))) => y < 2,
        (Some(N), Some((x, 1))) | (Some(S), Some((x, 0))) => x < 2,
        _ => false,
    }
}

fn is_sink(o: &Thing) -> bool {
    o.sprite.contains("sink")
}

/// Whether there is room on the counters of the square.
fn uncovered(here: &[Thing]) -> bool {
    !here.iter().any(|o| is_sink(o) || matches!(o.what, What::Stove | What::Radio))
}

pub(super) fn kitchen(s: &mut Stage<'_>, at: At) -> LuaResult<()> {
    let here = things(at)?;
    let (mut mug, mut washing, mut full) = (false, false, false);
    for o in &here {
        if o.sprite.is_empty() {
            continue;
        }
        if !mug && o.holds("microwave") && one_in(4) {
            if let Some(inside) = o.inside()? {
                let coffee = s.make("Base.Mugl")?;
                let value = crate::bind_item_container::container_value(&inside);
                s.call(&value, "removeAllItems", &[])?;
                if let Some(coffee) = coffee {
                    s.fill(&coffee, "Coffee")?;
                    s.into(&inside, &coffee)?;
                }
                mug = true;
            }
        }
        if !washing && is_sink(o) && one_in(4) {
            if o.facing.is_some() {
                let mut list = clutter("kitchenSinkClutter");
                if one_in(100) {
                    list.push("Base.PotScrubberFrog".into());
                }
                // Hardly ever: the sinks are almost always clean.
                if one_in(100) {
                    on_the_edge(s, o, list, true)?;
                }
                washing = true;
            }
        } else if !full && o.holds("counter") && one_in(6) {
            if uncovered(&here) && o.facing.is_some() {
                on_the_edge(s, o, clutter("kitchenCounterClutter"), false)?;
                full = true;
            }
        } else if o.what == What::Stove && o.holds("stove") && one_in(4) {
            on_the_stove(s, o)?;
        }
    }
    Ok(())
}

/// A pan on one of the hobs.
fn on_the_stove(s: &mut Stage<'_>, o: &Thing) -> LuaResult<()> {
    let list = clutter("kitchenStoveClutter");
    let (Some(facing), true) = (o.facing, list.len() > 1) else { return Ok(()) };
    let kind = &list[roll(list.len() as i32 - 1) as usize];
    let (x, y) = on_top(facing, pick(&[0.25, 0.82]), 0.5);
    s.set(kind, o.at, (x, y, o.top), roll(360)).map(|_| ())
}

pub(super) fn bathroom(s: &mut Stage<'_>, at: At) -> LuaResult<()> {
    let here = things(at)?;
    let (mut toilet, mut done) = (false, false);
    for o in &here {
        if o.sprite.is_empty() {
            continue;
        }
        if !toilet && o.prop("CustomName").is_some_and(|n| n.contains("Toilet")) && one_in(5) {
            let kind = if one_in(10) { "Base.ToiletPaper" } else { pick(&["Base.ToiletBrush", "Base.Plunger"]) };
            // On the floor, in a corner behind it.
            let (near, far) = (0.16, 0.84);
            let side = pick(&[near, far]);
            let (x, y) = match o.facing {
                Some(E) => (near, far),
                Some(W) => (far, side),
                Some(N) => (side, far),
                Some(S) => (far, near),
                _ => break,
            };
            s.put(kind, at, (x, y, 0.0))?;
            toilet = true;
        }
        if done || o.facing.is_none() {
            continue;
        }
        if is_sink(o) && o.top > 0.0 && one_in(5) {
            on_the_edge(s, o, clutter("bathroomSinkClutter"), true)?;
            done = true;
        } else if !is_sink(o) && o.holds("counter") && one_in(5) && uncovered(&here) {
            on_the_edge(s, o, clutter("bathroomSinkClutter"), false)?;
            done = true;
        }
    }
    Ok(())
}

fn laundry(s: &mut Stage<'_>, at: At) -> LuaResult<()> {
    let here = things(at)?;
    let (mut washing, mut full) = (false, false);
    for o in here.iter().filter(|o| !o.sprite.is_empty()) {
        let counter = o.holds("counter");
        if !washing && is_sink(o) && one_in(4) {
            on_the_edge(s, o, clutter("laundryRoomClutter"), true)?;
            washing = true;
        } else if !full && counter && one_in(6) {
            if uncovered(&here) {
                on_the_edge(s, o, clutter("laundryRoomClutter"), false)?;
                full = true;
            }
        } else if !counter && o.table && here.len() <= 3 && one_in(3) {
            s.some_on("laundryRoomClutter", o)?;
        }
    }
    Ok(())
}

/// A point of the top of furniture set against a wall: `along` the wall and
/// `out` from the back, from 0 to 1.
fn on_top(facing: IsoDirections, along: f32, out: f32) -> (f32, f32) {
    match facing {
        S => (along, 0.12 + 0.45 * out),
        N => (along, 0.93 - 0.42 * out),
        E => (0.21 + 0.38 * out, along),
        _ => (0.9 - 0.35 * out, along),
    }
}

use pz_world::IsoDirections;

/// A few things of the list along a counter, or in the corners of a sink:
/// each at its place and no two alike.
fn on_the_edge(s: &mut Stage<'_>, o: &Thing, mut list: Vec<String>, sink: bool) -> LuaResult<()> {
    let Some(facing) = o.facing else { return Ok(()) };
    let most = (list.len() as i32 + 1).min(if sink { 4 } else { 5 });
    if most < 2 {
        return Ok(());
    }
    let mut places = vec![0, 1, 2, 3];
    for _ in 0..between(1, most) {
        let place = places.swap_remove(roll(places.len() as i32) as usize);
        let (along, out) = if sink {
            (if place % 2 == 0 { 0.12 } else { 0.83 }, if place < 2 { 0.05 } else { 0.95 })
        } else {
            (0.14 + 0.25 * place as f32, float(0.1, 0.9))
        };
        let (x, y) = on_top(facing, along, out);
        let kind = list.swap_remove(roll(list.len() as i32) as usize);
        s.set(&kind, o.at, (x, y, o.top), roll(360))?;
    }
    Ok(())
}
