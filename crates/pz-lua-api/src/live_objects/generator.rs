//! `IsoGenerator`: what it powers, what it burns, its wear and its noise.

use super::*;
use crate::expose::{bool_arg, expose_class};
use crate::item_tooltip::chr::static_field;
use pz_world::objects::IsoGenerator;
use pz_world::world_state::generator_power_range;

const CLASS: &str = "zombie.iso.objects.IsoGenerator";
/// What it burns by itself, in litres an hour.
const IDLE: f32 = 0.02;
/// Frames between two looks at which parts of the map are loaded.
const LOOK: u64 = 30;
/// Frames after which it is worked out anew in any case.
const ANEW: u64 = 1200;

#[derive(Default)]
pub(super) struct State {
    /// Something around it has changed.
    stale: bool,
    worked_out: u64,
    /// The loaded parts of the map around it when it was worked out.
    parts: u64,
    /// Name, how many, and litres an hour of them all.
    powered: Vec<(String, i32, f32)>,
    /// Where it stands while it gives power.
    pub(super) reaches: Option<(i32, i32, i32)>,
}

fn look<R>(object: &IsoObjectRef, f: impl FnOnce(&mut IsoGenerator) -> R) -> LuaResult<R> {
    let mut body = object.try_borrow_mut().map_err(|_| borrowed("IsoGenerator"))?;
    match &mut body.kind {
        ObjectKind::Generator(g) => Ok(f(g)),
        _ => Err(pz_kahlua::LuaError::runtime("expected IsoGenerator")),
    }
}

/// `SandboxOptions.generatorFuelConsumption`.
fn thirst() -> f32 {
    crate::bind_sandbox::current_double("GeneratorFuelConsumption").unwrap_or(1.0) as f32
}

fn prefix(t: &mut Thread, this: &Value) -> LuaResult<String> {
    let props = call_or(t, this, "getProperties", &[], Value::Nil)?;
    let name = call_or(t, &props, "get", &[Value::str("GeneratorSound")], Value::Nil)?;
    Ok(match name {
        Value::Str(s) => s.to_string(),
        _ => "Generator".into(),
    })
}

/// Radius and volume of its noise, and one in how many hours it wears.
fn script(t: &mut Thread, this: &Value) -> LuaResult<(i32, i32, i32)> {
    let kind = call_or(t, this, "getGeneratorItemType", &[], Value::str("Base.Generator"))?;
    let get = t.globals().get_str("getScriptManager");
    if get.is_nil() {
        return Ok((20, 20, 30));
    }
    let manager = t.call1(&get, &[])?;
    let item = call_or(t, &manager, "getItem", &[kind], Value::Nil)?;
    if item.is_nil() {
        return Ok((20, 20, 30));
    }
    let radius = number(t, &item, "getSoundRadius")? as i32;
    let volume = number(t, &item, "getSoundVolume")? as i32;
    let wear = number(t, &item, "getConditionLowerChance")? as i32;
    Ok((
        if radius > 0 { radius } else { 20 },
        if volume > 0 { volume } else { 20 },
        wear.max(1),
    ))
}

pub(super) fn update(t: &mut Thread, this: &Value, object: &IsoObjectRef) -> LuaResult<()> {
    let Some(at) = place(object) else { return Ok(()) };
    let on = look(object, |g| g.activated)?;
    let frame = FRAME.with(Cell::get);
    if on {
        let name = prefix(t, this)?;
        sound_on(object, &format!("{name}Loop"));
        let (radius, volume, wear) = script(t, this)?;
        let square = square_of(object);
        let inside = indoors(t, &square)?;
        noise(t, this, at, if inside { radius / 2 } else { radius }, volume, false, true)?;
        let hour = hours() as i32;
        let last = look(object, |g| g.last_hour)?;
        if hour != last {
            if inside {
                toxic::set(at, true);
            }
            an_hour_later(t, this, object, at, hour - last, wear)?;
            look(object, |g| g.last_hour = hour)?;
        }
    }
    let (stale, parts, worked_out) = live(object, |l| (l.generator.stale, l.generator.parts, l.generator.worked_out));
    let due = worked_out == 0 || stale || frame >= worked_out + ANEW
        || (on && frame % LOOK == 0 && parts != loaded_parts(at));
    if due && (on || stale) {
        surround(t, object)?;
    }
    Ok(())
}

