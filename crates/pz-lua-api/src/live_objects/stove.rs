//! `IsoStove`: ovens, cookers and microwaves. They take time to heat up and
//! to cool down, go off when their time is up, and burn with metal inside.

use super::*;
use crate::expose::{bool_arg, expose_class, int_arg, num_arg};
use crate::item_tooltip::chr::static_field;
use pz_world::objects::IsoStove;

const CLASS: &str = "zombie.iso.objects.IsoStove";

#[derive(Clone, Copy, Default)]
pub(super) struct State {
    /// `currentTemperature`, in degrees over the room's.
    heat: f32,
    start: f64,
    stop: f64,
    metal: bool,
    /// Its sounds and its times have been set since it is on the map.
    ready: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Microwave,
    Stove,
    Other,
}

fn look<R>(object: &IsoObjectRef, f: impl FnOnce(&mut IsoStove) -> R) -> LuaResult<R> {
    let mut body = object.try_borrow_mut().map_err(|_| borrowed("IsoStove"))?;
    match &mut body.kind {
        ObjectKind::Stove(s) => Ok(f(s)),
        _ => Err(pz_kahlua::LuaError::runtime("expected IsoStove")),
    }
}

fn age() -> f64 {
    crate::bind_climate::shared_game_time().borrow().world_age_hours()
}

fn sort_of(c: Option<&ContainerRef>) -> Sort {
    let Some(c) = c else { return Sort::Other };
    match c.borrow().kind.as_str() {
        "microwave" => Sort::Microwave,
        "stove" | "toaster" | "coffeemaker" => Sort::Stove,
        _ => Sort::Other,
    }
}

pub(super) fn update(t: &mut Thread, this: &Value, object: &IsoObjectRef) -> LuaResult<()> {
    let main = main_container(t, this)?;
    let sort = sort_of(main.as_ref());
    if !live(object, |l| std::mem::replace(&mut l.stove.ready, true)) {
        let on = look(object, |s| s.activated)?;
        activate(t, this, object, main.as_ref(), on)?;
    }
    let mut on = look(object, |s| s.activated)?;
    if on {
        let power = match &main {
            Some(c) => crate::bind_item_container::is_powered(t, c)?,
            None => false,
        };
        let s = live(object, |l| l.stove);
        let done = sort == Sort::Microwave && s.stop > 0.0 && s.stop < age();
        if !power || done {
            toggle(t, this, object)?;
        }
        on = look(object, |s| s.activated)?;
    }
    // One in 400 frames, sixty a second.
    let chance = multiplier() / 0.8 / 400.0;
    if on && live(object, |l| l.stove.metal) && pz_core::random::next_float(0.0, 1.0) < chance {
        look(object, |s| s.seconds_timer = -1)?;
        toggle(t, this, object)?;
        look(object, |s| s.broken = true)?;
        if let Some(at) = place(object) {
            crate::bind_fire::light(t, at, 10_000)?;
        }
        on = false;
    }
    let (timer, max) = look(object, |s| (s.seconds_timer, s.max_temperature))?;
    if on {
        if sort == Sort::Microwave && timer == 0 {
            toggle(t, this, object)?;
        }
        let stop = live(object, |l| l.stove.stop);
        if stop > 0.0 && stop < age() {
            if sort == Sort::Stove && is_corner(this)? {
                if let Some(at) = place(object) {
                    sound_there(at, "StoveTimerExpired");
                }
            }
            live(object, |l| {
                l.stove.stop = 0.0;
                l.stove.start = 0.0;
            });
            look(object, |s| s.seconds_timer = -1)?;
        }
    }
    let on = look(object, |s| s.activated)?;
    let m = multiplier();
    live(object, |l| l.stove.heat = warmed(l.stove.heat, on, max, m, sort == Sort::Microwave));
    let timed = on && look(object, |s| s.seconds_timer)? > 0;
    if timed && is_corner(this)? {
        sound_on(object, "StoveTimer");
    } else {
        sound_off(object, "StoveTimer");
    }
    if !on && live(object, |l| l.stove.heat <= 0.0 && l.voice.as_ref().map_or(true, |v| v.borrow().is_empty())) {
        // Cold and silent: nothing more to do until it is turned on.
        LIVE.with(|all| all.borrow_mut().remove(&key(object)));
    }
    Ok(())
}

