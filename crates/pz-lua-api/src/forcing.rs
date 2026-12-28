//! Doors and windows opened with a crowbar (`IForceablePortal`): what each
//! holds, what each pull does to it and to who pulls, and the end of it.
//! The pulls are `ISForceOpen` of the game's Lua; the animation is
//! `ForceOpenState`.

use pz_characters::character::states::force_open::Forcing;
use pz_characters::character::SimEvent;
use pz_kahlua::{LuaResult, NativeCall, Thread, Value};
use pz_pathfind::mover::ObjectRef;
use pz_world::objects::ObjectKind;

use crate::bind_character_sim::{character_value, chr_from_value, chr_of, LuaGameCharacterRef, ISO_GAME_CHARACTER_CLASS, ISO_PLAYER_CLASS};
use crate::bind_climb::with_query_world;
use crate::bind_world_object::{borrowed, object_from_value, object_ref};
use crate::expose::expose_class;
use crate::item_tooltip::chr::call_or;
use crate::world_actions::{act, thumper_of};

const ISO_OBJECT: &str = "zombie.iso.IsoObject";
const DOOR: &str = "zombie.iso.objects.IsoDoor";
const WINDOW: &str = "zombie.iso.objects.IsoWindow";
const THUMPABLE: &str = "zombie.iso.objects.IsoThumpable";

fn burglar(chr: &LuaGameCharacterRef) -> LuaResult<bool> {
    let sm = crate::bind_registry::shared_script_manager();
    let chr = chr.try_borrow().map_err(|_| borrowed("forcing character"))?;
    Ok(chr.has_trait(&sm, "BURGLAR").unwrap_or(false))
}

/// `getBaseForceOpenChance(chr)`: how easily each kind gives way. What
/// somebody built has no kind of its own.
fn chance(object: &Value, owner: Option<&LuaGameCharacterRef>) -> LuaResult<i32> {
    let (Some(r), Some(world)) = (object_ref(object)?, object_from_value(object)) else { return Ok(0) };
    match &world.object.try_borrow().map_err(|_| borrowed("forced object"))?.kind {
        ObjectKind::Window(_) => return Ok(30),
        ObjectKind::Door(_) => {}
        _ => return Ok(0),
    }
    let garage = with_query_world(|w| Ok(w.garage_door_index(r)))? > 0;
    let script = crate::bind_loose_ends::script_name(object)?.unwrap_or_default();
    let base = match script.rsplit('.').next().unwrap_or_default() {
        _ if garage => -30,
        "WoodenDoorLvl1" => 30,
        "WoodenDoorLvl2" | "MetalDoorLvl1" => 15,
        "MetalDoorLvl2" | "MetalPoleFenceGate" | "DoubleFenceGate" => -15,
        _ => {
            let sound = with_query_world(|w| Ok(w.object_ref(r).map(|o| w.sound_prefix(&o.borrow()))))?;
            if !sound.is_some_and(|s| s.contains("Metal")) {
                return Ok(0);
            }
            -30
        }
    };
    Ok(base + if owner.map(burglar).transpose()?.unwrap_or(false) { 20 } else { 0 })
}

/// `tryForceOpen(chr)`: the animation of the side the hinges are on.
fn begin(object: &Value, chr: &LuaGameCharacterRef) -> LuaResult<()> {
    let (Some(r), Some(world)) = (object_ref(object)?, object_from_value(object)) else { return Ok(()) };
    let at = {
        let c = chr.try_borrow().map_err(|_| borrowed("forcing character"))?;
        (c.vars.x, c.vars.y)
    };
    let left = |north: bool| (north && r.y as f32 > at.1) || (!north && (r.x as f32) < at.0);
    let garage = with_query_world(|w| Ok(w.garage_door_index(r)))? > 0;
    let how = match &world.object.try_borrow().map_err(|_| borrowed("forced object"))?.kind {
        ObjectKind::Window(_) => Forcing::Window,
        ObjectKind::Door(_) | ObjectKind::Thumpable(_) if garage => Forcing::GarageDoor,
        ObjectKind::Door(d) if left(d.north) => Forcing::DoorLeft,
        ObjectKind::Thumpable(b) if left(b.north) => Forcing::DoorLeft,
        ObjectKind::Door(_) | ObjectKind::Thumpable(_) => Forcing::DoorRight,
        _ => return Ok(()),
    };
    chr.try_borrow_mut().map_err(|_| borrowed("forcing character"))?.force_open(r, how);
    Ok(())
}

