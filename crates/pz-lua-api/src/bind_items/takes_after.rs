//! What one item takes after another: `copyConditionStatesFrom` and its
//! kind, what a food keeps when it is cut up or cooked into another, and
//! what a crafted item inherits from those it was made from (the recipe's
//! `Inherit*` flags).

use pz_inventory::item::{FoodData, ItemKind};
use pz_kahlua::{LuaResult, Thread, Value};
use pz_scripts::objects::entity::components::crafting::{InputFlag, OutputFlag};

use super::outcomes::{quietly, set_head_condition};
use super::{env, item_arg, item_value, this, ItemRef, INVENTORY_ITEM_CLASS};
use crate::bind_world_object::host_error;
use crate::expose::{bool_arg, expose_class, int_arg, num_arg};
use crate::item_tooltip::chr::{call_or, static_field};
use crate::item_tooltip::components;

const FOOD_CLASS: &str = "zombie.inventory.types.Food";
/// `offAgeMax` of a food that never spoils.
const NEVER_SPOILS: i32 = 1_000_000_000;

/// The same part of another maximum, rounded down.
fn share_of(now: i32, max: i32, other_max: i32) -> i32 {
    if max == other_max {
        now
    } else {
        (other_max as f32 * (now as f32 / max.max(1) as f32)) as i32
    }
}

/// `setSharpnessFrom(item)`.
pub(super) fn copy_edge(to: &ItemRef, from: &ItemRef) -> LuaResult<()> {
    let edge = components::has_sharpness(&from.borrow()).then(|| components::sharpness(&from.borrow()));
    match edge {
        Some(edge) if components::has_sharpness(&to.borrow()) => components::set_sharpness(to, edge).map_err(host_error),
        _ => Ok(()),
    }
}

/// `setHeadConditionFromCondition(item)`.
pub(super) fn head_from_condition(t: &mut Thread, to: &ItemRef, from: &ItemRef) -> LuaResult<()> {
    if !components::has_head_condition(&to.borrow()) {
        return Ok(());
    }
    let (now, max) = { let o = from.borrow(); (o.condition, o.condition_max) };
    let head = components::head_condition_max(&to.borrow());
    set_head_condition(t, to, share_of(now, max, head))?;
    copy_edge(to, from)
}

/// `setConditionFrom(item)`.
pub(super) fn condition_from(t: &mut Thread, to: &ItemRef, from: &ItemRef) -> LuaResult<()> {
    copy_edge(to, from)?;
    let (now, max, repaired) = { let o = from.borrow(); (o.condition, o.condition_max, o.have_been_repaired) };
    let mine = to.borrow().condition_max;
    quietly(t, to, share_of(now, max, mine))?;
    if mine != max {
        to.borrow_mut().have_been_repaired = repaired;
    }
    Ok(())
}

/// `setConditionFromHeadCondition(item)`.
pub(super) fn condition_from_head(t: &mut Thread, to: &ItemRef, from: &ItemRef) -> LuaResult<()> {
    if !components::has_head_condition(&from.borrow()) {
        return Ok(());
    }
    let (now, max) = { let o = from.borrow(); (components::head_condition(&o), components::head_condition_max(&o)) };
    let mine = to.borrow().condition_max;
    quietly(t, to, share_of(now, max, mine))?;
    copy_edge(to, from)
}

/// `setTimesHeadRepaired(times)`.
fn set_times_head_repaired(item: &ItemRef, times: i32) -> LuaResult<()> {
    if components::has_times_head_repaired(&item.borrow()) {
        components::set_times_head_repaired(item, times).map_err(host_error)
    } else {
        item.borrow_mut().have_been_repaired = times;
        Ok(())
    }
}

/// `setCurrentUsesFrom(item)`: the same part of what it holds when full.
fn uses_from(to: &ItemRef, from: &ItemRef) {
    let left = { let o = from.borrow(); o.get_current_uses() as f32 / o.get_max_uses() as f32 };
    set_uses(to, |max| (left * max as f32) as i32);
}

fn set_uses(item: &ItemRef, uses: impl FnOnce(i32) -> i32) {
    let e = env();
    let mut i = item.borrow_mut();
    let uses = uses(i.get_max_uses());
    i.set_current_uses_with(uses, Some(e.context()));
}

