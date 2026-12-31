//! What becomes of an item because of where it turned up: food that has been
//! in a cupboard since it all began, clothes out of the washer, guns the way
//! people left them, things out of the rubbish or gnawed by the rats.

use pz_inventory::item::FoodData;
use pz_inventory::shared::{container_of, outermost_container_of, ContainerRef, ItemRef};
use pz_inventory::{InventoryItem, ItemKind};
use pz_kahlua::{LuaResult, Thread, Value};
use pz_scripts::objects::items::Item;

use super::outcomes::quietly;
use super::{env, item_value, this, INVENTORY_ITEM_CLASS};
use crate::expose::{expose_class, int_arg};
use crate::item_tooltip::chr::call_or;
use crate::item_tooltip::components;

pub(crate) mod tag {
    pub const SHOW_CONDITION: &str = "base:showcondition";
    pub const LESS_FULL: &str = "base:lessfull";
    pub const NEVER_EMPTY: &str = "base:neverempty";
    pub const BAGS_FILL_EXCEPTION: &str = "base:bagsfillexception";
    pub const ALWAYS_HAS_STUFF: &str = "base:alwayshasstuff";
    pub const SPAWN_COOKED: &str = "base:spawncooked";
    pub const SPAWN_FULL_UNLESS_LAUNDRY: &str = "base:spawnfullunlesslaundry";
    pub const REGIONAL: &str = "base:regional";
    pub const VERMIN: &str = "base:vermin";
    pub const BUILDING_KEY: &str = "base:buildingkey";
    pub const CAR_KEY: &str = "base:carkey";
}

/// Never goes off.
const KEEPS: i32 = 1_000_000_000;
/// `BloodBodyPartType.MAX`.
const PARTS: usize = 18;

/// `Rand.Next(100) < percent`.
pub(crate) fn chance(percent: i32) -> bool {
    pz_core::random::next(100) < percent
}

fn one_in(n: i32) -> bool {
    pz_core::random::next(n) == 0
}

/// `Rand.Next(from, to)`.
pub(crate) fn between(from: i32, to: i32) -> i32 {
    pz_core::random::next_range(from, to)
}

pub(crate) fn script<R>(item: &ItemRef, f: impl FnOnce(&Item) -> R) -> Option<R> {
    item.borrow().template.script.as_ref().map(|s| f(&s.0.borrow()))
}

pub(crate) fn has_tag(item: &ItemRef, tag: &str) -> bool {
    item.borrow().has_tag(tag)
}

fn food_of<R>(item: &ItemRef, f: impl FnOnce(&mut FoodData) -> R) -> Option<R> {
    match &mut item.borrow_mut().kind {
        ItemKind::Food(food) => Some(f(food)),
        _ => None,
    }
}

pub(crate) fn is_food(item: &ItemRef) -> bool {
    matches!(item.borrow().kind, ItemKind::Food(_))
}

pub(crate) fn is_weapon(item: &ItemRef) -> bool {
    matches!(item.borrow().kind, ItemKind::Weapon(_))
}

pub(crate) fn is_drainable(item: &ItemRef) -> bool {
    item.borrow().template.class == pz_inventory::ItemClass::Drainable
}

pub(crate) fn is_clothing(item: &InventoryItem) -> bool {
    matches!(item.kind, ItemKind::Clothing(_) | ItemKind::AlarmClockClothing(..))
}

/// `Food.setAutoAge()`: as old as the world is, except for the days a fridge
/// or a freezer had current.
pub(crate) fn auto_age(t: &mut Thread, item: &ItemRef) -> LuaResult<()> {
    if !is_food(item) {
        return Ok(());
    }
    let outer = outermost_container_of(item);
    let days = crate::bind_climate::world_age_days_since_begin() as f32;
    let option = |name: &str| crate::bind_sandbox::current_int(name).unwrap_or(3);
    let mut older = days;
    let fridge = crate::bind_item_age::in_fridge(t, outer.as_ref())?;
    if fridge || crate::bind_item_age::in_freezer(t, outer.as_ref())? {
        let shut = option("ElecShutModifier");
        if shut > -1 {
            let powered = (shut as f32).min(days);
            let freezes = food_of(item, |f| f.can_be_frozen).unwrap_or(false);
            if !fridge && freezes {
                let (kept, left) = frozen_for(days, powered);
                older = days - kept;
                food_of(item, |f| f.set_freezing_time(left));
            } else {
                older = days - powered + powered * pz_inventory::food_age::fridge_factor(option("FridgeFactor"));
            }
        }
    }
    let speed = pz_inventory::food_age::food_rot_speed(option("FoodRotSpeed"));
    let hours = crate::bind_climate::shared_game_time().borrow().world_age_hours() as f32;
    let heat = match &outer {
        Some(c) => Some(crate::bind_item_container::temperature(t, c)?),
        None => None,
    };
    food_of(item, |f| {
        f.age = older * speed;
        f.last_aged = hours;
        f.last_frozen_update = hours;
        if let Some(heat) = heat {
            f.heat = heat;
        }
    });
    Ok(())
}

