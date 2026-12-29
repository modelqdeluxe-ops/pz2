//! What Lua makes an animal do, or does to it: milk, shear, pet, feed,
//! lure, breed, move, make a sound, enter and leave the world.
//!
//! What only touches the animal happens at once. What needs the whole
//! world (walking somewhere, fleeing) is told to it
//! ([`LiveAnimals::tell`](crate::live_animals::LiveAnimals::tell)) and
//! done when it next updates, a frame later at most.

use pz_characters::character::state::StateCx;
use pz_characters::pz_animals::{character_ref, AnimalStat, Male};

use super::ask::{ask, food_of, with_live};
use super::*;
use crate::bind_characters::LuaItem;
use crate::expose::ClassBuilder;
use crate::live_animals::{self, settle, view};

/// `|animal, cx|` on the animal when it next updates.
pub(super) fn tell(
    animal: &LuaGameCharacterRef,
    order: impl FnOnce(&mut LuaGameCharacter, &mut StateCx<'_, LuaItem>) + 'static,
) -> LuaResult<()> {
    let id = animal.try_borrow().map_err(|_| busy())?.id;
    // One that is not in the world never updates.
    if let Some(live) = live_animals::current().filter(|l| l.by_id(id).is_some()) {
        live.tell(id, order);
    }
    Ok(())
}

fn husbandry(thread: &mut Thread, chr: &Value) -> LuaResult<i32> {
    crate::item_tooltip::chr::perk_level(thread, chr, "Husbandry")
}

/// `chr.getXp().AddXP(Perks.Husbandry, amount)`.
fn learn(thread: &mut Thread, chr: &Value, amount: i32) -> LuaResult<()> {
    let perk = crate::item_tooltip::chr::static_field(thread, "Perks", "Husbandry");
    let xp = method(thread, chr, "getXp", &[])?;
    method(thread, &xp, "AddXP", &[perk, Value::from(amount)])?;
    Ok(())
}

/// The breed's sound `id` (`idle`, `stressed`, `death`…) from where the
/// animal is.
pub(super) fn breed_sound(animal: &LuaGameCharacterRef, id: &str) -> LuaResult<()> {
    let (name, at) = {
        let a = animal.try_borrow().map_err(|_| busy())?;
        let name = a
            .animal_fields()
            .and_then(|f| f.animal.breed()?.sound(id)?.sound_name.clone());
        (name, [a.vars.x, a.vars.y, a.vars.z])
    };
    if let Some(name) = name {
        crate::bind_audio::sound_system().borrow_mut().play_world_clip(&name, at, true);
    }
    Ok(())
}

/// `Rand.NextBool(n)`.
fn one_in(n: i32) -> bool {
    n >= 0 && pz_core::random::next(n) == 0
}

/// Who does not know animals well upsets them now and then.
fn clumsy(animal: &LuaGameCharacterRef, level: i32) -> LuaResult<()> {
    if level <= 5 && one_in(level + 3) {
        let upset = pz_core::random::next_float(6.0 - level as f32 * 2.0, (6 - level * 6) as f32) / 8.0;
        if let Some(f) = animal.try_borrow_mut().map_err(|_| busy())?.animal_fields_mut() {
            f.animal.change_stress(upset);
        }
    }
    Ok(())
}

/// `milkAnimal(chr, bucket)`: a tenth of a litre at a time, into the vessel
/// that is given back. `nil` when there is no more milk or no more room.
fn milk(c: &mut NativeCall<'_>) -> LuaResult<usize> {
    let (animal, chr, bucket) = (animal_of(c)?, c.arg(1), c.arg(2));
    if bucket.is_nil() {
        return Ok(c.push(Value::Nil));
    }
    let number = |v: Value| v.as_num().unwrap_or(0.0) as f32;
    let mut room = number(method(c.thread, &chr, "getFreeInventoryCapacity", &[])?);
    if method(c.thread, &bucket, "isEquipped", &[])?.truthy()
        || method(c.thread, &chr, "isEquippedClothing", &[bucket.clone()])?.truthy()
    {
        room /= crate::bind_character_sim::zomboid_globals().equipped_or_worn_encumbrance_multiplier as f32;
    }
    let at_once = room.min(0.1);
    let fluid = method(c.thread, &bucket, "getFluidContainer", &[])?;
    let there = animal.try_borrow().map_err(|_| busy())?.animal_fields().map_or(0.0, |f| f.animal.data.milk_qty);
    if there < at_once || at_once <= 0.0 || method(c.thread, &fluid, "isFull", &[])?.truthy() {
        return Ok(c.push(Value::Nil));
    }
    let kind = ask(&animal, |a, _, cx, _| {
        a.data_update_last_time_milked(cx);
        a.data.can_have_milk = true;
        a.breed().and_then(|b| b.milk_type.clone())
    })?
    .flatten();
    let before = number(method(c.thread, &fluid, "getAmount", &[])?);
    if let Some(kind) = kind {
        method(c.thread, &fluid, "addFluid", &[Value::str(&kind), at_once.lua()])?;
    }
    let taken = number(method(c.thread, &fluid, "getAmount", &[])?) - before;
    ask(&animal, |a, _, cx, _| {
        let left = a.data.milk_qty - taken;
        a.data_set_milk_quantity(left, cx, &mut GameDraws);
        a.milk_removed += 1;
        // One that is milked often ends up giving more.
        if a.milk_removed >= 50 {
            a.milk_removed = 0;
            let most = a.max_milk(cx);
            a.data.max_milk_actual = (a.data.max_milk_actual + most * 0.001).min(most * 1.3);
        }
    })?;
    learn(c.thread, &chr, pz_core::random::next_range(2, 5))?;
    let level = husbandry(c.thread, &chr)?;
    clumsy(&animal, level)?;
    Ok(c.push(bucket))
}

/// `shearAnimal(chr, shears)`: whether there was wool to cut. Each call
/// cuts one unit, which is one item of the breed's wool, and wears the
/// shears.
fn shear(c: &mut NativeCall<'_>) -> LuaResult<usize> {
    let (animal, chr, shears) = (animal_of(c)?, c.arg(1), c.arg(2));
    let there = animal.try_borrow().map_err(|_| busy())?.animal_fields().map_or(0.0, |f| f.animal.data.wool_qty);
    let runs_out = crate::item_tooltip::chr::instance_of(&shears, "DrainableComboItem");
    if there < 1.0
        || method(c.thread, &shears, "isBroken", &[])?.truthy()
        || runs_out && method(c.thread, &shears, "getCurrentUsesFloat", &[])?.as_num().unwrap_or(0.0) <= 0.0
    {
        return Ok(c.push(false));
    }
    let kind = ask(&animal, |a, me, cx, _| {
        let left = a.data.wool_qty - 1.0;
        a.data_set_wool_quantity(left, false, me, cx);
        a.breed().and_then(|b| b.wool_type.clone())
    })?
    .flatten();
    let wool = kind.map(|k| crate::bind_items::try_create_item(&k, 1.0)).transpose()?.flatten();
    if let (Some(wool), Some(square)) = (wool, square_of(&animal)?) {
        crate::bind_items::initialise_item(c.thread, &wool);
        let somewhere = || pz_core::random::next_float(0.0, 0.8);
        crate::world_actions::place(square, &wool, somewhere(), somewhere(), 0.0)?;
    }
    let holds = method(c.thread, &shears, "getConditionLowerNormal", &[])?.as_num().unwrap_or(0.0) as i32;
    if one_in(holds) {
        let condition = method(c.thread, &shears, "getCondition", &[])?.as_num().unwrap_or(0.0) as i32;
        method(c.thread, &shears, "setCondition", &[Value::from(condition - 1)])?;
    }
    if runs_out {
        method(c.thread, &shears, "Use", &[])?;
    }
    learn(c.thread, &chr, pz_core::random::next_range(2, 5))?;
    let level = husbandry(c.thread, &chr)?;
    clumsy(&animal, level)?;
    Ok(c.push(true))
}

/// `petAnimal(chr)`: it likes it once in a while; who pets it, once an
/// hour.
fn pet(c: &mut NativeCall<'_>) -> LuaResult<usize> {
    let (animal, chr) = (animal_of(c)?, c.arg(1));
    let id = player_online_id(&chr);
    let level = husbandry(c.thread, &chr)?;
    let liked = {
        let mut a = animal.try_borrow_mut().map_err(|_| busy())?;
        let Some(f) = a.animal_fields_mut() else { return Ok(0) };
        let liked = f.animal.pet_timer == 0.0;
        f.animal.pet_animal(id, level, false, &mut GameDraws);
        liked
    };
    if liked {
        learn(c.thread, &chr, pz_core::random::next_range(5, 10))?;
    }
    method(c.thread, &chr, "petAnimal", &[])?;
    Ok(0)
}

/// `chr.petAnimal()`: a comfort, once an hour.
fn comfort(c: &mut NativeCall<'_>) -> LuaResult<usize> {
    let me = animal_char(c)?;
    let now = crate::bind_climate::shared_game_time().try_borrow().map(|g| g.calendar_time_in_millis()).unwrap_or(0);
    {
        let mut p = me.try_borrow_mut().map_err(|_| busy())?;
        if now - p.last_animal_pet <= 3_600_000 {
            return Ok(0);
        }
        p.last_animal_pet = now;
    }
    let stats = method(c.thread, &c.arg(0), "getStats", &[])?;
    for (stat, least, most) in
        [("STRESS", 0.15, 0.35), ("UNHAPPINESS", 15.0, 35.0), ("PAIN", 15.0, 35.0), ("BOREDOM", 15.0, 35.0)]
    {
        let which = crate::item_tooltip::chr::static_field(c.thread, "CharacterStat", stat);
        method(c.thread, &stats, "remove", &[which, pz_core::random::next_float(least, most).lua()])?;
    }
    Ok(0)
}

/// The animal eats `item`.
fn eat(animal: &LuaGameCharacterRef, item: &Value) -> LuaResult<bool> {
    let item = crate::bind_items::item_arg_value(item);
    let (Some(live), Some(item)) = (live_animals::current(), item) else { return Ok(false) };
    let handle = live.item_handle(&item);
    with_animal(&live, animal, |a, me, env| a.data_eat_item(handle, false, me, env))?.transpose().map_err(java)?;
    Ok(true)
}

/// `feedFromHand(chr, food)`.
fn eat_from_hand(c: &mut NativeCall<'_>) -> LuaResult<usize> {
    let (animal, chr) = (animal_of(c)?, c.arg(1));
    eat(&animal, &c.arg(2))?;
    learn(c.thread, &chr, pz_core::random::next_range(4, 10))?;
    let (id, level) = (player_online_id(&chr), husbandry(c.thread, &chr)?);
    if let Some(f) = animal.try_borrow_mut().map_err(|_| busy())?.animal_fields_mut() {
        f.animal.change_stress(pz_core::random::next_range(-4, -1) as f32 - level as f32 / 5.0);
        let trust = f.animal.acceptance_level(id, &mut GameDraws) + pz_core::random::next_range(1, 4) as f32;
        f.animal.set_debug_acceptance(id, trust.min(100.0));
    }
    Ok(0)
}

/// `eatFromLured(chr, item)`: what it came for.
fn eat_what_lured(c: &mut NativeCall<'_>) -> LuaResult<usize> {
    let (animal, chr) = (animal_of(c)?, c.arg(1));
    tell(&animal, |a, cx| a.animal_cancel_luring(cx))?;
    if !eat(&animal, &c.arg(2))? {
        return Ok(0);
    }
    animal.try_borrow_mut().map_err(|_| busy())?.set_var_str("idleAction", "eat");
    method(c.thread, &c.arg(0), "faceThisObject", &[chr.clone()])?;
    let (id, level) = (player_online_id(&chr), husbandry(c.thread, &chr)?);
    if let Some(f) = animal.try_borrow_mut().map_err(|_| busy())?.animal_fields_mut() {
        f.animal.add_acceptance(id, level, 5.0, &mut GameDraws);
    }
    Ok(0)
}

/// `LosUtil.lineClear` between the squares of two characters: whether
/// nothing stands between them.
fn sees(thread: &mut Thread, from: &LuaGameCharacterRef, to: &LuaGameCharacterRef) -> LuaResult<bool> {
    let (Some(from), Some(to)) = (square_of(from)?, square_of(to)?) else { return Ok(false) };
    use pz_characters::character::state::StateWorld;
    let line = crate::world_actions::act(thread, None, |w| StateWorld::<LuaItem>::los_line_clear(w, from, to, false))?;
    Ok(line.is_some_and(|l| l != pz_world::los::TestResults::Blocked))
}

/// `tryLure(chr, item)`: it comes if it sees who offers something it eats
/// and trusts them enough.
pub(super) fn try_lure(
    thread: &mut Thread,
    animal: &LuaGameCharacterRef,
    chr: &LuaGameCharacterRef,
    item: Option<&pz_inventory::shared::ItemRef>,
) -> LuaResult<bool> {
    if animal.try_borrow().map_err(|_| busy())?.animal_fields().is_none_or(|f| f.lured_by.is_some()) {
        return Ok(false);
    }
    let Some(item) = item else { return Ok(false) };
    if !sees(thread, animal, chr)? || !food_of(animal, chr)?.iter().any(|i| Rc::ptr_eq(i, item)) {
        return Ok(false);
    }
    let who = character_value(chr);
    let level = husbandry(thread, &who)?;
    let (id, trusted) = {
        let p = chr.try_borrow().map_err(|_| busy())?;
        (p.id, p.player.online_id)
    };
    let me = {
        let mut a = animal.try_borrow_mut().map_err(|_| busy())?;
        let me = a.id;
        let Some(f) = a.animal_fields_mut() else { return Ok(false) };
        let distrust = (100.0 - (f.animal.acceptance_level(trusted, &mut GameDraws) + 20.0)) * (1.0 + level as f32 / 10.0);
        if pz_core::random::next(100) as f32 <= distrust {
            return Ok(false);
        }
        let stress = f.animal.stress_level;
        if stress > 40.0 && one_in(5) || stress > 60.0 && one_in(3) || stress > 80.0 {
            return Ok(false);
        }
        f.lured_by = Some(id);
        f.lured_start_timer = pz_core::random::next_range(100, 200) as f32;
        me
    };
    chr.try_borrow_mut().map_err(|_| busy())?.player.lured_animals.push(me);
    learn(thread, &who, pz_core::random::next_range(5, 10))?;
    Ok(true)
}

/// Where the animal goes when it is let go.
fn square_of(animal: &LuaGameCharacterRef) -> LuaResult<Option<(i32, i32, i32)>> {
    let a = animal.try_borrow().map_err(|_| busy())?;
    Ok(Some((a.vars.x.floor() as i32, a.vars.y.floor() as i32, a.vars.z.floor() as i32)))
}

fn put_in_world(animal: &LuaGameCharacterRef) -> LuaResult<()> {
    if let Some(live) = live_animals::current() {
        settle::come_to_life(&live, animal)?;
    }
    if let Some(f) = animal.try_borrow_mut().map_err(|_| busy())?.animal_fields_mut() {
        f.exists_in_world = true;
    }
    Ok(())
}

pub(crate) fn take_from_world(animal: &LuaGameCharacterRef) -> LuaResult<()> {
    let id = animal.try_borrow().map_err(|_| busy())?.id;
    if let Some(live) = live_animals::current() {
        live.leaves(id);
    }
    if let Some(f) = animal.try_borrow_mut().map_err(|_| busy())?.animal_fields_mut() {
        f.exists_in_world = false;
    }
    Ok(())
}

/// `copyFrom(animal)`.
fn copy(from: &LuaGameCharacterRef, to: &LuaGameCharacterRef) -> LuaResult<()> {
    if Rc::ptr_eq(from, to) {
        return Ok(());
    }
    let from = from.try_borrow().map_err(|_| busy())?;
    let mut to = to.try_borrow_mut().map_err(|_| busy())?;
    let Some(source) = from.animal_fields() else { return Ok(()) };
    if let Some(f) = to.animal_fields_mut() {
        f.animal.copy_from(&source.animal);
        f.animal.skin_texture_name = source.animal.skin_texture_name.clone();
        f.animal.mother_id = source.animal.mother_id;
    }
    use pz_characters::pz_animals::AnimalCharacter;
    to.hours_survived = from.hours_survived;
    to.health = from.health;
    for stat in [AnimalStat::Hunger, AnimalStat::Thirst] {
        let v = AnimalCharacter::stat(&*from, stat);
        to.set_stat(stat, v);
    }
    let female = AnimalCharacter::is_female(&*from);
    to.set_female(female);
    Ok(())
}

/// Registers the actions on `IsoAnimal` (`b`) and `AnimalData` (`data`).
pub(super) fn register(thread: &mut Thread, b: &ClassBuilder, data: &ClassBuilder) {
    b.method("milkAnimal", milk);
    b.method("shearAnimal", shear);
    b.method("petAnimal", pet);
    b.method("feedFromHand", eat_from_hand);
    b.method("eatFromLured", eat_what_lured);
    b.method("tryLure", |c| {
        let animal = animal_of(c)?;
        if let Some(chr) = other(c, 1) {
            let item = crate::bind_items::item_arg_value(&c.arg(2));
            try_lure(c.thread, &animal, &chr, item.as_ref())?;
        }
        Ok(0)
    });
    b.method("cancelLuring", |c| {
        tell(&animal_of(c)?, |a, cx| a.animal_cancel_luring(cx))?;
        Ok(0)
    });

    // ---- moving ----
    b.method("pathToLocation", |c| {
        let (x, y, z) = (int_arg(c, 1), int_arg(c, 2), int_arg(c, 3));
        tell(&animal_of(c)?, move |a, cx| a.animal_path_to_location(x, y, z, cx))?;
        Ok(0)
    });
    b.method("pathToCharacter", |c| {
        let animal = animal_of(c)?;
        if let Some(id) = other(c, 1).and_then(|t| t.try_borrow().ok().map(|t| t.id)) {
            tell(&animal, move |a, cx| a.animal_path_to_character(id, cx))?;
        }
        Ok(0)
    });
    b.method("pathToTrough", |c| {
        let animal = animal_of(c)?;
        let trough = crate::bind_world_object::object_from_value(&c.arg(1)).map(|o| o.object.clone());
        let handle = with_live(|live| trough.map(|t| live.object_handle(&t)));
        if let Some(handle) = handle {
            tell(&animal, move |a, cx| {
                a.animal_path_to_trough(handle, cx);
            })?;
        }
        Ok(0)
    });
    b.method("fleeTo", |c| {
        let animal = animal_of(c)?;
        if let Some((x, y, z)) = crate::bind_world::square_coords(&c.arg(1)) {
            untie(&animal)?;
            tell(&animal, move |a, cx| {
                a.set_var_bool("animalRunning", true);
                a.animal_path_to_location(x, y, z, cx);
            })?;
        }
        Ok(0)
    });
    b.method("forceWanderNow", |c| {
        animal_of(c)?.try_borrow_mut().map_err(|_| busy())?.vars.state_event_delay_timer = 0.0;
        Ok(0)
    });
    b.method("stopAllMovementNow", |c| {
        let animal = animal_of(c)?;
        // What it was doing ends here even if it is not in the world.
        if let Ok(mut a) = animal.try_borrow_mut() {
            a.vars.moving = false;
        }
        tell(&animal, |a, cx| a.animal_stop_all_movement_now(cx))?;
        Ok(0)
    });
    b.method("killed", |c| {
        let animal = animal_of(c)?;
        let by = other(c, 1).and_then(|p| p.try_borrow().ok().map(|p| (p.id, (p.vars.x, p.vars.y))));
        tell(&animal, move |a, cx| {
            let (id, at) = by.map_or((None, (a.vars.x, a.vars.y)), |(id, at)| (Some(id), at));
            a.animal_killed(id, at, cx);
        })?;
        Ok(0)
    });
    b.method("alertOtherAnimals", |c| {
        let alert = bool_arg(c, 2);
        tell(&animal_of(c)?, move |a, cx| a.animal_alert_other_animals(alert, cx))?;
        Ok(0)
    });

    // ---- family ----
    b.method("fertilize", |c| {
        let (animal, male, force) = (animal_of(c)?, other(c, 1), bool_arg(c, 2));
        let force = force || male.is_none();
        match male.filter(|m| !Rc::ptr_eq(m, &animal)) {
            None => ask(&animal, |a, _, cx, _| a.fertilize(if force { Male::None } else { Male::This }, force, cx, &mut GameDraws))?,
            Some(male) => {
                let mut male = male.try_borrow_mut().map_err(|_| busy())?;
                male.with_animal(|m, _| ask(&animal, |a, _, cx, _| a.fertilize(Male::Other(m), force, cx, &mut GameDraws)))
                    .transpose()?
                    .flatten()
            }
        }
        .transpose()
        .map_err(java)?;
        Ok(0)
    });
    b.method("addBaby", |c| {
        let animal = animal_of(c)?;
        let Some(live) = live_animals::current() else { return Ok(c.push(Value::Nil)) };
        let baby = with_animal(&live, &animal, |a, me, env| a.add_baby(me, env))?
            .transpose()
            .map_err(java)?
            .flatten()
            .and_then(view::character_id);
        // It is born now, not when the animals next update.
        settle::settle(c.thread, &live);
        let baby = baby.and_then(|id| live.by_id(id));
        Ok(c.push(baby.as_ref().map_or(Value::Nil, character_value)))
    });
    b.method("addEgg", |c| {
        let (animal, meta) = (animal_of(c)?, bool_arg(c, 1));
        let Some(live) = live_animals::current() else { return Ok(c.push(false)) };
        let laid = with_animal(&live, &animal, |a, me, env| a.add_egg(meta, me, env))?.transpose().map_err(java)?;
        settle::settle(c.thread, &live);
        Ok(c.push(laid.unwrap_or(false)))
    });
    b.method("debugForceEgg", |c| {
        let animal = animal_of(c)?;
        let Some(live) = live_animals::current() else { return Ok(0) };
        with_animal(&live, &animal, |a, me, env| a.add_egg(false, me, env))?.transpose().map_err(java)?;
        settle::settle(c.thread, &live);
        Ok(0)
    });
    b.method("createEgg", |c| {
        let animal = animal_of(c)?;
        let Some(live) = live_animals::current() else { return Ok(c.push(Value::Nil)) };
        let egg = with_animal(&live, &animal, |a, _, env| a.create_egg(env))?.transpose().map_err(java)?.flatten();
        let egg = egg.and_then(|e| live.item(e));
        Ok(c.push(egg.as_ref().map_or(Value::Nil, crate::bind_items::item_value)))
    });
    b.method("setMother", |c| {
        let (animal, mother) = (animal_of(c)?, other(c, 1));
        let mother = mother.and_then(|m| m.try_borrow().ok().and_then(|m| Some((m.id, m.animal_fields()?.animal.animal_id))));
        if let Some(f) = animal.try_borrow_mut().map_err(|_| busy())?.animal_fields_mut() {
            f.animal.mother = mother.map(|(id, _)| character_ref(id));
            f.animal.mother_id = mother.map_or(0, |(_, id)| id);
        }
        if let Some((id, _)) = mother {
            tell(&animal, move |a, cx| a.animal_set_mother(id, cx))?;
        }
        Ok(0)
    });

    // ---- what it is ----
    b.method("copyFrom", |c| {
        if let Some(from) = other(c, 1) {
            copy(&from, &animal_of(c)?)?;
        }
        Ok(0)
    });
    b.method("setData", |c| {
        let animal = animal_of(c)?;
        let from = match c.arg(1) {
            Value::Object(o) => o.as_any().downcast_ref::<LuaAnimalData>().map(|d| d.0.clone()),
            _ => None,
        };
        if let Some(from) = from.filter(|f| !Rc::ptr_eq(f, &animal)) {
            let d = from.try_borrow().map_err(|_| busy())?.animal_fields().map(|f| f.animal.data.clone());
            if let (Some(f), Some(d)) = (animal.try_borrow_mut().map_err(|_| busy())?.animal_fields_mut(), d) {
                f.animal.data = d;
            }
        }
        Ok(0)
    });
    /// The days of its stage of life.
    fn days_to_grow(a: &Animal) -> i32 {
        let gene = a.used_gene("ageToGrow").map(|g| g.current_value);
        a.data.current_stage.as_ref().map_or(0, |s| s.age_to_grow_for(gene))
    }
    b.method("randomizeAge", |c| {
        ask(&animal_of(c)?, |a, me, cx, d| {
            let age = pz_core::random::next_range(d.min_age_for_baby, d.min_age_for_baby + days_to_grow(a) - 5);
            a.set_age_debug(age, me, cx)
        })?
        .transpose()
        .map_err(java)?;
        Ok(0)
    });
    b.method("setMaxSizeDebug", |c| {
        ask(&animal_of(c)?, |a, me, cx, _| a.set_age_debug(a.data.age + days_to_grow(a) - 3, me, cx))?
            .transpose()
            .map_err(java)?;
        Ok(0)
    });
    b.method("setAgeDebug", |c| {
        let (animal, age) = (animal_of(c)?, int_arg(c, 1));
        ask(&animal, |a, me, cx, _| a.set_age_debug(age, me, cx))?.transpose().map_err(java)?;
        Ok(0)
    });
    b.method("setWild", |c| {
        let (animal, wild) = (animal_of(c)?, bool_arg(c, 1));
        ask(&animal, |a, _, cx, _| a.set_wild(wild, cx, &mut GameDraws))?;
        Ok(0)
    });
    b.method("updateStatsAway", |c| {
        let (animal, hours) = (animal_of(c)?, int_arg(c, 1));
        let Some(live) = live_animals::current() else { return Ok(0) };
        with_animal(&live, &animal, |a, me, env| a.update_stats_away(hours, me, env))?.transpose().map_err(java)?;
        settle::settle(c.thread, &live);
        Ok(0)
    });
    b.method("addDebugBucketOfMilk", |c| {
        let kind = ask(&animal_of(c)?, |a, _, _, _| a.breed().and_then(|b| b.milk_type.clone()))?.flatten();
        let Some(bucket) = crate::bind_items::try_create_item("Base.BucketEmpty", 1.0)? else {
            return Ok(c.push(Value::Nil));
        };
        crate::bind_items::initialise_item(c.thread, &bucket);
        let bucket = crate::bind_items::item_value(&bucket);
        let fluid = method(c.thread, &bucket, "getFluidContainer", &[])?;
        let room = method(c.thread, &fluid, "getCapacity", &[])?;
        if let Some(kind) = kind {
            method(c.thread, &fluid, "addFluid", &[Value::str(&kind), room])?;
        }
        Ok(c.push(bucket))
    });
    // `copyGenome(genes)`, `copyGeneticDisorder(names)`: what a corpse knows
    // of the animal it was.
    b.method("copyGenome", |c| {
        let genes = crate::bind_java_util::values_of(&c.arg(1));
        if let Some(f) = animal_of(c)?.try_borrow_mut().map_err(|_| busy())?.animal_fields_mut() {
            f.animal.full_genome = Default::default();
            for gene in genes {
                let Value::Object(o) = &gene else { continue };
                let Some(gene) = o.as_any().downcast_ref::<LuaAnimalGene>().map(|g| g.0.borrow().clone()) else { continue };
                if let Some(name) = gene.name.clone() {
                    f.animal.full_genome.insert(name, gene);
                }
            }
        }
        Ok(0)
    });
    b.method("copyGeneticDisorder", |c| {
        let names = crate::bind_java_util::values_of(&c.arg(1));
        if let Some(f) = animal_of(c)?.try_borrow_mut().map_err(|_| busy())?.animal_fields_mut() {
            f.animal.genetic_disorder.clear();
            for name in names.iter().filter_map(|n| n.as_str().map(|s| s.to_string())) {
                if !f.animal.genetic_disorder.contains(&name) {
                    f.animal.genetic_disorder.push(name);
                }
            }
        }
        Ok(0)
    });
    b.method("setDZone", |c| {
        let animal = animal_of(c)?;
        let zone = crate::bind_designation::zone_argument(&c.arg(1)).ok();
        let zone = with_live(|live| zone.map(|z| live.zone_handle(&z)));
        if let Some(f) = animal.try_borrow_mut().map_err(|_| busy())?.animal_fields_mut() {
            f.animal.d_zone = zone;
            // It looks at where it is as soon as it can.
            f.animal.zone_check_timer = 0.0;
        }
        Ok(0)
    });
    b.method("setHook", |c| {
        let animal = animal_of(c)?;
        let hook = crate::bind_world_object::object_from_value(&c.arg(1)).and_then(|o| view::position(&o.object));
        let mut a = animal.try_borrow_mut().map_err(|_| busy())?;
        if let Some(f) = a.animal_fields_mut() {
            f.animal.hook = hook;
        }
        Ok(0)
    });
    b.method("setShouldFollowWall", |c| {
        let follow = bool_arg(c, 1);
        if let Some(f) = animal_of(c)?.try_borrow_mut().map_err(|_| busy())?.animal_fields_mut() {
            f.animal.should_follow_wall = follow;
        }
        Ok(0)
    });
    b.method("setLastCellSavedTo", |c| {
        let (x, y) = (int_arg(c, 1), int_arg(c, 2));
        if let Some(f) = animal_of(c)?.try_borrow_mut().map_err(|_| busy())?.animal_fields_mut() {
            f.animal.last_cell_saved_to_x = x;
            f.animal.last_cell_saved_to_y = y;
        }
        Ok(0)
    });
    b.method("debugAgeAway", |c| {
        let (animal, hours) = (animal_of(c)?, int_arg(c, 1));
        let Some(live) = live_animals::current() else { return Ok(0) };
        with_animal(&live, &animal, |a, me, env| {
            for _ in 0..hours.clamp(0, 24 * 365) {
                a.data_hour_grow(true, me, env)?;
            }
            a.data_grow_up(true, me, env)
        })?
        .transpose()
        .map_err(java)?;
        settle::settle(c.thread, &live);
        Ok(0)
    });

    // ---- sounds ----
    b.method("playBreedSound", |c| {
        let id = str_arg(c, 1).unwrap_or_default();
        breed_sound(&animal_of(c)?, &id)?;
        // The number of a playing sound: none can be asked about.
        Ok(c.push(0))
    });
    // `doDeathSplatterAndSounds(weapon, who, gory)`: one that dies in
    // somebody's hands only cries.
    b.method("doDeathSplatterAndSounds", |c| {
        let animal = animal_of(c)?;
        let cries = std::mem::take(&mut animal.borrow_mut().vars.do_death_sound);
        if cries {
            breed_sound(&animal, "death")?;
        }
        Ok(0)
    });
    for (name, id) in [("playDeadSound", "death"), ("playStressedSound", "stressed"), ("playSoundDebug", "idle")] {
        b.method(name, move |c| {
            breed_sound(&animal_of(c)?, id)?;
            Ok(0)
        });
    }

    // ---- the world ----
    b.method("addToWorld", |c| {
        put_in_world(&animal_of(c)?)?;
        Ok(0)
    });
    for name in ["removeFromWorld", "remove", "delete"] {
        b.method(name, |c| {
            take_from_world(&animal_of(c)?)?;
            Ok(0)
        });
    }
    // Leaving the world is leaving the square; Lua always asks for both.
    for name in ["removeFromSquare", "setSquare"] {
        b.method(name, |_| Ok(0));
    }
    // What the engine does by itself.
    for name in [
        "update", "updateStress", "updateLOS", "updateVocalProperties", "updateLoopingSounds", "unloaded",
        "updateLastTimeSinceUpdate", "removeFromUpdateLists", "sendExtraUpdateToClients", "sendImmediateToClients",
        "initializeStates", "drawRope", "renderShadow", "renderlast", "debugRandomIdleAnim", "debugRandomHappyAnim",
        "debugForceSit", "setAnimalZone",
    ] {
        b.method(name, |_| Ok(0));
    }

    // ---- its data ----
    data.method("setAttachedPlayer", |c| {
        let (animal, chr) = (animal_of(c)?, c.arg(1));
        // The rope is taken in hand.
        if !chr.is_nil() {
            let bag = method(c.thread, &chr, "getInventory", &[])?;
            let rope = method(c.thread, &bag, "getFirstType", &[Value::str("Rope")])?;
            if !rope.is_nil() {
                method(c.thread, &chr, "setPrimaryHandItem", &[rope])?;
            }
        }
        leash(&animal, other(c, 1).as_ref())?;
        Ok(0)
    });
    // ---- the values the animal's body has a say in ----
    data.method("setMilkQuantity", |c| {
        let (animal, v) = (animal_of(c)?, num_arg(c, 1) as f32);
        ask(&animal, |a, _, cx, _| a.data_set_milk_quantity(v, cx, &mut GameDraws))?;
        Ok(0)
    });
    data.method("setCanHaveMilk", |c| {
        let (animal, v) = (animal_of(c)?, bool_arg(c, 1));
        ask(&animal, |a, _, cx, _| a.data_set_can_have_milk(v, cx))?;
        Ok(0)
    });
    data.method("setWoolQuantity", |c| {
        let (animal, v, force) = (animal_of(c)?, num_arg(c, 1) as f32, bool_arg(c, 2));
        ask(&animal, |a, me, cx, _| a.data_set_wool_quantity(v, force, me, cx))?;
        Ok(0)
    });
    data.method("setSize", |c| {
        let (animal, v) = (animal_of(c)?, num_arg(c, 1) as f32);
        ask(&animal, |a, _, cx, _| a.data_set_size(v, cx))?.transpose().map_err(java)?;
        Ok(0)
    });
    data.method("setSizeForced", |c| {
        let (animal, v) = (animal_of(c)?, num_arg(c, 1) as f32);
        if let Some(f) = animal.try_borrow_mut().map_err(|_| busy())?.animal_fields_mut() {
            f.animal.data_set_size_forced(v);
        }
        Ok(0)
    });
    data.method("setWeight", |c| {
        let (animal, v) = (animal_of(c)?, num_arg(c, 1) as f32);
        ask(&animal, |a, _, cx, _| a.data_set_weight(v, cx))?;
        Ok(0)
    });
    data.method("setMaleGenome", |c| {
        let genes = (!c.arg(1).is_nil()).then(|| crate::bind_java_util::values_of(&c.arg(1)));
        if let Some(f) = animal_of(c)?.try_borrow_mut().map_err(|_| busy())?.animal_fields_mut() {
            f.animal.data.male_genome = genes.map(|genes| {
                let mut all = pz_characters::pz_animals::JHashMap::new();
                for gene in genes {
                    let Value::Object(o) = &gene else { continue };
                    let Some(gene) = o.as_any().downcast_ref::<LuaAnimalGene>().map(|g| g.0.borrow().clone()) else { continue };
                    if let Some(name) = gene.name.clone() {
                        all.insert(name, gene);
                    }
                }
                all
            });
        }
        Ok(0)
    });
    data.method("checkPoop", |c| {
        let (animal, meta, force) = (animal_of(c)?, bool_arg(c, 1), bool_arg(c, 2));
        let Some(live) = live_animals::current() else { return Ok(c.push(Value::Nil)) };
        let dung = with_animal(&live, &animal, |a, me, env| a.data_check_poop(meta, force, me, env))?
            .transpose()
            .map_err(java)?
            .flatten();
        settle::settle(c.thread, &live);
        let dung = dung.and_then(|d| live.item(d));
        Ok(c.push(dung.as_ref().map_or(Value::Nil, crate::bind_items::item_value)))
    });
    data.method("updateHealth", |c| {
        let animal = animal_of(c)?;
        let Some(live) = live_animals::current() else { return Ok(0) };
        with_animal(&live, &animal, |a, me, env| a.data_update_health(me, env))?;
        Ok(0)
    });
    data.method("updateHungerAndThirst", |c| {
        let (animal, meta) = (animal_of(c)?, bool_arg(c, 1));
        let Some(live) = live_animals::current() else { return Ok(0) };
        with_animal(&live, &animal, |a, me, env| a.data_update_hunger_and_thirst(meta, me, env.ctx))?;
        Ok(0)
    });
    data.method("setAttachedTree", |c| {
        let animal = animal_of(c)?;
        let tree = crate::bind_world_object::object_from_value(&c.arg(1)).map(|o| o.object.clone());
        let at = tree.as_ref().and_then(view::position).map(|(x, y, _)| (x, y));
        let tree = with_live(|live| tree.as_ref().map(|t| live.object_handle(t)));
        if let Some(f) = animal.try_borrow_mut().map_err(|_| busy())?.animal_fields_mut() {
            f.animal.data_set_attached_tree(tree, at);
        }
        Ok(0)
    });
    data.method("setBreed", |c| {
        let breed = match c.arg(1) {
            Value::Object(o) => {
                o.as_any().downcast_ref::<crate::bind_animals::LuaAnimalBreed>().map(|b| b.0.borrow().clone())
            }
            _ => None,
        };
        if let Some(f) = animal_of(c)?.try_borrow_mut().map_err(|_| busy())?.animal_fields_mut() {
            f.animal.data.breed = breed;
        }
        Ok(0)
    });
    data.method("updateLastTimeMilked", |c| {
        ask(&animal_of(c)?, |a, _, cx, _| a.data_update_last_time_milked(cx))?;
        Ok(0)
    });
    data.method("updateLastPregnancyTime", |c| {
        ask(&animal_of(c)?, |a, _, cx, _| a.data_update_last_pregnancy_time(cx))?;
        Ok(0)
    });
    data.method("checkFertilizedTime", |c| {
        ask(&animal_of(c)?, |a, _, cx, _| a.data_check_fertilized_time(cx))?;
        Ok(0)
    });
    data.method("resetEatingCheck", |c| {
        ask(&animal_of(c)?, |a, me, _, _| a.data_reset_eating_check(me))?;
        Ok(0)
    });
    data.method("eatItem", |c| {
        let (animal, item, ground) = (animal_of(c)?, crate::bind_items::item_arg_value(&c.arg(1)), bool_arg(c, 2));
        if let (Some(live), Some(item)) = (live_animals::current(), item) {
            let handle = live.item_handle(&item);
            with_animal(&live, &animal, |a, me, env| a.data_eat_item(handle, ground, me, env))?.transpose().map_err(java)?;
        }
        Ok(0)
    });
    for (name, grow_up) in [("hourGrow", false), ("growUp", true)] {
        data.method(name, move |c| {
            let (animal, meta) = (animal_of(c)?, bool_arg(c, 1));
            let Some(live) = live_animals::current() else { return Ok(0) };
            with_animal(&live, &animal, |a, me, env| {
                if grow_up {
                    a.data_grow_up(meta, me, env)
                } else {
                    a.data_hour_grow(meta, me, env)
                }
            })?
            .transpose()
            .map_err(java)?;
            settle::settle(c.thread, &live);
            Ok(0)
        });
    }
    register_player(thread);
}

/// `setAttachedPlayer(chr)`: the leash changes hands.
pub(crate) fn leash(animal: &LuaGameCharacterRef, holder: Option<&LuaGameCharacterRef>) -> LuaResult<()> {
    let (id, before) = {
        let mut a = animal.try_borrow_mut().map_err(|_| busy())?;
        let id = a.id;
        let Some(f) = a.animal_fields_mut() else { return Ok(()) };
        let before = f.animal.data.attached_player.and_then(view::character_id);
        f.animal.data.attached_player = holder.and_then(|h| h.try_borrow().ok()).map(|h| character_ref(h.id));
        if holder.is_some() {
            f.animal.data.attached_tree = None;
        }
        (id, before)
    };
    if let Some(old) = before.and_then(player_by_id) {
        old.try_borrow_mut().map_err(|_| busy())?.player.attached_animals.retain(|a| *a != id);
    }
    if let Some(h) = holder {
        let mut h = h.try_borrow_mut().map_err(|_| busy())?;
        if !h.player.attached_animals.contains(&id) {
            h.player.attached_animals.push(id);
        }
    }
    Ok(())
}

/// The animals among `ids`.
fn animals(ids: &[i32]) -> Vec<LuaGameCharacterRef> {
    with_live(|live| Some(ids.iter().filter_map(|id| live.by_id(*id)).collect())).unwrap_or_default()
}

/// What `IsoPlayer` has to do with animals.
fn register_player(thread: &mut Thread) {
    let p = expose_class(thread, ISO_PLAYER_CLASS, None);
    p.method("getAttachedAnimals", |c| {
        let ids = animal_char(c)?.try_borrow().map_err(|_| busy())?.player.attached_animals.clone();
        Ok(c.push(list_value(animals(&ids).iter().map(character_value).collect())))
    });
    p.method("getLuredAnimals", |c| {
        let ids = animal_char(c)?.try_borrow().map_err(|_| busy())?.player.lured_animals.clone();
        Ok(c.push(list_value(animals(&ids).iter().map(character_value).collect())))
    });
    p.method("addAttachedAnimal", |c| {
        let me = animal_char(c)?;
        if let Some(a) = other(c, 1) {
            leash(&a, Some(&me))?;
        }
        Ok(0)
    });
    p.method("removeAttachedAnimal", |c| {
        if let Some(a) = other(c, 1) {
            leash(&a, None)?;
        }
        Ok(0)
    });
    p.method("removeAllAttachedAnimals", |c| {
        let me = animal_char(c)?;
        let ids = std::mem::take(&mut me.try_borrow_mut().map_err(|_| busy())?.player.attached_animals);
        for a in animals(&ids) {
            leash(&a, None)?;
        }
        Ok(0)
    });
    p.method("setIsLuringAnimals", |c| {
        let on = bool_arg(c, 1);
        animal_char(c)?.try_borrow_mut().map_err(|_| busy())?.player.luring_animals = on;
        Ok(0)
    });
    p.method("lureAnimal", |c| {
        let (me, item) = (animal_char(c)?, crate::bind_items::item_arg_value(&c.arg(1)));
        let Some((x, y, z)) = square_of(&me)? else { return Ok(0) };
        let mut near = match crate::bind_designation::animal_zone_at((x, y, z))? {
            Some(zone) => live_animals::farm::animals_in(&[zone]),
            None => Vec::new(),
        };
        near.extend(around(&me, 10)?);
        for a in near {
            try_lure(c.thread, &a, &me, item.as_ref())?;
        }
        Ok(0)
    });
    p.method("stopLuringAnimals", |c| {
        let (me, eat) = (animal_char(c)?, bool_arg(c, 1));
        let this = c.arg(0);
        let held = method(c.thread, &this, "getPrimaryHandItem", &[])?;
        if held.is_nil() {
            return Ok(0);
        }
        let ids = {
            let mut p = me.try_borrow_mut().map_err(|_| busy())?;
            p.player.luring_animals = false;
            std::mem::take(&mut p.player.lured_animals)
        };
        for a in animals(&ids) {
            if eat {
                method(c.thread, &character_value(&a), "eatFromLured", &[this.clone(), held.clone()])?;
            }
            tell(&a, |a, cx| a.animal_cancel_luring(cx))?;
        }
        Ok(0)
    });
    p.method("petAnimal", comfort);
    p.method("getUseableAnimal", |c| {
        let me = animal_char(c)?;
        let Some((x, y, _)) = square_of(&me)? else { return Ok(c.push(Value::Nil)) };
        let ahead = {
            let (dx, dy) = me.try_borrow().map_err(|_| busy())?.vars.dir.delta();
            (x + dx, y + dy)
        };
        let far = |a: &LuaGameCharacterRef| {
            let (ax, ay, _) = square_of(a).ok()??;
            Some((ax - ahead.0).pow(2) + (ay - ahead.1).pow(2))
        };
        let nearest = around(&me, 2)?
            .into_iter()
            .filter_map(|a| Some((far(&a)?, a)))
            .min_by_key(|(d, _)| *d)
            .map(|(_, a)| a);
        Ok(c.push(nearest.as_ref().map_or(Value::Nil, character_value)))
    });
    drop(p);
    let anyone = expose_class(thread, crate::bind_character_sim::ISO_GAME_CHARACTER_CLASS, None);
    anyone.method("CanSee", |c| {
        let me = animal_char(c)?;
        let seen = match other(c, 1) {
            Some(it) => sees(c.thread, &me, &it)?,
            None => false,
        };
        Ok(c.push(seen))
    });
}

/// The animals on the squares from `reach` before to `reach - 1` after
/// where `me` stands.
fn around(me: &LuaGameCharacterRef, reach: i32) -> LuaResult<Vec<LuaGameCharacterRef>> {
    let Some((x, y, z)) = square_of(me)? else { return Ok(Vec::new()) };
    let close = |a: &LuaGameCharacterRef| {
        square_of(a).ok().flatten().is_some_and(|(ax, ay, az)| {
            az == z && (-reach..reach).contains(&(ax - x)) && (-reach..reach).contains(&(ay - y))
        })
    };
    Ok(with_live(|live| Some(live.list().into_iter().filter(close).collect())).unwrap_or_default())
}