/// `copyClothing(item)`: the game's own Lua function, for two garments.
pub(crate) fn copy_clothing(t: &mut Thread, to: &ItemRef, from: &ItemRef) -> LuaResult<bool> {
    let (to, from) = (item_value(to), item_value(from));
    for v in [&to, &from] {
        if call_or(t, v, "getClothingItem", &[], Value::Nil)?.is_nil() {
            return Ok(false);
        }
    }
    let copy = crate::bind_item_container::function_object(t, "copyClothingItem");
    if !copy.is_nil() {
        crate::global_objects::pcall_logged(t, &copy, &[from, to]);
    }
    Ok(true)
}

/// `copyConditionStatesFrom(item)`.
pub(crate) fn condition_states_from(t: &mut Thread, to: &ItemRef, from: &ItemRef) -> LuaResult<()> {
    if copy_clothing(t, to, from)? {
        return Ok(());
    }
    let marks = from.borrow().mod_data_own_entries().map_err(|e| pz_kahlua::LuaError::runtime(format!("{e:?}")))?;
    for (key, value) in marks {
        if let Some(key) = key.as_str().filter(|k| k.starts_with("condition:")) {
            to.borrow_mut()
                .set_mod_data_value(key, Some(value.clone()))
                .map_err(|e| pz_kahlua::LuaError::runtime(format!("{e:?}")))?;
        }
    }
    condition_from(t, to, from)?;
    let (repaired, favorite) = { let o = from.borrow(); (o.have_been_repaired, o.favorite) };
    to.borrow_mut().have_been_repaired = repaired;
    if components::has_head_condition(&to.borrow()) {
        let times = components::times_head_repaired(&from.borrow());
        set_times_head_repaired(to, times)?;
        head_from_condition(t, to, from)?;
    }
    copy_edge(to, from)?;
    to.borrow_mut().favorite = favorite;
    let (new, old) = (item_value(to), item_value(from));
    let blood = call_or(t, &old, "getBloodLevel", &[], Value::Num(0.0))?;
    call_or(t, &new, "setBloodLevel", &[blood], Value::Nil)?;
    let drainable = pz_inventory::template::ItemClass::Drainable;
    if to.borrow().template.class == drainable && from.borrow().template.class == drainable {
        let left = from.borrow().get_current_uses_float();
        let e = env();
        to.borrow_mut().set_current_uses_float(left, Some(e.context()));
    }
    Ok(())
}

fn change_food(item: &ItemRef, change: impl FnOnce(&mut FoodData)) {
    if let ItemKind::Food(f) = &mut item.borrow_mut().kind {
        change(f);
    }
}

fn food_of(item: &ItemRef) -> Option<FoodData> {
    match &item.borrow().kind {
        ItemKind::Food(f) => Some((**f).clone()),
        _ => None,
    }
}

/// `copyNutritionFromRatio(food, ratio)`: read as the player would find them
/// (what is burnt or stale already counts), written as the food's own.
fn nutrition_from(t: &mut Thread, to: &ItemRef, from: &ItemRef, ratio: f32) -> LuaResult<()> {
    let (new, old) = (item_value(to), item_value(from));
    for what in
        ["BaseHunger", "HungChange", "Carbohydrates", "Lipids", "Proteins", "Calories", "UnhappyChange", "ThirstChange", "BoredomChange"]
    {
        let v = call_or(t, &old, &format!("get{what}"), &[], Value::Num(0.0))?.as_num().unwrap_or(0.0) as f32;
        call_or(t, &new, &format!("set{what}"), &[Value::Num(f64::from(v * ratio))], Value::Nil)?;
    }
    Ok(())
}

/// `copyFrozenFrom(food)`.
fn frozen_from(to: &ItemRef, from: &FoodData) {
    change_food(to, |f| {
        if f.can_be_frozen {
            (f.freezing_time, f.frozen) = (from.freezing_time, from.frozen);
        }
    });
}

fn minutes_to_burn(item: &ItemRef) -> f32 {
    item.borrow().template.script.as_ref().map_or(120.0, |s| s.0.borrow().minutes_to_burn as f32)
}