/// How many days something in a freezer has been frozen, when there was
/// current for `powered` of the world's `days`, and how frozen it still is.
fn frozen_for(days: f32, powered: f32) -> (f32, f32) {
    if days <= powered {
        return (powered, 100.0);
    }
    let minutes = crate::bind_climate::shared_game_time().borrow().minutes_per_day;
    // How much of it melts in an hour.
    let melts = 0.0096 * (1440.0 / minutes * 60.0 * 5.0);
    let off = (days - powered) * 24.0;
    let left = 100.0 - melts * off;
    if left > 0.0 {
        (powered + off / 24.0, left)
    } else {
        (powered + 100.0 / melts / 24.0, 0.0)
    }
}

/// `DrainableComboItem.randomizeUses()`.
pub(crate) fn randomize_uses(item: &ItemRef) {
    let most = item.borrow().get_max_uses();
    if !is_drainable(item) || most == 1 {
        return;
    }
    let mut left = pz_core::random::next(most) + 1;
    if has_tag(item, tag::LESS_FULL) {
        left = left.min(pz_core::random::next(most) + 1);
    }
    if left > 0 && left <= most {
        set_uses(item, left);
    }
}

pub(crate) fn set_uses(item: &ItemRef, uses: i32) {
    let e = env();
    item.borrow_mut().set_current_uses_with(uses, Some(e.context()));
}

/// `getMaxAmmo()`.
fn most_rounds(item: &ItemRef) -> i32 {
    let own = item.borrow().template.max_ammo;
    own.unwrap_or_else(|| script(item, |s| s.max_ammo).unwrap_or(0))
}

/// `HandWeapon.getMagazineType()`, if it takes one.
fn magazine_of(weapon: &ItemRef) -> Option<String> {
    weapon.borrow().template.magazine_type.clone().filter(|m| !m.trim().is_empty())
}

fn rounds(item: &ItemRef, n: i32) {
    item.borrow_mut().set_current_ammo_count(n);
}

fn chambered(weapon: &ItemRef) {
    let have = weapon.borrow().template.have_chamber;
    if have {
        weapon.borrow_mut().set_round_chambered(true, have);
    }
}

fn clip_in(weapon: &ItemRef) {
    if magazine_of(weapon).is_some() {
        weapon.borrow_mut().set_contains_clip(true);
    }
}

