//! What the game's inventory and tailoring windows ask of an item beyond
//! its plain fields: blood and patches of clothing, sharpness, alarm
//! clocks, food, weapon loading and the world pose of an item on the floor.
//!
//! What one item takes after another is in `takes_after`.

use pz_inventory::item::{ClothingPatch, ItemKind};
use pz_inventory::InventoryItem;
use pz_kahlua::{LuaResult, NativeCall, Thread, Value};
use pz_scripts::objects::items::Item;

use super::{env, f, food, item_arg, item_arg_value, item_value, opt_str, part_arg, this, ItemRef,
    GAME_ENTITY_CLASS, INVENTORY_ITEM_CLASS};
use crate::expose::{bool_arg, expose_class, int_arg, num_arg, str_arg, ClassBuilder};
use crate::item_tooltip::chr::call_or;
use crate::item_tooltip::components;

/// `BloodBodyPartType.MAX`.
pub(super) const PARTS: usize = 18;
const FABRICS: [&str; 3] = ["Cotton", "Denim", "Leather"];

fn script<T>(i: &InventoryItem, read: impl FnOnce(&Item) -> T) -> Option<T> {
    i.template.script.as_ref().map(|s| read(&s.0.borrow()))
}
fn script_text(i: &InventoryItem, read: impl FnOnce(&Item) -> Option<String>) -> Value {
    script(i, read).flatten().map(Value::from).unwrap_or_default()
}
pub(super) fn read(b: &ClassBuilder, name: &'static str, get: fn(&InventoryItem) -> Value) {
    b.method(name, move |c| {
        let v = get(&this(c)?.borrow());
        Ok(c.push(v))
    });
}
pub(super) fn write(b: &ClassBuilder, name: &'static str, set: fn(&mut InventoryItem, &NativeCall<'_>)) {
    b.method(name, move |c| {
        let item = this(c)?;
        set(&mut item.borrow_mut(), c);
        Ok(0)
    });
}
/// The full type a script name means, with the item's own module.
fn full_type(module: &str, name: &str) -> String {
    if name.contains('.') { name.to_string() } else { format!("{module}.{name}") }
}
/// A sound of the item's holder, else of the first player.
fn sound(c: &mut NativeCall<'_>, name: &str) -> LuaResult<()> {
    if !name.is_empty() {
        let player = crate::item_tooltip::chr::player_instance();
        call_or(c.thread, &player, "playSound", &[Value::from(name)], Value::Nil)?;
    }
    Ok(())
}
pub(super) use super::outcomes::set_condition as condition;

pub(super) fn register(thread: &mut Thread) {
    let b = expose_class(thread, INVENTORY_ITEM_CLASS, Some(GAME_ENTITY_CLASS));
    base(&b);
    let b = expose_class(thread, "zombie.inventory.types.Clothing", Some(INVENTORY_ITEM_CLASS));
    clothing(&b);
    let b = expose_class(thread, "zombie.inventory.types.HandWeapon", Some(INVENTORY_ITEM_CLASS));
    weapon(&b);
    let b = expose_class(thread, "zombie.inventory.types.Food", Some(INVENTORY_ITEM_CLASS));
    foods(&b);
    let b = expose_class(thread, "zombie.inventory.types.Literature", Some(INVENTORY_ITEM_CLASS));
    literature(&b);
    pages(&b);
    for class in ["zombie.inventory.types.AlarmClock", "zombie.inventory.types.AlarmClockClothing"] {
        let parent = if class.ends_with("Clothing") { "zombie.inventory.types.Clothing" } else { INVENTORY_ITEM_CLASS };
        alarm(&expose_class(thread, class, Some(parent)));
    }
    let b = expose_class(thread, "zombie.inventory.types.DrainableComboItem", Some(INVENTORY_ITEM_CLASS));
    write(&b, "setHeat", |i, c| i.drainable_heat = Some(num_arg(c, 1) as f32));
    b.method("canConsolidate", |c| {
        let v = script(&this(c)?.borrow(), |s| !s.cant_be_consolided).unwrap_or(true);
        Ok(c.push(v))
    });
    let b = expose_class(thread, "zombie.inventory.types.InventoryContainer", Some(INVENTORY_ITEM_CLASS));
    read(&b, "getClothingExtraSubmenu", |i| script_text(i, |s| s.clothing_extra_submenu.clone()));
    let b = expose_class(thread, "zombie.inventory.types.Radio", Some("zombie.inventory.types.Moveable"));
    read(&b, "getClothingExtraSubmenu", |i| script_text(i, |s| s.clothing_extra_submenu.clone()));
    moveable(&b);
    let b = expose_class(thread, "zombie.inventory.types.Moveable", Some(INVENTORY_ITEM_CLASS));
    moveable(&b);
    let b = expose_class(thread, "zombie.inventory.types.Key", Some(INVENTORY_ITEM_CLASS));
    read(&b, "getNumberOfKey", |i| Value::from(match i.kind {
        ItemKind::Key { number_of_key, .. } => number_of_key as i32,
        _ => 0,
    }));
    write(&b, "setNumberOfKey", |i, c| {
        if let ItemKind::Key { number_of_key, .. } = &mut i.kind { *number_of_key = int_arg(c, 1) as i8; }
    });
    expose_class(thread, "zombie.scripting.logic.ItemCodeOnTest", Some("java.lang.Object"))
        .static_fn("hasScrewdriver", has_screwdriver);
    let b = expose_class(thread, "zombie.inventory.types.WeaponPart", Some(INVENTORY_ITEM_CLASS));
    read(&b, "getPartType", |i| script_text(i, |s| s.part_type.clone()));
    b.method("getMountOn", |c| {
        let all = mount_on(&this(c)?);
        Ok(c.push(crate::bind_java_util::list_value(all.iter().map(|n| Value::str(n)).collect())))
    });
    b.method("setMountOn", |c| {
        let part = this(c)?;
        let all: Vec<String> = crate::bind_process_items::argument_values(&c.arg(1)).iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect();
        let all = known_weapons(part.borrow().get_module(), &all);
        MOUNTS.with(|m| {
            let mut m = m.borrow_mut();
            m.retain(|(p, _)| p.upgrade().is_some_and(|p| !std::rc::Rc::ptr_eq(&p, &part)));
            if all != mount_on_script(&part) { m.push((std::rc::Rc::downgrade(&part), all)); }
        });
        Ok(0)
    });
    // The script's `CanAttach`/`CanDetach` functions decide, when it has them.
    for (name, attach) in [("canAttach", true), ("canDetach", false)] {
        b.method(name, move |c| {
            let part = this(c)?;
            let args = [c.arg(1), c.arg(2), c.arg(0)];
            let answer = part_allows(c.thread, &part, attach, &args)?;
            Ok(c.push(answer))
        });
    }
}

/// `ItemCodeOnTest.hasScrewdriver(character, weapon, part)`: what the scripts
/// of the weapon parts ask. As in the original, it only says no to who
/// carries a broken one.
fn has_screwdriver(c: &mut NativeCall<'_>) -> LuaResult<usize> {
    let character = c.arg(0);
    let mut yes = true;
    if !character.is_nil() {
        let bag = call_or(c.thread, &character, "getInventory", &[], Value::Nil)?;
        let tag = c.thread.globals().get_str("ItemTag");
        let tag = if tag.is_nil() { Value::Nil } else { c.thread.table_get(&tag, &Value::str("SCREWDRIVER"))? };
        let found = call_or(c.thread, &bag, "getAllTag", &[tag], Value::Nil)?;
        for item in crate::bind_process_items::argument_values(&found) {
            yes &= !item_arg_value(&item).is_some_and(|i| i.borrow().is_broken());
        }
    }
    Ok(c.push(yes))
}