/// The heat after a frame of `m` (0.8 in a sixtieth of a second).
pub(super) fn warmed(heat: f32, on: bool, max: f32, m: f32, microwave: bool) -> f32 {
    if microwave {
        return if on { max } else { 0.0 };
    }
    if !on {
        return (heat - 0.1 * m).max(0.0);
    }
    if max > 0.0 && heat < max {
        (heat + ((max - heat) / 700.0).max(0.05) * m).min(max)
    } else if heat > max {
        (heat - (heat - max) / 1000.0 * m).max(0.0)
    } else {
        heat
    }
}

/// A stove of several squares sounds once, from its first one.
fn is_corner(this: &Value) -> LuaResult<bool> {
    crate::world_menu_logic::sprite_grid::is_corner(this)
}

/// `Toggle()`.
fn toggle(t: &mut Thread, this: &Value, object: &IsoObjectRef) -> LuaResult<()> {
    let main = main_container(t, this)?;
    let on = !look(object, |s| s.activated)?;
    activate(t, this, object, main.as_ref(), on)?;
    others(t, this, object, true)?;
    if let Some(c) = &main {
        crate::bind_process_items::add_container_items(c)?;
    }
    if let Some(at) = place(object) {
        generator::changed_near(at);
    }
    Ok(())
}

/// `setActivated(on)`.
fn activate(t: &mut Thread, this: &Value, object: &IsoObjectRef, main: Option<&ContainerRef>, on: bool) -> LuaResult<()> {
    if look(object, |s| s.broken)? {
        return Ok(());
    }
    let sort = sort_of(main);
    let timer = look(object, |s| {
        s.activated = on;
        if s.first_turn_on && s.max_temperature == 0.0 && s.seconds_timer < 0 {
            match sort {
                Sort::Microwave => s.max_temperature = 100.0,
                Sort::Stove => s.max_temperature = 200.0,
                Sort::Other => {}
            }
        }
        s.first_turn_on = false;
        if on && sort == Sort::Microwave && s.seconds_timer <= 0 {
            s.seconds_timer = 60;
        }
        s.seconds_timer
    })?;
    let metal = on && sort == Sort::Microwave && match main {
        Some(c) => has_metal(t, c)?,
        None => false,
    };
    live(object, |l| {
        l.stove.ready = true;
        l.stove.metal = metal;
        if !on {
            l.stove.start = 0.0;
            l.stove.stop = 0.0;
        } else if timer > 0 {
            l.stove.start = age();
            l.stove.stop = l.stove.start + f64::from(timer) / 3600.0;
        }
    });
    if is_corner(this)? {
        sounds(t, object, main, sort, on, metal)?;
    }
    redraw(t, this)
}

fn sounds(t: &mut Thread, object: &IsoObjectRef, main: Option<&ContainerRef>, sort: Sort, on: bool, metal: bool) -> LuaResult<()> {
    const RUNNING: [&str; 2] = ["MicrowaveRunning", "MicrowaveCookingMetal"];
    match sort {
        Sort::Microwave => {
            let was = RUNNING.iter().any(|n| is_sounding(object, n));
            for name in RUNNING {
                sound_off(object, name);
            }
            sound_off(object, "StoveTimer");
            if on {
                sound(object, RUNNING[usize::from(metal)]);
            } else if was {
                let power = match main {
                    Some(c) => crate::bind_item_container::is_powered(t, c)?,
                    None => false,
                };
                if let (true, Some(at)) = (power, place(object)) {
                    sound_there(at, "MicrowaveTimerExpired");
                }
            }
        }
        Sort::Stove if on => sound_on(object, "StoveRunning"),
        Sort::Stove => {
            sound_off(object, "StoveRunning");
            sound_off(object, "StoveTimer");
        }
        Sort::Other => {}
    }
    Ok(())
}

