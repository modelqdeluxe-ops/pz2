//! Animals on the road: those that were hit, those that got out and the
//! trailer some were in.

use pz_kahlua::{LuaResult, Value};

use super::super::stage::*;
use super::{front_first, hit, ranch, square_of, thrown, Car, Site, Spot};

/// A breed, its female and its male.
type Breed = (&'static str, &'static str, &'static str);

const FARM: [Breed; 10] = [
    ("rhodeisland", "hen", "cockerel"),
    ("leghorn", "hen", "cockerel"),
    ("angus", "cow", "bull"),
    ("simmental", "cow", "bull"),
    ("holstein", "cow", "bull"),
    ("landrace", "sow", "boar"),
    ("largeblack", "sow", "boar"),
    ("suffolk", "ewe", "ram"),
    ("rambouillet", "ewe", "ram"),
    ("friesian", "ewe", "ram"),
];

const SMALL: [Breed; 4] = [
    ("appalachian", "rabdoe", "rabbuck"),
    ("cottontail", "rabdoe", "rabbuck"),
    ("swamp", "rabdoe", "rabbuck"),
    ("meleagris", "turkeyhen", "gobblers"),
];

impl Stage<'_> {
    fn animal(&mut self, spot: Spot, kind: &str, breed: Option<&str>) -> LuaResult<Value> {
        let at = square_of(spot);
        if !there(at) {
            return Ok(Value::Nil);
        }
        ranch::animal(self.t, at, kind, breed)
    }

    /// One that was hit, and what flew off it.
    fn killed(&mut self, (spot, way): (Spot, f32), kind: &str, breed: &str, blood: i32) -> LuaResult<()> {
        let animal = self.animal(spot, kind, Some(breed))?;
        if !animal.is_nil() {
            self.call(&animal, "setHealth", &[Value::from(0.0)])?;
            self.trail(spot, way, blood);
        }
        Ok(())
    }
}

pub(super) fn deer(s: &mut Stage<'_>, site: &Site) -> LuaResult<()> {
    match front_first(s, site)? {
        Some(end) => s.killed(end, pick(&["buck", "doe"]), "whitetailed", 15),
        None => Ok(()),
    }
}

pub(super) fn cattle_hit(s: &mut Stage<'_>, site: &Site) -> LuaResult<()> {
    let Some(end) = front_first(s, site)? else { return Ok(()) };
    let (breed, cow, bull) = pick(&FARM[2..7]);
    s.killed(end, if one_in(5) { bull } else { cow }, breed, 15)
}

/// The car did not stop.
pub(super) fn small_one_hit(s: &mut Stage<'_>, site: &Site) -> LuaResult<()> {
    // Of the five breeds that are drawn, the grey one does not exist.
    let n = roll(5) as usize;
    let Some(&(breed, doe, buck)) = [0, 1, 2, 9, 3].get(n).and_then(|&i: &usize| SMALL.get(i)) else { return Ok(()) };
    s.killed(thrown(site), if one_in(2) { buck } else { doe }, breed, 1)
}

pub(super) fn stray(s: &mut Stage<'_>, site: &Site) -> LuaResult<()> {
    let (breed, cow, bull) = pick(&FARM);
    s.animal(site.at(0.0, 0.0), if one_in(5) { bull } else { cow }, Some(breed)).map(|_| ())
}

pub(super) fn herd(s: &mut Stage<'_>, site: &Site) -> LuaResult<()> {
    let (breed, cow, bull) = pick(&FARM);
    for i in 0..=between(1, 6) {
        let Some((x, y, z)) = room_for_one(s, site)? else { return Ok(()) };
        let animal = s.animal((x as f32, y as f32, z as f32), if i == 0 { bull } else { cow }, Some(breed))?;
        if !animal.is_nil() && one_in(2) {
            // It is already on its way somewhere.
            s.call(&animal, "setStateEventDelayTimer", &[Value::from(0.0)])?;
        }
    }
    Ok(())
}