thread_local! {
    /// The parts that were told to go on other weapons than their script's.
    static MOUNTS: std::cell::RefCell<Vec<(std::rc::Weak<std::cell::RefCell<InventoryItem>>, Vec<String>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The full names of those that exist.
fn known_weapons(module: &str, names: &[String]) -> Vec<String> {
    let manager = crate::bind_registry::shared_script_manager();
    names.iter().map(|n| if n.contains('.') { n.clone() } else { format!("{module}.{n}") })
        .filter(|n| manager.get_script(pz_scripts::ScriptType::Item, n).is_some())
        .collect()
}

fn mount_on_script(part: &ItemRef) -> Vec<String> {
    let part = part.borrow();
    known_weapons(part.get_module(), &script(&part, |s| s.mount_on.clone()).flatten().unwrap_or_default())
}

/// `WeaponPart.getMountOn()`: the weapons it goes on, or none for all.
fn mount_on(part: &ItemRef) -> Vec<String> {
    let told = MOUNTS.with(|m| m.borrow().iter().find(|(p, _)| p.upgrade().is_some_and(|p| std::rc::Rc::ptr_eq(&p, part))).map(|(_, all)| all.clone()));
    told.unwrap_or_else(|| mount_on_script(part))
}

/// `WeaponPart.canAttach/canDetach(character, weapon)`; `args` ends with the
/// part itself.
fn part_allows(t: &mut Thread, part: &ItemRef, attach: bool, args: &[Value; 3]) -> LuaResult<bool> {
    if attach {
        let Some(weapon) = item_arg_value(&args[1]) else { return Ok(false) };
        let on = mount_on(part);
        if !on.is_empty() && !on.contains(&weapon.borrow().get_full_type().to_string()) { return Ok(false); }
    }
    let callback = script(&part.borrow(), |s| if attach { s.can_attach_callback.clone() } else { s.can_detach_callback.clone() }).flatten();
    let Some(name) = callback else { return Ok(true) };
    let function = crate::bind_item_container::function_object(t, &name);
    if function.is_nil() {
        return Ok(true);
    }
    // `protectedCallBoolean`: one that fails says no.
    Ok(match t.pcall(&function, args) {
        Ok(answers) => answers.first().is_some_and(Value::truthy),
        Err((e, _)) => {
            (t.log)(&format!("{name}: {}", pz_kahlua::exec::java_value_of(&e)));
            false
        }
    })
}

fn base(b: &ClassBuilder) {
    b.method("SynchSpawn", |_| Ok(0));
    read(b, "isBloody", |i| Value::from(if super::as_loot::is_clothing(i) {
        i.get_bloodlevel() > 25.0
    } else {
        crate::bind_item_name::blood_level(i, env().context().assets()) > 0.25
    }));
    read(b, "isDirty", |i| Value::from(super::as_loot::is_clothing(i) && i.get_dirtyness() > 15.0));
    // `getPlayer()`: the player who has it on them.
    b.method("getPlayer", |c| {
        let item = c.arg(0);
        let outer = call_or(c.thread, &item, "getOutermostContainer", &[], Value::Nil)?;
        let holder = call_or(c.thread, &outer, "getParent", &[], Value::Nil)?;
        Ok(c.push(if crate::item_tooltip::chr::is_player(&holder) { holder } else { Value::Nil }))
    });
    read(b, "getEvolvedRecipeName", |i| Value::from(crate::bind_text::evolved_recipe_name(&i.get_full_type())));
    read(b, "getInverseCoughProbability", |i| f64::from(script(i, |s| s.inverse_cough_probability).unwrap_or(0)).into());
    read(b, "getInverseCoughProbabilitySmoker", |i| f64::from(script(i, |s| s.inverse_cough_probability_smoker).unwrap_or(0)).into());
    write(b, "setFatigueChange", |i, c| if let ItemKind::Food(x) = &mut i.kind { x.fatigue_change = num_arg(c, 1) as f32 });
    write(b, "incrementCondition", |i, c| i.condition += int_arg(c, 1));
    // Whatever holds liquids, and not what its script says of water.
    b.method("canStoreWater", |c| {
        let holds = crate::bind_world_object::fluid_component(&c.arg(0))?.is_some();
        Ok(c.push(holds))
    });
    read(b, "getAlcoholPower", |i| f(i.template.alcohol_power));
    read(b, "getBandagePower", |i| f(script(i, |s| s.bandage_power).unwrap_or(0.0)));
    read(b, "getAnimalFeedType", |i| script_text(i, |s| s.animal_feed_type.clone()));
    read(b, "isAnimalFeed", |i| Value::from(script(i, |s| s.animal_feed_type.is_some()).unwrap_or(false)));
    read(b, "getShoutType", |i| script_text(i, |s| s.shout_type.clone()));
    read(b, "getShoutMultiplier", |i| f(script(i, |s| s.shout_multiplier).unwrap_or(1.0)));
    read(b, "getAttachSound", |i| script_text(i, |s| s.sound_by_id("Attach").map(str::to_string)));
    read(b, "getDetachSound", |i| script_text(i, |s| s.sound_by_id("Detach").map(str::to_string)));
    read(b, "getConsolidateOption", |i| script_text(i, |s| s.consolidate_option.clone()));
    read(b, "getLootType", |i| {
        let sm = crate::bind_registry::shared_script_manager();
        script(i, |s| crate::item_picker::loot_type(&sm, s)).map_or(Value::Nil, Value::from)
    });
    read(b, "getStringItemType", |i| {
        let sm = crate::bind_registry::shared_script_manager();
        Value::from(script(i, |s| string_item_type(&sm, s)).unwrap_or("Other"))
    });
    read(b, "getPourLiquidOnGroundSound", |i| script_text(i, |s| {
        s.sound_by_id("PourLiquidOnGround").map(str::to_string).or(Some("PourLiquidOnGround".into()))
    }));
    read(b, "getRemoteRange", |i| Value::from(i.remote_range));
    read(b, "getGunTypeString", |i| script_text(i, |s| s.gun_type.as_ref().and_then(|g| g.first().cloned())));
    read(b, "getWorldXRotation", |i| f(i.world_x_rotation));
    read(b, "getWorldYRotation", |i| f(i.world_y_rotation));
    write(b, "setWorldXRotation", |i, c| i.world_x_rotation = num_arg(c, 1) as f32);
    write(b, "setWorldYRotation", |i, c| i.world_y_rotation = num_arg(c, 1) as f32);
    read(b, "isFishingLure", |i| Value::from(script(i, |s| s.fishing_lure).unwrap_or(false)));
    // A closed bottle: its name says so.
    b.method("isSealed", |c| {
        let item = c.arg(0);
        let name = call_or(c.thread, &item, "getName", &[], Value::Nil)?;
        let sealed = crate::item_tooltip::tr("Fluid_Sealed");
        Ok(c.push(name.as_str().is_some_and(|n| n.contains(sealed.as_str()))))
    });
    read(b, "hasHeadCondition", |i| Value::from(components::has_head_condition(i)));
    read(b, "hasSharpness", |i| Value::from(components::has_sharpness(i)));
    write(b, "setWorker", |i, c| i.worker = str_arg(c, 1).map(|s| s.to_string()));
    write(b, "setColorRed", |i, c| i.color_red = num_arg(c, 1) as f32);
    write(b, "setColorGreen", |i, c| i.color_green = num_arg(c, 1) as f32);
    write(b, "setColorBlue", |i, c| i.color_blue = num_arg(c, 1) as f32);
    for (name, get) in [("getOriginX", 0usize), ("getOriginY", 1), ("getOriginZ", 2)] {
        b.method(name, move |c| {
            let item = c.arg(0);
            let world = call_or(c.thread, &item, "getWorldItem", &[], Value::Nil)?;
            let square = call_or(c.thread, &world, "getSquare", &[], Value::Nil)?;
            let at = crate::bind_world::square_coords(&square).map_or(0, |(x, y, z)| [x, y, z][get]);
            Ok(c.push(at))
        });
    }
    // What it holds, or what the object it is on the ground holds.
    b.method("getFluidContainerFromSelfOrWorldItem", |c| {
        let item = c.arg(0);
        let mut inside = call_or(c.thread, &item, "getFluidContainer", &[], Value::Nil)?;
        if inside.is_nil() {
            let world = call_or(c.thread, &item, "getWorldItem", &[], Value::Nil)?;
            inside = call_or(c.thread, &world, "getFluidContainer", &[], Value::Nil)?;
        }
        Ok(c.push(inside))
    });
    b.method("isFluidContainer", |c| {
        let item = c.arg(0);
        let inside = call_or(c.thread, &item, "getFluidContainer", &[], Value::Nil)?;
        Ok(c.push(!inside.is_nil()))
    });
    b.method("isPureWater", |c| {
        let (item, tainted_too) = (c.arg(0), bool_arg(c, 1));
        let mut inside = call_or(c.thread, &item, "getFluidContainer", &[], Value::Nil)?;
        if inside.is_nil() {
            let world = call_or(c.thread, &item, "getWorldItem", &[], Value::Nil)?;
            inside = call_or(c.thread, &world, "getFluidContainer", &[], Value::Nil)?;
        }
        let mut pure = false;
        for water in if tainted_too { &["Water", "TaintedWater"][..] } else { &["Water"] } {
            let water = crate::bind_fluid_barricade_regions::fluid_of_ref(&pz_entity::FluidRef::named(water));
            pure |= call_or(c.thread, &inside, "isPureFluid", &[water], Value::Bool(false))?.truthy();
        }
        Ok(c.push(pure))
    });
    b.method("isOnGroundOrInsideBagOnSquare", |c| {
        let (item, square) = (c.arg(0), c.arg(1));
        let mut world = call_or(c.thread, &item, "getWorldItem", &[], Value::Nil)?;
        if world.is_nil() {
            let mut inside = call_or(c.thread, &item, "getContainer", &[], Value::Nil)?;
            for _ in 0..8 {
                let bag = call_or(c.thread, &inside, "getContainingItem", &[], Value::Nil)?;
                if bag.is_nil() { break }
                world = call_or(c.thread, &bag, "getWorldItem", &[], Value::Nil)?;
                if !world.is_nil() { break }
                inside = call_or(c.thread, &bag, "getContainer", &[], Value::Nil)?;
            }
        }
        let at = call_or(c.thread, &world, "getSquare", &[], Value::Nil)?;
        let here = crate::bind_world::square_coords(&at);
        Ok(c.push(here.is_some() && here == crate::bind_world::square_coords(&square)))
    });
    // Who has it in a hand.
    b.method("getEquipParent", |c| {
        let (item, id) = (c.arg(0), this(c)?.borrow().id);
        let container = call_or(c.thread, &item, "getContainer", &[], Value::Nil)?;
        let owner = call_or(c.thread, &container, "getCharacter", &[], Value::Nil)?;
        for hand in ["getPrimaryHandItem", "getSecondaryHandItem"] {
            let held = call_or(c.thread, &owner, hand, &[], Value::Nil)?;
            if item_arg_value(&held).is_some_and(|held| held.borrow().id == id) {
                return Ok(c.push(owner));
            }
        }
        Ok(c.push(Value::Nil))
    });
    b.method("getEquipWornOrHotbarParent", |c| {
        let item = c.arg(0);
        let container = call_or(c.thread, &item, "getContainer", &[], Value::Nil)?;
        let owner = call_or(c.thread, &container, "getCharacter", &[], Value::Nil)?;
        let slot = this(c)?.borrow().attached_slot;
        let held = !owner.is_nil() && (slot > -1
            || call_or(c.thread, &item, "isEquipped", &[], Value::Bool(false))?.truthy()
            || call_or(c.thread, &item, "isWorn", &[], Value::Bool(false))?.truthy());
        Ok(if held { c.push(owner) } else { 0 })
    });
    // `createCloneItem()`: a new item of the same type with this one's state.
    b.method("createCloneItem", |c| {
        let item = this(c)?;
        let name = item.borrow().get_full_type();
        let Some(copy) = super::try_create_item(&name, 0.0)? else { return Ok(0) };
        {
            let (from, mut to) = (item.borrow(), copy.borrow_mut());
            to.condition = from.condition;
            to.condition_max = from.condition_max;
            to.broken = from.broken;
            to.uses = from.uses;
            to.name = from.name.clone();
            to.custom_name = from.custom_name;
            to.visual = from.visual.clone();
            to.col = from.col;
            to.custom_color = from.custom_color;
            (to.color_red, to.color_green, to.color_blue) = (from.color_red, from.color_green, from.color_blue);
            to.have_been_repaired = from.have_been_repaired;
            to.current_ammo_count = from.current_ammo_count;
            to.favorite = from.favorite;
            to.key_id = from.key_id;
            to.recorded_media_index = from.recorded_media_index;
            to.model_index = from.model_index;
            if !matches!(from.kind, ItemKind::Container(_)) { to.kind = from.kind.clone(); }
        }
        let (old, new) = (c.arg(0), item_value(&copy));
        let data = call_or(c.thread, &old, "getModData", &[], Value::Nil)?;
        if item.borrow().table.is_some() { call_or(c.thread, &new, "copyModData", &[data], Value::Nil)?; }
        Ok(c.push(new))
    });
    // Blood on an item: on each covered part, or as the weapon's level.
    b.method("setBlood", |c| {
        let item = this(c)?;
        let (part, amount) = (part_arg(c, 1), num_arg(c, 2) as f32);
        if let Some(v) = &mut item.borrow_mut().visual { v.set_blood(part, amount, PARTS); }
        recount(&item);
        Ok(0)
    });
    b.method("setBloodLevel", |c| {
        let item = this(c)?;
        blood(&item, num_arg(c, 1) as f32);
        Ok(0)
    });
    b.method("copyBloodLevelFrom", |c| {
        let (item, other) = (this(c)?, item_arg(c, 1)?);
        let level = crate::bind_item_name::blood_level(&other.borrow(), env().context().assets());
        blood(&item, level);
        Ok(0)
    });
    read(b, "getBloodLevelAdjustedLow", |i| f(crate::bind_item_name::blood_level(i, env().context().assets()) / 100.0));
    for (name, id) in [("playActivateSound", Some("Activate")), ("playDeactivateSound", Some("Deactivate")), ("playActivateDeactivateSound", None)] {
        b.method(name, move |c| {
            let name = {
                let item = this(c)?;
                let i = item.borrow();
                let id = id.unwrap_or(if i.activated { "Activate" } else { "Deactivate" });
                script(&i, |s| s.sound_by_id(id).map(str::to_string)).flatten()
            };
            sound(c, name.as_deref().unwrap_or_default())?;
            Ok(0)
        });
    }
    b.method("getExtinguishedItem", |c| {
        let name = {
            let r = this(c)?;
            let i = r.borrow();
            script(&i, |s| s.replace_on_extinguish.clone()).flatten().map(|n| full_type(&i.template.module, &n))
        };
        let made = match name { Some(n) => super::try_create_item(&n, 0.0)?, None => None };
        let Some(made) = made else { return Ok(c.push(Value::Nil)) };
        let burning = this(c)?;
        super::takes_after::condition_states_from(c.thread, &made, &burning)?;
        Ok(c.push(item_value(&made)))
    });
    // Unwanted and "no recipes" marks live in the player's and the item's
    // mod data, where `isUnwanted` and `isNoRecipes` read them.
    b.method("setUnwanted", |c| {
        let (player, unwanted) = (c.arg(1), c.arg(2));
        let item = this(c)?;
        let mut id = item.borrow().get_full_type();
        let value = c.arg(0);
        if call_or(c.thread, &value, "isRecordedMedia", &[], Value::Bool(false))?.truthy() {
            let data = call_or(c.thread, &value, "getMediaData", &[], Value::Nil)?;
            if let Value::Str(of) = call_or(c.thread, &data, "getId", &[], Value::Nil)? { id = of.to_string(); }
        } else {
            for key in ["literatureTitle", "printMedia", "collectibleKey"] {
                let v = crate::item_tooltip::mod_value(&item, key)?;
                if let Some(v) = v { id = pz_kahlua::exec::java_value_of(&v); break }
            }
        }
        call_or(c.thread, &player, "setUnwanted", &[Value::from(id), unwanted], Value::Nil)?;
        Ok(0)
    });
    b.method("setNoRecipes", |c| {
        let item = this(c)?;
        let (player, on) = (c.arg(1), bool_arg(c, 2));
        let name = call_or(c.thread, &player, "getFullName", &[], Value::Nil)?;
        crate::item_tooltip::mod_set(&item, "itemNoRecipes", on.then_some(name))?;
        Ok(0)
    });
    // The tape or disc it is: its name is that of what is recorded on it.
    for name in ["setRecordedMediaIndex", "setRecordedMediaIndexInteger"] {
        b.method(name, |c| {
            let (item, index) = (this(c)?, int_arg(c, 1) as i16);
            let data = if index >= 0 { crate::bind_radio::media_data_from_index(index) } else { Value::Nil };
            let title = if data.is_nil() {
                None
            } else {
                call_or(c.thread, &data, "getTranslatedItemDisplayName", &[], Value::Nil)?.as_str().map(str::to_string)
            };
            let plain = if index < 0 {
                let script = call_or(c.thread, &c.arg(0), "getScriptItem", &[], Value::Nil)?;
                call_or(c.thread, &script, "getDisplayName", &[], Value::Nil)?.as_str().map(str::to_string)
            } else {
                None
            };
            let mut item = item.borrow_mut();
            item.recorded_media_index = if data.is_nil() { -1 } else { index };
            if let Some(name) = title.or(plain) {
                item.name = name;
            }
            Ok(0)
        });
    }
    b.method("setRecordedMediaData", |c| {
        let item = this(c)?;
        let data = c.arg(1);
        let index = call_or(c.thread, &data, "getIndex", &[], Value::Num(-1.0))?.as_num().unwrap_or(-1.0);
        if index < 0.0 { return Ok(0) }
        item.borrow_mut().recorded_media_index = index as i16;
        let title = call_or(c.thread, &data, "getTranslatedItemDisplayName", &[], Value::Nil)?;
        if let Some(title) = title.as_str() { item.borrow_mut().name = title.to_string(); }
        Ok(0)
    });
    for (name, world) in [("setStaticModel", false), ("setWorldStaticModel", true)] {
        b.method(name, move |c| {
            let item = this(c)?;
            let model = match c.arg(1) {
                Value::Object(o) => Some(o.to_lua_string()),
                v => v.as_str().map(str::to_string),
            };
            let Some(model) = model else { return Ok(0) };
            let mut i = item.borrow_mut();
            let list = Some(std::rc::Rc::new(vec![model]));
            if world { i.world_static_models_by_index = list } else { i.static_models_by_index = list }
            if i.model_index < 0 { i.model_index = 0; }
            Ok(0)
        });
    }
    // The engine keeps neither flag: nothing but the original's own drawing
    // of a half-placed item and its water sound reads them.
    for name in ["setBeingFilled", "setDoingExtendedPlacement"] { b.method(name, |_| Ok(0)); }
    b.method("getIsCraftingConsumed", |c| Ok(c.push(false)));
    b.method("researchRecipes", |c| {
        let (item, who) = (c.arg(0), c.arg(1));
        let script = call_or(c.thread, &item, "getScriptItem", &[], Value::Nil)?;
        let list = call_or(c.thread, &script, "getResearchableRecipes", &[who.clone(), Value::Bool(true)], Value::Nil)?;
        let Value::Object(o) = &list else { return Ok(0) };
        let names = o.as_any().downcast_ref::<crate::bind_java_util::JavaList>().map(|l| l.snapshot()).unwrap_or_default();
        for name in names { call_or(c.thread, &who, "learnRecipe", &[name], Value::Nil)?; }
        Ok(0)
    });
    // A corpse carried as an item.
    b.method("createAndStoreDefaultDeadBody", |_| Ok(0));
}

/// The clothing's or bag's blood and dirt fields after its visual changed.
fn recount(item: &ItemRef) {
    let e = env();
    if let Some(a) = e.context().assets() { item.borrow_mut().calc_total_blood_and_dirt(a); }
}

/// Takes `amount` (of 1) of blood and dirt off every part of a garment.
pub(crate) fn washed(item: &ItemRef, amount: f32) {
    if let Some(v) = &mut item.borrow_mut().visual {
        for part in 0..PARTS {
            let (blood, dirt) = (v.get_blood(part), v.get_dirt(part));
            if blood > 0.0 { v.set_blood(part, blood - amount, PARTS); }
            if dirt > 0.0 { v.set_dirt(part, dirt - amount, PARTS); }
        }
    }
    recount(item);
}

fn blood(item: &ItemRef, level: f32) {
    let e = env();
    let parts = e.context().assets().and_then(|a| item.borrow().get_covered_parts(a)).unwrap_or_default();
    let mut i = item.borrow_mut();
    match &mut i.kind {
        ItemKind::Weapon(w) => w.blood_level = level.clamp(0.0, 1.0),
        ItemKind::Clothing(c) | ItemKind::AlarmClockClothing(c, _) => {
            // The number alone: each part of the garment keeps its own.
            c.blood_level = level.clamp(0.0, 100.0);
        }
        ItemKind::Container(_) => {
            if let Some(v) = &mut i.visual {
                for p in &parts { v.set_blood(*p, level.clamp(0.0, 1.0), PARTS); }
            }
        }
        _ => {}
    }
}

fn clothing_data(i: &mut InventoryItem) -> Option<&mut pz_inventory::item::ClothingData> {
    match &mut i.kind {
        ItemKind::Clothing(c) | ItemKind::AlarmClockClothing(c, _) => Some(c),
        _ => None,
    }
}

/// `ClothingPatch`: what Lua reads of a patch.
struct LuaPatch(ClothingPatch);
const PATCH: &str = "zombie.inventory.types.Clothing$ClothingPatch";
const FABRIC_TYPE: &str = "zombie.inventory.types.Clothing$ClothingPatchFabricType";
impl pz_kahlua::LuaObject for LuaPatch {
    fn class_name(&self) -> &str { PATCH }
    fn as_any(&self) -> &dyn std::any::Any { self }
}

/// `ClothingPatch.getFabricTypes`: which cloth a rag or strip is.
fn fabric_of(i: &InventoryItem) -> i8 {
    let name = script(i, |s| s.fabric_type.clone()).flatten().unwrap_or_else(|| "Cotton".into());
    FABRICS.iter().position(|f| *f == name).map_or(1, |p| p as i8 + 1)
}

/// `ClothingPatchFabricType`: the most a patch of each cloth protects from
/// scratches and from bites.
fn most(fabric: i8) -> (i32, i32) {
    match fabric { 1 => (5, 0), 2 => (10, 5), _ => (20, 10) }
}

/// What a tailor of `level` gets of that: a tenth a level, and something.
fn defense(most: i32, level: i32) -> i32 {
    if most == 0 { 0 } else { (most as f32 * (level as f32 / 10.0)).max(1.0) as i32 }
}

/// `new ClothingPatch(tailorLvl, fabricType, hasHole)`.
pub(crate) fn new_patch(level: i32, fabric: i8, hole: bool) -> ClothingPatch {
    let (scratch, bite) = most(fabric);
    ClothingPatch { tailor_lvl: level as i8, fabric_type: fabric, scratch_defense: defense(scratch, level) as i8, bite_defense: defense(bite, level) as i8, has_hole: hole, condition_gain: 0 }
}

/// `Clothing.getCondLossPerHole()`.
pub(super) fn loss_per_hole(i: &InventoryItem) -> i32 {
    let e = env();
    let covered = e.context().assets().and_then(|a| i.get_covered_parts(a)).map_or(0, |p| p.len());
    (i.condition_max / (covered.max(1) as i32)).max(1)
}

/// `chr`'s tailoring, 1 at least.
fn tailoring(c: &mut NativeCall<'_>, who: &Value) -> LuaResult<i32> {
    Ok(crate::item_tooltip::chr::perk_level(c.thread, who, "Tailoring")?.max(1))
}

/// `Clothing.canFullyRestore(chr, part, fabric)`: a tailor of level 8 or
/// more sews the hole with the garment's own cloth as if it had never been
/// there.
fn restores(i: &InventoryItem, level: i32, part: usize, fabric: i8) -> bool {
    let own = script(i, |s| s.fabric_type.is_some()).unwrap_or(false);
    level > 7 && own && fabric == fabric_of(i) && i.visual.as_ref().is_some_and(|v| v.get_hole(part) > 0.0)
}

fn clothing(b: &ClassBuilder) {
    // `setNoFilter()`, `setNoTank()`: the mask without it, and its picture.
    for (name, tags, note, crafted, picture) in [
        ("setNoFilter", &["base:gasmask", "base:respirator", "base:improvisedgasmask"][..], "filterType",
            "Base.Hat_ImprovisedGasMask", "Item_GasMask_Crafted"),
        ("setNoTank", &["base:scba"][..], "tankType", "Base.SCBA", "Item_SCBA"),
    ] {
        b.method(name, move |c| {
            let item = this(c)?;
            if !tags.iter().any(|tag| item.borrow().has_tag(tag)) {
                return Ok(0);
            }
            let notes = pz_inventory::moddata::get_mod_data_ref(&item).map_err(|error| error.to_lua_error())?;
            notes.set_str(note, Value::Nil);
            if item.borrow().get_full_type() == crafted {
                notes.set_str("customInventoryIcon", Value::str(picture));
            }
            Ok(0)
        });
    }
    read(b, "canBe3DRender", |i| Value::from(i.template.static_model.is_some() || i.template.world_static_model.is_some()
        || script(i, |s| s.clothing_item.is_some()).unwrap_or(false)));
    read(b, "getClothingExtraSubmenu", |i| script_text(i, |s| s.clothing_extra_submenu.clone()));
    read(b, "getCombatSpeedModifier", |i| f(script(i, |s| s.combat_speed_modifier).unwrap_or(1.0)));
    read(b, "getRunSpeedModifier", |i| f(script(i, |s| s.run_speed_modifier).unwrap_or(1.0)));
    read(b, "getStompPower", |i| f(script(i, |s| s.stomp_power).unwrap_or(1.0)));
    b.method("setDirtiness", |c| {
        let level = num_arg(c, 1) as f32;
        let item = this(c)?;
        if let Some(d) = clothing_data(&mut item.borrow_mut()) { d.dirtyness = level.clamp(0.0, 100.0); }
        Ok(0)
    });
    b.method("getBloodlevelForPart", |c| {
        let v = this(c)?.borrow().visual.as_ref().map_or(0.0, |v| v.get_blood(part_arg(c, 1)));
        Ok(c.push(f(v)))
    });
    b.method("getPatchType", |c| {
        let patch = this(c)?.borrow().get_patch_type(part_arg(c, 1)).cloned();
        Ok(c.push(patch.map(|p| Value::Object(std::rc::Rc::new(LuaPatch(p)))).unwrap_or_default()))
    });
    // `addPatch(character, part, fabric)`: closes the hole, or reinforces
    // the cloth, with the character's tailoring.
    b.method("addPatch", |c| {
        let (item, who, part) = (this(c)?, c.arg(1), part_arg(c, 2));
        let fabric = fabric_of(&item_arg(c, 3)?.borrow());
        let level = tailoring(c, &who)?;
        let gain = {
            let mut i = item.borrow_mut();
            let loss = loss_per_hole(&i);
            if restores(&i, level, part, fabric) {
                if let Some(v) = &mut i.visual { v.remove_hole(part); }
                loss
            } else {
                let hole = i.visual.as_ref().is_some_and(|v| v.get_hole(part) > 0.0);
                if let Some(v) = &mut i.visual {
                    match fabric { 1 => v.set_basic_patch(part, PARTS), 2 => v.set_denim_patch(part, PARTS), _ => v.set_leather_patch(part, PARTS) }
                    v.remove_hole(part);
                }
                let clumsy = match level { ..3 => 2, 3..6 => 1, _ => 0 };
                let gain = if hole { (loss - clumsy).max(1) } else { 0 };
                let mut patch = new_patch(level, fabric, hole);
                patch.condition_gain = gain as i16;
                if let Some(d) = clothing_data(&mut i) {
                    let list = d.patches.get_or_insert_with(Vec::new);
                    list.retain(|(p, _)| *p as usize != part);
                    list.push((part as i8, patch));
                }
                gain
            }
        };
        if gain > 0 { let now = item.borrow().condition; condition(c.thread, &item, now + gain)?; }
        call_or(c.thread, &who, "resetModelNextFrame", &[], Value::Nil)?;
        Ok(0)
    });
    b.method("canFullyRestore", |c| {
        let (item, who, part) = (this(c)?, c.arg(1), part_arg(c, 2));
        let fabric = item_arg_value(&c.arg(3)).map(|i| fabric_of(&i.borrow()));
        let level = tailoring(c, &who)?;
        let ok = fabric.is_some_and(|fabric| restores(&item.borrow(), level, part, fabric));
        Ok(c.push(ok))
    });
    b.method("getCondLossPerHole", |c| {
        let v = loss_per_hole(&this(c)?.borrow());
        Ok(c.push(v))
    });
    b.method("fullyRestore", |c| {
        let item = this(c)?;
        let max = {
            let mut i = item.borrow_mut();
            if let Some(d) = clothing_data(&mut i) { d.patches = None; d.dirtyness = 0.0; d.blood_level = 0.0; }
            if let Some(v) = &mut i.visual {
                for p in 0..PARTS { v.remove_hole(p); v.remove_patch(p); }
                v.remove_blood();
                v.remove_dirt();
            }
            i.condition_max
        };
        condition(c.thread, &item, max)?;
        Ok(0)
    });
    b.method("copyPatchesTo", |c| {
        let (item, other) = (this(c)?, item_arg(c, 1)?);
        let (from, visual) = {
            let mut i = item.borrow_mut();
            (clothing_data(&mut i).and_then(|d| d.patches.clone()), i.visual.clone())
        };
        let mut o = other.borrow_mut();
        if let Some(d) = clothing_data(&mut o) { d.patches = from; }
        if let (Some(from), Some(to)) = (visual, &mut o.visual) {
            for p in 0..PARTS {
                if from.get_basic_patch(p) > 0.0 { to.set_basic_patch(p, PARTS) }
                if from.get_denim_patch(p) > 0.0 { to.set_denim_patch(p, PARTS) }
                if from.get_leather_patch(p) > 0.0 { to.set_leather_patch(p, PARTS) }
            }
        }
        Ok(0)
    });
}

/// The methods of a patch, on its own class.
pub(super) fn register_patch(thread: &mut Thread) {
    let b = expose_class(thread, "zombie.inventory.types.Clothing", Some(INVENTORY_ITEM_CLASS));
    // `getScratchDefenseFromItem(chr, fabric)`, `getBiteDefenseFromItem`:
    // what a patch of that cloth would give.
    for (name, bites) in [("getScratchDefenseFromItem", false), ("getBiteDefenseFromItem", true)] {
        b.static_fn(name, move |c| {
            let who = c.arg(0);
            let (scratch, bite) = most(fabric_of(&item_arg(c, 1)?.borrow()));
            let level = tailoring(c, &who)?;
            Ok(c.push(defense(if bites { bite } else { scratch }, level)))
        });
    }
    let b = crate::expose::expose_enum(thread, FABRIC_TYPE, &FABRICS);
    b.static_fn("fromIndex", |c| {
        let name = usize::try_from(int_arg(c, 0) - 1).ok().and_then(|i| FABRICS.get(i));
        Ok(c.push(name.map_or(Value::Nil, |n| crate::expose::enum_value(FABRIC_TYPE, n))))
    });
    b.static_fn("fromType", |c| {
        let name = str_arg(c, 0);
        let name = FABRICS.iter().find(|f| Some(**f) == name.as_deref());
        Ok(c.push(name.map_or(Value::Nil, |n| crate::expose::enum_value(FABRIC_TYPE, n))))
    });
    let b = expose_class(thread, PATCH, None);
    fn patch(c: &NativeCall<'_>) -> LuaResult<ClothingPatch> {
        crate::expose::with_this::<LuaPatch, _>(c, |p| p.0.clone())
    }
    b.method("getFabricType", |c| { let v = patch(c)?.fabric_type as i32; Ok(c.push(v)) });
    b.method("getScratchDefense", |c| { let v = patch(c)?.scratch_defense as i32; Ok(c.push(v)) });
    b.method("getBiteDefense", |c| { let v = patch(c)?.bite_defense as i32; Ok(c.push(v)) });
    b.method("getFabricTypeName", |c| {
        let name = FABRICS.get((patch(c)?.fabric_type as usize).wrapping_sub(1)).copied().unwrap_or("Cotton");
        Ok(c.push(crate::bind_text::translate(&format!("IGUI_FabricType_{name}"))))
    });
}

/// What is attached to a weapon, as items of their own.
fn weapon_parts(weapon: &ItemRef) -> Vec<ItemRef> {
    match &weapon.borrow().kind {
        ItemKind::Weapon(w) => w.attachments.iter().map(|p| pz_inventory::shared::new_item(p.clone())).collect(),
        _ => Vec::new(),
    }
}

fn weapon(b: &ClassBuilder) {
    read(b, "getDamageCategory", |i| script_text(i, |s| s.damage_category.clone()));
    read(b, "isDamageMakeHole", |i| Value::from(script(i, |s| s.damage_make_hole).unwrap_or(false)));
    read(b, "getRackSound", |i| script_text(i, |s| s.rack_sound.clone()));
    read(b, "getShellFallSound", |i| script_text(i, |s| s.shell_fall_sound.clone()));
    read(b, "getTreeDamage", |i| Value::from(script(i, |s| s.tree_damage).unwrap_or(0)));
    read(b, "isInsertAllBulletsReload", |i| Value::from(script(i, |s| s.insert_all_bullets_reload).unwrap_or(false)));
    read(b, "needToBeClosedOnceReload", |i| Value::from(script(i, |s| s.need_to_be_closed_once_reload).unwrap_or(false)));
    read(b, "getWeaponReloadType", |i| script_text(i, |s| s.weapon_reload_type.clone()));
    read(b, "canChamberRound", |i| {
        let ItemKind::Weapon(w) = &i.kind else { return Value::from(false) };
        let loads = script(i, |s| s.chamber_round_type.as_deref() != Some("NONE")).unwrap_or(true);
        Value::from(i.template.have_chamber && !w.round_chambered && loads)
    });
    read(b, "isSelectFire", |i| Value::from(matches!(&i.kind,
        ItemKind::Weapon(w) if w.fire_mode_possibilities.as_ref().is_some_and(|p| p.len() > 1))));
    b.method("cycleFireMode", |c| {
        let item = this(c)?;
        let mut i = item.borrow_mut();
        let ItemKind::Weapon(w) = &mut i.kind else { return Ok(0) };
        if let Some(modes) = w.fire_mode_possibilities.as_ref().filter(|m| m.len() > 1 && w.fire_mode.is_some()) {
            let at = modes.iter().position(|m| Some(m.as_str()) == w.fire_mode.as_deref());
            if let Some(next) = modes.get(at.map_or(0, |a| (a + 1) % modes.len().max(1))) { w.fire_mode = Some(next.clone()); }
        }
        let mode = w.fire_mode.clone();
        drop(i);
        Ok(c.push(opt_str(mode.as_deref())))
    });
    b.method("setAmmoPerShoot", |_| Ok(0));
    write(b, "setExplosionTimer", |i, c| if let ItemKind::Weapon(w) = &mut i.kind { w.explosion_timer = int_arg(c, 1) });
    b.method("getWeaponPart", |c| {
        let item = this(c)?;
        let wanted = match c.arg(1) { Value::Object(o) => item_part_type(&Value::Object(o)), v => v.as_str().map(str::to_string) };
        let found = {
            let i = item.borrow();
            let ItemKind::Weapon(w) = &i.kind else { return Ok(0) };
            w.attachments.iter().find(|p| script(p, |s| s.part_type.clone()).flatten() == wanted).cloned()
        };
        Ok(c.push(found.map(|p| item_value(&pz_inventory::shared::new_item(p))).unwrap_or_default()))
    });
    b.method("getAllWeaponParts", |c| {
        let parts = weapon_parts(&this(c)?);
        Ok(c.push(crate::bind_java_util::list_value(parts.iter().map(item_value).collect())))
    });
    b.method("getDetachableWeaponParts", |c| {
        let parts = weapon_parts(&this(c)?);
        let mut off = Vec::new();
        for part in &parts {
            let value = item_value(part);
            if part_allows(c.thread, part, false, &[c.arg(1), c.arg(0), value.clone()])? {
                off.push(value);
            }
        }
        Ok(c.push(crate::bind_java_util::list_value(off)))
    });
    // `(part)`, `(part, change)`, `(character, part)` or `(character, part,
    // change)`; a part to take off may be named by where it goes.
    b.method("attachWeaponPart", |c| {
        let weapon = this(c)?;
        let at = if item_arg_value(&c.arg(1)).is_some() { 1 } else { 2 };
        let who = if at == 2 { c.arg(1) } else { Value::Nil };
        let change = c.nargs() <= at + 1 || bool_arg(c, at + 1);
        let part = item_arg(c, at)?;
        let kind = part_type(&part.borrow());
        if let Some(old) = kind.as_deref().and_then(|k| take_part(&weapon, k)) {
            part_off(c.thread, &weapon, &pz_inventory::shared::new_item(old), &who, change)?;
        }
        let value = part.borrow().clone();
        if kind.is_some_and(|k| !k.is_empty()) {
            if let ItemKind::Weapon(w) = &mut weapon.borrow_mut().kind { w.attachments.push(value); }
        }
        if change {
            part_change(&weapon, &part.borrow(), 1.0);
            part_says(c.thread, &weapon, &part, &who, true)?;
        }
        Ok(0)
    });
    b.method("detachWeaponPart", |c| {
        let weapon = this(c)?;
        let at = if item_arg_value(&c.arg(1)).is_some() || c.arg(1).as_str().is_some() { 1 } else { 2 };
        let who = if at == 2 { c.arg(1) } else { Value::Nil };
        let change = c.nargs() <= at + 1 || bool_arg(c, at + 1);
        let kind = match c.arg(at) { Value::Str(s) => Some(s.to_string()), v => item_part_type(&v) };
        if let Some(old) = kind.as_deref().and_then(|k| take_part(&weapon, k)) {
            part_off(c.thread, &weapon, &pz_inventory::shared::new_item(old), &who, change)?;
        }
        Ok(0)
    });
    b.method("detachAllWeaponParts", |c| {
        let weapon = this(c)?;
        for part in weapon_parts(&weapon) {
            let kind = part_type(&part.borrow());
            if let Some(old) = kind.as_deref().and_then(|k| take_part(&weapon, k)) {
                part_off(c.thread, &weapon, &pz_inventory::shared::new_item(old), &Value::Nil, true)?;
            }
        }
        Ok(0)
    });
    // The fullest magazine of the weapon's type the character carries, in
    // the bags too.
    b.method("getBestMagazine", |c| {
        let (item, owner) = (this(c)?, c.arg(1));
        let kind = item.borrow().template.magazine_type.clone();
        let Some(kind) = kind else { return Ok(0) };
        let bag = call_or(c.thread, &owner, "getInventory", &[], Value::Nil)?;
        let list = call_or(c.thread, &bag, "getAllTypeRecurse", &[Value::from(kind)], Value::Nil)?;
        let Value::Object(o) = &list else { return Ok(0) };
        let items = o.as_any().downcast_ref::<crate::bind_java_util::JavaList>().map(|l| l.snapshot()).unwrap_or_default();
        let best = items.into_iter().filter_map(|v| Some((item_arg_value(&v)?.borrow().current_ammo_count, v)))
            .fold(None, |best: Option<(i32, Value)>, new| match best { Some(b) if b.0 >= new.0 => Some(b), _ => Some(new) });
        Ok(c.push(best.map(|(_, v)| v).unwrap_or_default()))
    });
}

fn item_part_type(v: &Value) -> Option<String> {
    item_arg_value(v).and_then(|i| script(&i.borrow(), |s| s.part_type.clone()).flatten())
}

fn part_type(part: &InventoryItem) -> Option<String> {
    script(part, |s| s.part_type.clone()).flatten()
}

/// The part of a type out of the weapon, if it has one.
fn take_part(weapon: &ItemRef, kind: &str) -> Option<InventoryItem> {
    let mut i = weapon.borrow_mut();
    let ItemKind::Weapon(w) = &mut i.kind else { return None };
    let at = w.attachments.iter().position(|p| part_type(p).as_deref() == Some(kind))?;
    Some(w.attachments.remove(at))
}

/// A part already out of the weapon takes with it what it gave.
fn part_off(t: &mut Thread, weapon: &ItemRef, part: &ItemRef, who: &Value, change: bool) -> LuaResult<()> {
    if !change {
        return Ok(());
    }
    part_change(weapon, &part.borrow(), -1.0);
    let clip = script(&part.borrow(), |s| s.clip_size_modifier).unwrap_or(0);
    if let ItemKind::Weapon(w) = &mut weapon.borrow_mut().kind { w.clip_size -= clip; }
    part_says(t, weapon, part, who, false)
}

/// `WeaponPart.onAttach/onDetach(character, weapon)`.
fn part_says(t: &mut Thread, weapon: &ItemRef, part: &ItemRef, who: &Value, on: bool) -> LuaResult<()> {
    let name = script(&part.borrow(), |s| if on { s.on_attach_callback.clone() } else { s.on_detach_callback.clone() }).flatten();
    if let Some(name) = name.filter(|n| !n.is_empty()) {
        let function = crate::bind_item_container::function_object(t, &name);
        if !function.is_nil() {
            crate::global_objects::pcall_logged(t, &function, &[who.clone(), item_value(weapon), item_value(part)]);
        }
    }
    Ok(())
}

/// What a part adds to its weapon (`sign` 1) or takes with it (-1). (How it
/// spreads the shot is read off the parts when it fires.)
fn part_change(weapon: &ItemRef, part: &InventoryItem, sign: f32) {
    let Some(m) = script(part, |s| (s.max_range_modifier, s.damage_modifier, s.recoil_delay_modifier, s.reload_time_modifier,
        s.aiming_time_modifier, s.hit_chance_modifier)) else { return };
    if let ItemKind::Weapon(w) = &mut weapon.borrow_mut().kind {
        w.max_range += m.0 * sign;
        w.min_damage += m.1 * sign;
        w.max_damage += m.1 * sign;
        w.recoil_delay = (w.recoil_delay as f32 + m.2 * sign) as i32;
        w.reload_time += m.3 * sign as i32;
        w.aiming_time += m.4 * sign as i32;
        w.hit_chance += m.5 * sign as i32;
    }
}

/// `InventoryItem.getStringItemType()`.
fn string_item_type(sm: &pz_scripts::ScriptManager, item: &Item) -> &'static str {
    let is = |t: &str| item.is_item_type(sm, t);
    if is("FOOD") {
        return if item.canned_food { "CannedFood" } else { "Food" };
    }
    if item.display_category.as_deref() == Some("Ammo") {
        return "Ammo";
    }
    let weapon = is("WEAPON");
    if weapon && !item.ranged {
        return "MeleeWeapon";
    }
    if weapon || is("WEAPON_PART") || (is("NORMAL") && item.ammo_type.is_some()) {
        return "RangedWeapon";
    }
    match () {
        _ if is("LITERATURE") => "Literature",
        _ if item.medical => "Medical",
        _ if item.survival_gear => "SurvivalGear",
        _ if item.mechanics_item => "Mechanic",
        _ => "Other",
    }
}

fn foods(b: &ClassBuilder) {
    read(b, "getFoodType", |i| script_text(i, |s| s.food_type.clone()));
    read(b, "isBadCold", |i| Value::from(i.template.bad_cold));
    read(b, "isGoodHot", |i| Value::from(i.template.good_hot));
    read(b, "isCookedInMicrowave", |i| Value::from(matches!(&i.kind, ItemKind::Food(x) if x.cooked_in_microwave)));
    read(b, "isFresh", |i| Value::from(matches!(&i.kind, ItemKind::Food(x) if x.fertilized || x.age < x.off_age as f32)));
    read(b, "getCookingTime", |i| food(i, |x| x.cooking_time));
    // The hours left until thawed, at the rate of the frozen share left.
    read(b, "getMeltingTime", |i| food(i, |x| x.freezing_time));
    write(b, "setOffAge", |i, c| if let ItemKind::Food(x) = &mut i.kind { x.off_age = int_arg(c, 1) });
    write(b, "setOffAgeMax", |i, c| if let ItemKind::Food(x) = &mut i.kind { x.off_age_max = int_arg(c, 1) });
    write(b, "setHeat", |i, c| if let ItemKind::Food(x) = &mut i.kind { x.heat = num_arg(c, 1) as f32 });
    write(b, "setChef", |i, c| if let ItemKind::Food(x) = &mut i.kind { x.chef = str_arg(c, 1).map(|s| s.to_string()) });
    write(b, "multiplyFoodValues", |i, c| if let ItemKind::Food(x) = &mut i.kind {
        let by = num_arg(c, 1) as f32;
        for v in [&mut x.boredom_change, &mut x.unhappy_change, &mut x.hung_change, &mut x.fatigue_change, &mut x.stress_change,
            &mut x.thirst_change, &mut x.end_change, &mut x.pain_reduction, &mut x.calories, &mut x.carbohydrates, &mut x.lipids, &mut x.proteins] {
            *v *= by;
        }
        x.poison_power = (x.poison_power as f32 * by) as i32;
        x.flu_reduction = (x.flu_reduction as f32 * by) as i32;
        x.food_sickness_change = (x.food_sickness_change as f32 * by) as i32;
    });
}

fn literature(b: &ClassBuilder) {
    read(b, "getPageToWrite", |i| Value::from(match &i.kind { ItemKind::Literature(l) => l.page_to_write, _ => 0 }));
    write(b, "setLockedBy", |i, c| if let ItemKind::Literature(l) = &mut i.kind { l.locked_by = str_arg(c, 1).map(|s| s.to_string()) });
    // Pages are numbered from one; one never written is empty.
    b.method("seePage", |c| {
        let n = int_arg(c, 1);
        let text = match &this(c)?.borrow().kind {
            ItemKind::Literature(l) => l.custom_pages.as_ref().and_then(|p| p.get((n - 1).max(0) as usize).cloned()),
            _ => None,
        };
        Ok(c.push(text.unwrap_or_default()))
    });
    b.method("getCustomPages", |c| {
        // One never written has a first page, empty.
        let pages = match &this(c)?.borrow().kind { ItemKind::Literature(l) => l.custom_pages.clone(), _ => None };
        let pages = pages.unwrap_or_else(|| vec![String::new()]);
        let map = crate::bind_java_util::JavaMap::hash_map();
        for (i, p) in pages.into_iter().enumerate() { map.put(Value::from(i as i32 + 1), Value::from(p)); }
        Ok(c.push(Value::Object(std::rc::Rc::new(map))))
    });
}

/// The longest a page may be.
const PAGE: usize = 16384;

fn pages(b: &ClassBuilder) {
    b.method("addPage", |c| {
        let (n, text) = (int_arg(c, 1), str_arg(c, 2).unwrap_or_default());
        let text: String = text.chars().take(PAGE).collect();
        if let ItemKind::Literature(l) = &mut this(c)?.borrow_mut().kind {
            let pages = l.custom_pages.get_or_insert_with(Vec::new);
            let at = (n - 1).max(0) as usize;
            if pages.len() <= at { pages.resize(at + 1, String::new()); }
            pages[at] = text;
        }
        Ok(0)
    });
}

fn alarm(b: &ClassBuilder) {
    use pz_inventory::alarm::{alarm, alarm_mut};
    fn minutes() -> i32 {
        let tod = crate::bind_climate::shared_game_time().borrow().time_of_day;
        ((tod - tod.floor()) * 60.0) as i32
    }
    read(b, "getHour", |i| Value::from(alarm(i).map_or(-1, |a| a.alarm_hour)));
    read(b, "getMinute", |i| Value::from(alarm(i).map_or(-1, |a| a.alarm_minutes)));
    read(b, "isAlarmSet", |i| Value::from(alarm(i).is_some_and(|a| a.alarm_set)));
    read(b, "isRinging", |i| Value::from(alarm(i).is_some_and(|a| a.is_ringing())));
    read(b, "isDigital", |i| Value::from(crate::hud::alarm_clocks::alarm_clock_is_digital(i)));
    write(b, "setHour", |i, c| if let Some(a) = alarm_mut(i) { a.set_hour(int_arg(c, 1)) });
    write(b, "setMinute", |i, c| if let Some(a) = alarm_mut(i) { a.set_minute(int_arg(c, 1)) });
    b.method("setAlarmSet", |c| {
        let item = this(c)?;
        let set = bool_arg(c, 1);
        if let Some(a) = alarm_mut(&mut item.borrow_mut()) {
            a.set_alarm_set(set, minutes());
        }
        if set {
            crate::bind_process_items::put_away(&item);
        }
        Ok(0)
    });
    write(b, "stopRinging", |i, _| if let Some(a) = alarm_mut(i) { a.stop_ringing(minutes()); });
    // Packets of a multiplayer game.
    b.method("syncAlarmClock", |_| Ok(0));
    b.method("syncStopRinging", |_| Ok(0));
    // Where what rings is: whatever holds it, or itself on the ground.
    b.method("getAlarmSquare", |c| {
        let item = c.arg(0);
        let t = &mut *c.thread;
        let holder = call_or(t, &item, "getOutermostContainer", &[], Value::Nil)?;
        let mut square = call_or(t, &holder, "getSourceGrid", &[], Value::Nil)?;
        if square.is_nil() {
            let parent = call_or(t, &holder, "getParent", &[], Value::Nil)?;
            square = call_or(t, &parent, "getSquare", &[], Value::Nil)?;
        }
        if square.is_nil() {
            let bag = call_or(t, &holder, "getContainingItem", &[], Value::Nil)?;
            let world = call_or(t, &bag, "getWorldItem", &[], Value::Nil)?;
            square = call_or(t, &world, "getSquare", &[], Value::Nil)?;
        }
        if square.is_nil() {
            let world = call_or(t, &item, "getWorldItem", &[], Value::Nil)?;
            square = call_or(t, &world, "getSquare", &[], Value::Nil)?;
        }
        Ok(c.push(square))
    });
}

fn moveable(b: &ClassBuilder) {
    fn data(i: &InventoryItem) -> Option<&pz_inventory::item::MoveableData> {
        match &i.kind { ItemKind::Moveable(m) | ItemKind::Radio(m, _) => Some(m), _ => None }
    }
    read(b, "getWorldSprite", |i| opt_str(data(i).map(|m| m.world_sprite.as_str())));
    read(b, "getCustomNameFull", |i| opt_str(data(i).map(|m| m.custom_name_full.as_str())));
    read(b, "getMovableFullName", |i| opt_str(data(i).map(|m| m.movable_full_name.as_str())));
    write(b, "setWorldSprite", |i, c| {
        let name = str_arg(c, 1).map(|s| s.to_string()).unwrap_or_default();
        if let ItemKind::Moveable(m) | ItemKind::Radio(m, _) = &mut i.kind { m.world_sprite = name; }
    });
    b.method("ReadFromWorldSprite", |c| {
        let item = this(c)?;
        let Some(name) = str_arg(c, 1) else { return Ok(c.push(false)) };
        let (ok, picture) = super::with_factory_env(|env, _| {
            let ok = item.borrow_mut().read_from_world_sprite(&name, env);
            (ok, pz_inventory::item_texture::moveable_picture_ref(&item, env))
        });
        picture.map_err(crate::bind_world_object::host_error)?;
        Ok(c.push(ok))
    });
    // A thing of several tiles goes down through the moveables cursor.
    read(b, "CanBeDroppedOnFloor", |i| {
        let sprite = data(i).map(|m| m.world_sprite.clone()).unwrap_or_default();
        let single = crate::bind_sprites::sprite_property(&sprite, "ForceSingleItem").flatten().is_some();
        let grid = crate::bind_sprites::manager().ok().is_some_and(|m| {
            let m = m.borrow();
            m.named_map.get(&sprite).is_some_and(|s| m.sprites[*s].sprite_grid.is_some())
        });
        Value::from(sprite.is_empty() || !grid || single)
    });
}
