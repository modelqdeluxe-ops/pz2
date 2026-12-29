//! What the machines of the map do by themselves: a generator burns petrol
//! and powers what is around it, an oven heats up, a washing machine washes,
//! a battery charger charges, a lamp drains its battery, a bomb goes off, an
//! animal on a hook bleeds.
//!
//! The objects and what is saved of them are in `pz_world::objects`. What is
//! not saved (the sound that is playing, how hot the oven is, since when the
//! wash runs) is kept here, per object, for as long as it is on the map.

use crate::bind_item_container::container_of_value;
use crate::bind_world_object::{borrowed, object_value};
use crate::item_tooltip::chr::call_or;
use pz_inventory::shared::ContainerRef;
use pz_kahlua::{LuaResult, Thread, Value};
use pz_sound::world_emitters::EmitterRef;
use pz_world::objects::ObjectKind;
use pz_world::IsoObjectRef;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

pub(crate) mod generator;
mod bullets;
pub(crate) mod hook;
mod laundry;
mod small;
mod stove;
mod thrown;
mod toxic;
mod trap;
mod wet;
pub(crate) use wet::is_wet;
#[cfg(test)]
mod tests;

pub use bullets::lands as bullet_lands;
pub use hook::leaves as hook_leaves;
pub use thrown::{in_the_air, swing};
pub use toxic::is_toxic;
pub use trap::{has_gone_off, item as trap_item, set_off};

/// What is known of a machine and not saved with it.
struct Live {
    object: Weak<RefCell<pz_world::IsoObject>>,
    /// The last frame in which the map had it.
    seen: u64,
    voice: Option<EmitterRef>,
    generator: generator::State,
    stove: stove::State,
    washer: laundry::Cycle,
    dryer: laundry::Cycle,
    /// Minutes until the bulb may break again.
    next_break: i64,
    trap: trap::State,
    hook: hook::State,
}

thread_local! {
    static LIVE: RefCell<HashMap<usize, Live>> = RefCell::new(HashMap::new());
    static FRAME: Cell<u64> = const { Cell::new(1) };
}

fn key(object: &IsoObjectRef) -> usize {
    Rc::as_ptr(object) as *const () as usize
}

/// The state of `object`, made if it is new. `f` must not call Lua.
fn live<R>(object: &IsoObjectRef, f: impl FnOnce(&mut Live) -> R) -> R {
    LIVE.with(|all| {
        let mut all = all.borrow_mut();
        let frame = FRAME.with(Cell::get);
        let entry = all.entry(key(object)).or_insert_with(|| Live {
            object: Rc::downgrade(object),
            seen: frame,
            voice: None,
            generator: generator::State::default(),
            stove: stove::State::default(),
            washer: laundry::Cycle::default(),
            dryer: laundry::Cycle::default(),
            next_break: 0,
            trap: trap::State::default(),
            hook: hook::State::default(),
        });
        entry.seen = frame;
        f(entry)
    })
}

fn known(object: &IsoObjectRef) -> bool {
    LIVE.with(|all| all.borrow().contains_key(&key(object)))
}

// ---- time and place ----

fn hours() -> f32 {
    crate::bind_climate::shared_game_time().borrow().world_age_hours() as f32
}

fn minutes_stamp() -> i64 {
    crate::bind_climate::shared_game_time().borrow().minutes_stamp
}

/// `GameTime.getMultiplier()`: 0.8 in a sixtieth of a second at speed one.
pub fn multiplier() -> f32 {
    let ctx = crate::bind_climate::LuaClimateContext::new();
    crate::bind_climate::shared_game_time().borrow().get_multiplier(&ctx)
}

/// `GameTime.checkHours(last, now)`.
fn check_hours(last: f32, now: f32) -> f32 {
    if last < 0.0 || last > now { now } else { last }
}

/// The square an object of the map is on.
fn place(object: &IsoObjectRef) -> Option<(i32, i32, i32)> {
    let body = object.try_borrow().ok()?;
    let square = body.square_slot()?;
    let square = square.try_borrow().ok()?;
    Some((square.x, square.y, square.z))
}

fn square_of(object: &IsoObjectRef) -> Value {
    place(object).map_or(Value::Nil, |(x, y, z)| crate::bind_world::square_value(x, y, z))
}

fn truthy(t: &mut Thread, object: &Value, name: &str) -> LuaResult<bool> {
    Ok(call_or(t, object, name, &[], Value::Bool(false))?.truthy())
}