/// `failForceOpen(chr)`: a door takes the crowbar's blow, and the crowbar
/// may wear.
fn fails(c: &mut NativeCall<'_>) -> LuaResult<usize> {
    let (this, owner) = (c.arg(0), c.arg(1));
    let (Some(r), Some(chr)) = (object_ref(&this)?, chr_from_value(&owner)) else { return Ok(0) };
    let window = object_from_value(&this)
        .is_some_and(|o| o.object.try_borrow().is_ok_and(|o| matches!(o.kind, ObjectKind::Window(_))));
    let tool = {
        let chr = chr.try_borrow().map_err(|_| borrowed("forcing character"))?;
        chr.items.primary_hand_item().filter(|i| pz_characters::character::items::is_hand_weapon(&i.borrow()))
    };
    let damage = match &tool {
        Some(tool) => {
            let sm = crate::bind_registry::shared_script_manager();
            let blow = pz_characters::character::state::cx::ObjectBlow::of(&sm, &tool.borrow());
            blow.door_damage
        }
        None => 0,
    };
    let thumper = thumper_of(&chr)?;
    act(c.thread, Some(&chr), |w| w.force_fails(r, &thumper, damage))?;
    let Some(tool) = tool.filter(|_| !window) else { return Ok(0) };
    let skill = {
        let characters = crate::bind_characters::shared_characters();
        let perk = characters.borrow().perks.constant("Maintenance");
        let level = chr.borrow().perk_level(perk.as_ref());
        level
    };
    if crate::bind_misc::random_below(100) < 50 - 3 * skill {
        let tool = crate::bind_items::item_value(&tool);
        call_or(c.thread, &tool, "reduceCondition", &[], Value::Nil)?;
    }
    Ok(0)
}

/// The end of a pull that the animation tells: `forceOpen(chr)`, or
/// `forceStruggleEffects(chr)`.
pub fn apply_event(t: &mut Thread, chr: &LuaGameCharacterRef, event: &SimEvent) -> LuaResult<bool> {
    let (object, what): (&ObjectRef, _) = match event {
        SimEvent::ForcedOpen { object } => (object, "forceOpen"),
        SimEvent::ForceStruggle { object } => (object, "forceStruggleEffects"),
        _ => return Ok(false),
    };
    let this = crate::contextual_action::object_value_of(*object)?;
    if !this.is_nil() {
        call_or(t, &this, what, &[character_value(chr)], Value::Nil)?;
    }
    Ok(true)
}

pub(crate) fn register(t: &mut Thread) {
    for class in [DOOR, WINDOW, THUMPABLE] {
        let b = expose_class(t, class, Some(ISO_OBJECT));
        b.method("isNotValidForForcing", |c| {
            let v = match object_ref(&c.arg(0))? {
                Some(r) => with_query_world(|w| Ok(w.forceable_at(r)))?.is_none_or(|f| f.spoilt),
                None => true,
            };
            Ok(c.push(v))
        });
        b.method("getBaseForceOpenChance", |c| {
            let v = chance(&c.arg(0), chr_from_value(&c.arg(1)).as_ref())?;
            Ok(c.push(v))
        });
        b.method("tryForceOpen", |c| {
            if let Some(chr) = chr_from_value(&c.arg(1)) {
                begin(&c.arg(0), &chr)?;
            }
            Ok(0)
        });
        b.method("forceOpen", move |c| {
            let (this, owner) = (c.arg(0), c.arg(1));
            let no = Value::Bool(false);
            let (locks, open) = if class == WINDOW {
                (["setIsLocked", "setPermaLocked"], "ToggleWindow")
            } else {
                (["setIsLocked", "setLockedByKey"], "ToggleDoor")
            };
            for lock in locks {
                call_or(c.thread, &this, lock, &[no.clone()], Value::Nil)?;
            }
            if !call_or(c.thread, &this, "IsOpen", &[], no)?.truthy() {
                call_or(c.thread, &this, open, &[owner], Value::Nil)?;
            }
            Ok(0)
        });
        b.method("failForceOpen", fails);
        b.method("forceStruggleEffects", |c| {
            if let (Some(r), Some(chr)) = (object_ref(&c.arg(0))?, chr_from_value(&c.arg(1))) {
                let thumper = thumper_of(&chr)?;
                act(c.thread, Some(&chr), |w| w.force_struggle(r, &thumper))?;
            }
            Ok(0)
        });
        // A burglar's hand spares it half the times.
        b.method("forceStruggleDamage", |c| {
            if let (Some(r), Some(chr)) = (object_ref(&c.arg(0))?, chr_from_value(&c.arg(1))) {
                if !burglar(&chr)? || crate::bind_misc::random_below(100) < 50 {
                    let thumper = thumper_of(&chr)?;
                    act(c.thread, Some(&chr), |w| w.force_damage(r, &thumper, 1))?;
                }
            }
            Ok(0)
        });
    }
    let b = expose_class(t, ISO_GAME_CHARACTER_CLASS, None);
    b.method("getBaseForceOpenChance", |c| {
        let characters = crate::bind_characters::shared_characters();
        let v = chr_of(c)?.borrow().base_force_open_chance(&characters.borrow());
        Ok(c.push(v))
    });
    b.method("exertForForcing", |c| {
        crate::bind_states::with_state_cx(c, |chr, cx| chr.exert_for_forcing(cx.sm, cx.chars, cx.ctx))?;
        Ok(0)
    });
    let p = expose_class(t, ISO_PLAYER_CLASS, None);
    for b in [b, p] {
        b.method("forceOpenWindowOrDoor", |c| {
            begin(&c.arg(1), &chr_of(c)?)?;
            Ok(0)
        });
    }
}
