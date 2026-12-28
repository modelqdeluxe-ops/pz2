//! `IsoButcherHook`: an animal hangs from it, bleeds into whatever is under
//! it and is taken apart.

use super::*;
use crate::bind_character_sim::{character_value, chr_from_value, LuaGameCharacterRef};
use crate::bind_item_container::function_object;
use crate::bind_world_object::{construction, object_from_value, ISO_OBJECT};
use crate::expose::{bool_arg, expose_class};
use pz_kahlua::{LuaError, NativeCall, TableRef};
use pz_world::objects::IsoObject;

const ISO_BUTCHER_HOOK: &str = "zombie.iso.IsoButcherHook";
const BLEEDING: &str = "ButcheringBleedCorpse";
/// The sprite of a hook somebody builds.
const SPRITE: &str = "crafted_04_120";
/// What it loses at a time and how often, in thirtieths of a second.
const DROP: f32 = 0.5;
const EVERY: f32 = 30.0;

#[derive(Default)]
pub(super) struct State {
    animal: Option<LuaGameCharacterRef>,
    bleeding: bool,
    /// Somebody gathers the blood by hand.
    noisy: bool,
    tick: f32,
    progress: f32,
    blood_at_start: f32,
    /// The window that waits for it to end.
    window: Option<TableRef>,
}

fn state<R>(hook: &IsoObjectRef, f: impl FnOnce(&mut State) -> R) -> R {
    live(hook, |l| f(&mut l.hook))
}

/// The animal that hangs from `hook`.
pub(crate) fn hanging(hook: &IsoObjectRef) -> Option<LuaGameCharacterRef> {
    known(hook).then(|| state(hook, |s| s.animal.clone())).flatten()
}

fn mod_data(animal: &LuaGameCharacterRef) -> LuaResult<TableRef> {
    Ok(animal.try_borrow_mut().map_err(|_| borrowed("IsoAnimal"))?.get_mod_data())
}

fn blood(data: &TableRef) -> f32 {
    data.get_str("BloodQty").as_num().unwrap_or(0.0) as f32
}

/// The hook is looked at every frame from now on.
fn watch(hook: &IsoObjectRef) {
    crate::bind_world::look_at_world(|w| {
        if let Some(cell) = w.cell.as_ref() {
            if let Ok(mut list) = cell.process_objects.try_borrow_mut() {
                list.add(hook);
            }
        }
    });
}

/// `setAnimal(animal)`: hangs it, or takes down who hung there.
pub(crate) fn hang(hook: &IsoObjectRef, animal: Option<&LuaGameCharacterRef>) -> LuaResult<()> {
    watch(hook);
    let before = state(hook, |s| std::mem::replace(&mut s.animal, animal.cloned()));
    let at = place(hook);
    let mark = |a: &LuaGameCharacterRef, on: bool| -> LuaResult<()> {
        let mut a = a.try_borrow_mut().map_err(|_| borrowed("IsoAnimal"))?;
        if let Some(f) = a.animal_fields_mut() {
            f.animal.on_hook = on;
            f.animal.hook = at.filter(|_| on);
        }
        a.set_var_bool("onhook", on);
        Ok(())
    };
    if let Some(before) = before {
        mark(&before, false)?;
    }
    if let Some(animal) = animal {
        // One Lua made for the hook is on the map from here on.
        if let Some(live) = crate::live_animals::current() {
            crate::live_animals::settle::come_to_life(&live, animal)?;
        }
        mark(animal, true)?;
    }
    Ok(())
}

/// `reattachAnimal(animal)`: the one that hung there when the map was left.
pub(crate) fn reattach(t: &mut Thread, hook: &IsoObjectRef, animal: &LuaGameCharacterRef) -> LuaResult<()> {
    hang(hook, Some(animal))?;
    let f = function_object(t, "ButcheringUtil.onReattachAnimal");
    if !f.is_nil() {
        t.call1(&f, &[object_value(hook)?, character_value(animal)])?;
    }
    Ok(())
}

fn stop_bleeding(t: &mut Thread, hook: &IsoObjectRef) -> LuaResult<()> {
    let window = state(hook, |s| {
        (s.bleeding, s.noisy, s.tick, s.progress) = (false, false, 0.0, 0.0);
        s.window.clone()
    });
    if let Some(window) = window {
        let f = function_object(t, "ISButcherHookUI.onStopBleedingAnimal");
        if !f.is_nil() {
            t.call1(&f, &[Value::Table(window)])?;
        }
    }
    Ok(())
}

