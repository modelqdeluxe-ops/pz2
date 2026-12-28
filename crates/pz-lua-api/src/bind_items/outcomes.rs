//! What using or wearing out an item does around it: it leaves its bag and
//! the hands that held it, what is left of it takes its place, it sounds,
//! it breaks into pieces (`OnBreak`), worn clothes fall off.

use super::{env, item_arg, item_value, this, ItemRef, GAME_ENTITY_CLASS, INVENTORY_ITEM_CLASS};
use crate::expose::{bool_arg, expose_class, int_arg, num_arg};
use crate::bind_character_sim::fire_event;
use crate::bind_item_container::{function_object, item_user_use_item, parent};
use crate::item_tooltip::chr::{call_or, instance_of};
use crate::item_tooltip::components;
use pz_inventory::gameplay::{ConditionOutcome, UseOutcome};
use pz_inventory::item::ItemKind;
use pz_inventory::shared::{container_of, set_container};
use pz_kahlua::{LuaResult, NativeCall, Thread, Value};
use pz_scripts::objects::items::Item;

const CHARACTER: &str = "zombie.characters.IsoGameCharacter";
const PLAYER: &str = "zombie.characters.IsoPlayer";

/// Who carries `item` directly in its inventory.
fn holder(item: &ItemRef) -> Value {
    let who = container_of(item).map_or(Value::Nil, |c| parent(&c));
    if instance_of(&who, CHARACTER) { who } else { Value::Nil }
}

fn script<R>(item: &ItemRef, f: impl FnOnce(&Item) -> R) -> Option<R> {
    item.borrow().template.script.as_ref().map(|s| f(&s.0.borrow()))
}

/// The rest of `Use(crafting, inContainer, sync)`.
pub fn used(t: &mut Thread, item: &ItemRef, out: UseOutcome) -> LuaResult<()> {
    if out.ignored {
        return Ok(());
    }
    if out.world_item_use {
        return item_user_use_item(t, item, 1, false, false).map(|_| ());
    }
    let (v, who) = (item_value(item), holder(item));
    if out.unwear {
        unwear(t, item, false)?;
    }
    let bag = container_of(item);
    if let (Some(added), Some(bag)) = (out.added, &bag) {
        if let Some(new) = added.item {
            let new = pz_inventory::shared::new_item(new);
            let held = |t: &mut Thread, get: &str| -> LuaResult<bool> {
                Ok(call_or(t, &who, get, &[], Value::Nil)?.raw_equals(&v))
            };
            let hands = [held(t, "getPrimaryHandItem")?, held(t, "getSecondaryHandItem")?];
            super::initialise_item(t, &new);
            crate::bind_item_container::add_item(t, bag, Some(new.clone()))?;
            if added.takes_hands {
                for (held, set) in hands.into_iter().zip(["setPrimaryHandItem", "setSecondaryHandItem"]) {
                    if held {
                        call_or(t, &who, set, &[item_value(&new)], Value::Nil)?;
                    }
                }
            }
        }
    }
    if out.remove_from_hands {
        call_or(t, &who, "removeFromHands", &[v], Value::Nil)?;
    }
    if let (true, Some(bag)) = (out.remove, bag) {
        {
            let mut bag = bag.borrow_mut();
            if let Some(i) = bag.index_of(item) {
                bag.items.remove(i);
            }
            bag.dirty = true;
            bag.draw_dirty = true;
        }
        set_container(item, None);
    }
    Ok(())
}

/// The rest of `setCondition`: its sounds, `OnBreak` and the clothes that
/// are no use broken.
pub fn worn_out(t: &mut Thread, item: &ItemRef, out: ConditionOutcome) -> LuaResult<()> {
    let (v, who) = (item_value(item), holder(item));
    for sound in &out.sounds {
        if instance_of(&who, PLAYER) {
            call_or(t, &who, "playSound", &[Value::str(sound)], Value::Nil)?;
        }
    }
    for name in &out.on_break_calls {
        let f = function_object(t, name);
        if !f.is_nil() {
            crate::global_objects::pcall_logged(t, &f, &[v.clone(), who.clone()]);
        }
    }
    if let Some(bag) = container_of(item) {
        bag.borrow_mut().draw_dirty = true;
    }
    if out.unwear_and_drop {
        unwear(t, item, true)?;
    }
    Ok(())
}

