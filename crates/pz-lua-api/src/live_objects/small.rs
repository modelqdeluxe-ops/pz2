//! The battery charger, and what lamps and light switches do: whether there
//! is power for them, the bulb that burns out, the battery that runs down.

use super::*;
use crate::bind_world_object::object_from_value;
use crate::expose::{bool_arg, expose_class};
use pz_world::objects::{IsoCarBatteryCharger, IsoLightSwitch};
use pz_world::save::items::ItemBlob;

const CHARGER: &str = "zombie.iso.objects.IsoCarBatteryCharger";
const LIGHT: &str = "zombie.iso.objects.IsoLightSwitch";
const CHARGING: &str = "CarBatteryChargerRunning";

fn receiver(c: &pz_kahlua::NativeCall<'_>) -> LuaResult<(Value, IsoObjectRef)> {
    let this = c.arg(0);
    let object = object_from_value(&this)
        .ok_or_else(|| pz_kahlua::LuaError::runtime("expected IsoObject receiver"))?
        .object.clone();
    Ok((this, object))
}

// ---- the battery charger ----

fn charger<R>(object: &IsoObjectRef, f: impl FnOnce(&mut IsoCarBatteryCharger) -> R) -> LuaResult<R> {
    let mut body = object.try_borrow_mut().map_err(|_| borrowed("IsoCarBatteryCharger"))?;
    match &mut body.kind {
        ObjectKind::CarBatteryCharger(c) => Ok(f(c)),
        _ => Err(pz_kahlua::LuaError::runtime("expected IsoCarBatteryCharger")),
    }
}

/// Uses and uses when full of what is on it.
fn battery(c: &IsoCarBatteryCharger) -> Option<(f32, i32)> {
    match &c.battery {
        Some(ItemBlob::Item(i)) if i.drainable_heat.is_some() => {
            Some((i.get_current_uses_float(), i.get_max_uses()))
        }
        _ => None,
    }
}

pub(super) fn charge(t: &mut Thread, _this: &Value, object: &IsoObjectRef) -> LuaResult<()> {
    let held = charger(object, |c| battery(c))?;
    let on = charger(object, |c| c.activated)?;
    let square = square_of(object);
    let power = on && held.is_some()
        && (truthy(t, &square, "haveElectricity")?
            || truthy(t, &square, "hasGridPower")? && indoors(t, &square)?);
    let Some((uses, full)) = held.filter(|_| power) else {
        charger(object, |c| {
            c.activated = false;
            c.last_update = -1.0;
        })?;
        sound_off(object, CHARGING);
        LIVE.with(|all| all.borrow_mut().remove(&key(object)));
        if let (true, Some(at)) = (on, place(object)) {
            generator::changed_near(at);
        }
        return Ok(());
    };
    sound_on(object, CHARGING);
    if uses >= 1.0 {
        return Ok(());
    }
    let now = hours();
    charger(object, |c| {
        let since = check_hours(c.last_update, now);
        let whole = (full as f32 * (uses + c.charge_rate * (now - since)).min(1.0)) as i32;
        // It goes up one use at a time: the time of a part of one is kept.
        if whole > (full as f32 * uses).round() as i32 {
            if let Some(ItemBlob::Item(i)) = &mut c.battery {
                i.set_current_uses_with(whole, None);
            }
            c.last_update = now;
        } else {
            c.last_update = since;
        }
    })
}

// ---- lamps ----

fn light<R>(object: &IsoObjectRef, f: impl FnOnce(&mut IsoLightSwitch) -> R) -> LuaResult<R> {
    let mut body = object.try_borrow_mut().map_err(|_| borrowed("IsoLightSwitch"))?;
    match &mut body.kind {
        ObjectKind::LightSwitch(l) => Ok(f(l)),
        _ => Err(pz_kahlua::LuaError::runtime("expected IsoLightSwitch")),
    }
}

/// In a building or under its roof.
fn in_building(t: &mut Thread, square: &Value) -> LuaResult<bool> {
    Ok(indoors(t, square)? || !call_or(t, square, "getRoofHideBuilding", &[], Value::Nil)?.is_nil())
}