/// Some drops fall under the animal.
fn drip(animal: &LuaGameCharacterRef, z: f32) -> LuaResult<()> {
    use pz_core::random::{next, next_float, next_range};
    let (x, y) = {
        let a = animal.try_borrow().map_err(|_| borrowed("IsoAnimal"))?;
        (a.vars.x, a.vars.y)
    };
    let age = hours();
    let sprites = crate::bind_sprites::manager()?;
    let sprites = sprites.try_borrow().map_err(|_| borrowed("IsoSpriteManager"))?;
    crate::bind_world::with_world_state_cell(|w| {
        let Ok(mut w) = w.try_borrow_mut() else { return };
        let Some(cell) = w.cell.as_mut() else { return };
        for _ in 0..next_range(5, 10) {
            let (x, y, kind) = (x + next_float(-0.2, 0.2), y + next_float(-0.2, 0.2), next(20));
            let chunk = ((x.floor() as i32).div_euclid(8), (y.floor() as i32).div_euclid(8));
            if let Some(chunk) = cell.chunks.get_mut(&chunk) {
                chunk.add_blood_splat(x, y, z, kind, age.into(), |sq| sq.treat_as_solid_floor(&sprites));
            }
        }
    });
    Ok(())
}

fn bleed(t: &mut Thread, hook: &IsoObjectRef) -> LuaResult<()> {
    let Some(animal) = state(hook, |s| s.animal.clone()) else {
        state(hook, |s| (s.bleeding, s.tick, s.progress) = (false, 0.0, 0.0));
        return Ok(());
    };
    let data = mod_data(&animal)?;
    let mut left = blood(&data);
    let dt = multiplier();
    let drops = state(hook, |s| {
        s.tick += dt;
        let start = s.blood_at_start;
        s.progress = if start > 0.0 { 1.0 - left / start + DROP / start * (s.tick / EVERY) } else { 1.0 };
        let drops = s.tick >= EVERY;
        if drops {
            s.tick = 0.0;
        }
        drops
    });
    if !drops {
        return Ok(());
    }
    left = (left - DROP).max(0.0);
    data.set_str("BloodQty", f64::from(left));
    drip(&animal, place(hook).map_or(0.0, |(_, _, z)| z as f32))?;
    if left <= 0.0 {
        stop_bleeding(t, hook)?;
    }
    Ok(())
}

/// How long the animal has been dead, for what its meat is like.
fn age(animal: &LuaGameCharacterRef) -> LuaResult<()> {
    let data = mod_data(animal)?;
    let now = f64::from(hours());
    let died = data.get_str("deathTime").as_num();
    if died.is_none() {
        data.set_str("deathTime", now);
    }
    let died = died.map_or(now, |died| f64::from(check_hours(died as f32, now as f32)));
    data.set_str("deathAge", now - died);
    Ok(())
}

pub(super) fn update(t: &mut Thread, hook: &IsoObjectRef) -> LuaResult<()> {
    if state(hook, |s| s.bleeding) {
        bleed(t, hook)?;
    }
    let (animal, sounds) = state(hook, |s| (s.animal.clone(), s.bleeding || s.noisy));
    if sounds && animal.is_some() {
        sound_on(hook, BLEEDING);
    } else {
        sound_ends(hook, BLEEDING);
    }
    animal.as_ref().map_or(Ok(()), age)
}

/// `playPutDownCorpseSound(animal)`.
fn put_down_sound(hook: &IsoObjectRef, animal: &LuaGameCharacterRef) -> LuaResult<()> {
    let name = {
        let a = animal.try_borrow().map_err(|_| borrowed("IsoAnimal"))?;
        let breed = a.animal_fields().and_then(|f| f.animal.breed());
        breed.and_then(|b| b.sound("put_down_corpse")).and_then(|s| s.sound_name.clone())
    };
    if let Some(at) = place(hook) {
        sound_there(at, name.as_deref().unwrap_or("BodyHitGround"));
    }
    Ok(())
}

/// The hook leaves the map; the animal on it knows where it hung.
pub fn leaves(hook: &IsoObjectRef) {
    let (Some(animal), Some((x, y, z))) = (hanging(hook), place(hook)) else { return };
    let Ok(mut animal) = animal.try_borrow_mut() else { return };
    if let Some(f) = animal.animal_fields_mut() {
        f.animal.attach_back_to_hook_x = x;
        f.animal.attach_back_to_hook_y = y;
        f.animal.attach_back_to_hook_z = z;
    }
}

/// `removeHook()`: what hangs from it falls.
fn take_away(t: &mut Thread, hook: &IsoObjectRef) -> LuaResult<()> {
    let at = place(hook);
    if let Some(animal) = hanging(hook) {
        let data = mod_data(&animal)?;
        if let Some(body) = crate::lua_zombies::dead_body(t, &animal, false, true)? {
            let mut b = body.try_borrow_mut().map_err(|_| borrowed("IsoDeadBody"))?;
            b.base.mod_data = None;
            b.runtime_mod_data = Some(pz_world::object_mod_data::LiveModData(data));
            b.base.z = at.map_or(b.base.z, |(_, _, z)| z as f32);
        }
        hang(hook, None)?;
        crate::bind_iso_animal::take_from_world(&animal)?;
    }
    let Some((x, y, z)) = at else { return Ok(()) };
    let square = crate::bind_world::square_value(x, y, z);
    call_or(t, &square, "transmitRemoveItemFromSquare", &[object_value(hook)?], Value::Nil)?;
    Ok(())
}

