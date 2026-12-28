//! What the game's menus ask an animal: whether it can be milked, sheared,
//! picked up or petted, how it is doing and what it eats.
//!
//! The answers that need a rule of the game (age, seasons, milk, wool) are
//! `pz-animals`'; the rest is read off the animal's definition.

use pz_characters::character::animal::CtxClock;
use pz_characters::pz_animals::{Animal, AnimalCharacter, AnimalCtx, AnimalDefinitions, AnimalStat};
use pz_inventory::item::{InventoryItem, ItemKind};
use pz_inventory::shared::ItemRef;

use super::*;
use crate::live_animals::{self, view, LiveAnimals};

/// The animal beside its character, with the clock, the sandbox options and
/// its definition. `None` for one the installed game does not define.
pub(super) fn ask<R>(
    chr: &LuaGameCharacterRef,
    f: impl FnOnce(&mut Animal, &mut LuaGameCharacter, AnimalCtx<'_>, &AnimalDefinitions) -> R,
) -> LuaResult<Option<R>> {
    let Some(live) = live_animals::current() else { return Ok(None) };
    let sim = crate::bind_character_sim::current_sim_context();
    let (clock, sandbox) = (CtxClock(&*sim), sim.animal_sandbox());
    let ctx = AnimalCtx { defs: &live.defs, clock: &clock, sandbox: &sandbox };
    let mut chr = chr.try_borrow_mut().map_err(|_| busy())?;
    let Some(adef) = chr.animal_fields().and_then(|f| f.def.as_ref()).map(|d| d.adef.clone()) else {
        return Ok(None);
    };
    Ok(chr.with_animal(|a, me| f(a, me, ctx, &adef)))
}

fn text(key: &str) -> String {
    crate::item_tooltip::tr(key)
}

fn filled(s: &Option<String>) -> bool {
    s.as_deref().is_some_and(|s| !s.is_empty())
}

/// How hungry or thirsty it is.
fn need(me: &LuaGameCharacter, stat: AnimalStat) -> f32 {
    AnimalCharacter::stat(me, stat)
}

fn strings(list: Option<&Vec<String>>) -> Value {
    list_value(list.into_iter().flatten().map(|s| Value::str(s)).collect())
}

/// `getEatTypePossibleFromHand()`.
fn eats_from_hand(a: &Animal, d: &AnimalDefinitions) -> Vec<String> {
    let mut all: Vec<String> = d.feed_by_hand_type.iter().flatten().cloned().collect();
    all.extend(d.eat_type_trough.iter().flatten().cloned());
    if a.is_baby().unwrap_or(false) {
        all.extend(a.breed().and_then(|b| b.milk_type.clone()).filter(|m| !m.is_empty()));
    }
    all.push("AnimalMilk".into());
    all
}

/// `Food.isSpice()`: its script's `Spice`.
fn is_spice(item: &InventoryItem) -> bool {
    item.template.script.as_ref().is_some_and(|s| s.0.try_borrow().is_ok_and(|s| s.spice))
}

/// `canEatThis(item)`: what it takes from a trough.
pub(super) fn eats_from_trough(d: &AnimalDefinitions, item: &InventoryItem) -> bool {
    let eats = |s: Option<&str>| s.is_some_and(|s| d.eat_type_trough.iter().flatten().any(|t| t == s));
    let food_type = || match view::AnimalView::feed_kind(item) {
        pz_characters::pz_animals::env::FeedItemKind::Food { food_type, .. } => food_type,
        _ => None,
    };
    eats(Some("All"))
        || eats(Some(&item.get_full_type()))
        || eats(live_animals::farm::animal_feed_type(item).as_deref())
        || eats(food_type().as_deref())
}

/// The name an item goes by in those lists, and its second one: `None` for
/// what no animal eats out of a hand (`getAllFoodsForAnimals`).
fn as_animal_food(item: &InventoryItem) -> Option<(String, Option<String>)> {
    let feed = live_animals::farm::animal_feed_type(item).filter(|f| !f.is_empty());
    let food = match (&item.kind, view::AnimalView::feed_kind(item)) {
        (ItemKind::Food(f), pz_characters::pz_animals::env::FeedItemKind::Food { food_type, hunger_change, .. }) => {
            Some((f.milk_type.clone(), food_type, hunger_change))
        }
        _ => None,
    };
    let edible = food.as_ref().is_some_and(|(milk, kind, hunger)| {
        (matches!(kind.as_deref(), Some("Fruits" | "Vegetables")) || milk.is_some())
            && *hunger < 0.0
            && !item.is_rotten()
            && !is_spice(item)
    });
    if feed.is_none() && !edible {
        return None;
    }
    let (milk, kind) = food.map_or((None, None), |(milk, kind, _)| (milk, kind));
    Some((feed.or(milk).unwrap_or_else(|| item.get_full_type()), kind))
}

/// What `chr` carries that the animal eats from a hand
/// (`getAllPossibleFoodFromInv`).
pub(super) fn food_of(animal: &LuaGameCharacterRef, chr: &LuaGameCharacterRef) -> LuaResult<Vec<ItemRef>> {
    let Some(eats) = ask(animal, |a, _, _, d| eats_from_hand(a, d))? else { return Ok(Vec::new()) };
    let bag = chr.try_borrow().map_err(|_| busy())?.items.inventory.clone();
    let items = bag.try_borrow().map_err(|_| busy())?.items.clone();
    let wanted = |i: &ItemRef| {
        let food = i.try_borrow().ok().and_then(|i| as_animal_food(&i));
        food.is_some_and(|(name, kind)| eats.contains(&name) || kind.is_some_and(|k| eats.contains(&k)))
    };
    Ok(items.into_iter().filter(wanted).collect())
}

/// `Float.toString(PZMath.roundFloat(v, 2))`.
fn rounded(v: f32) -> String {
    pz_kahlua::exec::java_value_of(&Value::Num(f64::from((v * 100.0).round() / 100.0)))
}

/// The age in words: who knows little of animals only tells the young from
/// the grown.
fn age_text(a: &Animal, me: &LuaGameCharacter, cx: AnimalCtx<'_>, d: &AnimalDefinitions, cheat: bool, skill: i32) -> String {
    let days = a.days_survived(me);
    let unskilled = skill < 4 && !crate::bind_core::shared_core().borrow().animal_cheat;
    let mut words = String::new();
    let mut until = String::new();
    if a.is_baby().unwrap_or(false) {
        let stage = d.stages.iter().find(|s| s.stage == a.animal_type && filled(&s.next_stage));
        if let Some(stage) = stage {
            let grown = stage.age_to_grow_for(a.used_gene("ageToGrow").map(|g| g.current_value));
            let half = days < grown / 2;
            words = text(if half && !unskilled { "IGUI_Animal_Baby" } else { "IGUI_Animal_Juvenile" });
            until = format!("/ {}", if half { grown / 2 } else { grown });
        }
    } else {
        let weaned = a.min_age_for_baby(cx);
        (words, until) = if days > d.min_age * 2 {
            let old = a.is_geriatric(me, cx);
            let last = ((a.max_age_geriatric(cx) - d.min_age as f32) * 0.8) as i32;
            (text(if old { "IGUI_Animal_Geriatric" } else { "IGUI_Animal_Adult" }), format!("/ {last}"))
        } else if days < weaned {
            (text("IGUI_Animal_JuvenileWeaned"), format!("/ {weaned}"))
        } else {
            (text("IGUI_Animal_Adolescent"), format!("/ {}", d.min_age * 2))
        };
        if unskilled {
            words = text("IGUI_Animal_Adult");
        }
    }
    if cheat {
        words += &format!(" ( {days}{until})({:?} hrs)", me.hours_survived);
    }
    words
}

fn health_text(a: &Animal, me: &LuaGameCharacter, cx: AnimalCtx<'_>, cheat: bool, skill: i32) -> String {
    let health = f64::from(me.health);
    let mut words = text(if skill < 5 {
        if health < 0.7 { "IGUI_Animal_Sickly" } else { "IGUI_Animal_Healthy" }
    } else if health > 0.8 {
        "IGUI_Animal_Healthy"
    } else if health > 0.55 {
        "IGUI_Animal_OffColor"
    } else if health > 0.3 {
        "IGUI_Animal_Sickly"
    } else {
        "IGUI_Animal_Dying"
    });
    if cheat {
        words += &format!(" ({})", rounded(me.health));
        if a.is_geriatric(me, cx) {
            words += " losing health due to age.";
        }
    }
    words
}

/// How fed and watered it looks.
fn appearance_text(hunger: f32, thirst: f32, cheat: bool) -> String {
    let of = |v: f32, names: [&str; 3]| {
        let v = f64::from(v);
        text(names[if v < 0.3 { 0 } else if v < 0.6 { 1 } else { 2 }])
    };
    let mut words = format!(
        "{}, {}",
        of(hunger, ["IGUI_Animal_WellFed", "IGUI_Animal_Underfed", "IGUI_Animal_Starving"]),
        of(thirst, ["IGUI_Animal_FullyWatered", "IGUI_Animal_Thirsty", "IGUI_Animal_DyingThirst"])
    );
    if cheat {
        let short = |v: f32| ((v * 100.0).round() / 100.0).to_string();
        words += &format!(" ({},{})", short(hunger), short(thirst));
    }
    words
}

fn stress_text(stress: f32, cheat: bool, skill: i32) -> String {
    let mut words = text(match stress {
        s if skill < 4 => if s > 40.0 { "IGUI_Animal_Stressed" } else { "IGUI_Animal_Calm" },
        s if s > 80.0 => "IGUI_Animal_Agitated",
        s if s > 60.0 => "IGUI_Animal_Stressed",
        s if s > 40.0 => "IGUI_Animal_Unnerved",
        _ => "IGUI_Animal_Calm",
    });
    if cheat {
        words += &format!(" ({})", rounded(stress));
    }
    words
}

/// `getFullName()`.
pub(crate) fn full_name(a: &Animal) -> String {
    let mut name = match &a.custom_name {
        Some(name) if !name.is_empty() => name.clone(),
        _ => {
            let kind = text(&format!("IGUI_AnimalType_{}", a.animal_type.as_deref().unwrap_or("null")));
            match a.breed() {
                Some(b) => {
                    let breed = text(&format!("IGUI_Breed_{}", b.name.as_deref().unwrap_or("null")));
                    crate::item_tooltip::tr_args("IGUI_AnimalFullName", &[&breed, &kind])
                }
                None => kind,
            }
        }
    };
    if a.is_wild() {
        name += &format!(" ({})", text("IGUI_Animal_Wild"));
    }
    name
}

fn icon(a: &Animal, me: &LuaGameCharacter) -> Option<String> {
    a.data_inventory_icon_texture_name(me).ok().flatten()
}

/// Registers the questions on `IsoAnimal` (`b`) and `AnimalData` (`data`).
pub(super) fn register(b: &crate::expose::ClassBuilder, data: &crate::expose::ClassBuilder) {
    /// `|animal, character, clock and options, definition, call| value`.
    macro_rules! ask {
        ($class:ident, $($name:literal)|+, |$a:pat_param, $me:pat_param, $cx:pat_param, $d:pat_param, $c:ident| $body:expr) => {
            $($class.method($name, |$c| {
                let chr = animal_of($c)?;
                let v: Option<Value> = ask(&chr, |$a, $me, $cx, $d| Lua::lua($body))?;
                Ok($c.push(v.unwrap_or(Value::Nil)))
            });)+
        };
    }

    // ---- what can be done with it ----
    ask!(b, "canBeFeedByHand", |_, _, _, d, _c| d.can_be_feed_by_hand);
    ask!(b, "canBeKilledWithoutWeapon", |_, _, _, d, _c| d.can_be_killed_without_weapon);
    ask!(b, "canBeMilked", |_, _, _, d, _c| d.can_be_milked);
    ask!(b, "readyToBeMilked", |a, _, _, d, _c| a.data.milk_qty > 1.0 && d.can_be_milked);
    ask!(b, "canBeSheared", |a, _, cx, _, _c| a.can_be_sheared(cx));
    ask!(b, "readyToBeSheared", |a, _, cx, _, _c| a.data.wool_qty > 1.0 && a.can_be_sheared(cx));
    ask!(b, "canBePet", |_, _, _, d, _c| d.can_be_pet);
    b.method("canBePicked", |c| {
        let (animal, chr) = (animal_of(c)?, c.arg(1));
        for anything in ["isUnlimitedCarry", "isGodMod"] {
            if method(c.thread, &chr, anything, &[])?.truthy() {
                return Ok(c.push(true));
            }
        }
        let strength = crate::item_tooltip::chr::perk_level(c.thread, &chr, "Strength")?;
        let can = ask(&animal, |a, _, _, d| d.can_be_picked && a.data.weight < (40 + strength * 7) as f32)?;
        Ok(c.push(can == Some(true)))
    });
    ask!(b, "canClimbStairs", |_, _, _, d, _c| d.can_climb_stairs);
    ask!(b, "canClimbFences", |_, _, _, d, _c| d.can_climb_fences);
    ask!(b, "canHaveEggs", |_, _, _, d, _c| d.eggs_per_day > 0);
    ask!(b, "canPoop", |_, _, _, d, _c| d.dung.is_some());
    ask!(b, "hasUdder", |_, _, _, d, _c| d.udder);
    ask!(b, "needMom", |_, _, _, d, _c| d.need_mom);
    ask!(b, "needHutch", |_, _, _, d, _c| d.hutches.as_ref().is_some_and(|h| !h.is_empty()));
    ask!(b, "attackOtherMales", |a, me, _, d, _c| {
        !a.is_baby().unwrap_or(false) && !AnimalCharacter::is_female(me) && !d.dont_attack_other_male
    });
    ask!(b, "haveHappyAnim", |_, _, _, d, _c| d.happy_anim > 0);
    ask!(b, "canDoAction", |a, me, _, d, _c| {
        !attacking(me, d) && !me.animal_is_sitting() && !a.behavior.block_movement && !me.animal_is_moving()
    });
    ask!(b, "canBePutInHutch", |a, _, _, d, c| {
        let hutch = crate::bind_world_object::object_from_value(&c.arg(1)).map(|o| o.object.clone());
        let kind = hutch.as_ref().and_then(crate::bind_world_object::hutch::kind);
        let _ = a;
        kind.is_some_and(|k| d.hutches.as_ref().is_some_and(|h| h.contains(&k)))
    });

    // ---- who it is ----
    ask!(b, "getAdef", |_, _, _, d, _c| crate::bind_animals::def_value(d.clone()));
    for class in [b, data] {
        ask!(class, "getBreed", |a, _, _, _, _c| a.breed().cloned().map_or(Value::Nil, crate::bind_animals::breed_value));
        ask!(class, "getInventoryIconTextureName", |a, me, _, _, _c| opt_str(&icon(a, me)));
    }
    b.method("getInventoryIconTexture", |c| {
        let chr = animal_of(c)?;
        let name = ask(&chr, |a, me, _, _| icon(a, me))?.flatten();
        let v = match name {
            Some(name) => call_global(c.thread, "getTexture", &[Value::str(&name)])?,
            None => Value::Nil,
        };
        Ok(c.push(v))
    });
    ask!(b, "GetAnimSetName", |_, _, _, d, _c| opt_str(&d.animset));
    ask!(b, "getMate", |_, _, _, d, _c| opt_str(&d.mate));
    ask!(b, "getBabyType", |_, _, _, d, _c| opt_str(&d.baby_type));
    ask!(b, "getNextStageAnimalType", |a, _, _, _, _c| opt_str(
        &a.data.current_stage.as_ref().and_then(|s| s.next_stage.clone())
    ));
    ask!(b, "getMilkType", |a, _, _, _, _c| opt_str(&a.breed().and_then(|b| b.milk_type.clone())));
    ask!(b, "getMilkAnimPreset", |_, _, _, d, _c| opt_str(&d.milk_anim_preset));
    ask!(b, "getFeedByHandAnim", |_, _, _, d, _c| opt_str(&d.feed_by_hand_anim));
    ask!(b, "getFeatherItem", |a, _, _, _, _c| opt_str(&a.breed().and_then(|b| b.feather_item.clone())));
    ask!(b, "getFeatherNumber", |a, _, _, _, _c| {
        let breed = a.breed().filter(|b| !a.is_baby().unwrap_or(false) && filled(&b.feather_item));
        breed.map_or(0, |b| (b.max_feather.max(0) as f32 * a.data.size) as i32)
    });
    ask!(b, "getEatTypePossibleFromHand", |a, _, _, d, _c| strings(Some(&eats_from_hand(a, d))));
    ask!(b, "getMinAgeForBaby", |a, _, cx, _, _c| a.min_age_for_baby(cx));
    ask!(b, "getEggsPerDay", |_, _, _, d, _c| d.eggs_per_day);
    ask!(b, "getMinClutchSize", |_, _, _, d, _c| d.min_clutch_size);
    ask!(b, "getMaxClutchSize", |_, _, _, d, _c| d.max_clutch_size);
    ask!(b, "getFertilizedTimeMax", |_, _, _, d, _c| d.fertilized_time_max);
    ask!(b, "getHungerBoost", |_, _, _, d, _c| d.hunger_boost);
    ask!(b, "getThirstBoost", |_, _, _, d, _c| d.thirst_boost);
    ask!(b, "getThumpDelay", |a, _, _, _, _c| a.thump_delay);
    ask!(b, "calcDamage", |_, me, _, _, _c| me.animal_calc_damage().unwrap_or(0.0));
    ask!(b, "getLastCellSavedToX", |a, _, _, _, _c| a.last_cell_saved_to_x);
    ask!(b, "getLastCellSavedToY", |a, _, _, _, _c| a.last_cell_saved_to_y);
    // The room it takes grows with it, as its corpse does.
    ask!(b, "getAnimalTrailerSize", |a, _, _, d, _c| trailer_size(a, d));
    ask!(b, "getCorpseSize", |_, _, _, d, _c| d.corpse_size);
    ask!(b, "getCorpseLength", |_, _, _, d, _c| d.corpse_length);
    ask!(b, "getBloodQuantity", |a, _, _, d, _c| {
        let weight = a.data.weight;
        let grown = (weight - d.min_weight) / (d.max_weight - weight);
        (d.min_blood + (d.max_blood - d.min_blood) * grown) / 100.0
    });
    ask!(b, "shouldAnimalStressAboveGround", |_, me, _, d, _c| d.stress_above_ground && me.vars.z > 0.0);
    b.method("getFullName", |c| {
        let animal = animal_of(c)?;
        let name = animal.try_borrow().map_err(|_| busy())?.animal_fields().map(|f| full_name(&f.animal));
        Ok(c.push(name.map_or(Value::Nil, Value::from)))
    });

    // ---- how it is ----
    ask!(b, "haveMatingSeason", |a, _, cx, _, _c| a.have_mating_season(cx));
    ask!(b, "isInMatingSeason", |a, _, cx, _, _c| a.is_in_mating_season(cx));
    ask!(b, "isGeriatric", |a, me, cx, _, _c| a.is_geriatric(me, cx));
    ask!(b, "isHappy", |_, me, _, _, _c| me.variable_string("idleAction").starts_with("happy"));
    ask!(b, "isHeld", |a, _, _, _, _c| a.held_by.is_some());
    ask!(b, "isAnimalAttacking", |_, me, _, d, _c| attacking(me, d));
    ask!(b, "isSkinRemoved", |_, me, _, _, _c| me.says("skinned"));
    ask!(b, "shouldBeSkeleton", |a, _, _, _, _c| a.should_be_skeleton);
    ask!(b, "shouldFollowWall", |a, _, _, _, _c| a.should_follow_wall);
    ask!(b, "getAgeText", |a, me, cx, d, c| Value::str(&age_text(a, me, cx, d, bool_arg(c, 1), int_arg(c, 2))));
    ask!(b, "getHealthText", |a, me, cx, _, c| Value::str(&health_text(a, me, cx, bool_arg(c, 1), int_arg(c, 2))));
    ask!(b, "getAppearanceText", |_, me, _, _, c| {
        Value::str(&appearance_text(need(me, AnimalStat::Hunger), need(me, AnimalStat::Thirst), bool_arg(c, 1)))
    });
    ask!(b, "getStressTxt", |a, _, _, _, c| Value::str(&stress_text(a.stress_level, bool_arg(c, 1), int_arg(c, 2))));
    for never in ["canRagdoll", "allowsTwist", "shouldBecomeZombieAfterDeath", "isLocalPlayer", "isAnimalRunningToDeathPosition"] {
        b.method(never, |c| Ok(c.push(false)));
    }

    // ---- what it eats ----
    for name in ["getPossibleLuringItems", "getAllPossibleFoodFromInv"] {
        b.method(name, |c| {
            let animal = animal_of(c)?;
            let food = match other(c, 1) {
                Some(chr) => food_of(&animal, &chr)?,
                None => Vec::new(),
            };
            Ok(c.push(list_value(food.iter().map(crate::bind_items::item_value).collect())))
        });
    }
    b.method("canEatFromTrough", |c| {
        let animal = animal_of(c)?;
        let trough = crate::bind_world_object::object_from_value(&c.arg(1)).map(|o| o.object.clone());
        let mut found = None;
        if let (Some(live), Some(trough)) = (live_animals::current(), trough) {
            let handle = live.object_handle(&trough);
            found = with_animal(&live, &animal, |a, _, env| {
                let ctx = env.ctx;
                a.data_can_eat_from_trough(handle, ctx, env)
            })?
            .flatten()
            .and_then(|i| live.item(i));
        }
        Ok(c.push(found.as_ref().map_or(Value::Nil, crate::bind_items::item_value)))
    });

    // ---- its family and where it is ----
    b.method("getMother", |c| {
        let animal = animal_of(c)?;
        let found = with_live(|live| {
            let a = animal.try_borrow().ok()?;
            let f = a.animal_fields()?;
            f.animal
                .mother
                .and_then(view::character_id)
                .and_then(|id| live.by_id(id))
                .or_else(|| (f.animal.mother_id > 0).then(|| live.by_animal_id(f.animal.mother_id)).flatten())
        });
        Ok(c.push(found.as_ref().map_or(Value::Nil, character_value)))
    });
    b.method("getBabies", |c| {
        let animal = animal_of(c)?;
        let babies: Vec<Value> = with_live(|live| {
            let id = animal.try_borrow().ok()?.animal_fields()?.animal.animal_id;
            let is_his = |a: &LuaGameCharacterRef| {
                a.try_borrow().is_ok_and(|a| {
                    a.animal_fields().is_some_and(|f| f.animal.mother_id == id && f.animal.is_baby().unwrap_or(false))
                })
            };
            Some(live.list().iter().filter(|a| is_his(a)).map(character_value).collect())
        })
        .unwrap_or_default();
        Ok(c.push(list_value(babies)))
    });
    b.method("getDZone", |c| {
        let zone = zone_of(&animal_of(c)?)?;
        Ok(c.push(zone.as_ref().map(crate::bind_designation::zone_value).transpose()?.unwrap_or(Value::Nil)))
    });
    b.method("getConnectedDZone", |c| {
        let zone = zone_of(&animal_of(c)?)?;
        let zones: Vec<Value> = zone
            .iter()
            .flat_map(live_animals::farm::connected)
            .map(|z| crate::bind_designation::zone_value(&z))
            .collect::<LuaResult<_>>()?;
        Ok(c.push(list_value(zones)))
    });
    for (class, name) in [(b, "getHutch"), (data, "getRegionHutch")] {
        class.method(name, |c| {
            let animal = animal_of(c)?;
            let hutch = with_live(|live| {
                let handle = animal.try_borrow().ok()?.animal_fields()?.animal.hutch;
                handle.and_then(|h| live.object(h))
            });
            Ok(c.push(hutch.as_ref().map(crate::bind_world_object::object_value).transpose()?.unwrap_or(Value::Nil)))
        });
    }
    b.method("getHook", |c| {
        let at = animal_of(c)?.try_borrow().map_err(|_| busy())?.animal_fields().and_then(|f| f.animal.hook);
        let hook = at.and_then(crate::live_animals::settle::hook_at);
        Ok(c.push(hook.as_ref().map(crate::bind_world_object::object_value).transpose()?.unwrap_or(Value::Nil)))
    });
    b.method("getRandomSquareInZone", |c| {
        let animal = animal_of(c)?;
        let mut square = None;
        if let Some(live) = live_animals::current() {
            square = with_animal(&live, &animal, |a, _, env| a.random_square_in_zone(env))?.flatten();
        }
        let at = square.and_then(pz_characters::pz_animals::square_ref_xyz);
        Ok(c.push(at.map_or(Value::Nil, |(x, y, z)| crate::bind_world::square_value(x, y, z))))
    });

    // ---- its growth ----
    ask!(data, "canHaveBaby", |a, me, cx, _, _c| a.data_can_have_baby(me, cx));
    ask!(data, "canBePregnant", |a, me, cx, _, _c| a.data_can_be_pregnant(me, cx));
    ask!(data, "getPregnantPeriod", |a, _, cx, _, _c| a.data_pregnant_period(cx));
    ask!(data, "getTimeBeforeNextPregnancy", |a, _, cx, _, _c| a.data_time_before_next_pregnancy(cx));
    ask!(data, "getLastPregnancyPeriod", |a, _, cx, _, _c| opt_str(&a.data_last_pregnancy_period(cx)));
    ask!(data, "getClutchSize", |a, _, _, _, _c| a.data.clutch_size);
    ask!(data, "haveLayingEggPeriod", |a, _, cx, _, _c| a.data_have_laying_egg_period(cx));
    ask!(data, "isInLayingEggPeriod", |a, _, cx, _, _c| a.data_is_in_laying_egg_period(cx.clock.calendar_millis(), cx));
    ask!(data, "getGeriatricPercentage", |a, _, cx, _, _c| a.geriatric_percentage(cx));
    ask!(data, "getMaxAgeGeriatric", |a, _, cx, _, _c| a.max_age_geriatric(cx));
    ask!(data, "getAgeGrowModifier", |a, _, cx, _, _c| a.data_age_grow_modifier(cx));
    ask!(data, "getHealthLoss", |a, _, cx, _, c| a.data_health_loss((!c.arg(1).is_nil()).then(|| num_arg(c, 1) as f32), cx));
    ask!(data, "reduceHealthDueToMilk", |a, _, cx, _, _c| a.data_reduce_health_due_to_milk(cx));
    ask!(data, "getMinSize", |a, _, cx, _, _c| a.min_size(cx).unwrap_or(0.0));
    ask!(data, "getMaxSize", |a, _, cx, _, _c| a.max_size(cx).unwrap_or(1.0));
    ask!(data, "getMinWeight", |a, _, cx, _, _c| a.min_weight(cx));
    ask!(data, "getMaxWeight", |a, _, cx, _, _c| a.max_weight(cx));
    ask!(data, "getMinMilk", |a, _, cx, _, _c| a.min_milk(cx));
    ask!(data, "getMaxMilk", |a, _, cx, _, _c| a.max_milk(cx));
    ask!(data, "getMilkInc", |a, _, cx, _, _c| a.data_milk_inc(cx));
    ask!(data, "getMaxWool", |a, _, cx, _, _c| a.max_wool(cx));
    ask!(data, "getWoolInc", |a, _, cx, _, _c| a.data_wool_inc(cx));
    ask!(data, "getLastTimeMilkedInHour", |a, _, cx, _, _c| a.data_last_time_milked_in_hour(cx));
    ask!(data, "getLastImpregnatePeriod", |a, me, cx, _, _c| a.data_last_impregnate_period(me, cx));
    ask!(data, "getGrowStage", |_, _, _, d, _c| list_value(
        d.stages.iter().cloned().map(crate::bind_animals::stage_value).collect()
    ));
    data.method("getAttachedPlayer", |c| {
        let id = animal_of(c)?.try_borrow().map_err(|_| busy())?.animal_fields().and_then(|f| f.animal.data.attached_player);
        let player = id.and_then(view::character_id).and_then(player_by_id);
        Ok(c.push(player.as_ref().map_or(Value::Nil, character_value)))
    });
    data.method("getAttachedTree", |c| {
        let at = animal_of(c)?.try_borrow().map_err(|_| busy())?.animal_fields().and_then(|f| f.animal.data.attached_tree);
        let tree = with_live(|live| at.and_then(|t| live.object(t)));
        Ok(c.push(tree.as_ref().map(crate::bind_world_object::object_value).transpose()?.unwrap_or(Value::Nil)))
    });
}

/// `isAnimalAttacking()`.
fn attacking(me: &LuaGameCharacter, d: &AnimalDefinitions) -> bool {
    me.animal_fields().is_some_and(|f| f.atk_target.is_some() || d.can_thump && f.thump_target.is_some())
}

/// How much of a trailer it fills.
pub(crate) fn trailer_size(a: &Animal, d: &AnimalDefinitions) -> f32 {
    d.trailer_base_size * a.data.size
}

fn zone_of(animal: &LuaGameCharacterRef) -> LuaResult<Option<pz_world::designation::DesignationZoneRef>> {
    let (known, (x, y, z)) = {
        let a = animal.try_borrow().map_err(|_| busy())?;
        let known = a.animal_fields().and_then(|f| f.animal.d_zone);
        (known, (a.vars.x.floor() as i32, a.vars.y.floor() as i32, a.vars.z.floor() as i32))
    };
    match with_live(|live| known.and_then(|h| live.zone(h))) {
        Some(zone) => Ok(Some(zone)),
        None => crate::bind_designation::animal_zone_at((x, y, z)),
    }
}

pub(super) fn with_live<R>(f: impl FnOnce(&LiveAnimals) -> Option<R>) -> Option<R> {
    live_animals::current().and_then(|live| f(&live))
}