fn has_metal(t: &mut Thread, c: &ContainerRef) -> LuaResult<bool> {
    let items: Vec<_> = c.borrow().items.clone();
    let tag = static_field(t, "ItemTag", "HAS_METAL");
    for item in items {
        let item = crate::bind_items::item_value(&item);
        if number(t, &item, "getMetalValue")? > 0.0
            || !tag.is_nil() && call_or(t, &item, "hasTag", &[tag.clone()], Value::Bool(false))?.truthy()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The other squares of the same stove do the same.
fn others(t: &mut Thread, this: &Value, object: &IsoObjectRef, toggled: bool) -> LuaResult<()> {
    let same = look(object, |s| s.clone())?;
    let state = live(object, |l| l.stove);
    for other in crate::world_menu_logic::sprite_grid::objects(this, false)? {
        let Some(o) = crate::bind_world_object::object_from_value(&other).map(|o| o.object.clone()) else { continue };
        if Rc::ptr_eq(&o, object) || look(&o, |_| ()).is_err() {
            continue;
        }
        look(&o, |s| {
            s.activated = same.activated;
            s.max_temperature = same.max_temperature;
            s.first_turn_on = same.first_turn_on;
            s.seconds_timer = same.seconds_timer;
        })?;
        live(&o, |l| {
            l.stove = State { heat: l.stove.heat, ready: true, ..state };
        });
        let main = main_container(t, &other)?;
        if is_corner(&other)? {
            sounds(t, &o, main.as_ref(), sort_of(main.as_ref()), same.activated, state.metal)?;
        }
        if toggled {
            if let Some(c) = &main {
                crate::bind_process_items::add_container_items(c)?;
            }
            redraw(t, &other)?;
        }
    }
    Ok(())
}

fn receiver(c: &pz_kahlua::NativeCall<'_>) -> LuaResult<(Value, IsoObjectRef)> {
    let this = c.arg(0);
    let object = crate::bind_world_object::object_from_value(&this)
        .ok_or_else(|| pz_kahlua::LuaError::runtime("expected IsoStove"))?
        .object.clone();
    Ok((this, object))
}

/// The state, without making one for an oven that is off.
fn state(object: &IsoObjectRef) -> State {
    if known(object) { live(object, |l| l.stove) } else { State::default() }
}

pub(super) fn register(t: &mut Thread) {
    let b = expose_class(t, CLASS, None);
    b.method("setActivated", |c| {
        let (this, object) = receiver(c)?;
        let on = bool_arg(c, 1);
        let main = main_container(c.thread, &this)?;
        activate(c.thread, &this, &object, main.as_ref(), on)?;
        others(c.thread, &this, &object, false)?;
        if let Some(at) = place(&object) {
            generator::changed_near(at);
        }
        Ok(0)
    });
    b.method("Toggle", |c| {
        let (this, object) = receiver(c)?;
        toggle(c.thread, &this, &object)?;
        Ok(0)
    });
    b.method("PlayToggleSound", |c| {
        let (this, object) = receiver(c)?;
        let main = main_container(c.thread, &this)?;
        if let Some(at) = place(&object) {
            sound_there(at, if sort_of(main.as_ref()) == Sort::Microwave { "ToggleMicrowave" } else { "ToggleStove" });
        }
        Ok(0)
    });
    b.method("setTimer", |c| {
        let (_, object) = receiver(c)?;
        let seconds = int_arg(c, 1);
        let on = look(&object, |s| {
            s.seconds_timer = seconds;
            s.activated
        })?;
        if on && seconds > 0 {
            live(&object, |l| {
                l.stove.start = age();
                l.stove.stop = l.stove.start + f64::from(seconds) / 3600.0;
            });
        }
        Ok(0)
    });
    b.method("isMicrowave", |c| {
        let this = c.arg(0);
        let main = main_container(c.thread, &this)?;
        Ok(c.push(sort_of(main.as_ref()) == Sort::Microwave))
    });
    b.method("getMaxTemperature", |c| {
        let v = look(&receiver(c)?.1, |s| s.max_temperature)?;
        Ok(c.push(f64::from(v)))
    });
    b.method("setMaxTemperature", |c| {
        let v = num_arg(c, 1) as f32;
        look(&receiver(c)?.1, |s| s.max_temperature = v)?;
        Ok(0)
    });
    // 1.0 at the room's temperature, 3.0 at 200 degrees.
    b.method("getCurrentTemperature", |c| {
        let heat = state(&receiver(c)?.1).heat;
        Ok(c.push(f64::from((heat + 100.0) / 100.0)))
    });
    b.method("isTemperatureChanging", |c| {
        let (_, object) = receiver(c)?;
        let goal = look(&object, |s| if s.activated { s.max_temperature } else { 0.0 })?;
        Ok(c.push(state(&object).heat != goal))
    });
    b.method("isRunningFor", |c| {
        let start = state(&receiver(c)?.1).start;
        let v = if start == 0.0 { 0.0 } else { ((age() - start) * 3600.0).trunc() };
        Ok(c.push(v))
    });
    b.method("setBroken", |c| {
        let v = bool_arg(c, 1);
        look(&receiver(c)?.1, |s| s.broken = v)?;
        Ok(0)
    });
    b.method("getGeneratorPowerConsumption", |c| {
        let on = look(&receiver(c)?.1, |s| s.activated)?;
        Ok(c.push(if on { 0.09 } else { 0.0 }))
    });
    b.method("syncSpriteGridObjects", |c| {
        let (this, object) = receiver(c)?;
        let toggled = bool_arg(c, 1);
        others(c.thread, &this, &object, toggled)?;
        Ok(0)
    });
}
