//! What was asked for last: who may open what, the push-ups' pace, how long
//! one has lived, the tilesets, a sound put anywhere, corpses on a hook.

use super::*;
use crate::bind_dead_body::dead_body_of;
use crate::bind_java_util::list_value;
use crate::expose::{bool_arg, num_arg};
use std::cell::RefCell;
use pz_world::save::visual::DeadBodyRef;
use std::rc::{Rc, Weak};

const CHARACTER: &str = "zombie.characters.IsoGameCharacter";
const PLAYER: &str = "zombie.characters.IsoPlayer";
const WORLD: &str = "zombie.iso.IsoWorld";

pub(super) fn register(t: &mut Thread) {
    people(t);
    crafts(t);
    containers(t);
    scripts(t);
    corpses(t);
    // Nobody else to tell.
    for class in ["zombie.inventory.InventoryItem", OBJECT] {
        expose_class(t, class, None).method("sendSyncEntity", |_| Ok(0));
    }
    let b = &expose_class(t, WORLD, None);
    // `getAllTilesName()` and `getAllTiles(tileset)`, for who picks tiles by
    // hand.
    b.method("getAllTilesName", |c| {
        let names = tilesets(None)?.into_iter().map(Value::from).collect();
        Ok(c.push(list_value(names)))
    });
    b.method("getAllTiles", |c| {
        let of = str_arg(c, 1);
        let names = tilesets(Some(of.as_deref().unwrap_or_default()))?;
        Ok(c.push(list_value(names.into_iter().map(Value::from).collect())))
    });
    // `getFreeEmitter([x, y, z])`: it goes back by itself once silent.
    b.method("getFreeEmitter", |c| {
        let at = [1, 2, 3].map(|i| num_arg(c, i) as f32);
        Ok(c.push(crate::bind_audio::world_emitter_value((c.nargs() > 3).then_some(at))))
    });
    crate::bind_audio::register_emitter_owners(b);
    b.method("getZombiesEnabled", |c| {
        let off = crate::bind_sandbox::current_int("Zombies").unwrap_or(4) == 6;
        Ok(c.push(!off))
    });
    let b = &expose_class(t, "zombie.GameTime", None);
    b.method("getDaysSurvived", |c| {
        let longest = (0..crate::bind_players::MAX_PLAYERS)
            .filter_map(crate::bind_players::player)
            .map(|p| p.borrow().hours_survived)
            .fold(0.0, f64::max);
        Ok(c.push((longest as i32 / 24 % 30) as f64))
    });
    // The original says that it means nothing, and gives what no one counts.
    b.method("getHoursSurvived", |c| Ok(c.push(0.0)));
    b.method("getTimeSurvived", |c| {
        let who = c.arg(1);
        let v = call_or(c.thread, &who, "getTimeSurvived", &[], Value::str(""))?;
        Ok(c.push(v))
    });
}

fn people(t: &mut Thread) {
    // Whether nothing keeps a container from them, and what does.
    let shut = |c: &mut NativeCall<'_>| -> LuaResult<&'static str> {
        let (this, container) = (c.arg(0), c.arg(1));
        if call_or(c.thread, &container, "doesVehicleDoorNeedOpening", &[], Value::Bool(false))?.truthy() {
            let can = call_or(c.thread, &container, "canCharacterOpenVehicleDoor", &[this], Value::Bool(true))?.truthy();
            return Ok(if can { "IGUI_Tooltip_DoorClosed" } else { "IGUI_Tooltip_VehicleDoorLocked" });
        }
        let locked = call_or(c.thread, &container, "isLockedToCharacter", &[this], Value::Bool(false))?.truthy();
        Ok(if locked { "IGUI_Tooltip_ContainerLocked" } else { "" })
    };
    let b = &expose_class(t, CHARACTER, None);
    b.method("canAccessContainer", move |c| {
        let v = matches!(shut(c)?, "" | "IGUI_Tooltip_DoorClosed");
        Ok(c.push(v))
    });
    b.method("getContainerToolTip", move |c| {
        let v = shut(c)?;
        Ok(c.push(Value::str(v)))
    });

    let b = &expose_class(t, PLAYER, Some(CHARACTER));
    b.method("setFitnessSpeed", |c| {
        let this = c.arg(0);
        let globals = c.thread.globals().clone();
        let one = |class: &str, name: &str| match globals.get_str(class) {
            Value::Table(t) => t.get_str(name),
            _ => Value::Nil,
        };
        let fitness = call_or(c.thread, &this, "getPerkLevel", &[one("Perks", "Fitness")], Value::Num(0.0))?;
        let tired = call_or(c.thread, &this, "getMoodleLevel", &[one("MoodleType", "ENDURANCE")], Value::Num(0.0))?;
        let (speed, struggles) = pace(fitness.as_num().unwrap_or(0.0) as f32, tired.as_num().unwrap_or(0.0) as f32);
        call_or(c.thread, &this, "clearVariable", &[Value::str("FitnessStruggle")], Value::Nil)?;
        if struggles {
            call_or(c.thread, &this, "setVariable", &[Value::str("FitnessStruggle"), Value::Bool(true)], Value::Nil)?;
        }
        call_or(c.thread, &this, "setVariable", &[Value::str("FitnessSpeed"), Value::Num(f64::from(speed))], Value::Nil)?;
        Ok(0)
    });
    b.method("getPlayerCraftHistory", |c| {
        let v = CraftHistory(c.arg(0));
        Ok(c.push(Value::Object(Rc::new(v))))
    });
}