/// Four squares free around the middle (`getRandomFreeUnoccupiedSquare`).
fn room_for_one(s: &mut Stage<'_>, site: &Site) -> LuaResult<Option<At>> {
    let (x, y, z) = site.middle();
    let (dx, dy) = (site.room.0 / 2, site.room.1 / 2);
    if !there((x, y, z)) {
        return Ok(None);
    }
    'other: for _ in 0..1000 {
        let at = (between(x - dx, x + dx), between(y - dy, y + dy), z);
        for (i, j) in [(-1, -1), (-1, 0), (0, -1), (0, 0)] {
            let at = (at.0 + i, at.1 + j, z);
            if !there(at) || !s.square(at, "isFree", &[Value::Bool(true)])?.truthy() || s.square_is(at, "isVehicleIntersecting")? {
                continue 'other;
            }
        }
        return Ok(Some(at));
    }
    Ok(None)
}

/// A van with a trailer of animals that another car has hit: some have got
/// out, if the door gave way.
pub(super) fn trailer(s: &mut Stage<'_>, site: &Site) -> LuaResult<()> {
    let right = one_in(2);
    let car = Car { crashed: true, ..Car::of("Base.PickUpVan").with("Rancher") };
    let mut trailer = None;
    if let Some(v) = s.car(site.at(0.0, -1.5), site.ahead(), car)? {
        let v = s.smash(&v, "Front")?;
        trailer = s.tows(&v, Car::of(pick(&["Base.Trailer_Livestock", "Base.Trailer_Horsebox"])))?;
        if percent(80) {
            s.zombies_by(&v, 1, Some("Farmer"), None)?;
        }
    }
    hit(s, site, -5.0, right)?;
    let middle = square_of(site.at(0.0, 8.5));
    if !there(middle) {
        return Ok(());
    }
    // Male, female, and from how many to how many.
    let (male, female, from, to) = pick(&[
        ("bull", "cow", 1, 2),
        ("ram", "ewe", 2, 4),
        ("boar", "sow", 2, 4),
        ("cockerel", "hen", 3, 10),
        ("gobblers", "turkeyhen", 3, 6),
        ("rabdoe", "rabbuck", 3, 10),
    ]);
    let mut left = between(from, to);
    let mut all = Vec::new();
    let mut females = Vec::new();
    let Some(at) = room_near(s, middle)? else { return Ok(()) };
    let first = s.animal(spot(at), male, None)?;
    if first.is_nil() {
        return Ok(());
    }
    travelled(s, &first, &Value::Nil)?;
    let breed = breed_of(s, &first)?;
    all.push(first.clone());
    left -= 1;
    let mut i = 0;
    while i < left {
        i += 1;
        let Some(at) = room_near(s, middle)? else { continue };
        let animal = s.animal(spot(at), female, Some(&breed))?;
        if animal.is_nil() {
            continue;
        }
        travelled(s, &animal, &first)?;
        all.push(animal.clone());
        females.push(animal.clone());
        if grown(s, &animal)? && one_in(6) {
            let baby = s.call(&animal, "addBaby", &[])?;
            if !baby.is_nil() {
                s.call(&baby, "randomizeAge", &[])?;
                travelled(s, &baby, &Value::Nil)?;
                all.push(baby);
                left -= 1;
            }
        }
    }
    let Some(trailer) = trailer else { return Ok(()) };
    let value = pz_vehicles::lua::vehicle_value(&trailer);
    let open = one_in(3);
    if open {
        if let Some(door) = trailer.part_by_id("TrunkDoorOpened") {
            let door = s.call(&pz_vehicles::lua::part_value(&door), "getDoor", &[])?;
            if !door.is_nil() {
                s.call(&door, "setOpen", &[Value::Bool(true)])?;
            }
        }
    }
    for animal in &all {
        let out = open && (roll(100) <= 30 || !s.call(&value, "canAddAnimalInTrailer", std::slice::from_ref(animal))?.truthy());
        if !out {
            s.call(&value, "addAnimalInTrailer", std::slice::from_ref(animal))?;
        } else if one_in(10) {
            s.call(animal, "setHealth", &[Value::from(0.0)])?;
        }
    }
    if let Some(manger) = trailer.part_by_id("TrailerAnimalFood").and_then(|p| crate::bind_item_container::part_container(&p)) {
        let (food, from, to) = pick(&[("Base.AnimalFeedBag", 2, 5), ("Base.HayTuft", 15, 50), ("Base.GrassTuft", 15, 50)]);
        for _ in 0..between(from, to) {
            if let Some(food) = s.make(food)? {
                s.into(&manger, &food)?;
            }
        }
    }
    eggs(s, &trailer, &females)
}