/// `copyCookedBurntFrom(food)`: as far into its own cooking as the other was.
fn cooked_from(to: &ItemRef, from: &ItemRef) -> LuaResult<()> {
    let Some(old) = food_of(from) else { return Ok(()) };
    let Some(FoodData { minutes_to_cook: cook, .. }) = food_of(to) else { return Ok(()) };
    let burn = minutes_to_burn(to);
    let (old_cook, old_burn) = (old.minutes_to_cook, minutes_to_burn(from));
    let is_cooked = old.cooked && !old.burnt;
    let time = cook * (old.cooking_time / if old.burnt { old_burn } else { old_cook });
    change_food(to, |f| {
        if old.burnt || is_cooked {
            let done = if old.burnt { burn } else { cook };
            f.burnt |= old.burnt;
            f.cooked |= is_cooked;
            f.cooked_in_microwave |= old.cooked_in_microwave;
            f.cooking_time = if time >= done { time } else { f.cooking_time.max(done) };
        } else if old.cooking_time > 0.0 && time < cook {
            f.cooking_time = time;
        }
    });
    Ok(())
}

/// `copyAgeFrom(food)`: as far into its own life as the other was, stale or
/// rotten as it was.
fn age_from(to: &ItemRef, from: &FoodData) {
    let (stale, rotten) = (from.off_age as f32, from.off_age_max as f32);
    change_food(to, |f| {
        if f.off_age_max == NEVER_SPOILS || from.age <= 0.0 {
            return;
        }
        let (mine_stale, mine_rotten) = (f.off_age as f32, f.off_age_max as f32);
        let (age, holds) = if from.age >= rotten {
            let age = mine_rotten * (from.age / rotten);
            (age, age >= mine_rotten)
        } else {
            let age = mine_stale * (from.age / stale);
            (age, (age >= mine_stale) == (from.age >= stale))
        };
        if holds {
            f.age = age;
        }
    });
}

/// `copyPoisonFrom(food)`.
fn poison_from(to: &ItemRef, from: &FoodData) {
    change_food(to, |f| {
        f.tainted |= from.tainted;
        if from.poison_detection_level > -1 {
            f.poison_detection_level = from.poison_detection_level;
        }
        if from.poison_power > 0 {
            f.poison_power = from.poison_power;
        }
    });
}

/// `copyExtraItems(food)`.
fn extras_from(t: &mut Thread, to: &ItemRef, from: &ItemRef) -> LuaResult<()> {
    let (new, old) = (item_value(to), item_value(from));
    if call_or(t, &old, "haveExtraItems", &[], Value::Bool(false))?.truthy() {
        let list = call_or(t, &old, "getExtraItems", &[], Value::Nil)?;
        let names = match &list {
            Value::Object(o) => o.as_any().downcast_ref::<crate::bind_java_util::JavaList>().map(|l| l.snapshot()),
            _ => None,
        };
        for name in names.unwrap_or_default() {
            call_or(t, &new, "addExtraItem", &[name], Value::Nil)?;
        }
    }
    if let Some(spices) = food_of(from).and_then(|f| f.spices).filter(|s| !s.is_empty()) {
        change_food(to, |f| f.spices = Some(spices));
    }
    Ok(())
}

/// `copyFoodFromSplit(food, split)`.
fn food_from(t: &mut Thread, to: &ItemRef, from: &ItemRef, split: i32) -> LuaResult<()> {
    let Some(old) = food_of(from) else { return Ok(()) };
    nutrition_from(t, to, from, 1.0 / split as f32)?;
    frozen_from(to, &old);
    cooked_from(to, from)?;
    change_food(to, |f| f.heat = old.heat);
    poison_from(to, &old);
    age_from(to, &old);
    extras_from(t, to, from)
}

/// `inheritAmmunition(weapon)`.
fn ammunition_from(to: &ItemRef, from: &ItemRef) {
    let old = from.borrow();
    let mut new = to.borrow_mut();
    let new = &mut *new;
    let chambers = old.template.have_chamber && new.template.have_chamber;
    let magazines = old.template.magazine_type.is_some() && new.template.magazine_type.is_some();
    let (ItemKind::Weapon(n), ItemKind::Weapon(o)) = (&mut new.kind, &old.kind) else { return };
    n.is_jammed = o.is_jammed;
    if chambers {
        (n.round_chambered, n.spent_round_chambered) = (o.round_chambered, o.spent_round_chambered);
    }
    if magazines {
        n.contains_clip = o.contains_clip;
    }
    n.fire_mode = o.fire_mode.clone();
    new.current_ammo_count = old.current_ammo_count;
}