fn an_hour_later(t: &mut Thread, this: &Value, object: &IsoObjectRef, at: (i32, i32, i32), elapsed: i32, wear: i32) -> LuaResult<()> {
    use pz_core::random::next;
    let per_hour = look(object, |g| g.total_power_using)? * thirst();
    let (empty, worn) = look(object, |g| {
        let (mut burnt, mut lost) = (0.0f32, 0);
        for _ in 0..elapsed.max(0) {
            burnt += per_hour;
            if !crate::shared_world::is_guest() && next(wear) == 0 {
                lost += next(2) + 1;
            }
            if g.fuel - burnt <= 0.0 || g.condition - lost <= 0 {
                break;
            }
        }
        g.fuel = (g.fuel - burnt).max(0.0);
        g.condition = (g.condition - lost).max(0);
        (g.fuel <= 0.0, g.condition <= 0)
    })?;
    if empty || worn {
        activate(t, this, object, false)?;
    }
    if crate::shared_world::is_guest() {
        return Ok(());
    }
    let condition = look(object, |g| g.condition)?;
    let one_in = match condition {
        i32::MIN..=20 => 5,
        21..=30 => 10,
        31..=40 => 15,
        _ => 0,
    };
    if one_in > 0 && next(one_in) == 0 {
        let name = prefix(t, this)?;
        sound(object, &format!("{name}Backfire"));
        noise(t, this, at, 40, 60, false, false)?;
    }
    if condition <= 20 {
        let square = square_of(object);
        if next(10) == 0 {
            crate::bind_fire::light(t, at, 1000)?;
            look(object, |g| g.condition = 0)?;
            activate(t, this, object, false)?;
        } else if next(20) == 0 {
            crate::bind_fire::explode(t, at, 100_000)?;
            let _ = square;
            look(object, |g| g.condition = 0)?;
            activate(t, this, object, false)?;
        }
    }
    Ok(())
}

/// `setActivated(on)`.
fn activate(t: &mut Thread, this: &Value, object: &IsoObjectRef, on: bool) -> LuaResult<()> {
    if look(object, |g| g.activated)? == on {
        return Ok(());
    }
    if let Some(at) = place(object) {
        let square = square_of(object);
        if indoors(t, &square)? {
            toxic::set(at, on);
        }
        let name = prefix(t, this)?;
        if !on {
            silence(object);
        }
        sound(object, &format!("{name}{}", if on { "Starting" } else { "Stopping" }));
        age_the_food(t, at)?;
    }
    let hour = hours() as i32;
    look(object, |g| {
        if on {
            g.last_hour = hour;
        }
        g.activated = on;
    })?;
    surround(t, object)?;
    crate::bind_character_sim::fire_event(t, "OnElectricityChanged", &[]);
    Ok(())
}

/// The food in the fridges around it ages up to now, in the cold or the
/// warmth it had until now.
fn age_the_food(t: &mut Thread, at: (i32, i32, i32)) -> LuaResult<()> {
    let mut fridges = Vec::new();
    around(at, |object, _| {
        if let Ok(o) = object.try_borrow() {
            if has_cold(&o).iter().any(|c| *c) {
                fridges.push(object.clone());
            }
        }
    });
    for fridge in fridges {
        let value = object_value(&fridge)?;
        for kind in ["fridge", "freezer"] {
            let Some(c) = container(t, &value, kind)? else { continue };
            let items: Vec<_> = c.borrow().items.clone();
            for item in items {
                let item = crate::bind_items::item_value(&item);
                call_or(t, &item, "updateAge", &[], Value::Nil)?;
            }
        }
    }
    Ok(())
}

/// Calls `f` with every object of the squares it reaches.
fn around(at: (i32, i32, i32), mut f: impl FnMut(&IsoObjectRef, (i32, i32, i32))) {
    let range = generator_power_range();
    let r = range.radius;
    crate::bind_world::look_at_world(|w| {
        let Some(cell) = w.cell.as_ref() else { return };
        for wy in (at.1 - r).div_euclid(8)..=(at.1 + r).div_euclid(8) {
            for wx in (at.0 - r).div_euclid(8)..=(at.0 + r).div_euclid(8) {
                let Some(chunk) = cell.chunks.get(&(wx, wy)) else { continue };
                for square in chunk.squares() {
                    let Ok(square) = square.try_borrow() else { continue };
                    if !range.reaches(at, square.x, square.y, square.z) {
                        continue;
                    }
                    for slot in &square.objects {
                        f(&slot.ref_handle(), (square.x, square.y, square.z));
                    }
                }
            }
        }
    });
}

