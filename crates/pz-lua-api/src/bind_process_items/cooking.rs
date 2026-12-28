//! Food on the fire and food forgotten in a cupboard: the cooking, burning
//! and going off of `Food.update()`.

use super::turn::{catch_fire, is_open_fire, leaves_floor, on_floor, swap_on_floor, Turn, COOKS};
use crate::bind_character_sim::fire_event;
use crate::bind_item_container as bags;
use crate::bind_items::as_loot::{has_tag, script, served};
use crate::bind_items::{item_value, takes_after::condition_states_from, try_create_item};
use crate::item_tooltip::chr::{call_or, instance_of, static_field};
use pz_inventory::item::FoodData;
use pz_inventory::shared::{container_of, ContainerRef, ItemRef};
use pz_inventory::ItemKind;
use pz_kahlua::{LuaResult, Thread, Value};

const COMPOST: &str = "zombie.iso.objects.IsoCompost";
/// Dry until it is cooked: then it goes off like anything else.
const BOILED: [&str; 10] = [
    "RicePot", "PastaPot", "RicePan", "PastaPan", "WaterPotRice", "WaterPotPasta", "WaterSaucepanRice",
    "WaterSaucepanPasta", "RiceBowl", "PastaBowl",
];

fn microwaved(t: &ContainerRef) -> bool {
    t.borrow().kind == "microwave"
}

fn spoilt_in_microwave(f: &mut FoodData) {
    f.unhappy_change = 5.0;
    f.boredom_change = 5.0;
    f.cooked_in_microwave = true;
}

/// A minute on the fire. Whether something else took its place.
pub(super) fn cook(turn: &mut Turn, t: &mut Thread, item: &ItemRef, outer: &ContainerRef) -> LuaResult<bool> {
    let minute = turn.minute;
    let due = turn.with_food(item, |f| {
        if f.heat <= COOKS || f.frozen || !f.is_cookable && !f.tainted {
            return None;
        }
        if f.is_cookable {
            f.fertilized = false;
        }
        (std::mem::replace(&mut f.last_cook_minute, minute) != minute).then_some(f.is_cookable)
    });
    let Some(cookable) = due.flatten() else { return Ok(false) };
    let on = turn.heat_of(t, outer)?.0 > COOKS;
    if !cookable {
        // It only boils what is wrong with it away.
        turn.with_food(item, |f| {
            f.cooking_time += if on { 1.0 } else { 0.2 };
            f.tainted = f.cooking_time <= 10.0;
        });
        return Ok(false);
    }
    let burns_at = script(item, |s| s.minutes_to_burn).unwrap_or(120) as f32;
    let ready = turn.with_food(item, |f| {
        f.cooking_time += f.heat / 1.5 * if on { 1.0 } else { 0.05 };
        if f.tainted && f.cooking_time > f.minutes_to_cook.min(10.0) {
            f.tainted = false;
        }
        !f.cooked && !f.burnt && (f.cooking_time > f.minutes_to_cook || f.cooking_time > burns_at)
    });
    super::sizzle::starts(item);
    if ready == Some(true) && done(turn, t, item)? {
        return Ok(true);
    }
    let burnt = turn.with_food(item, |f| {
        if f.cooking_time > burns_at {
            f.burnt = true;
            f.cooked = false;
        }
        f.burnt && f.cooking_time >= 50.0 && f.cooking_time >= f.minutes_to_cook * 2.0 + burns_at / 2.0
    });
    if burnt == Some(true) {
        blaze(turn, t, item)?;
    }
    Ok(false)
}

/// It is ready to eat. Whether what it turns into took its place.
fn done(turn: &mut Turn, t: &mut Thread, item: &ItemRef) -> LuaResult<bool> {
    let Some(bag) = container_of(item) else { return Ok(false) };
    let bad = |i: &ItemRef| script(i, |s| s.bad_in_microwave).unwrap_or(false);
    let becomes = script(item, |s| s.replace_on_cooked.clone()).flatten();
    let rotten = item.borrow().is_rotten();
    if let (Some(becomes), false) = (becomes, rotten) {
        for kind in &becomes {
            let Some(new) = bags::add_item_type(t, &bag, kind)? else { continue };
            condition_states_from(t, &new, item)?;
            if microwaved(&bag) && bad(&new) {
                turn.with_food(&new, spoilt_in_microwave);
            }
        }
        bags::remove(t, &bag, item)?;
        return Ok(true);
    }
    let cheers = script(item, |s| (s.remove_unhappiness_when_cooked, s.remove_negative_effect_on_cooked));
    let (cheers, mends) = cheers.unwrap_or((false, false));
    let boiled = BOILED.contains(&item.borrow().type_.as_str());
    turn.with_food(item, |f| {
        f.set_cooked(true);
        if cheers {
            f.unhappy_change = 0.0;
        }
        if boiled {
            f.age = 0.0;
            f.off_age = 1;
            f.off_age_max = 2;
        }
        if mends {
            for change in [&mut f.thirst_change, &mut f.unhappy_change, &mut f.boredom_change] {
                *change = change.min(0.0);
            }
        }
    });
    served(t, item);
    if microwaved(&bag) && bad(item) {
        turn.with_food(item, spoilt_in_microwave);
    }
    if !rotten && !has_tag(item, "base:nocookingxp") {
        thanks_to_the_chef(turn, t, item)?;
    }
    Ok(false)
}