/// `new IsoButcherHook(square)` or `(cell)`.
fn new(c: &mut NativeCall<'_>) -> LuaResult<usize> {
    let mut body = IsoObject::new(0, ObjectKind::ButcherHook, None);
    let first = c.arg(0);
    if !first.is_nil() && !first.raw_equals(&crate::bind_world::current_cell()) {
        if let Ok((_, square)) = construction::get_square(&first) {
            body.replace_square(Some(&square), &mut pz_entity::RetiredComponents::new());
            // Without the game's tiles (the tests) it has none.
            if let Ok(sprite) = construction::named_sprite(SPRITE) {
                body.sprite = sprite;
            }
        }
    }
    let slot = pz_world::ObjectSlot::new(body);
    watch(&slot.ref_handle());
    Ok(c.push(object_value(slot.owner_slot())?))
}

pub(crate) fn register(t: &mut Thread) {
    let b = expose_class(t, ISO_BUTCHER_HOOK, Some(ISO_OBJECT));
    fn this(c: &NativeCall<'_>) -> LuaResult<IsoObjectRef> {
        object_from_value(&c.arg(0)).map(|o| o.object.clone()).ok_or_else(|| LuaError::runtime("Expected an IsoButcherHook"))
    }
    b.static_fn("new", new);
    b.method("getObjectName", |c| Ok(c.push(Value::str("ButcherHook"))));
    b.method("setAnimal", |c| {
        hang(&this(c)?, chr_from_value(&c.arg(1)).as_ref())?;
        Ok(0)
    });
    b.method("reattachAnimal", |c| {
        let (hook, animal) = (this(c)?, chr_from_value(&c.arg(1)));
        if let Some(animal) = animal {
            reattach(c.thread, &hook, &animal)?;
        }
        Ok(0)
    });
    // `updateAnimalModel()`: how it looks follows from what it is; it still
    // hangs there.
    b.method("updateAnimalModel", |c| {
        let hook = this(c)?;
        if let Some(animal) = hanging(&hook) {
            reattach(c.thread, &hook, &animal)?;
        }
        Ok(0)
    });
    b.method("getAnimal", |c| {
        let animal = hanging(&this(c)?);
        Ok(c.push(animal.as_ref().map_or(Value::Nil, character_value)))
    });
    b.method("startRemovingBlood", |c| {
        let (hook, window) = (this(c)?, c.arg(1).as_table().cloned());
        let start = match hanging(&hook) {
            Some(animal) => blood(&mod_data(&animal)?),
            None => 0.0,
        };
        watch(&hook);
        state(&hook, |s| (s.bleeding, s.blood_at_start, s.window) = (true, start, window));
        Ok(0)
    });
    b.method("stopRemovingBlood", |c| {
        let hook = this(c)?;
        stop_bleeding(c.thread, &hook)?;
        Ok(0)
    });
    b.method("isRemovingBlood", |c| {
        let hook = this(c)?;
        let v = known(&hook) && state(&hook, |s| s.bleeding);
        Ok(c.push(v))
    });
    b.method("getRemovingBloodProgress", |c| {
        let hook = this(c)?;
        let v = if known(&hook) { state(&hook, |s| s.progress) } else { 0.0 };
        Ok(c.push(Value::Num(v.into())))
    });
    b.method("setPlayRemovingBloodSound", |c| {
        let (hook, on) = (this(c)?, bool_arg(c, 1));
        watch(&hook);
        state(&hook, |s| s.noisy = on);
        Ok(0)
    });
    b.method("setLuaHook", |c| {
        let (hook, window) = (this(c)?, c.arg(1).as_table().cloned());
        watch(&hook);
        state(&hook, |s| s.window = window);
        Ok(0)
    });
    b.method("update", |c| {
        let hook = this(c)?;
        update(c.thread, &hook)?;
        Ok(0)
    });
    b.method("playPutDownCorpseSound", |c| {
        let (hook, animal) = (this(c)?, chr_from_value(&c.arg(1)));
        if let Some(animal) = animal {
            put_down_sound(&hook, &animal)?;
        }
        Ok(0)
    });
    b.method("removeHook", |c| {
        let hook = this(c)?;
        take_away(c.thread, &hook)?;
        Ok(0)
    });
}