/// `Clothing.Unwear(drop)`.
fn unwear(t: &mut Thread, item: &ItemRef, drop: bool) -> LuaResult<()> {
    let (v, who) = (item_value(item), holder(item));
    let worn = matches!(item.borrow().kind, ItemKind::Clothing(_) | ItemKind::AlarmClockClothing(..))
        && env().owner(item).is_worn(&item.borrow());
    if !worn || who.is_nil() {
        return Ok(());
    }
    call_or(t, &who, "removeWornItem", std::slice::from_ref(&v), Value::Nil)?;
    if instance_of(&who, PLAYER) {
        fire_event(t, "OnClothingUpdated", std::slice::from_ref(&who));
    }
    let square = call_or(t, &who, "getSquare", &[], Value::Nil)?;
    let riding = !call_or(t, &who, "getVehicle", &[], Value::Nil)?.is_nil();
    if drop && !square.is_nil() && !riding {
        if let Some(bag) = container_of(item) {
            crate::bind_item_container::remove(t, &bag, item)?;
        }
        let zero = Value::Num(0.0);
        call_or(t, &square, "AddWorldInventoryItem", &[v, zero.clone(), zero.clone(), zero], Value::Nil)?;
        fire_event(t, "OnContainerUpdate", &[]);
    }
    Ok(())
}

/// `setCondition(value)`, with all it brings.
pub fn set_condition(t: &mut Thread, item: &ItemRef, value: i32) -> LuaResult<()> {
    let e = env();
    let owner = e.owner(item);
    let out = item.borrow_mut().set_condition(value, owner.as_ref(), e.context());
    worn_out(t, item, out)
}

fn lose_condition(t: &mut Thread, item: &ItemRef) -> LuaResult<()> {
    let now = item.borrow().condition;
    set_condition(t, item, now - 1)
}

/// `setHeadCondition(value)`: without a head the whole thing breaks.
pub fn set_head_condition(t: &mut Thread, item: &ItemRef, value: i32) -> LuaResult<()> {
    if !components::has_head_condition(&item.borrow()) {
        return Ok(());
    }
    let max = components::head_condition_max(&item.borrow());
    let value = value.max(0).min(max);
    components::set_head_condition(item, value).map_err(crate::bind_world_object::host_error)?;
    if value <= 0 {
        set_condition(t, item, 0)?;
    }
    Ok(())
}

pub fn lose_head_condition(t: &mut Thread, item: &ItemRef) -> LuaResult<()> {
    let now = components::has_head_condition(&item.borrow()).then(|| components::head_condition(&item.borrow()));
    match now {
        Some(now) => set_head_condition(t, item, now - 1),
        None => Ok(()),
    }
}

/// `getMaintenanceMod(isEquipped, character)`: how much who uses it takes
/// care of it.
pub fn maintenance(t: &mut Thread, item: &ItemRef, equipped: bool, by: &Value) -> LuaResult<i32> {
    let v = item_value(item);
    let user = holder(item);
    let mut in_hands = false;
    for get in ["getPrimaryHandItem", "getSecondaryHandItem"] {
        in_hands |= call_or(t, &user, get, &[], Value::Nil)?.raw_equals(&v);
    }
    let in_hands = in_hands || env().owner(item).is_worn(&item.borrow());
    if equipped && !in_hands {
        return Ok(0);
    }
    let who = if by.is_nil() { user } else { by.clone() };
    if who.is_nil() {
        return Ok(0);
    }
    let perk = crate::item_tooltip::chr::static_field(t, "Perks", "Maintenance");
    let mut level = call_or(t, &who, "getPerkLevel", &[perk], Value::Num(0.0))?.as_num().unwrap_or(0.0) as i32;
    if matches!(item.borrow().kind, ItemKind::Weapon(_)) {
        level += call_or(t, &who, "getWeaponLevel", &[v], Value::Num(0.0))?.as_num().unwrap_or(0.0) as i32 / 2;
    }
    Ok(level)
}

/// `Rand.NextBool(n)`: once in `n` times.
fn once_in(n: i32) -> bool {
    n <= 1 || pz_core::random::next(n) == 0
}

fn lower_chance(item: &ItemRef) -> i32 {
    script(item, |s| s.condition_lower_chance).unwrap_or(10)
}