fn number(t: &mut Thread, object: &Value, name: &str) -> LuaResult<f32> {
    Ok(call_or(t, object, name, &[], Value::Num(0.0))?.as_num().unwrap_or(0.0) as f32)
}

/// Not outside: under a roof and in a building.
fn indoors(t: &mut Thread, square: &Value) -> LuaResult<bool> {
    Ok(!call_or(t, square, "getRoom", &[], Value::Nil)?.is_nil())
}

fn container(t: &mut Thread, this: &Value, kind: &str) -> LuaResult<Option<ContainerRef>> {
    let c = call_or(t, this, "getContainerByType", &[Value::str(kind)], Value::Nil)?;
    Ok(container_of_value(&c))
}

fn main_container(t: &mut Thread, this: &Value) -> LuaResult<Option<ContainerRef>> {
    let c = call_or(t, this, "getItemContainer", &[], Value::Nil)?;
    Ok(container_of_value(&c))
}

fn redraw(t: &mut Thread, this: &Value) -> LuaResult<()> {
    call_or(t, this, "invalidateRenderChunkLevel", &[Value::Num(256.0)], Value::Nil)?;
    Ok(())
}

// ---- sounds ----

fn with_voice(object: &IsoObjectRef, f: impl FnOnce(&mut pz_sound::emitter::FmodSoundEmitter, &mut pz_sound::emitter::Ctx)) {
    let Some((x, y, z)) = place(object) else { return };
    let system = crate::bind_audio::sound_system();
    let Ok(mut system) = system.try_borrow_mut() else { return };
    let voice = live(object, |l| l.voice.clone()).unwrap_or_else(|| {
        let voice = system.world_emitters.new_emitter();
        live(object, |l| l.voice = Some(voice.clone()));
        voice
    });
    system.with_world_emitters(|_, ctx| {
        let mut e = voice.borrow_mut();
        e.set_pos(x as f32 + 0.5, y as f32 + 0.5, z as f32);
        f(&mut e, ctx);
    });
}

/// Starts `name` at the object, unless it is sounding already.
fn sound_on(object: &IsoObjectRef, name: &str) {
    let playing = live(object, |l| l.voice.clone()).is_some_and(|v| v.borrow().is_playing_name(name));
    if !playing {
        sound(object, name);
    }
}

fn sound(object: &IsoObjectRef, name: &str) {
    with_voice(object, |e, ctx| {
        e.play_sound_impl(name, pz_sound::emitter::ParentObject::None, ctx);
    });
}

fn is_sounding(object: &IsoObjectRef, name: &str) -> bool {
    known(object) && live(object, |l| l.voice.clone()).is_some_and(|v| v.borrow().is_playing_name(name))
}

fn sound_off(object: &IsoObjectRef, name: &str) {
    if is_sounding(object, name) {
        with_voice(object, |e, ctx| { e.stop_sound_by_name(name, ctx); });
    }
}

/// Lets a sound with an ending play it (`stopOrTriggerSound`).
fn sound_ends(object: &IsoObjectRef, name: &str) {
    if is_sounding(object, name) {
        with_voice(object, |e, ctx| e.stop_or_trigger_sound_by_name(name, ctx));
    }
}

fn silence(object: &IsoObjectRef) {
    if known(object) && live(object, |l| l.voice.is_some()) {
        with_voice(object, |e, ctx| e.stop_all(ctx));
    }
}

/// A sound that outlives the object.
fn sound_there((x, y, z): (i32, i32, i32), name: &str) {
    let system = crate::bind_audio::sound_system();
    let Ok(mut system) = system.try_borrow_mut() else { return };
    system.play_world_clip(name, [x as f32 + 0.5, y as f32 + 0.5, z as f32], true);
}

/// What the zombies hear.
fn noise(t: &mut Thread, this: &Value, at: (i32, i32, i32), radius: i32, volume: i32, humans: bool, repeating: bool) -> LuaResult<()> {
    use crate::bind_zombie::{emit_world_sound, NoiseKind};
    let source = match this {
        Value::Object(o) => Some(pz_audio::world_sound::SoundSource {
            id: (Rc::as_ptr(o) as *const () as usize as u64) | (1 << 63),
            ..Default::default()
        }),
        _ => None,
    };
    let request = pz_characters::character::context::WorldSoundRequest {
        source,
        x: at.0,
        y: at.1,
        z: at.2,
        radius,
        volume,
        stress_humans: humans,
        zombie_ignore_dist: 0.0,
        stress_mod: 1.0,
    };
    let kind = if repeating { NoiseKind::Repeating } else { NoiseKind::Once };
    emit_world_sound(t, request, this.clone(), kind)?;
    Ok(())
}

