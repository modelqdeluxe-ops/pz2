//! The animals of the farms of the map: the first time all of a "Ranch"
//! zone is loaded it may get some, and it is a zone for animals from then on
//! (`RandomizedRanchBase`).

use super::{call, free, one_in, there, zones, At};
use crate::bind_designation::zone_argument;
use crate::bind_world::{look_at_world, with_world};
use crate::item_tooltip::chr::static_field;
use pz_core::random::{next, next_float, next_range};
use pz_kahlua::{LuaResult, Thread, Value};
use pz_world::zones::ZoneId;

const ZONE_CLASS: &str = "DesignationZoneAnimal";

/// One line of `RanchZoneDefinitions.type`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Herd {
    pub kind: String,
    global_name: String,
    pub chance: i32,
    female: String,
    male: String,
    females: (i32, i32),
    males: (i32, i32),
    breed: Option<String>,
    baby_chance: i32,
    male_chance: i32,
    /// It is really one of these.
    one_of: Vec<String>,
}

/// The table, by the name of each line.
pub(super) fn herds(table: &Value) -> Vec<Herd> {
    let Value::Table(types) = table else { return Vec::new() };
    let mut out: Vec<Herd> = types.try_entries().unwrap_or_default().iter().filter_map(|(_, v)| herd(v)).collect();
    out.sort_by(|a, b| a.kind.cmp(&b.kind));
    out
}

fn herd(line: &Value) -> Option<Herd> {
    let Value::Table(line) = line else { return None };
    let text = |v: &Value| v.as_str().map(|s| s.trim().to_owned());
    let mut h = Herd { male_chance: 100, ..Default::default() };
    for (key, v) in line.try_entries().ok()? {
        let n = v.as_num().unwrap_or_default() as i32;
        match key.as_str()?.to_ascii_lowercase().as_str() {
            "type" => h.kind = text(&v)?,
            "globalname" => h.global_name = text(&v)?,
            "chance" => h.chance = n,
            "femaletype" => h.female = text(&v)?,
            "maletype" => h.male = text(&v)?,
            "minfemalenb" => h.females.0 = n,
            "maxfemalenb" => h.females.1 = n,
            "minmalenb" => h.males.0 = n,
            "maxmalenb" => h.males.1 = n,
            "forcedbreed" => h.breed = text(&v),
            "chanceforbaby" => h.baby_chance = n,
            "malechance" => h.male_chance = n,
            "possibledef" => {
                if let Value::Table(names) = &v {
                    h.one_of = names.try_entries().ok()?.iter().filter_map(|(_, v)| text(v)).collect();
                }
            }
            _ => {}
        }
    }
    Some(h)
}

/// One of them, by weight.
fn weighed<'a>(herds: &[&'a Herd], roll: &mut dyn FnMut(i32) -> i32) -> Option<&'a Herd> {
    let mut at = roll(herds.iter().map(|h| h.chance).sum());
    herds.iter().copied().find(|h| {
        let this = h.chance >= at;
        at -= h.chance;
        this
    })
}

/// What a zone called `name` gets: any, if it has no name.
pub(super) fn choose<'a>(herds: &'a [Herd], name: &str, roll: &mut dyn FnMut(i32) -> i32) -> Option<&'a Herd> {
    let named = |name: &str| herds.iter().filter(|h| name.is_empty() || h.kind == name).collect::<Vec<_>>();
    let chosen = weighed(&named(name), roll)?;
    if chosen.one_of.is_empty() {
        return Some(chosen);
    }
    let all: Vec<&Herd> = chosen.one_of.iter().filter(|n| !n.is_empty()).flat_map(|n| named(n)).collect();
    weighed(&all, roll)
}

/// Out of a hundred, by `AnimalRanchChance`.
pub(super) fn odds(option: i32) -> i32 {
    match option {
        1 => 0,
        2 => 7,
        4 => 20,
        5 => 55,
        6 => 85,
        7 => 120,
        _ => 6,
    }
}

/// The ranches that touch the chunk and nobody had been to, once all of each
/// is on the map (`checkRanchStory`).
pub(super) fn fill(t: &mut Thread, chunk: (i32, i32)) -> LuaResult<()> {
    for id in zones(chunk) {
        let Some((name, at, w, h)) = look_at_world(|world| {
            let z = world.meta_grid.as_ref()?.zone(id);
            (z.zone_type == "Ranch" && z.hour_last_seen == 0).then(|| (z.name.clone(), (z.x, z.y, z.z), z.w, z.h))
        }) else {
            continue;
        };
        if there(at) && there((at.0 + w - 1, at.1 + h - 1, at.2)) {
            settle(t, id, &name, at, w, h)?;
        }
    }
    Ok(())
}