fn thanks_to_the_chef(turn: &mut Turn, t: &mut Thread, item: &ItemRef) -> LuaResult<()> {
    let chef = turn.with_food(item, |f| f.chef.clone()).flatten().filter(|c| !c.is_empty());
    let Some(chef) = chef else { return Ok(()) };
    for player in (0..4).filter_map(crate::bind_players::player) {
        let me = crate::bind_character_sim::character_value(&player);
        let dead = call_or(t, &me, "isDead", &[], Value::Nil)?.truthy();
        if dead || call_or(t, &me, "getFullName", &[], Value::Nil)?.as_str() != Some(chef.as_str()) {
            continue;
        }
        let xp = call_or(t, &me, "getXp", &[], Value::Nil)?;
        let cooking = static_field(t, "Perks", "Cooking");
        call_or(t, &xp, "AddXP", &[cooking, Value::Num(10.0)], Value::Nil)?;
        break;
    }
    Ok(())
}

/// Left burning long enough, it sets the kitchen on fire.
fn blaze(turn: &mut Turn, t: &mut Thread, item: &ItemRef) -> LuaResult<()> {
    let Some(bag) = container_of(item) else { return Ok(()) };
    let stove = bags::parent(&bag);
    if !call_or(t, &stove, "hasGridPower", &[], Value::Nil)?.truthy() {
        return Ok(());
    }
    let one_in = crate::bind_character_sim::with_sim_context(|ctx| {
        pz_characters::character::body_part::adjust_for_framerate(ctx, 200)
    });
    if pz_core::random::next(one_in.max(1)) != 0 || is_open_fire(t, &bag)? {
        return Ok(());
    }
    if catch_fire(t, &bag)? {
        turn.with_food(item, |f| f.is_cookable = false);
    }
    Ok(())
}

/// `updateRotting(container)`, once a minute. Whether it is gone.
pub(super) fn rot(turn: &mut Turn, t: &mut Thread, item: &ItemRef, outer: Option<&ContainerRef>) -> LuaResult<bool> {
    let becomes = {
        let i = item.borrow();
        let ItemKind::Food(f) = &i.kind else { return Ok(false) };
        if f.off_age_max == 1_000_000_000 {
            return Ok(false);
        }
        f.replace_on_rotten.clone().filter(|r| !r.is_empty())
    };
    if let Some(kind) = becomes {
        ages(t, item)?;
        if item.borrow().is_rotten() {
            let full = format!("{}.{kind}", item.borrow().get_module());
            let new = rotten_as(&full, item)?;
            if let Some(new) = new {
                condition_states_from(t, &new, item)?;
                if on_floor(item).is_some() {
                    swap_on_floor(t, item, &new)?;
                    return Ok(true);
                }
                if let Some(bag) = container_of(item) {
                    bags::add_item(t, &bag, Some(new))?;
                }
            }
            throw_away(t, item)?;
            return Ok(true);
        }
    }
    if turn.removal < 0 || outer.is_some_and(|c| instance_of(&bags::parent(c), COMPOST)) {
        return Ok(false);
    }
    ages(t, item)?;
    let gone = {
        let i = item.borrow();
        i.is_rotten() && i.get_age() > (i.get_off_age_max() + turn.removal) as f32
    };
    if gone {
        throw_away(t, item)?;
    }
    Ok(gone)
}

fn ages(t: &mut Thread, item: &ItemRef) -> LuaResult<()> {
    crate::bind_item_age::update_age(t, item, None)
}

/// `InventoryItemFactory.CreateItem(type, food)`: as nourishing as it was.
fn rotten_as(kind: &str, old: &ItemRef) -> LuaResult<Option<ItemRef>> {
    let Some(new) = try_create_item(kind, 1.0)? else { return Ok(None) };
    {
        let (old, mut new) = (old.borrow(), new.borrow_mut());
        let (ItemKind::Food(from), ItemKind::Food(to)) = (&old.kind, &mut new.kind) else { return Ok(None) };
        to.base_hunger = from.base_hunger;
        to.hung_change = from.hung_change;
        to.boredom_change = from.boredom_change;
        to.unhappy_change = from.unhappy_change;
        to.carbohydrates = from.carbohydrates;
        to.lipids = from.lipids;
        to.proteins = from.proteins;
        to.calories = from.calories;
        to.age = from.age;
        to.last_aged = from.last_aged;
    }
    Ok(Some(new))
}

/// `destroyThisItem()`.
fn throw_away(t: &mut Thread, item: &ItemRef) -> LuaResult<()> {
    if on_floor(item).is_some() {
        let object = crate::bind_world_object::get_world_item(item)?;
        leaves_floor(t, item, &object)?;
    } else if let Some(bag) = container_of(item) {
        bags::remove(t, &bag, item)?;
        let shelf = bags::parent(&bag);
        if !shelf.is_nil() && !super::turn::is_character(&shelf) {
            let f = bags::function_object(t, "ItemPicker.updateOverlaySprite");
            if !f.is_nil() {
                crate::global_objects::pcall_logged(t, &f, &[shelf]);
            }
        }
    }
    fire_event(t, "OnContainerUpdate", &[]);
    let _ = item_value(item);
    Ok(())
}