/// Whether the object has a fridge and whether it has a freezer.
fn has_cold(o: &pz_world::IsoObject) -> [bool; 2] {
    let mut found = [false; 2];
    let mut see = |kind: &str| match kind {
        "fridge" => found[0] = true,
        "freezer" => found[1] = true,
        _ => {}
    };
    if let Some(runtime) = &o.runtime_containers {
        for c in runtime.iter() {
            if let Ok(c) = c.try_borrow() {
                see(&c.kind);
            }
        }
    } else {
        for c in o.container.iter().chain(o.secondary_containers.iter()) {
            see(c.kind.as_deref().unwrap_or(""));
        }
    }
    found
}

enum Named {
    Pump,
    Lights,
    Furniture,
    Other,
}

/// Litres an hour of an object while it is on, and how it is called.
fn needs(o: &pz_world::IsoObject, pump: bool) -> Option<(f32, Named)> {
    let on = |on: bool, much: f32| if on { much } else { 0.0 };
    let need = match &o.kind {
        ObjectKind::LightSwitch(l) => return (l.activated && !l.street_light).then_some((0.002, Named::Lights)),
        ObjectKind::CarBatteryCharger(c) => return c.activated.then_some((0.05, Named::Other)),
        ObjectKind::Stove(s) => on(s.activated, 0.09),
        ObjectKind::ClothingWasher(w) => on(w.activated, 0.09),
        ObjectKind::ClothingDryer(d) => on(d.activated, 0.09),
        ObjectKind::CombinationWasherDryer(b) => on(if b.dryer_mode { b.dryer.activated } else { b.washer.activated }, 0.09),
        ObjectKind::StackedWasherDryer(b) => on(b.washer.activated, 0.9) + on(b.dryer.activated, 0.9),
        ObjectKind::Television(d) => on(d.is_turned_on, 0.03),
        ObjectKind::Radio(d) => on(d.is_turned_on && !d.is_battery_powered, 0.01),
        ObjectKind::WorldInventory(_) => 0.0,
        _ if pump => return Some((0.03, Named::Pump)),
        _ => match has_cold(o) {
            [true, true] => 0.13,
            [false, false] => 0.0,
            _ => 0.08,
        },
    };
    (need > 0.0).then_some((need, Named::Furniture))
}

fn loaded_parts((x, y, _): (i32, i32, i32)) -> u64 {
    let r = generator_power_range().radius;
    crate::bind_world::look_at_world(|w| {
        let Some(cell) = w.cell.as_ref() else { return 0 };
        let mut sum = 1u64;
        for wy in (y - r).div_euclid(8)..=(y + r).div_euclid(8) {
            for wx in (x - r).div_euclid(8)..=(x + r).div_euclid(8) {
                sum = sum.wrapping_mul(3).wrapping_add(u64::from(cell.chunks.contains_key(&(wx, wy))));
            }
        }
        sum
    })
}

/// Notes in the parts of the map it reaches that it powers them, or no longer.
fn mark((x, y, z): (i32, i32, i32), on: bool) {
    let r = generator_power_range().radius;
    crate::bind_world::with_world(|w| {
        let Some(cell) = w.cell.as_mut() else { return };
        for wy in (y - r).div_euclid(8)..=(y + r).div_euclid(8) {
            for wx in (x - r).div_euclid(8)..=(x + r).div_euclid(8) {
                let Some(chunk) = cell.chunks.get_mut(&(wx, wy)) else { continue };
                let me = (x, y, z as i8);
                let list = chunk.saved.generators.get_or_insert_with(Vec::new);
                if !on {
                    list.retain(|g| *g != me);
                } else if !list.contains(&me) {
                    list.push(me);
                }
                if list.is_empty() {
                    chunk.saved.generators = None;
                }
            }
        }
    });
}