/// What an item made by a recipe takes after `from`, the first of those it
/// was made from whose line has the flag. `split` is how many the recipe's
/// line makes.
pub(crate) fn inherit(
    t: &mut Thread,
    player: &Value,
    new: &ItemRef,
    from: &ItemRef,
    flag: InputFlag,
    split: i32,
) -> LuaResult<()> {
    if std::rc::Rc::ptr_eq(new, from) {
        return Ok(());
    }
    let (n, o) = (item_value(new), item_value(from));
    match flag {
        InputFlag::InheritColor => {
            let color = call_or(t, &o, "getColor", &[], Value::Nil)?;
            for (get, set) in
                [("getRedFloat", "setColorRed"), ("getGreenFloat", "setColorGreen"), ("getBlueFloat", "setColorBlue")]
            {
                let v = call_or(t, &color, get, &[], Value::Num(1.0))?;
                call_or(t, &n, set, &[v], Value::Nil)?;
            }
            call_or(t, &n, "setColor", &[color], Value::Nil)?;
            new.borrow_mut().custom_color = true;
        }
        InputFlag::InheritModelVariation => {
            let model = from.borrow().model_index;
            new.borrow_mut().model_index = model;
            let (mine, other) = (call_or(t, &n, "getVisual", &[], Value::Nil)?, call_or(t, &o, "getVisual", &[], Value::Nil)?);
            if !mine.is_nil() && !other.is_nil() {
                let choice = call_or(t, &other, "getTextureChoice", &[], Value::Num(-1.0))?;
                call_or(t, &mine, "setTextureChoice", &[choice], Value::Nil)?;
            }
            call_or(t, &n, "synchWithVisual", &[], Value::Nil)?;
        }
        InputFlag::InheritCondition => {
            let keeps_own = static_field(t, "ItemTag", "DONT_INHERIT_CONDITION");
            if !call_or(t, &n, "hasTag", &[keeps_own], Value::Bool(false))?.truthy() {
                condition_from(t, new, from)?;
                let repaired = from.borrow().have_been_repaired;
                new.borrow_mut().have_been_repaired = repaired;
            }
        }
        // The head of a tool put on a handle.
        InputFlag::IsHeadPart => {
            if components::has_head_condition(&new.borrow()) {
                head_from_condition(t, new, from)?;
                let times = from.borrow().have_been_repaired;
                set_times_head_repaired(new, times)?;
            }
        }
        // A tool taken apart, or put on another handle.
        InputFlag::InheritHeadCondition => {
            if components::has_head_condition(&new.borrow()) {
                let head = components::head_condition(&from.borrow());
                set_head_condition(t, new, head)?;
                copy_edge(new, from)?;
            } else {
                condition_from_head(t, new, from)?;
            }
            let times = components::times_head_repaired(&from.borrow());
            new.borrow_mut().have_been_repaired = times;
        }
        InputFlag::InheritSharpness => copy_edge(new, from)?,
        InputFlag::InheritEquipped => {
            for (is, set) in [("isPrimaryHandItem", "setPrimaryHandItem"), ("isSecondaryHandItem", "setSecondaryHandItem")] {
                if call_or(t, player, is, &[o.clone()], Value::Bool(false))?.truthy() {
                    call_or(t, player, set, &[n.clone()], Value::Nil)?;
                }
            }
        }
        InputFlag::InheritUses => {
            if matches!(new.borrow().kind, ItemKind::Radio(..)) {
                let device = call_or(t, &n, "getDeviceData", &[], Value::Nil)?;
                let left = new.borrow().get_current_uses_float();
                call_or(t, &device, "setPower", &[Value::Num(f64::from(left))], Value::Nil)?;
                call_or(t, &device, "setHasBattery", &[Value::Bool(true)], Value::Nil)?;
            } else {
                uses_from(new, from);
            }
        }
        InputFlag::InheritUsesAndEmpty => {
            uses_from(new, from);
            let e = env();
            from.borrow_mut().set_current_uses_float(0.0, Some(e.context()));
            // The battery out of a radio.
            if matches!(from.borrow().kind, ItemKind::Radio(..)) {
                let device = call_or(t, &o, "getDeviceData", &[], Value::Nil)?;
                let power = call_or(t, &device, "getPower", &[], Value::Num(0.0))?.as_num().unwrap_or(0.0) as f32;
                set_uses(new, |max| (max as f32 * power) as i32);
                call_or(t, &device, "setPower", &[Value::Num(0.0)], Value::Nil)?;
                call_or(t, &device, "setHasBattery", &[Value::Bool(false)], Value::Nil)?;
                call_or(t, &device, "setIsTurnedOn", &[Value::Bool(false)], Value::Nil)?;
            }
        }
        InputFlag::InheritFavorite => {
            let favorite = from.borrow().favorite;
            new.borrow_mut().favorite = favorite;
        }
        InputFlag::InheritAmmunition => ammunition_from(new, from),
        InputFlag::CopyClothing => {
            copy_clothing(t, new, from)?;
        }
        InputFlag::InheritWeight => {
            for (get, set) in [("getWeight", "setWeight"), ("getActualWeight", "setActualWeight")] {
                let v = call_or(t, &o, get, &[], Value::Num(0.0))?.as_num().unwrap_or(0.0) as f32;
                call_or(t, &n, set, &[Value::Num(f64::from(v / 2.0))], Value::Nil)?;
            }
        }
        InputFlag::InheritName => {
            let name = call_or(t, &o, "getDisplayName", &[], Value::Nil)?;
            call_or(t, &n, "setName", &[name], Value::Nil)?;
            new.borrow_mut().custom_name = true;
        }
        InputFlag::InheritFood => food_from(t, new, from, split)?,
        InputFlag::InheritCooked => cooked_from(new, from)?,
        InputFlag::InheritFreezingTime => {
            if let Some(old) = food_of(from) {
                frozen_from(new, &old);
            }
        }
        InputFlag::InheritFoodAge => {
            if let Some(old) = food_of(from) {
                age_from(new, &old);
            }
        }
        _ => {}
    }
    Ok(())
}

