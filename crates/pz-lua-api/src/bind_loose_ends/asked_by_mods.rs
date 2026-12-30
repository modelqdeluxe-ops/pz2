//! What the game itself never calls from its scripts, and mods do: found by
//! going over everything the mods of the launcher's list name.

use super::*;
use crate::bind_java_util::{java_equals, list_value, JavaList};
use crate::expose::{bool_arg, enum_value, expose_enum, global, num_arg, ClassBuilder};
use crate::bind_characters::LuaItem;
use pz_characters::character::state::StateWorld;
use pz_inventory::InventoryItem;
use pz_scripts::objects::items::Item;
use pz_world::los::TestResults;

const ITEM: &str = "zombie.inventory.InventoryItem";
const WEAPON: &str = "zombie.inventory.types.HandWeapon";
const PLAYER: &str = "zombie.characters.IsoPlayer";

pub(super) fn register(t: &mut Thread) {
    items(t);
    weapons(t);
    people(t);
    vehicles(t);
    heat(t);
    classes(t);
}

// ---- items ----

fn get(b: &ClassBuilder, name: &str, f: impl Fn(&InventoryItem) -> Value + 'static) {
    b.method(name, move |c| {
        let v = f(&item_arg(c, 0)?.borrow());
        Ok(c.push(v))
    });
}