/// `setSurroundingElectricity()`.
fn surround(t: &mut Thread, object: &IsoObjectRef) -> LuaResult<()> {
    let Some(at) = place(object) else { return Ok(()) };
    let on = look(object, |g| g.activated)?;
    mark(at, on);
    let frame = FRAME.with(Cell::get);
    let parts = loaded_parts(at);
    let outside = crate::bind_sandbox::current_bool("AllowExteriorGenerator").unwrap_or(true);
    let mut found = Vec::new();
    {
        let sprites = crate::bind_sprites::manager()?;
        let sprites = sprites.try_borrow().map_err(|_| borrowed("IsoSpriteManager"))?;
        around(at, |other, square| {
            let Ok(o) = other.try_borrow() else { return };
            let read = o.sprite.try_read(&sprites).ok().flatten();
            let props = read.as_ref().map(|s| &s.properties);
            let pump = props.is_some_and(|p| p.get(&sprites.alias, "fuelAmount").is_some());
            if let Some((need, named)) = needs(&o, pump) {
                let name = props.and_then(|p| {
                    let name = p.get(&sprites.alias, "CustomName")?;
                    Some(match p.get(&sprites.alias, "GroupName") {
                        Some(group) => format!("{group} {name}"),
                        None => name.to_string(),
                    })
                });
                found.push((other.clone(), square, need, named, name));
            }
        });
        if !outside {
            crate::bind_world::look_at_world(|w| {
                let Some(cell) = w.cell.as_ref() else { return };
                found.retain(|(_, (x, y, z), ..)| {
                    cell.get_grid_square(*x, *y, *z)
                        .is_some_and(|s| s.try_borrow().is_ok_and(|s| !s.is_exterior(&sprites)))
                });
            });
        }
    }
    let by_the_grid = static_field(t, "ItemContainer", "isObjectPowered");
    let mut powered: Vec<(String, i32, f32)> = Vec::new();
    let mut total = IDLE;
    for (other, _, need, named, name) in found {
        let value = object_value(&other)?;
        if !by_the_grid.is_nil() && t.call1(&by_the_grid, &[value.clone(), Value::Bool(false)])?.truthy() {
            continue;
        }
        if truthy(t, &value, "isUnplugged")? {
            continue;
        }
        if matches!(named, Named::Pump) && number(t, &value, "getPipedFuelAmount")? <= 0.0 {
            continue;
        }
        let name = match (named, name) {
            (Named::Lights, _) => text(t, "IGUI_Lights")?,
            (Named::Other, _) => text(t, "IGUI_VehiclePartCatOther")?,
            (_, Some(name)) => {
                let f = static_field(t, "Translator", "getMoveableDisplayName");
                if f.is_nil() { name } else { string(t.call1(&f, &[Value::from(name)])?) }
            }
            (Named::Pump, None) => text(t, "IGUI_GasPump")?,
            (_, None) => text(t, "IGUI_VehiclePartCatOther")?,
        };
        total += need;
        match powered.iter_mut().find(|p| p.0 == name) {
            Some(p) => {
                p.1 += 1;
                p.2 += need;
            }
            None => powered.push((name, 1, need)),
        }
    }
    powered.sort_by_key(|p| p.0.to_lowercase());
    look(object, |g| g.total_power_using = total)?;
    live(object, |l| {
        l.generator = State {
            stale: false,
            worked_out: frame,
            parts,
            powered,
            reaches: on.then_some(at),
        };
    });
    Ok(())
}

fn string(v: Value) -> String {
    match v {
        Value::Str(s) => s.to_string(),
        _ => String::new(),
    }
}

fn text(t: &mut Thread, key: &str) -> LuaResult<String> {
    let f = t.globals().get_str("getText");
    if f.is_nil() {
        return Ok(key.to_string());
    }
    Ok(string(t.call1(&f, &[Value::str(key)])?))
}

/// `updateGenerator(square)`: something near it was switched, put down or
/// taken away.
pub(crate) fn changed_near(at: (i32, i32, i32)) {
    let range = generator_power_range();
    LIVE.with(|all| {
        for l in all.borrow_mut().values_mut() {
            let Some(object) = l.object.upgrade() else { continue };
            let near = place(&object).is_some_and(|g| {
                let (dx, dy) = (i64::from(at.0 - g.0), i64::from(at.1 - g.1));
                dx * dx + dy * dy <= i64::from(range.radius) * i64::from(range.radius)
            });
            if near {
                l.generator.stale = true;
            }
        }
    });
}