/// `sharpnessCheck(skill, multiplier, maintenance, isEquipped, character)`.
pub fn sharpness_check(t: &mut Thread, item: &ItemRef, skill: i32, multiplier: f32, care: bool, equipped: bool, by: &Value) -> LuaResult<bool> {
    if !components::has_sharpness(&item.borrow()) {
        return Ok(false);
    }
    let care = if care { maintenance(t, item, equipped, by)? } else { 0 };
    if !once_in(2 * (lower_chance(item) as f32 * multiplier.max(0.0) + (skill + care) as f32) as i32) {
        return Ok(false);
    }
    let (sharp, step) = {
        let i = item.borrow();
        (components::sharpness(&i), 1.0 / i.condition_max.max(1) as f32)
    };
    if sharp > 0.0 {
        components::set_sharpness(item, sharp - step).map_err(crate::bind_world_object::host_error)?;
    } else if components::has_head_condition(&item.borrow()) {
        lose_head_condition(t, item)?;
    } else {
        lose_condition(t, item)?;
    }
    Ok(true)
}

/// `headConditionCheck(skill, multiplier, maintenance, isEquipped, character)`.
pub fn head_check(t: &mut Thread, item: &ItemRef, skill: i32, multiplier: f32, care: bool, equipped: bool, by: &Value) -> LuaResult<bool> {
    if !components::has_head_condition(&item.borrow()) {
        return Ok(false);
    }
    let care = if care { maintenance(t, item, equipped, by)? } else { 0 };
    let share = script(item, |s| s.head_condition_lower_chance_multiplier).unwrap_or(1.0);
    let chance = (lower_chance(item) as f32 * share) as i32;
    if !once_in((chance as f32 * multiplier.max(0.0) + (skill + care) as f32) as i32) {
        return Ok(false);
    }
    lose_head_condition(t, item)?;
    Ok(true)
}

/// `damageCheck(skill, multiplier, maintenance, isEquipped, character)`:
/// a blow may take the edge off, loosen the head or wear the whole weapon.
pub fn damage_check(t: &mut Thread, item: &ItemRef, skill: i32, multiplier: f32, care: bool, equipped: bool, by: &Value) -> LuaResult<bool> {
    let multiplier = multiplier.max(0.0);
    let skill = skill + if care { maintenance(t, item, equipped, by)? } else { 0 };
    let mut damaged = sharpness_check(t, item, skill / 2, multiplier / 2.0, false, equipped, &Value::Nil)?;
    damaged |= head_check(t, item, skill, multiplier, false, equipped, &Value::Nil)?;
    if once_in((lower_chance(item) as f32 * multiplier + skill as f32) as i32) {
        lose_condition(t, item)?;
        return Ok(true);
    }
    Ok(damaged)
}

/// Shoes that kick, clothes that catch: `reduceCondition()`.
pub fn reduce_condition(t: &mut Thread, item: &ItemRef) -> LuaResult<()> {
    lose_condition(t, item)
}

/// `awardMaintenanceXP(multiplier, owner)`.
fn learn_care(t: &mut Thread, item: &ItemRef, times: i32, who: &Value) -> LuaResult<()> {
    let tag = crate::item_tooltip::chr::static_field(t, "ItemTag", "NO_MAINTENANCE_XP");
    for (of, ask, args) in [(&item_value(item), "hasTag", vec![tag]), (who, "isShoving", vec![]), (who, "isDoStomp", vec![])] {
        if call_or(t, of, ask, &args, Value::Bool(false))?.truthy() {
            return Ok(());
        }
    }
    let mut amount = 2.0 * times as f32;
    let lower = lower_chance(item);
    if lower > 10 {
        amount *= 10.0 / lower as f32;
    }
    let perk = crate::item_tooltip::chr::static_field(t, "Perks", "Maintenance");
    let xp = call_or(t, who, "getXp", &[], Value::Nil)?;
    call_or(t, &xp, "AddXP", &[perk, Value::Num(f64::from(amount))], Value::Nil)?;
    Ok(())
}

/// The arguments the three checks share: skill, multiplier, care, equipped
/// and who does it, each with what it is when left out.
fn check_args(c: &NativeCall<'_>) -> (i32, f32, bool, bool, Value) {
    let or = |i: usize, d: bool| if c.nargs() > i { bool_arg(c, i) } else { d };
    let multiplier = if c.nargs() > 2 { num_arg(c, 2) as f32 } else { 1.0 };
    (if c.nargs() > 1 { int_arg(c, 1) } else { 0 }, multiplier, or(3, true), or(4, true), c.arg(5))
}

/// A condition as the same part of another maximum.
fn share_of(now: i32, max: i32, other_max: i32) -> i32 {
    if max == other_max { now } else { (other_max as f32 * (now as f32 / max as f32)) as i32 }
}