/// `hasElectricityAround()`: on its square, on those around it or on the
/// ones below.
pub(crate) fn has_electricity_around(t: &mut Thread, object: &IsoObjectRef) -> LuaResult<bool> {
    let Some((x, y, z)) = place(object) else { return Ok(false) };
    let street = light(object, |l| l.street_light)?;
    let square = square_of(object);
    let grid = truthy(t, &square, "hasGridPower")?;
    if grid && (street || in_building(t, &square)?) || !grid && truthy(t, &square, "haveElectricity")? {
        return Ok(true);
    }
    for dz in [0, -1] {
        for dx in -1..=1 {
            for dy in -1..=1 {
                if (dx, dy, dz) == (0, 0, 0) {
                    continue;
                }
                let near = crate::bind_world::square_value(x + dx, y + dy, z + dz);
                if near.is_nil() {
                    continue;
                }
                if grid && in_building(t, &near)? || truthy(t, &near, "haveElectricity")? {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// `canSwitchLight()`.
fn can_switch(t: &mut Thread, object: &IsoObjectRef) -> LuaResult<bool> {
    let (bulb, mains, battery) = light(object, |l| {
        (l.bulb_item.is_some(), !l.use_battery, l.can_be_modified && l.use_battery && l.has_battery && l.power > 0.0)
    })?;
    Ok(bulb && (battery || mains && has_electricity_around(t, object)?))
}

/// `switchLight(on)`: the whole room, or the lamp.
fn switch(t: &mut Thread, this: &Value, object: &IsoObjectRef, on: bool) -> LuaResult<()> {
    let room = light(object, |l| {
        l.activated = on;
        for s in &mut l.lights {
            s.active = on;
        }
        l.light_room
    })?;
    if room {
        if let Some((x, y, z)) = place(object) {
            crate::bind_world::set_room_light((x, y, z), on);
        }
        let square = square_of(object);
        let room = call_or(t, &square, "getRoom", &[], Value::Nil)?;
        let switches = call_or(t, &room, "getLightSwitches", &[], Value::Nil)?;
        for other in crate::bind_process_items::argument_values(&switches) {
            if let Some(o) = object_from_value(&other) {
                light(&o.object, |l| l.activated = on)?;
            }
        }
    }
    for other in crate::world_menu_logic::sprite_grid::objects(this, false)? {
        let Some(o) = object_from_value(&other).map(|o| o.object.clone()) else { continue };
        if !Rc::ptr_eq(&o, object) && light(&o, |l| l.activated).is_ok_and(|was| was != on) {
            set_active(t, &other, &o, on, false)?;
        }
    }
    redraw(t, this)?;
    if let Some(at) = place(object) {
        generator::changed_near(at);
    }
    Ok(())
}

/// `setActive(on, false, ignore)`.
fn set_active(t: &mut Thread, this: &Value, object: &IsoObjectRef, on: bool, ignore: bool) -> LuaResult<bool> {
    let (was, bulb, own) = light(object, |l| (l.activated, l.bulb_item.is_some(), l.can_be_modified))?;
    let on = on && bulb;
    if on == was {
        return Ok(was);
    }
    let square = square_of(object);
    if !own && !indoors(t, &square)? {
        return Ok(was);
    }
    if ignore || can_switch(t, object)? {
        switch(t, this, object, on)?;
        return Ok(on);
    }
    Ok(was)
}

/// Whether [`lamp`] has nothing to do yet with one that is on.
pub(super) fn lamp_waits(object: &IsoObjectRef) -> LuaResult<bool> {
    let now = minutes_stamp();
    light(object, |l| l.activated && l.last_minute_stamp != -1 && now <= l.last_minute_stamp)
}

/// A minute of a lamp that is on.
pub(super) fn lamp(t: &mut Thread, this: &Value, object: &IsoObjectRef) -> LuaResult<()> {
    let now = minutes_stamp();
    let on = light(object, |l| {
        if !l.activated {
            l.last_minute_stamp = -1;
        } else if l.last_minute_stamp == -1 {
            l.last_minute_stamp = now;
        }
        l.activated
    })?;
    if !on {
        LIVE.with(|all| all.borrow_mut().remove(&key(object)));
        return Ok(());
    }
    let since = light(object, |l| l.last_minute_stamp)?;
    if now <= since {
        return Ok(());
    }
    let passed = now - since;
    if light(object, |l| l.bulb_burn_minutes)? == -1 {
        let square = square_of(object);
        let days = crate::bind_sandbox::current_int("ElecShutModifier").unwrap_or(0);
        let lit = if truthy(t, &square, "isNoPower")? { 0 } else { i64::from(days) * 24 * 60 };
        light(object, |l| l.bulb_burn_minutes = since.min(lit) as i32)?;
    }
    let battery = light(object, |l| l.use_battery && l.has_battery && l.power > 0.0)?;
    let mains = !light(object, |l| l.use_battery)?;
    let power = battery || mains && has_electricity_around(t, object)?;
    let life = crate::bind_sandbox::current_double("LightBulbLifespan").unwrap_or(1.0);
    let wears = power && life > 0.0;
    let burnt = light(object, |l| {
        l.last_minute_stamp = now;
        if wears && l.bulb_item.is_some() {
            l.bulb_burn_minutes = l.bulb_burn_minutes.saturating_add(passed as i32);
        }
        l.bulb_burn_minutes
    })?;
    let look = !crate::shared_world::is_guest() && live(object, |l| {
        l.next_break -= passed;
        if l.next_break <= 0 {
            l.next_break = 60;
            true
        } else {
            false
        }
    });
    let bulb = light(object, |l| l.bulb_item.is_some())?;
    if look && bulb && wears && pz_core::random::next(((1000.0 * life) as i32).max(1)) < burnt / 10_000 {
        set_active(t, this, object, false, true)?;
        light(object, |l| {
            l.bulb_burn_minutes = 0;
            l.bulb_item = None;
        })?;
        if let Some(at) = place(object) {
            sound_there(at, "LightbulbBurnedOut");
        }
    }
    let flat = light(object, |l| {
        if l.activated && battery && l.bulb_item.is_some() {
            l.power = (l.power - l.delta * passed as f32).max(0.0);
        }
        l.activated && (l.use_battery && (l.power <= 0.0 || !l.has_battery) || l.bulb_item.is_none())
    })?;
    if flat {
        set_active(t, this, object, false, true)?;
    }
    Ok(())
}

pub(super) fn register(t: &mut Thread) {
    let b = expose_class(t, CHARGER, None);
    b.method("setActivated", |c| {
        let (_, object) = receiver(c)?;
        let on = bool_arg(c, 1);
        charger(&object, |c| {
            c.activated = on;
            if !on {
                c.last_update = -1.0;
            }
        })?;
        if let Some(at) = place(&object) {
            generator::changed_near(at);
        }
        Ok(0)
    });
    b.method("getBattery", |c| {
        let (this, object) = receiver(c)?;
        if charger(&object, |c| c.activated)? {
            live(&object, |_| ());
            charge(c.thread, &this, &object)?;
        }
        let v = charger(&object, |c| match &c.battery {
            Some(ItemBlob::Item(i)) => {
                crate::bind_items::item_value(&Rc::new(RefCell::new(pz_inventory::InventoryItem::clone(i))))
            }
            _ => Value::Nil,
        })?;
        Ok(c.push(v))
    });
    b.method("getGeneratorPowerConsumption", |c| {
        let on = charger(&receiver(c)?.1, |c| c.activated)?;
        Ok(c.push(if on { 0.05 } else { 0.0 }))
    });

    let b = expose_class(t, LIGHT, None);
    b.method("canSwitchLight", |c| {
        let (_, object) = receiver(c)?;
        let v = can_switch(c.thread, &object)?;
        Ok(c.push(v))
    });
    b.method("hasElectricityAround", |c| {
        let (_, object) = receiver(c)?;
        let v = has_electricity_around(c.thread, &object)?;
        Ok(c.push(v))
    });
    b.method("setActive", |c| {
        let (this, object) = receiver(c)?;
        let (on, only, ignore) = (bool_arg(c, 1), bool_arg(c, 2), bool_arg(c, 3));
        if only {
            let on = on && light(&object, |l| l.bulb_item.is_some())?;
            if ignore || can_switch(c.thread, &object)? {
                light(&object, |l| l.activated = on)?;
            }
        } else {
            set_active(c.thread, &this, &object, on, ignore)?;
        }
        let v = light(&object, |l| l.activated)?;
        Ok(c.push(v))
    });
    b.method("toggle", |c| {
        let (this, object) = receiver(c)?;
        let on = !light(&object, |l| l.activated)?;
        let v = set_active(c.thread, &this, &object, on, false)?;
        Ok(c.push(v))
    });
    b.method("switchLight", |c| {
        let (this, object) = receiver(c)?;
        let on = bool_arg(c, 1);
        switch(c.thread, &this, &object, on)?;
        Ok(0)
    });
    b.method("couldBePoweredByGenerator", |c| {
        let v = light(&receiver(c)?.1, |l| !l.street_light)?;
        Ok(c.push(v))
    });
    b.method("getGeneratorPowerConsumption", |c| {
        let on = light(&receiver(c)?.1, |l| l.activated && !l.street_light)?;
        Ok(c.push(if on { 0.002 } else { 0.0 }))
    });
    b.method("shouldShowOnOverlay", |c| {
        let v = light(&receiver(c)?.1, |l| l.activated)?;
        Ok(c.push(v))
    });
}