// ---- the frame ----

/// One frame of `object`. False if it is not one of these machines.
pub fn update(t: &mut Thread, object: &IsoObjectRef) -> LuaResult<bool> {
    enum What { Generator, Stove, Laundry, Charger, Lamp, Trap, Hook }
    let (what, on) = {
        let body = object.try_borrow().map_err(|_| borrowed("IsoObject.update"))?;
        match &body.kind {
            ObjectKind::Generator(g) => (What::Generator, g.activated),
            ObjectKind::Stove(s) => (What::Stove, s.activated),
            ObjectKind::ClothingWasher(w) => (What::Laundry, w.activated),
            ObjectKind::ClothingDryer(d) => (What::Laundry, d.activated),
            ObjectKind::CombinationWasherDryer(b) | ObjectKind::StackedWasherDryer(b) => {
                (What::Laundry, b.washer.activated || b.dryer.activated)
            }
            ObjectKind::CarBatteryCharger(c) => (What::Charger, c.activated),
            ObjectKind::LightSwitch(l) => {
                // The switches of the rooms are most of what is on the list.
                if l.light_room || !l.can_be_modified {
                    return Ok(true);
                }
                (What::Lamp, l.activated)
            }
            ObjectKind::Trap(_) => (What::Trap, true),
            ObjectKind::ButcherHook => (What::Hook, false),
            _ => return Ok(false),
        }
    };
    // Nothing on and nothing that has yet to cool down or fall silent.
    if !on && !known(object) {
        return Ok(true);
    }
    live(object, |_| ());
    // A lamp does something once a minute, and a street has many.
    if matches!(what, What::Lamp) && small::lamp_waits(object)? {
        return Ok(true);
    }
    let this = object_value(object)?;
    match what {
        What::Generator => generator::update(t, &this, object)?,
        What::Stove => stove::update(t, &this, object)?,
        What::Laundry => laundry::update(t, &this, object)?,
        What::Charger => small::charge(t, &this, object)?,
        What::Lamp => small::lamp(t, &this, object)?,
        What::Trap => trap::update(t, &this, object)?,
        What::Hook => hook::update(t, object)?,
    }
    Ok(true)
}

/// After the objects of the frame: the sounds go on, and what has left the
/// map falls silent.
pub fn end_frame(t: &mut Thread) -> LuaResult<()> {
    let frame = FRAME.with(|f| {
        f.set(f.get() + 1);
        f.get()
    });
    let mut voices = Vec::new();
    let mut gone = Vec::new();
    LIVE.with(|all| {
        all.borrow_mut().retain(|_, l| {
            if l.seen + 2 < frame {
                gone.push((l.voice.take(), l.generator.reaches.take()));
                return false;
            }
            if let Some(v) = &l.voice {
                voices.push(v.clone());
            }
            true
        });
    });
    if !voices.is_empty() || gone.iter().any(|(v, _)| v.is_some()) {
        let system = crate::bind_audio::sound_system();
        let system = system.try_borrow_mut();
        if let Ok(mut system) = system {
            system.with_world_emitters(|_, ctx| {
                for v in &voices {
                    v.borrow_mut().tick(ctx);
                }
                for v in gone.iter().filter_map(|(v, _)| v.as_ref()) {
                    v.borrow_mut().stop_all(ctx);
                }
            });
        }
    }
    thrown::update(t)?;
    let taken = gone.iter().any(|(_, reaches)| reaches.is_some());
    if taken || frame % 300 == 0 {
        generator::forget_missing(t)?;
    }
    Ok(())
}

/// The world is gone.
pub fn reset() {
    let all: Vec<Live> = LIVE.with(|all| all.borrow_mut().drain().map(|(_, l)| l).collect());
    toxic::reset();
    thrown::reset();
    bullets::reset();
    if all.iter().all(|l| l.voice.is_none()) {
        return;
    }
    let system = crate::bind_audio::sound_system();
    let Ok(mut system) = system.try_borrow_mut() else { return };
    system.with_world_emitters(|_, ctx| {
        for v in all.iter().filter_map(|l| l.voice.as_ref()) {
            v.borrow_mut().stop_all(ctx);
        }
    });
}

pub(crate) fn register(t: &mut Thread) {
    generator::register(t);
    stove::register(t);
    laundry::register(t);
    small::register(t);
    trap::register(t);
    toxic::register(t);
    wet::register(t);
}