pub(super) fn register(thread: &mut Thread) {
    pz_inventory::edge::install_edge_reader(|item| {
        components::raw_sharpness(item).map(|raw| (components::sharpness(item), (raw + 1.0) / 2.0))
    });
    let b = &expose_class(thread, INVENTORY_ITEM_CLASS, Some(GAME_ENTITY_CLASS));
    type Check = fn(&mut Thread, &ItemRef, i32, f32, bool, bool, &Value) -> LuaResult<bool>;
    for (name, check) in [("damageCheck", damage_check as Check), ("sharpnessCheck", sharpness_check), ("headConditionCheck", head_check)] {
        b.method(name, move |c| {
            let (skill, multiplier, care, equipped, by) = check_args(c);
            let item = this(c)?;
            let hit = check(c.thread, &item, skill, multiplier, care, equipped, &by)?;
            Ok(c.push(hit))
        });
    }
    b.method("reduceCondition", |c| {
        let item = this(c)?;
        reduce_condition(c.thread, &item)?;
        Ok(0)
    });
    b.method("reduceHeadCondition", |c| {
        let item = this(c)?;
        lose_head_condition(c.thread, &item)?;
        Ok(0)
    });
    b.method("setHeadCondition", |c| {
        let (item, value) = (this(c)?, int_arg(c, 1));
        set_head_condition(c.thread, &item, value)?;
        Ok(0)
    });
    // `getMaintenanceMod()`, `(isEquipped)`, `(character)`, `(isEquipped,
    // character)`.
    b.method("getMaintenanceMod", |c| {
        let item = this(c)?;
        let (equipped, by) = match c.arg(1) {
            Value::Nil => (true, Value::Nil),
            Value::Bool(b) => (b, c.arg(2)),
            who => (false, who),
        };
        let level = maintenance(c.thread, &item, equipped, &by)?;
        Ok(c.push(level))
    });
    b.method("awardMaintenanceXP", |c| {
        let (item, times, who) = (this(c)?, int_arg(c, 1), c.arg(2));
        learn_care(c.thread, &item, times, &who)?;
        Ok(0)
    });
    b.method("getSharpness", |c| {
        let item = this(c)?;
        let v = components::sharpness(&item.borrow());
        Ok(c.push(f64::from(v)))
    });
    b.method("getSharpnessMultiplier", |c| {
        let item = this(c)?;
        let v = { let item = item.borrow(); if components::has_sharpness(&item) { (components::sharpness(&item) + 1.0) / 2.0 } else { 1.0 } };
        Ok(c.push(f64::from(v)))
    });
    b.method("getHeadCondition", |c| {
        let v = components::head_condition(&this(c)?.borrow());
        Ok(c.push(v))
    });
    b.method("getHeadConditionMax", |c| {
        let v = components::head_condition_max(&this(c)?.borrow());
        Ok(c.push(v))
    });
    b.method("getMaxSharpness", |c| {
        let item = this(c)?;
        let v = if components::has_sharpness(&item.borrow()) { components::max_sharpness(&item.borrow()).clamp(0.0, 1.0) } else { 1.0 };
        Ok(c.push(f64::from(v)))
    });
    b.method("getSharpnessIncrement", |c| {
        let item = this(c)?;
        let v = if components::has_sharpness(&item.borrow()) { 1.0 / item.borrow().condition_max.max(1) as f32 } else { 0.0 };
        Ok(c.push(f64::from(v)))
    });
    b.method("isDull", |c| {
        let item = this(c)?;
        let item = item.borrow();
        let v = components::has_sharpness(&item) && components::sharpness(&item) <= components::max_sharpness(&item).clamp(0.0, 1.0) / 3.0;
        Ok(c.push(v))
    });
    b.method("isDamaged", |c| {
        let v = { let item = this(c)?; let item = item.borrow(); item.condition < item.condition_max };
        Ok(c.push(v))
    });
    let host = crate::bind_world_object::host_error;
    b.method("setSharpness", move |c| {
        let (item, value) = (this(c)?, num_arg(c, 1) as f32);
        if components::has_sharpness(&item.borrow()) {
            components::set_sharpness(&item, value).map_err(host)?;
        }
        Ok(0)
    });
    b.method("applyMaxSharpness", move |c| {
        let item = this(c)?;
        if components::has_sharpness(&item.borrow()) {
            components::set_sharpness(&item, 1.0).map_err(host)?;
        }
        Ok(0)
    });
    // The head keeps the part of its life that the other item has left, and
    // its edge.
    b.method("setHeadConditionFromCondition", move |c| {
        let (item, other) = (this(c)?, item_arg(c, 1)?);
        if components::has_head_condition(&item.borrow()) {
            let (now, max) = { let o = other.borrow(); (o.condition, o.condition_max.max(1)) };
            let head = components::head_condition_max(&item.borrow());
            set_head_condition(c.thread, &item, share_of(now, max, head))?;
            copy_edge(&item, &other).map_err(host)?;
        }
        Ok(0)
    });
    b.method("setConditionFrom", move |c| {
        let (item, other) = (this(c)?, item_arg(c, 1)?);
        copy_edge(&item, &other).map_err(host)?;
        let (now, max, repaired) = { let o = other.borrow(); (o.condition, o.condition_max.max(1), o.have_been_repaired) };
        let mine = item.borrow().condition_max;
        quietly(c.thread, &item, share_of(now, max, mine))?;
        if mine != max {
            item.borrow_mut().have_been_repaired = repaired;
        }
        Ok(0)
    });
    b.method("setConditionFromHeadCondition", move |c| {
        let (item, other) = (this(c)?, item_arg(c, 1)?);
        if components::has_head_condition(&other.borrow()) {
            let (now, max) = { let o = other.borrow(); (components::head_condition(&o), components::head_condition_max(&o).max(1)) };
            let value = share_of(now, max, item.borrow().condition_max);
            quietly(c.thread, &item, value)?;
            copy_edge(&item, &other).map_err(host)?;
        }
        Ok(0)
    });
    b.method("getOnBreak", |c| {
        let v = { let item = this(c)?; let item = item.borrow(); item.template.on_break.clone() };
        Ok(c.push(v.map_or(Value::Nil, Value::from)))
    });
    b.method("onBreak", |c| {
        let item = this(c)?;
        let on_break_calls = item.borrow().template.on_break.iter().cloned().collect();
        worn_out(c.thread, &item, ConditionOutcome { on_break_calls, ..Default::default() })?;
        Ok(0)
    });
    b.method("setBroken", |c| {
        let (item, broken) = (this(c)?, bool_arg(c, 1));
        let out = item.borrow_mut().set_broken(broken, env().context());
        worn_out(c.thread, &item, out)?;
        Ok(0)
    });
    b.method("checkSyncItemFields", |_c| Ok(0));
    // `randomize…Condition()`: a weapon only when it is thrown.
    b.method("randomizeCondition", |c| {
        let item = this(c)?;
        randomize(c.thread, &item)?;
        Ok(0)
    });
    b.method("randomizeHeadCondition", |c| {
        let item = this(c)?;
        if components::has_head_condition(&item.borrow()) {
            some_condition(c.thread, &item)?;
        }
        Ok(0)
    });
    b.method("randomizeSharpness", move |c| {
        dull_a_little(&this(c)?).map_err(host)?;
        Ok(0)
    });
    b.method("randomizeGeneralCondition", move |c| {
        let item = this(c)?;
        randomize(c.thread, &item)?;
        if components::has_head_condition(&item.borrow()) {
            some_condition(c.thread, &item)?;
        }
        dull_a_little(&item).map_err(host)?;
        Ok(0)
    });
}