fn settle(t: &mut Thread, id: ZoneId, name: &str, (x, y, z): At, w: i32, h: i32) -> LuaResult<()> {
    let seen = |by: i32| {
        with_world(|world| {
            if let Some(meta) = world.meta_grid.as_mut() {
                meta.zone_mut(id).hour_last_seen += by;
            }
        });
    };
    seen(1);
    let class = t.table_get(&Value::Table(t.globals().clone()), &Value::str(ZONE_CLASS))?;
    let new = t.table_get(&class, &Value::str("new"))?;
    let corner = [x, y, z, x + w, y + h].map(Value::from);
    let mut args = vec![Value::str("Ranch")];
    args.extend(corner);
    args.push(Value::Bool(true));
    let yard = t.call1(&new, &args)?;
    // A ranch drawn as several zones is one, and filled once.
    let all = t.table_get(&class, &Value::str("getAllDZones"))?;
    let all = t.call1(&all, &[Value::Nil, yard.clone(), Value::Nil])?;
    let mine = zone_argument(&yard)?;
    let all = match &all {
        Value::Object(o) => o.as_any().downcast_ref::<crate::bind_java_util::JavaList>().map(|l| l.snapshot()),
        _ => None,
    };
    for other in all.unwrap_or_default() {
        let other = zone_argument(&other)?;
        let (hours, name) = {
            let o = other.borrow();
            (o.hour_last_seen, o.name.clone())
        };
        if hours > 0 && !std::rc::Rc::ptr_eq(&other, &mine) {
            let mut mine = mine.borrow_mut();
            mine.name = name;
            mine.hour_last_seen = hours;
        }
    }
    if mine.borrow().hour_last_seen == 0 {
        let chance = odds(crate::bind_sandbox::current_int("AnimalRanchChance").unwrap_or(3));
        if next(100) < chance {
            stock(t, name, (x, y, z), w, h, &yard)?;
        }
    }
    mine.borrow_mut().hour_last_seen += 1;
    Ok(())
}

/// One in `190 - days`, once two months have gone by: nobody fed them.
fn starved(until: i32) -> bool {
    let days = crate::bind_climate::world_age_days_since_begin();
    days > 60.0 && one_in((until - days as i32).max(0))
}

/// `new IsoAnimal(...)`, `addToWorld()` and `randomizeAge()`.
pub(crate) fn animal(t: &mut Thread, (x, y, z): At, kind: &str, breed: Option<&str>) -> LuaResult<Value> {
    let add = t.table_get(&Value::Table(t.globals().clone()), &Value::str("addAnimal"))?;
    let breed = breed.map_or(Value::Nil, Value::str);
    let args = [Value::Nil, Value::from(x), Value::from(y), Value::from(z), Value::str(kind), breed];
    let animal = t.call1(&add, &args)?;
    if !animal.is_nil() {
        call(t, &animal, "addToWorld", &[])?;
        call(t, &animal, "randomizeAge", &[])?;
    }
    Ok(animal)
}

/// `randomizeRanch(zone, designationZone)`.
fn stock(t: &mut Thread, name: &str, (x, y, z): At, w: i32, h: i32, yard: &Value) -> LuaResult<()> {
    let types = static_field(t, "RanchZoneDefinitions", "type");
    let herds = herds(&types);
    let Some(herd) = choose(&herds, name, &mut next) else { return Ok(()) };
    let breed = herd.breed.as_deref().filter(|b| !b.is_empty());
    let anywhere = || (next_range(x, x + w), next_range(y, y + h), z);
    let females = next_range(herd.females.0, herd.females.1 + 1);
    let males = next_range(herd.males.0, herd.males.1 + 1);
    let males = if next(100) > herd.male_chance { 0 } else { males };
    for _ in 0..females {
        let mut at = None;
        for _ in 0..100 {
            let here = anywhere();
            if free(t, here, true)? {
                at = Some(here);
                break;
            }
        }
        let Some(at) = at else { return Ok(()) };
        let cow = animal(t, at, &herd.female, breed)?;
        if cow.is_nil() {
            break;
        }
        call(t, &cow, "setWild", &[Value::Bool(false)])?;
        let data = call(t, &cow, "getData", &[])?;
        let mut calf = Value::Nil;
        if call(t, &data, "canHaveBaby", &[])?.truthy() && next(100) <= herd.baby_chance {
            calf = call(t, &cow, "addBaby", &[])?;
            if call(t, &cow, "canBeMilked", &[])?.truthy() {
                let most = call(t, &data, "getMaxMilk", &[])?.as_num().unwrap_or_default();
                call(t, &data, "setMilkQuantity", &[Value::from(f64::from(next_float(5.0, most as f32)))])?;
            }
            if !calf.is_nil() {
                call(t, &calf, "setWild", &[Value::Bool(false)])?;
                call(t, &calf, "randomizeAge", &[])?;
            }
        }
        if starved(190) {
            for dead in [&cow, &calf] {
                if !dead.is_nil() {
                    call(t, dead, "setHealth", &[Value::from(0.0)])?;
                }
            }
        }
    }
    for _ in 0..males {
        let bull = animal(t, anywhere(), &herd.male, breed)?;
        if !bull.is_nil() && starved(250) {
            call(t, &bull, "setHealth", &[Value::from(0.0)])?;
        }
    }
    let text = t.table_get(&Value::Table(t.globals().clone()), &Value::str("getText"))?;
    let kind = t.call1(&text, &[Value::from(format!("IGUI_AnimalType_Global_{}", herd.global_name))])?;
    let name = t.call1(&text, &[Value::str("UI_Ranch"), kind, Value::from(next(10000))])?;
    call(t, yard, "setName", &[name])?;
    Ok(())
}