fn eggs(s: &mut Stage<'_>, trailer: &pz_vehicles::vehicle::VehicleRef, hens: &[Value]) -> LuaResult<()> {
    let Some(nest) = trailer.part_by_id("TrailerAnimalEggs").and_then(|p| crate::bind_item_container::part_container(&p)) else { return Ok(()) };
    if hens.is_empty() {
        return Ok(());
    }
    for _ in 0..between(3, 10) {
        let egg = s.call(&hens[roll(hens.len() as i32) as usize], "createEgg", &[])?;
        if egg.is_nil() {
            return Ok(());
        }
        s.call(&egg, "setFertilizedTime", &[Value::from(between(2, 20))])?;
        if let Some(egg) = crate::bind_items::item_arg_value(&egg) {
            s.into(&nest, &egg)?;
        }
    }
    Ok(())
}

fn spot((x, y, z): At) -> Spot {
    (x as f32, y as f32, z as f32)
}

fn room_near(s: &mut Stage<'_>, (x, y, z): At) -> LuaResult<Option<At>> {
    let mut last = None;
    for _ in 0..20 {
        let at = (between(x - 5, x + 5), between(y - 5, y + 5), z);
        last = there(at).then_some(at);
        if last.is_some() && s.square(at, "isFree", &[Value::Bool(false)])?.truthy() {
            break;
        }
    }
    Ok(last)
}

fn breed_of(s: &mut Stage<'_>, animal: &Value) -> LuaResult<String> {
    let breed = s.call(animal, "getBreed", &[])?;
    Ok(s.call(&breed, "getName", &[])?.as_str().unwrap_or_default().to_string())
}

/// Old enough to have had young.
fn grown(s: &mut Stage<'_>, animal: &Value) -> LuaResult<bool> {
    let data = s.call(animal, "getData", &[])?;
    let days = s.call(&data, "getDaysSurvived", &[])?.as_num().unwrap_or_default();
    let least = s.call(animal, "getMinAgeForBaby", &[])?.as_num().unwrap_or(f64::MAX);
    Ok(days >= least)
}

/// As they are after the crash; a female may be expecting.
fn travelled(s: &mut Stage<'_>, animal: &Value, male: &Value) -> LuaResult<()> {
    s.call(animal, "setWild", &[Value::Bool(false)])?;
    s.call(animal, "setHealth", &[Value::from(f64::from(float(0.5, 1.0)))])?;
    s.call(animal, "setDebugStress", &[Value::from(f64::from(float(30.0, 70.0)))])?;
    if one_in(5) && !male.is_nil() && s.call(animal, "isFemale", &[])?.truthy() && grown(s, animal)? {
        s.call(animal, "fertilize", &[male.clone(), Value::Bool(true)])?;
        let data = s.call(animal, "getData", &[])?;
        s.call(&data, "setPregnancyTime", &[Value::from(between(20, 60))])?;
        s.call(&data, "setFertilizedTime", &[Value::from(between(20, 60))])?;
    }
    Ok(())
}