/// How fast the exercises go, and whether it shows that they cost.
fn pace(fitness: f32, tired: f32) -> (f32, bool) {
    let speed = (fitness / 5.0 / 1.1 - tired / 20.0).min(1.5);
    if speed < 0.85 { (1.0, true) } else { (speed, false) }
}

/// `PlayerCraftHistory` of a player.
struct CraftHistory(Value);

const CRAFT_HISTORY: &str = "zombie.characters.PlayerCraftHistory";
const CRAFT_ENTRY: &str = "zombie.characters.PlayerCraftHistory$CraftHistoryEntry";

impl LuaObject for CraftHistory {
    fn class_name(&self) -> &str {
        CRAFT_HISTORY
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// How many times something was made, and when last.
struct CraftEntry(i32, f64);

impl LuaObject for CraftEntry {
    fn class_name(&self) -> &str {
        CRAFT_ENTRY
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn crafts(t: &mut Thread) {
    fn owner(c: &NativeCall<'_>) -> LuaResult<Value> {
        let o = this::<CraftHistory>(c)?;
        Ok(o.as_any().downcast_ref::<CraftHistory>().map(|h| h.0.clone()).unwrap_or_default())
    }
    let b = &expose_class(t, CRAFT_HISTORY, None);
    b.method("addCraftHistoryCraftedEvent", |c| {
        let name = str_arg(c, 1).unwrap_or_default();
        crate::bind_craft_recipe_manager::add_to_craft_history(&owner(c)?, &name)?;
        Ok(0)
    });
    b.method("getCraftHistoryFor", |c| {
        let name = str_arg(c, 1).unwrap_or_default();
        let who = crate::bind_character_sim::chr_from_value(&owner(c)?);
        let entry = who.and_then(|w| w.borrow().player_fields.craft_history.get(&name).copied());
        let v = entry.map_or(CraftEntry(0, 0.0), |e| CraftEntry(e.craft_count, e.last_craft_time));
        Ok(c.push(Value::Object(Rc::new(v))))
    });
    let b = &expose_class(t, CRAFT_ENTRY, None);
    fn entry<R>(c: &NativeCall<'_>, f: impl FnOnce(&CraftEntry) -> R) -> LuaResult<R> {
        let o = this::<CraftEntry>(c)?;
        Ok(f(o.as_any().downcast_ref::<CraftEntry>().expect("a CraftHistoryEntry")))
    }
    b.method("getCraftCount", |c| {
        let v = entry(c, |e| e.0)?;
        Ok(c.push(v))
    });
    b.method("getLastCraftTime", |c| {
        let v = entry(c, |e| e.1)?;
        Ok(c.push(v))
    });
}

fn containers(t: &mut Thread) {
    let b = &expose_class(t, "zombie.inventory.ItemContainer", None);
    b.method("getAnimalInventoryItem", |c| {
        let (this, animal) = (c.arg(0), c.arg(1));
        let wanted = call_or(c.thread, &animal, "getAnimalID", &[], Value::Nil)?;
        let items = call_or(c.thread, &this, "getItems", &[], Value::Nil)?;
        for item in crate::bind_leftovers::elements(&items) {
            let held = call_or(c.thread, &item, "getAnimal", &[], Value::Nil)?;
            if !held.is_nil() && call_or(c.thread, &held, "getAnimalID", &[], Value::Nil)?.raw_equals(&wanted) {
                return Ok(c.push(item));
            }
        }
        Ok(c.push(Value::Nil))
    });
    b.method("getAllFoodsForAnimals", |c| {
        let this = c.arg(0);
        let items = call_or(c.thread, &this, "getItems", &[], Value::Nil)?;
        let mut food = Vec::new();
        for item in crate::bind_leftovers::elements(&items) {
            let mut ask = |name: &str| call_or(c.thread, &item, name, &[], Value::Nil);
            let greens = matches!(ask("getFoodType")?.as_str(), Some("Fruits" | "Vegetables")) || !ask("getMilkType")?.is_nil();
            let fed = ask("getHungerChange")?.as_num().is_some_and(|n| n < 0.0);
            if ask("isAnimalFeed")?.truthy() || greens && fed && !ask("isRotten")?.truthy() && !ask("isSpice")?.truthy() {
                food.push(item);
            }
        }
        Ok(c.push(list_value(food)))
    });
}

fn scripts(t: &mut Thread) {
    let b = &expose_class(t, "zombie.scripting.objects.Item", None);
    b.method("isUnwanted", |c| {
        let (this, player) = (c.arg(0), c.arg(1));
        let id = call_or(c.thread, &this, "getFullName", &[], Value::Nil)?;
        let v = call_or(c.thread, &player, "isUnwanted", &[id], Value::Bool(false))?;
        Ok(c.push(v))
    });
    b.method("setUnwanted", |c| {
        let (this, player) = (c.arg(0), c.arg(1));
        let unwanted = Value::Bool(c.nargs() < 3 || bool_arg(c, 2));
        let id = call_or(c.thread, &this, "getFullName", &[], Value::Nil)?;
        call_or(c.thread, &player, "setUnwanted", &[id, unwanted], Value::Nil)?;
        Ok(0)
    });
    // What there is to learn from taking a good look at it.
    b.method("researchRecipes", |c| {
        let (this, who) = (c.arg(0), c.arg(1));
        if who.is_nil() {
            return Ok(0);
        }
        let list = call_or(c.thread, &this, "getResearchableRecipes", &[who.clone(), Value::Bool(true)], Value::Nil)?;
        for recipe in crate::bind_leftovers::elements(&list) {
            call_or(c.thread, &who, "learnRecipe", &[recipe.clone()], Value::Nil)?;
            let shown = crate::bind_everyday_globals::call_global(c.thread, "getRecipeDisplayName", &[recipe])?;
            let told = crate::bind_everyday_globals::call_global(c.thread, "getText", &[Value::str("IGUI_HaloNote_LearnedRecipe"), shown])?;
            if let Value::Table(halo) = c.thread.globals().get_str("HaloTextHelper") {
                let add = halo.get_str("addGoodText");
                c.thread.call1(&add, &[who.clone(), told, Value::str("[br/]")])?;
            }
        }
        Ok(0)
    });
}

thread_local! {
    /// The corpses somebody is hanging, for nobody else to take them.
    static HUNG: RefCell<Vec<Weak<RefCell<pz_world::save::visual::IsoDeadBody>>>> = const { RefCell::new(Vec::new()) };
}

fn corpses(t: &mut Thread) {
    fn body(c: &NativeCall<'_>) -> LuaResult<DeadBodyRef> {
        dead_body_of(&c.arg(0)).ok_or_else(|| LuaError::runtime("expected IsoDeadBody receiver"))
    }
    let b = &expose_class(t, crate::bind_dead_body::ISO_DEAD_BODY, None);
    b.method("setOnHook", |c| {
        let (body, on) = (body(c)?, bool_arg(c, 1));
        HUNG.with(|h| {
            let mut h = h.borrow_mut();
            h.retain(|w| w.strong_count() > 0 && w.as_ptr() != Rc::as_ptr(&body));
            if on {
                h.push(Rc::downgrade(&body));
            }
        });
        Ok(0)
    });
    b.method("isOnHook", |c| {
        let body = body(c)?;
        let v = HUNG.with(|h| h.borrow().iter().any(|w| w.as_ptr() == Rc::as_ptr(&body)));
        Ok(c.push(v))
    });
    b.method("getOutfitName", |c| {
        let id = body(c)?.try_borrow().map_err(|_| borrowed("IsoDeadBody"))?.persistent_outfit_id;
        let outfits = crate::bind_zombie_outfits::shared_zombie_outfits();
        let v = outfits.borrow().persistent.data_of_id(id).map(|d| Value::str(&d.outfit_name));
        Ok(c.push(v.unwrap_or_default()))
    });
}

/// The tilesets by name, or the tiles of one.
fn tilesets(of: Option<&str>) -> LuaResult<Vec<String>> {
    let sprites = crate::bind_sprites::manager()?;
    let sprites = sprites.try_borrow().map_err(|_| LuaError::runtime("IsoSpriteManager is in use"))?;
    let parts = sprites.named_map.keys().filter_map(|n| {
        let (sheet, i) = n.rsplit_once('_')?;
        Some((sheet, i.parse::<i32>().ok()?))
    });
    Ok(match of {
        None => parts.map(|(s, _)| s.to_string()).collect::<std::collections::BTreeSet<_>>().into_iter().collect(),
        Some(of) => {
            let mut all: Vec<i32> = parts.filter(|(s, _)| *s == of).map(|(_, i)| i).collect();
            all.sort_unstable();
            all.into_iter().map(|i| format!("{of}_{i}")).collect()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fit_go_faster_and_the_unfit_struggle() {
        assert_eq!(pace(0.0, 0.0), (1.0, true));
        assert_eq!(pace(4.0, 0.0), (1.0, true));
        let (speed, struggles) = pace(6.0, 0.0);
        assert!((speed - 1.0909).abs() < 1e-3 && !struggles);
        assert_eq!(pace(10.0, 0.0), (1.5, false));
        assert_eq!(pace(6.0, 6.0), (1.0, true), "worn out");
    }
}