fn set(b: &ClassBuilder, name: &str, f: impl Fn(&mut InventoryItem, &NativeCall<'_>) + 'static) {
    b.method(name, move |c| {
        f(&mut item_arg(c, 0)?.borrow_mut(), c);
        Ok(0)
    });
}

/// What its script says; `or` without a script.
fn told<R>(item: &InventoryItem, or: R, f: impl FnOnce(&Item) -> R) -> R {
    match item.template.script.as_ref().map(|s| s.0.try_borrow()) {
        Some(Ok(script)) => f(&script),
        _ => or,
    }
}

fn texts(of: Option<&Rc<Vec<String>>>) -> Value {
    of.map_or(Value::Nil, |l| list_value(l.iter().map(|s| Value::str(s)).collect()))
}

fn texts_arg(c: &NativeCall<'_>, i: usize) -> Option<Rc<Vec<String>>> {
    let Value::Object(o) = c.arg(i) else { return None };
    let list = o.as_any().downcast_ref::<JavaList>()?;
    let items = list.items.borrow();
    Some(Rc::new(items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()))
}

fn items(t: &mut Thread) {
    let b = &expose_class(t, ITEM, None);
    get(b, "getStaticModelsByIndex", |i| texts(i.static_models_by_index.as_ref()));
    get(b, "getWorldStaticModelsByIndex", |i| texts(i.world_static_models_by_index.as_ref()));
    set(b, "setStaticModelsByIndex", |i, c| i.static_models_by_index = texts_arg(c, 1));
    set(b, "setWorldStaticModelsByIndex", |i, c| i.world_static_models_by_index = texts_arg(c, 1));
    set(b, "setAttachmentsProvided", |i, c| i.attachments_provided = texts_arg(c, 1));
    get(b, "getRecordedMediaIndex", |i| Value::from(i32::from(i.recorded_media_index)));
    get(b, "isCookable", |i| match &i.kind {
        ItemKind::Food(food) => food.is_cookable.into(),
        _ => i.template.is_cookable.into(),
    });
    get(b, "isFood", |i| matches!(i.kind, ItemKind::Food(_)).into());
    set(b, "setInfected", |i, c| i.zombie_infected = bool_arg(c, 1));
    // Which mod it comes from; the game's own things are `pz-vanilla`.
    b.method("getModID", |c| {
        let id = mod_of(c)?;
        Ok(c.push(id))
    });
    b.method("getModName", |c| {
        let id = mod_of(c)?;
        if id.as_str().is_none_or(|id| id == "pz-vanilla") {
            return Ok(c.push("Project Zomboid"));
        }
        let info = crate::bind_everyday_globals::call_global(c.thread, "getModInfoByID", &[id.clone()])?;
        let name = if info.is_nil() { Value::Nil } else { call_or(c.thread, &info, "getName", &[], Value::Nil)? };
        Ok(c.push(if name.is_nil() { id } else { name }))
    });
    // Worn or held: where who has it is.
    for name in ["getSquare", "getX", "getY", "getZ"] {
        b.method(name, move |c| {
            let this = c.arg(0);
            let who = call_or(c.thread, &this, "getEquipParent", &[], Value::Nil)?;
            let v = if !who.is_nil() {
                call_or(c.thread, &who, name, &[], Value::Nil)?
            } else if name == "getSquare" {
                Value::Nil
            } else {
                Value::Num(f64::from(f32::MAX))
            };
            Ok(c.push(v))
        });
    }
    b.method("isOutside", |c| {
        let this = c.arg(0);
        let square = call_or(c.thread, &this, "getSquare", &[], Value::Nil)?;
        let v = if square.is_nil() { Value::Bool(false) } else { call_or(c.thread, &square, "isOutside", &[], Value::Bool(false))? };
        Ok(c.push(v))
    });
    b.method("isSharpenable", |c| {
        let this = c.arg(0);
        let tag = enum_or_field(c.thread, "ItemTag", "SHARPENABLE");
        let mut ask = |name: &str, args: &[Value]| call_or(c.thread, &this, name, args, Value::Nil);
        let can = ask("hasTag", &[tag])?.truthy() && ask("hasSharpness", &[])?.truthy();
        let less = can && ask("getSharpness", &[])?.as_num() < ask("getMaxSharpness", &[])?.as_num();
        Ok(c.push(less))
    });
    // `RemoveFromContainer(item)`: out of whatever it is in.
    b.static_fn("RemoveFromContainer", |c| {
        let item = c.arg(0);
        let from = call_or(c.thread, &item, "getContainer", &[], Value::Nil)?;
        if from.is_nil() {
            return Ok(c.push(false));
        }
        let lying = call_or(c.thread, &item, "getWorldItem", &[], Value::Nil)?;
        if !lying.is_nil() {
            let square = call_or(c.thread, &lying, "getSquare", &[], Value::Nil)?;
            if !square.is_nil() {
                call_or(c.thread, &square, "transmitRemoveItemFromSquare", &[lying], Value::Nil)?;
                call_or(c.thread, &item, "setWorldItem", &[Value::Nil], Value::Nil)?;
            }
        }
        call_or(c.thread, &from, "DoRemoveItem", &[item], Value::Nil)?;
        Ok(c.push(true))
    });
    let food = &expose_class(t, "zombie.inventory.types.Food", None);
    food.method("getBaseHungChange", |c| {
        let this = c.arg(0);
        let v = call_or(c.thread, &this, "getHungChange", &[], Value::Num(0.0))?;
        Ok(c.push(v))
    });
    let book = &expose_class(t, "zombie.inventory.types.Literature", None);
    set(book, "setCanBeWrite", |i, c| {
        if let ItemKind::Literature(l) = &mut i.kind {
            l.can_be_write = bool_arg(c, 1);
        }
    });
    // `addPatchForSync(part, level, fabric, hole)`: as it was sewn elsewhere.
    let clothes = &expose_class(t, "zombie.inventory.types.Clothing", None);
    set(clothes, "addPatchForSync", |i, c| {
        let (part, level, fabric) = (int_arg(c, 1), int_arg(c, 2), int_arg(c, 3));
        let hole = bool_arg(c, 4);
        if let ItemKind::Clothing(clothes) = &mut i.kind {
            let patch = crate::bind_items::deeds::new_patch(level, fabric as i8, hole);
            let all = clothes.patches.get_or_insert_with(Vec::new);
            match all.iter_mut().find(|(p, _)| i32::from(*p) == part) {
                Some(old) => old.1 = patch,
                None => all.push((part as i8, patch)),
            }
        }
    });
}

fn mod_of(c: &mut NativeCall<'_>) -> LuaResult<Value> {
    let this = c.arg(0);
    let script = call_or(c.thread, &this, "getScriptItem", &[], Value::Nil)?;
    if script.is_nil() {
        return Ok(Value::Nil);
    }
    call_or(c.thread, &script, "getModID", &[], Value::Nil)
}

/// `Class.NAME`, whatever kind of class it is.
fn enum_or_field(t: &Thread, class: &str, name: &str) -> Value {
    t.globals().get_own(&Value::str(class)).as_table().map_or(Value::Nil, |class| class.get_own(&Value::str(name)))
}

fn weapons(t: &mut Thread) {
    let b = &expose_class(t, WEAPON, None);
    get(b, "getPhysicsObject", |i| told(i, Value::Nil, |s| s.physics_object.as_deref().map_or(Value::Nil, Value::str)));
    get(b, "getMaxHitCount", |i| told(i, Value::from(1000), |s| Value::from(s.max_hit_count)));
    get(b, "getSplatNumber", |i| told(i, Value::from(2), |s| Value::from(s.splat_number)));
    get(b, "getExplosionRange", |i| told(i, Value::from(0), |s| Value::from(s.explosion_range)));
    get(b, "getSubCategory", |i| told(i, Value::Nil, |s| s.sub_category.as_deref().map_or(Value::Nil, Value::str)));
    // `isInstantExplosion()`: neither timed, nor set off by who passes, nor
    // from afar.
    get(b, "isInstantExplosion", |i| {
        let ItemKind::Weapon(w) = &i.kind else { return false.into() };
        (w.explosion_timer <= 0 && w.sensor_range <= 0 && i.remote_control_id == -1 && !i.can_be_remote).into()
    });
    get(b, "getWeaponSpritesByIndex", |i| match &i.kind {
        ItemKind::Weapon(w) => texts(w.weapon_sprites_by_index.as_ref()),
        _ => Value::Nil,
    });
    set(b, "setWeaponSpritesByIndex", |i, c| {
        if let ItemKind::Weapon(w) = &mut i.kind {
            w.weapon_sprites_by_index = texts_arg(c, 1);
        }
    });
    set(b, "setClipSize", |i, c| {
        if let ItemKind::Weapon(w) = &mut i.kind {
            w.clip_size = int_arg(c, 1);
        }
    });
    set(b, "clearAllWeaponParts", |i, _| {
        if let ItemKind::Weapon(w) = &mut i.kind {
            w.attachments.clear();
        }
    });
    // `getPerk()`: the skill it is used with.
    b.method("getPerk", |c| {
        let kind = {
            let item = item_arg(c, 0)?;
            let item = item.borrow();
            let of = |category: &str| {
                let is = |c: &String| c.rsplit(':').next().is_some_and(|c| c.replace('_', "").eq_ignore_ascii_case(category));
                item.template.weapon_categories.iter().any(is)
            };
            ["Axe", "LongBlade", "Spear", "SmallBlade", "SmallBlunt"]
                .into_iter()
                .find(|category| of(category))
                .unwrap_or(if told(&item, false, |s| s.ranged) { "Aiming" } else { "Blunt" })
        };
        let v = enum_or_field(c.thread, "Perks", kind);
        Ok(c.push(v))
    });
}

// ---- people ----

fn people(t: &mut Thread) {
    // `getID()`: a number of their own while they are in the world.
    expose_class(t, "zombie.characters.IsoGameCharacter", None).method("getID", |c| {
        let this = c.arg(0);
        let who = crate::bind_character_sim::chr_from_value(&this).ok_or_else(|| LuaError::runtime("expected IsoGameCharacter"))?;
        let id = who.borrow().id;
        Ok(c.push(id))
    });
    let b = &expose_class(t, PLAYER, None);
    for (name, least, most) in [("setVoiceType", 0.0, 3.0), ("setVoicePitch", -100.0, 100.0)] {
        b.method(name, move |c| {
            let (this, v) = (c.arg(0), num_arg(c, 1).clamp(least, most));
            let who = call_or(c.thread, &this, "getDescriptor", &[], Value::Nil)?;
            call_or(c.thread, &who, name, &[Value::Num(v)], Value::Nil)?;
            Ok(0)
        });
    }
    b.method("playGainExperienceLevelSound", |c| {
        let (this, sound) = (c.arg(0), Value::str("GainExperienceLevel"));
        let emitter = call_or(c.thread, &this, "getEmitter", &[], Value::Nil)?;
        if emitter.is_nil() || call_or(c.thread, &emitter, "isPlaying", &[sound.clone()], Value::Bool(false))?.truthy() {
            return Ok(c.push(0.0));
        }
        let v = call_or(c.thread, &emitter, "playSound", &[sound], Value::Num(0.0))?;
        Ok(c.push(v))
    });
    // `isSafeToClimbOver(direction)`: there is something to land on.
    b.method("isSafeToClimbOver", |c| {
        let (this, way) = (c.arg(0), c.arg(1));
        let to = [("N", (0, -1)), ("W", (-1, 0)), ("S", (0, 1)), ("E", (1, 0))]
            .into_iter()
            .find(|(name, _)| java_equals(&enum_value("zombie.iso.IsoDirections", name), &way));
        let Some((_, (dx, dy))) = to else { return Ok(c.push(false)) };
        let mut at = |name: &str| Ok::<_, LuaError>(call_or(c.thread, &this, name, &[], Value::Num(0.0))?.as_num().unwrap_or(0.0).floor() as i32);
        let (x, y, z) = (at("getX")? + dx, at("getY")? + dy, at("getZ")?);
        let square = crate::bind_world::square_value(x, y, z);
        if square.is_nil() {
            return Ok(c.push(false));
        }
        let mut is = |name: &str| Ok::<_, LuaError>(call_or(c.thread, &square, name, &[], Value::Bool(false))?.truthy());
        let safe = !is("isWaterSquare")? && (is("isSolidFloor")? || is("HasStairsBelow")?);
        Ok(c.push(safe))
    });
}

// ---- vehicles ----

const MATERIAL: &str = "zombie.audio.parameters.ParameterVehicleRoadMaterial$Material";
const MATERIALS: [&str; 10] =
    ["Concrete", "Grass", "Gravel", "Puddle", "Snow", "Wood", "Carpet", "Dirt", "Sand", "Railroad"];

fn vehicles(t: &mut Thread) {
    let materials = expose_enum(t, MATERIAL, &MATERIALS);
    let b = &expose_class(t, "zombie.vehicles.BaseVehicle", None);
    drop(materials);
    b.method("getID", |c| {
        let this = c.arg(0);
        let v = call_or(c.thread, &this, "getId", &[], Value::Num(-1.0))?;
        Ok(c.push(v))
    });
    // The wear of a vehicle is drawn as it is, each time.
    b.method("updateDamageOverlayLater", |_| Ok(0));
    b.method("getRoadMaterial", |c| {
        let this = c.arg(0);
        let mut at = |name: &str| Ok::<_, LuaError>(call_or(c.thread, &this, name, &[], Value::Num(0.0))?.as_num().unwrap_or(0.0).floor() as i32);
        let at = (at("getX")?, at("getY")?, at("getZ")?);
        let which = usize::from(crate::bind_eat::road_material(at)).min(MATERIALS.len() - 1);
        Ok(c.push(enum_value(MATERIAL, MATERIALS[which])))
    });
    // The boot, or the bed of a pickup.
    b.method("getTrunkPart", |c| {
        let this = c.arg(0);
        let mut part = |name: &str| call_or(c.thread, &this, "getPartById", &[Value::str(name)], Value::Nil);
        let mut found = part("TruckBed")?;
        if found.is_nil() {
            found = part("TruckBedOpen")?;
        }
        Ok(c.push(found))
    });
    b.method("getTrailerTrunkPart", |c| {
        let this = c.arg(0);
        let v = call_or(c.thread, &this, "getPartById", &[Value::str("TrailerTrunk")], Value::Nil)?;
        Ok(c.push(v))
    });
}

// ---- heat ----

const HEAT: &str = "zombie.iso.IsoHeatSource";

/// `IsoHeatSource`: warmth that a script puts somewhere.
struct Heat(RefCell<[i32; 5]>);

impl LuaObject for Heat {
    fn class_name(&self) -> &str {
        HEAT
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

thread_local! {
    static WARM: RefCell<Vec<Rc<dyn LuaObject>>> = const { RefCell::new(Vec::new()) };
}

/// The warmth that scripts have put in the world: x, y, z, how far it
/// reaches and how warm it is.
pub fn warmth() -> Vec<[i32; 5]> {
    WARM.with(|w| {
        let w = w.borrow();
        w.iter().filter_map(|o| Some(*o.as_any().downcast_ref::<Heat>()?.0.borrow())).collect()
    })
}

/// A new world has none.
pub fn forget_warmth() {
    WARM.with(|w| w.borrow_mut().clear());
}

fn heat(t: &mut Thread) {
    let b = &expose_class(t, HEAT, None);
    b.ctor(|c| {
        let given = std::array::from_fn(|i| int_arg(c, i));
        Ok(c.push(Value::Object(Rc::new(Heat(RefCell::new(given))))))
    });
    for (i, get, set) in [
        (0, "getX", "setX"),
        (1, "getY", "setY"),
        (2, "getZ", "setZ"),
        (3, "getRadius", "setRadius"),
        (4, "getTemperature", "setTemperature"),
    ] {
        b.method(get, move |c| {
            let source = this::<Heat>(c)?;
            let v = source.as_any().downcast_ref::<Heat>().unwrap().0.borrow()[i];
            Ok(c.push(v))
        });
        b.method(set, move |c| {
            let source = this::<Heat>(c)?;
            source.as_any().downcast_ref::<Heat>().unwrap().0.borrow_mut()[i] = int_arg(c, 1);
            Ok(0)
        });
    }
    let cell = &expose_class(t, "zombie.iso.IsoCell", None);
    for (name, add) in [("addHeatSource", true), ("removeHeatSource", false)] {
        cell.method(name, move |c| {
            let Value::Object(source) = c.arg(1) else { return Ok(0) };
            if source.as_any().is::<Heat>() {
                WARM.with(|w| {
                    let mut w = w.borrow_mut();
                    w.retain(|o| !Rc::ptr_eq(o, &source));
                    if add {
                        w.push(source);
                    }
                });
            }
            Ok(0)
        });
    }
}

// ---- of the classes themselves ----

fn classes(t: &mut Thread) {
    let b = &expose_class(t, "zombie.iso.objects.IsoGenerator", None);
    // `isPoweringSquare(generator x, y, z, x, y, z)`.
    b.static_fn("isPoweringSquare", |c| {
        let at: [i32; 6] = std::array::from_fn(|i| int_arg(c, i));
        let reach = |name: &str, or: i32| crate::bind_sandbox::current_int(name).unwrap_or(or);
        let (far, high) = (reach("GeneratorTileRange", 20), reach("GeneratorVerticalPowerRange", 3));
        let level = at[5] >= (at[2] - high).max(-32) && at[5] <= (at[2] + high).min(31);
        let (dx, dy) = (at[0] - at[3], at[1] - at[4]);
        Ok(c.push(level && dx * dx + dy * dy <= far * far))
    });
    let b = &expose_class(t, "zombie.iso.IsoDirections", None);
    b.static_fn("getRandom", |c| {
        Ok(c.push(enum_value("zombie.iso.IsoDirections", crate::stories::any_direction())))
    });
    let b = &expose_class(t, "zombie.iso.IsoCamera", None);
    for (name, of) in [("getOffX", "getCameraOffX"), ("getOffY", "getCameraOffY")] {
        b.static_fn(name, move |c| {
            let v = crate::bind_everyday_globals::call_global(c.thread, of, &[])?;
            Ok(c.push(v))
        });
    }
    // The radio there is, by its class.
    let b = &expose_class(t, "zombie.radio.ZomboidRadio", None);
    b.static_fn("getInstance", |c| {
        let v = crate::bind_everyday_globals::call_global(c.thread, "getZomboidRadio", &[])?;
        Ok(c.push(v))
    });
    let b = &expose_class(t, "zombie.iso.IsoWorld", None);
    // What each place holds is read again as scripts have left it.
    b.static_fn("parseDistributions", |c| {
        let picker = c.thread.globals().get_own(&Value::str("ItemPickerJava"));
        for name in ["Parse", "InitSandboxLootSettings"] {
            call_or(c.thread, &picker, name, &[], Value::Nil)?;
        }
        Ok(0)
    });
    crate::stories::register_maker(t);
    // It goes back to where the drawings that nobody uses are.
    expose_class(t, "zombie.iso.sprite.IsoSpriteInstance", None).static_fn("add", |_| Ok(0));
    // `LosUtil.lineClear(cell, x0, y0, z0, x1, y1, z1, ignoreDoors)`: what
    // one sees from a square of another; and whether something stops who
    // walks from one to the other.
    let results = expose_enum(t, SEEN, &SEEN_AS);
    drop(results);
    let b = &expose_class(t, "zombie.iso.LosUtil", None);
    b.static_fn("lineClear", |c| {
        let ((from, to), doors) = (ends(c, 1), bool_arg(c, 7));
        let seen = crate::world_actions::act(c.thread, None, |w| StateWorld::<LuaItem>::los_line_clear(w, from, to, doors))?;
        let seen = seen.unwrap_or(TestResults::Clear);
        Ok(c.push(enum_value(SEEN, SEEN_AS[seen as usize])))
    });
    b.static_fn("lineClearCollide", |c| {
        let ((from, to), doors) = (ends(c, 0), bool_arg(c, 6));
        let stops = crate::world_actions::act(c.thread, None, |w| StateWorld::<LuaItem>::los_line_clear_collide(w, from, to, doors))?;
        Ok(c.push(stops.unwrap_or(false)))
    });
    global(t, "getConnectedPlayers", |c| {
        let v = crate::bind_everyday_globals::call_global(c.thread, "getOnlinePlayers", &[])?;
        Ok(c.push(v))
    });
}

const SEEN: &str = "zombie.iso.LosUtil$TestResults";
const SEEN_AS: [&str; 5] = ["Clear", "ClearThroughOpenDoor", "ClearThroughWindow", "Blocked", "ClearThroughClosedDoor"];

type At = (i32, i32, i32);

/// Six numbers from the argument `i` on: two places.
fn ends(c: &NativeCall<'_>, i: usize) -> (At, At) {
    let n: [i32; 6] = std::array::from_fn(|k| int_arg(c, i + k));
    ((n[0], n[1], n[2]), (n[3], n[4], n[5]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warmth_is_there_while_the_script_keeps_it() {
        let mut t = Thread::new(pz_kahlua::TableRef::new());
        crate::expose::expose_class(&mut t, "zombie.iso.IsoCell", None);
        heat(&mut t);
        forget_warmth();
        let source: Rc<dyn LuaObject> = Rc::new(Heat(RefCell::new([10, 20, 0, 3, 12])));
        WARM.with(|w| w.borrow_mut().push(source.clone()));
        assert_eq!(warmth(), [[10, 20, 0, 3, 12]]);
        source.as_any().downcast_ref::<Heat>().unwrap().0.borrow_mut()[0] = 11;
        assert_eq!(warmth(), [[11, 20, 0, 3, 12]]);
        forget_warmth();
        assert!(warmth().is_empty());
    }
}