/// `HandWeapon.randomizeFirearmAsLoot()`: a gun with its magazine in or next
/// to it, more or less loaded, and at times with its ammunition.
pub(crate) fn firearm(t: &mut Thread, weapon: &ItemRef) -> LuaResult<()> {
    let magazine = magazine_of(weapon);
    let difficulty = crate::bind_core::shared_core().borrow().get_option_reload_difficulty();
    let bag = container_of(weapon);
    let mut box_chance = 30;
    if let Some(kind) = magazine.as_deref().filter(|_| difficulty > 1 && chance(90)) {
        if one_in(3) {
            let clip = match &bag {
                Some(bag) => crate::bind_item_picker::spawn_item(t, bag, kind)?,
                None => None,
            };
            if let Some(clip) = clip {
                let most = most_rounds(&clip);
                if one_in(5) {
                    rounds(&clip, between(1, most));
                }
                if !one_in(5) {
                    rounds(&clip, most);
                }
            }
        } else {
            clip_in(weapon);
            if one_in(6) {
                rounds(weapon, between(1, most_rounds(weapon)));
            } else {
                box_chance = between(60, 100);
            }
        }
        if one_in(5) {
            chambered(weapon);
        }
    }
    if difficulty == 1 || magazine.is_none() && chance(30) {
        rounds(weapon, between(1, most_rounds(weapon)));
        chambered(weapon);
    }
    let Some(bag) = bag else { return Ok(()) };
    let Some(boxed) = ammo_box(weapon) else { return Ok(()) };
    if chance(box_chance) {
        crate::bind_item_picker::spawn_item(t, &bag, &boxed)?;
    } else if chance(50) {
        let kind = call_or(t, &item_value(weapon), "getAmmoType", &[], Value::Nil)?;
        let round = call_or(t, &kind, "getItemKey", &[], Value::Nil)?;
        if let Some(round) = round.as_str().map(str::to_string) {
            for _ in 0..between(1, 5) {
                crate::bind_item_container::add_item_type(t, &bag, &round)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn ammo_box(weapon: &ItemRef) -> Option<String> {
    script(weapon, |s| s.ammo_box.clone()).flatten().filter(|s| !s.is_empty())
}

/// A gun somebody has just been using: a few rounds less than it takes.
pub(crate) fn load(weapon: &ItemRef) {
    let most = most_rounds(weapon);
    rounds(weapon, between((most - 8).max(0), (most - 2).max(1)));
    clip_in(weapon);
    chambered(weapon);
}

/// `HandWeapon.randomizeBullets()`: how many it has in the end.
pub(crate) fn bullets(weapon: &ItemRef) -> i32 {
    if weapon.borrow().is_ranged() && !one_in(4) {
        let most = most_rounds(weapon);
        rounds(weapon, between(most - 2, most));
        clip_in(weapon);
        chambered(weapon);
    }
    weapon.borrow().current_ammo_count
}

/// `doGunStorageContainer`: a gun in its rack, with its magazines and boxes.
pub(crate) fn gun_rack(t: &mut Thread, weapon: &ItemRef, bag: &ContainerRef, no_ammo: bool) -> LuaResult<()> {
    let magazine = magazine_of(weapon);
    let clips = if magazine.is_some() { between(1, between(2, 4)) } else { 0 };
    let boxed = ammo_box(weapon);
    let boxes = if boxed.is_some() { between(0, between(1, 3)) } else { 0 };
    for _ in 0..clips {
        let kind = magazine.as_deref().unwrap_or_default();
        if let Some(clip) = crate::bind_item_picker::spawn_item(t, bag, kind)? {
            if !no_ammo {
                let most = most_rounds(&clip);
                rounds(&clip, most);
            }
        }
    }
    for _ in 0..boxes {
        crate::bind_item_picker::spawn_item(t, bag, boxed.as_deref().unwrap_or_default())?;
    }
    if !no_ammo {
        weapon.borrow_mut().set_contains_clip(magazine.is_some());
        let most = most_rounds(weapon);
        rounds(weapon, most);
    }
    Ok(())
}

/// Where a garment can get dirty or torn.
fn covered(item: &ItemRef) -> Vec<usize> {
    let e = env();
    let parts = e.context().assets().and_then(|a| item.borrow().get_covered_parts(a));
    parts.unwrap_or_default()
}

fn recount(item: &ItemRef) {
    let e = env();
    if let Some(a) = e.context().assets() {
        item.borrow_mut().calc_total_blood_and_dirt(a);
    }
}

/// `addRandomDirt()` or `addRandomBlood()`.
fn stain(item: &ItemRef, parts: &[usize], blood: bool) {
    if parts.is_empty() {
        return;
    }
    let part = parts[pz_core::random::next(parts.len() as i32) as usize];
    let much = (pz_core::random::next(100) + 1) as f32 / 100.0;
    if let Some(v) = &mut item.borrow_mut().visual {
        if blood {
            v.set_blood(part, much, PARTS);
        } else {
            v.set_dirt(part, much, PARTS);
        }
    }
    recount(item);
}

fn can_have_holes(item: &ItemRef) -> bool {
    item.borrow().template.can_have_holes
}

/// `addRandomHole()`.
fn tear(t: &mut Thread, item: &ItemRef, parts: &[usize]) -> LuaResult<()> {
    if parts.is_empty() || !can_have_holes(item) {
        return Ok(());
    }
    let part = parts[pz_core::random::next(parts.len() as i32) as usize];
    let torn = match &mut item.borrow_mut().visual {
        Some(v) if v.get_hole(part) <= 0.0 => {
            v.set_hole(part, PARTS);
            true
        }
        _ => false,
    };
    let (condition, loss) = {
        let i = item.borrow();
        (i.condition, super::deeds::loss_per_hole(&i))
    };
    quietly(t, item, condition - if torn { loss } else { 0 })
}

/// `Clothing.randomizeCondition(wet, dirt, blood, holes)`: the chance of
/// each, out of a hundred.
pub(crate) fn clothes(t: &mut Thread, item: &ItemRef, wet: i32, dirt: i32, blood: i32, holes: i32) -> LuaResult<()> {
    if !is_clothing(&item.borrow()) || item.borrow().template.cosmetic {
        return Ok(());
    }
    if chance(wet) {
        let how = between(0, 100) as f32;
        item.borrow_mut().set_wetness(how);
    }
    let parts = covered(item);
    if parts.is_empty() {
        return Ok(());
    }
    for (likely, blood) in [(dirt, false), (blood, true)] {
        if chance(likely) {
            for _ in 0..parts.len() {
                stain(item, &parts, blood);
            }
        }
    }
    if chance(holes) {
        if can_have_holes(item) {
            for _ in 0..pz_core::random::next(parts.len() as i32 + 1) {
                tear(t, item, &parts)?;
            }
        } else {
            let condition = item.borrow().condition;
            quietly(t, item, pz_core::random::next(condition) + 1)?;
        }
    }
    Ok(())
}

/// What an item has gone through.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Neglect {
    /// `trashItem`: thrown away.
    Trash,
    /// `trashItemLooted`: what looters left behind.
    Looted,
    /// `trashItemRats`.
    Rats,
    /// `wearDownItem`.
    Worn,
}

/// Something whose condition shows, or a weapon to hit with.
fn wears_out(item: &ItemRef) -> bool {
    has_tag(item, tag::SHOW_CONDITION) || is_weapon(item) && script(item, |s| s.physics_object.is_none()).unwrap_or(true)
}

pub(crate) fn neglect(t: &mut Thread, item: &ItemRef, how: Neglect) -> LuaResult<()> {
    let wears = wears_out(item);
    if how == Neglect::Rats {
        if wears && chance(75) {
            neglect(t, item, Neglect::Worn)?;
        }
    } else {
        worn_condition(t, item, how, wears)?;
        if is_drainable(item) {
            if chance(if how == Neglect::Trash { 90 } else { 75 }) {
                set_uses(item, 1);
            } else {
                randomize_uses(item);
            }
        }
    }
    let edible = script(item, |s| !s.canned_food || !s.cant_eat).unwrap_or(true);
    if is_food(item) && edible {
        bad_food(item, how);
    }
    let (wet, dirt, blood, holes) = match how {
        Neglect::Trash => (25, 95, 10, 75),
        Neglect::Looted => (10, 50, 10, 50),
        Neglect::Rats => (25, 95, 10, 95),
        Neglect::Worn => (0, 25, 1, 25),
    };
    clothes(t, item, wet, dirt, blood, holes)
}

fn worn_condition(t: &mut Thread, item: &ItemRef, how: Neglect, wears: bool) -> LuaResult<()> {
    if wears {
        match how {
            Neglect::Trash => quietly(t, item, 1)?,
            Neglect::Worn if !chance(25) => {
                let most = item.borrow().condition_max;
                let roll = (0..3).map(|_| pz_core::random::next(most)).min().unwrap_or(0);
                quietly(t, item, roll + 1)?;
            }
            Neglect::Worn => quietly(t, item, 1)?,
            _ if chance(50) => quietly(t, item, 1)?,
            _ => {}
        }
    }
    if components::has_head_condition(&item.borrow()) {
        let most = components::head_condition_max(&item.borrow());
        let left = if how != Neglect::Trash || one_in(2) { between(1, most) } else { 1 };
        super::outcomes::set_head_condition(t, item, left)?;
    }
    if components::has_sharpness(&item.borrow()) {
        let most = components::max_sharpness(&item.borrow()).clamp(0.0, 1.0);
        let left = if how != Neglect::Trash || one_in(2) { pz_core::random::next_float(0.0, most) } else { 0.0 };
        components::set_sharpness(item, left).map_err(crate::bind_world_object::host_error)?;
    }
    Ok(())
}

/// Food someone cooked, burnt, left to rot or did not finish.
fn bad_food(item: &ItemRef, how: Neglect) {
    let vermin = has_tag(item, tag::VERMIN);
    let (canned, becomes) = script(item, |s| (s.canned_food, s.replace_on_cooked.is_some())).unwrap_or((false, false));
    let (mut burnt, mut gross) = (false, false);
    // How likely it is to have been cooked, to have gone off, and to have
    // been started.
    let (cooked, spoilt, eaten) = match how {
        Neglect::Trash => (if canned { 0 } else { 75 }, 95, 99),
        Neglect::Worn => (50, 75, 75),
        Neglect::Looted => (0, 0, 75),
        Neglect::Rats => (0, 0, 100),
    };
    let cookable = food_of(item, |f| f.is_cookable).unwrap_or(false);
    if cooked > 0 && !vermin && cookable && !becomes && chance(cooked) {
        burnt = !chance(50);
        if burnt {
            burn(item);
        } else {
            cook(item);
        }
    }
    if spoilt > 0 {
        gross = go_off(item, spoilt, spoilt);
        if gross && one_in(2) {
            gross = false;
        }
    }
    if how != Neglect::Rats {
        let i = item.borrow();
        gross |= vermin || i.is_b_dangerous_uncooked() && !i.is_cooked();
    }
    if burnt || gross || !chance(eaten) {
        return;
    }
    let feeds = {
        let i = item.borrow();
        let of = |h: f32| f64::from(h * 100.0 * -1.0) + 0.1;
        of(i.get_base_hunger()).min(of(i.get_hunger_change()))
    };
    let left = if feeds >= 4.0 {
        let worn = how == Neglect::Worn;
        match pz_core::random::next(8) {
            0 => 0.75,
            1 | 2 => if worn { 0.75 } else { 0.5 },
            3 | 4 if worn => 0.5,
            _ => 0.25,
        }
    } else if feeds >= 2.0 {
        0.5
    } else {
        return;
    };
    item.borrow_mut().multiply_food_values(left);
}

/// Rotten, or stale at least. Whether it changed.
fn go_off(item: &ItemRef, rotten: i32, stale: i32) -> bool {
    let (is_rotten, is_fresh) = {
        let i = item.borrow();
        (i.is_rotten(), i.is_fresh())
    };
    let Some((off, off_max)) = food_of(item, |f| (f.off_age, f.off_age_max)) else { return false };
    if !is_rotten && off_max < KEEPS && chance(rotten) {
        food_of(item, |f| f.age = off_max as f32);
        true
    } else if is_fresh && off < KEEPS && chance(stale) {
        food_of(item, |f| f.age = off as f32);
        true
    } else {
        false
    }
}

/// `rotItem`: out of a fridge that has been off for long.
pub(crate) fn rot(t: &mut Thread, item: &ItemRef) -> LuaResult<()> {
    let edible = script(item, |s| !s.canned_food || !s.cant_eat).unwrap_or(true);
    let spoils = food_of(item, |f| f.off_age_max < KEEPS).unwrap_or(false);
    if edible && spoils {
        if item.borrow().is_rotten() {
            return Ok(());
        }
        go_off(item, 75, 95);
    }
    clothes(t, item, 0, 75, 1, 25)
}

/// `Food.setCooked(true)`, on the fire for as long as it takes.
pub(crate) fn cook(item: &ItemRef) {
    food_of(item, |f| {
        f.cooked = true;
        f.cooking_time = f.cooking_time.max(f.minutes_to_cook);
    });
}

/// `Food.setBurnt(true)`.
pub(crate) fn burn(item: &ItemRef) {
    let minutes = script(item, |s| s.minutes_to_burn).unwrap_or(120) as f32;
    food_of(item, |f| {
        f.burnt = true;
        f.cooking_time = f.cooking_time.max(minutes);
    });
}

/// Cooked, with what its script does then (`OnCooked`).
pub(crate) fn served(t: &mut Thread, item: &ItemRef) {
    cook(item);
    let after = script(item, |s| s.on_cooked.clone()).flatten().filter(|s| !s.is_empty());
    if let Some(name) = after {
        let f = crate::bind_item_container::function_object(t, &name);
        if !f.is_nil() {
            crate::global_objects::pcall_logged(t, &f, &[item_value(item)]);
        }
    }
}

/// `unsealIfNotFull()`.
pub(crate) fn unseal(t: &mut Thread, item: &ItemRef) -> LuaResult<()> {
    let fluid = call_or(t, &item_value(item), "getFluidContainer", &[], Value::Nil)?;
    call_or(t, &fluid, "unsealIfNotFull", &[], Value::Nil).map(|_| ())
}

/// `itemSpawnSanityCheck`: the bags of a shop are for sale and empty, what
/// is served is cooked, what is open is not sealed.
pub(crate) fn settle(t: &mut Thread, item: &ItemRef, in_shop: bool) -> LuaResult<()> {
    let inside = pz_inventory::shared::inventory_of(&item.borrow());
    if let Some(inside) = inside {
        let mut inside = inside.borrow_mut();
        if in_shop && !has_tag(item, tag::ALWAYS_HAS_STUFF) {
            inside.items.clear();
        }
        inside.explored = true;
    }
    if is_food(item) && has_tag(item, tag::SPAWN_COOKED) {
        served(t, item);
    }
    unseal(t, item)?;
    let (keeps, left) = {
        let i = item.borrow();
        (i.is_keep_on_deplete(), i.get_current_uses())
    };
    if is_drainable(item) && !keeps && left <= 0 {
        set_uses(item, 1);
    }
    Ok(())
}

/// Turned some way or other on the floor (`randomizeWorldZRotation`).
pub(crate) fn turned(item: &ItemRef) {
    item.borrow_mut().world_z_rotation = pz_core::random::next(360) as f32;
}

pub(super) fn register(thread: &mut Thread) {
    let b = expose_class(thread, INVENTORY_ITEM_CLASS, None);
    b.method("setAutoAge", |c| {
        let item = this(c)?;
        auto_age(c.thread, &item)?;
        Ok(0)
    });
    b.method("randomizeWorldZRotation", |c| {
        turned(&this(c)?);
        Ok(0)
    });
    let b = expose_class(thread, "zombie.inventory.types.DrainableComboItem", Some(INVENTORY_ITEM_CLASS));
    b.method("randomizeUses", |c| {
        randomize_uses(&this(c)?);
        Ok(0)
    });
    let b = expose_class(thread, "zombie.inventory.types.Food", Some(INVENTORY_ITEM_CLASS));
    b.method("freeze", |c| {
        food_of(&this(c)?, |f| f.set_freezing_time(100.0));
        Ok(0)
    });
    // What makes it rotten is its age.
    b.method("setRotten", |_| Ok(0));
    b.method("getReplaceOnCooked", |c| {
        let names = script(&this(c)?, |s| s.replace_on_cooked.clone()).flatten();
        let list = names.map(|n| crate::bind_java_util::list_value(n.into_iter().map(Value::from).collect()));
        Ok(c.push(list.unwrap_or_default()))
    });
    let b = expose_class(thread, "zombie.inventory.types.HandWeapon", Some(INVENTORY_ITEM_CLASS));
    b.method("randomizeFirearmAsLoot", |c| {
        let item = this(c)?;
        firearm(c.thread, &item)?;
        Ok(0)
    });
    b.method("randomizeBullets", |c| {
        let n = bullets(&this(c)?);
        Ok(c.push(n))
    });
    b.method("getAmmoBox", |c| {
        let name = ammo_box(&this(c)?);
        Ok(c.push(name.map(Value::from).unwrap_or_default()))
    });
    let b = expose_class(thread, "zombie.inventory.types.Clothing", Some(INVENTORY_ITEM_CLASS));
    b.method("getNbrOfCoveredParts", |c| {
        let n = covered(&this(c)?).len() as i32;
        Ok(c.push(n))
    });
    b.method("addRandomHole", |c| {
        let item = this(c)?;
        let parts = covered(&item);
        tear(c.thread, &item, &parts)?;
        Ok(0)
    });
    for (name, blood) in [("addRandomDirt", false), ("addRandomBlood", true)] {
        b.method(name, move |c| {
            let item = this(c)?;
            stain(&item, &covered(&item), blood);
            Ok(0)
        });
    }
    // With its four chances; without them, what any item does.
    b.method("randomizeCondition", |c| {
        let item = this(c)?;
        if c.nargs() >= 5 {
            let [wet, dirt, blood, holes] = [1, 2, 3, 4].map(|n| int_arg(c, n));
            clothes(c.thread, &item, wet, dirt, blood, holes)?;
        } else {
            super::outcomes::randomize(c.thread, &item)?;
        }
        Ok(0)
    });
}