/// How a recipe's line wants the item it makes, before it takes after
/// anything.
pub(crate) fn as_made(t: &mut Thread, player: &Value, item: &ItemRef, flag: OutputFlag) -> LuaResult<()> {
    match flag {
        OutputFlag::IsBlunt if components::has_sharpness(&item.borrow()) => {
            components::set_sharpness(item, 0.0).map_err(host_error)?;
        }
        OutputFlag::HasOneUse => set_uses(item, |_| 1),
        // What is lit starts empty too: it takes the uses of what it was.
        OutputFlag::HasNoUses | OutputFlag::SetActivated => set_uses(item, |_| 0),
        OutputFlag::EquipSecondary => {
            let first = call_or(t, player, "getPrimaryHandItem", &[], Value::Nil)?;
            let second = call_or(t, player, "getSecondaryHandItem", &[], Value::Nil)?;
            if first.raw_equals(&second) {
                call_or(t, player, "setPrimaryHandItem", &[Value::Nil], Value::Nil)?;
            }
            call_or(t, player, "setSecondaryHandItem", &[item_value(item)], Value::Nil)?;
        }
        // The rest is about the liquid inside, which its own code has seen to.
        _ => {}
    }
    Ok(())
}

pub(super) fn register(thread: &mut Thread) {
    let b = &expose_class(thread, INVENTORY_ITEM_CLASS, None);
    type Copy = fn(&mut Thread, &ItemRef, &ItemRef) -> LuaResult<()>;
    let both: [(&'static str, Copy); 8] = [
        ("setHeadConditionFromCondition", head_from_condition),
        ("setConditionFrom", condition_from),
        ("setConditionFromHeadCondition", condition_from_head),
        ("copyConditionStatesFrom", condition_states_from),
        ("setSharpnessFrom", |_, to, from| copy_edge(to, from)),
        ("copyClothing", |t, to, from| copy_clothing(t, to, from).map(|_| ())),
        ("setCurrentUsesFrom", |_, to, from| {
            uses_from(to, from);
            Ok(())
        }),
        ("inheritAmmunition", |_, to, from| {
            ammunition_from(to, from);
            Ok(())
        }),
    ];
    for (name, copy) in both {
        b.method(name, move |c| {
            let to = this(c)?;
            if !c.arg(1).is_nil() {
                let from = item_arg(c, 1)?;
                copy(c.thread, &to, &from)?;
            }
            Ok(0)
        });
    }
    b.method("getTimesHeadRepaired", |c| {
        let times = components::times_head_repaired(&this(c)?.borrow());
        Ok(c.push(times))
    });
    b.method("setTimesHeadRepaired", |c| {
        let times = int_arg(c, 1);
        set_times_head_repaired(&this(c)?, times)?;
        Ok(0)
    });
    b.method("getTimesRepaired", |c| {
        let times = this(c)?.borrow().have_been_repaired;
        Ok(c.push(times))
    });
    for name in ["setTimesRepaired", "setHaveBeenRepaired"] {
        b.method(name, |c| {
            let times = int_arg(c, 1);
            this(c)?.borrow_mut().have_been_repaired = times;
            Ok(0)
        });
    }
    b.method("setModelIndex", |c| {
        let model = int_arg(c, 1);
        this(c)?.borrow_mut().model_index = model;
        Ok(0)
    });

    let b = &expose_class(thread, FOOD_CLASS, Some(INVENTORY_ITEM_CLASS));
    let foods: [(&'static str, Copy); 8] = [
        ("copyFoodFrom", |t, to, from| food_from(t, to, from, 1)),
        ("copyNutritionFrom", |t, to, from| nutrition_from(t, to, from, 1.0)),
        ("copyCookedBurntFrom", |_, to, from| cooked_from(to, from)),
        ("copyExtraItems", extras_from),
        ("copyFrozenFrom", |_, to, from| {
            food_of(from).iter().for_each(|f| frozen_from(to, f));
            Ok(())
        }),
        ("copyAgeFrom", |_, to, from| {
            food_of(from).iter().for_each(|f| age_from(to, f));
            Ok(())
        }),
        ("copyPoisonFrom", |_, to, from| {
            food_of(from).iter().for_each(|f| poison_from(to, f));
            Ok(())
        }),
        ("copyTemperatureFrom", |_, to, from| {
            food_of(from).iter().for_each(|old| change_food(to, |f| f.heat = old.heat));
            Ok(())
        }),
    ];
    for (name, copy) in foods {
        b.method(name, move |c| {
            let (to, from) = (this(c)?, item_arg(c, 1)?);
            copy(c.thread, &to, &from)?;
            Ok(0)
        });
    }
    b.method("copyFoodFromSplit", |c| {
        let (to, from, split) = (this(c)?, item_arg(c, 1)?, int_arg(c, 2));
        food_from(c.thread, &to, &from, split)?;
        Ok(0)
    });
    type Mark = fn(&mut FoodData, bool);
    let marks: [(&'static str, Mark); 3] = [
        ("setFrozen", |f, v| f.frozen = v),
        ("setTainted", |f, v| f.tainted = v),
        ("setCookedInMicrowave", |f, v| f.cooked_in_microwave = v),
    ];
    for (name, mark) in marks {
        b.method(name, move |c| {
            let v = bool_arg(c, 1);
            change_food(&this(c)?, |f| mark(f, v));
            Ok(0)
        });
    }
    // What is marked as done has been on the fire for as long as it takes.
    b.method("setCooked", |c| {
        let v = bool_arg(c, 1);
        change_food(&this(c)?, |f| {
            f.cooked = v;
            if v {
                f.cooking_time = f.cooking_time.max(f.minutes_to_cook);
            }
        });
        Ok(0)
    });
    b.method("setBurnt", |c| {
        let (item, v) = (this(c)?, bool_arg(c, 1));
        let minutes = minutes_to_burn(&item);
        change_food(&item, |f| {
            f.burnt = v;
            if v {
                f.cooking_time = f.cooking_time.max(minutes);
            }
        });
        Ok(0)
    });
    b.method("getMinutesToCook", |c| {
        let minutes = food_of(&this(c)?).map_or(60.0, |f| f.minutes_to_cook);
        Ok(c.push(f64::from(minutes)))
    });
    b.method("getMinutesToBurn", |c| {
        let minutes = minutes_to_burn(&this(c)?);
        Ok(c.push(f64::from(minutes)))
    });
    b.method("setCookingTime", |c| {
        let v = num_arg(c, 1) as f32;
        change_food(&this(c)?, |f| f.cooking_time = v);
        Ok(0)
    });
}

#[cfg(test)]
mod tests;