fn copy_edge(to: &ItemRef, from: &ItemRef) -> pz_entity::runtime_load::HostResult<()> {
    let edge = components::has_sharpness(&from.borrow()).then(|| components::sharpness(&from.borrow()));
    match edge {
        Some(edge) if components::has_sharpness(&to.borrow()) => components::set_sharpness(to, edge),
        _ => Ok(()),
    }
}

/// `setConditionNoSound(value)`.
pub(super) fn quietly(t: &mut Thread, item: &ItemRef, value: i32) -> LuaResult<()> {
    let e = env();
    let owner = e.owner(item);
    let out = item.borrow_mut().set_condition_no_sound(value, owner.as_ref(), e.context());
    worn_out(t, item, out)
}

fn some_condition(t: &mut Thread, item: &ItemRef) -> LuaResult<()> {
    let max = item.borrow().condition_max;
    quietly(t, item, pz_core::random::next(max + 1).max(1))
}

fn randomize(t: &mut Thread, item: &ItemRef) -> LuaResult<()> {
    let kept = matches!(item.borrow().kind, ItemKind::Weapon(_)) && script(item, |s| s.physics_object.is_none()).unwrap_or(true);
    if kept { Ok(()) } else { some_condition(t, item) }
}

fn dull_a_little(item: &ItemRef) -> pz_entity::runtime_load::HostResult<()> {
    if !components::has_sharpness(&item.borrow()) {
        return Ok(());
    }
    let max = components::max_sharpness(&item.borrow()).clamp(0.0, 1.0);
    components::set_sharpness(item, pz_core::random::next_float(0.0, max))
}