/// `IsoChunk.checkForMissingGenerators()`: a generator that was carried off,
/// burnt or turned off powers nothing any more.
pub(super) fn forget_missing(_t: &mut Thread) -> LuaResult<()> {
    let missing = crate::bind_world::look_at_world(|w| {
        let Some(cell) = w.cell.as_ref() else { return Vec::new() };
        let mut told: Vec<(i32, i32, i8)> = cell.chunks.values()
            .filter_map(|c| c.saved.generators.as_ref())
            .flatten().copied().collect();
        told.sort_unstable();
        told.dedup();
        told.retain(|&(x, y, z)| {
            // Not loaded: it may well be running there.
            if !cell.chunks.contains_key(&(x.div_euclid(8), y.div_euclid(8))) {
                return false;
            }
            let Some(square) = cell.get_grid_square(x, y, i32::from(z)) else { return true };
            let Ok(square) = square.try_borrow() else { return false };
            !square.objects.iter().any(|o| {
                o.try_borrow().map_or(true, |o| matches!(&o.kind, ObjectKind::Generator(g) if g.activated))
            })
        });
        told
    });
    for (x, y, z) in missing {
        mark((x, y, i32::from(z)), false);
    }
    Ok(())
}

/// `DecimalFormat("#.####")` of litres an hour.
pub(crate) fn per_hour(litres: f64) -> String {
    let s = format!("{litres:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    format!("{} L/h", if s.is_empty() || s == "-0" { "0" } else { s })
}

fn receiver(c: &pz_kahlua::NativeCall<'_>) -> LuaResult<(Value, IsoObjectRef)> {
    let this = c.arg(0);
    let object = crate::bind_world_object::object_from_value(&this)
        .ok_or_else(|| pz_kahlua::LuaError::runtime("expected IsoGenerator"))?
        .object.clone();
    Ok((this, object))
}

pub(super) fn register(t: &mut Thread) {
    let g = expose_class(t, CLASS, None);
    g.method("setActivated", |c| {
        let (this, object) = receiver(c)?;
        let on = bool_arg(c, 1);
        activate(c.thread, &this, &object, on)?;
        Ok(0)
    });
    g.method("setConnected", |c| {
        let (_, object) = receiver(c)?;
        let on = bool_arg(c, 1);
        look(&object, |g| g.connected = on)?;
        Ok(0)
    });
    g.method("failToStart", |c| {
        let (this, object) = receiver(c)?;
        let name = prefix(c.thread, &this)?;
        sound(&object, &format!("{name}FailedToStart"));
        Ok(0)
    });
    g.method("setSurroundingElectricity", |c| {
        let (_, object) = receiver(c)?;
        surround(c.thread, &object)?;
        Ok(0)
    });
    g.method("getTotalPowerUsing", |c| {
        let (_, object) = receiver(c)?;
        let v = look(&object, |g| g.total_power_using)? * thirst();
        Ok(c.push(f64::from(v)))
    });
    g.method("getTotalPowerUsingString", |c| {
        let (_, object) = receiver(c)?;
        let v = look(&object, |g| g.total_power_using)? * thirst();
        Ok(c.push(per_hour(f64::from(v))))
    });
    g.method("getBasePowerConsumption", |c| Ok(c.push(f64::from(IDLE * thirst()))));
    g.method("getBasePowerConsumptionString", |c| Ok(c.push(per_hour(f64::from(IDLE * thirst())))));
    g.method("getSoundPrefix", |c| {
        let (this, _) = receiver(c)?;
        let v = prefix(c.thread, &this)?;
        Ok(c.push(v))
    });
    g.method("getItemsPowered", |c| {
        let (_, object) = receiver(c)?;
        if live(&object, |l| l.generator.worked_out == 0) {
            surround(c.thread, &object)?;
        }
        let much = thirst();
        let list = live(&object, |l| {
            l.generator.powered.iter()
                .map(|(name, n, need)| Value::from(format!("{name} x{n} ({})", per_hour(f64::from(need * much)))))
                .collect::<Vec<_>>()
        });
        Ok(c.push(crate::bind_java_util::list_value(list)))
    });
    g.method("getNumberOfElectricalItems", |c| {
        let (_, object) = receiver(c)?;
        let n: i32 = live(&object, |l| l.generator.powered.iter().map(|p| p.1).sum());
        Ok(c.push(n))
    });
    g.static_fn("updateGenerator", |c| {
        if let Some(at) = crate::bind_world::square_coords(&c.arg(0)) {
            changed_near(at);
        }
        Ok(0)
    });
}
