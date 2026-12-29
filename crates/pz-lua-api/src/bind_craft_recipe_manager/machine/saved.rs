//! A machine as the map saves it: `Resources` and `CraftLogic` or
//! `DryingCraftLogic`, with the items inside as the game writes them.

use super::*;
use pz_entity::components::crafting::CraftRecipeData as SavedCraft;
use pz_entity::components::resources::ItemList;
use pz_scripts::objects::entity::components::resources::ResourcesScript;
use pz_kahlua::java_io::JavaReader;
use pz_kahlua::table_save::{load_table, save_table, Flavor};

const VERSION: i32 = pz_world::save::WORLD_VERSION;
/// What says, among a craft's own data, when it was written.
const SEEN: &str = "CuarentenaSeen";

fn wrong(what: impl std::fmt::Display) -> LuaError {
    LuaError::runtime(format!("machine save: {what}"))
}

/// The two components of a machine, or none.
fn parts(object: &IsoObjectRef) -> LuaResult<Option<(ComponentType, pz_entity::ComponentRef, pz_entity::ComponentRef)>> {
    let body = object.try_borrow().map_err(|_| borrowed("machine"))?;
    let runtime = body.components.runtime();
    let Some(resources) = runtime.get_ref(ComponentType::Resources).map_err(runtime_error)? else { return Ok(None) };
    for kind in [ComponentType::DryingCraftLogic, ComponentType::CraftLogic] {
        if let Some(logic) = runtime.get_ref(kind).map_err(runtime_error)? {
            return Ok(Some((kind, logic, resources)));
        }
    }
    Ok(None)
}

/// Whether something was being made in it when it was saved.
pub(crate) fn is_making(object: &IsoObjectRef) -> LuaResult<bool> {
    let Some((_, logic, _)) = parts(object)? else { return Ok(false) };
    let mut logic = logic.borrow_mut();
    Ok(match logic.typed_mut() {
        ComponentBodyMut::DryingCraftLogic(d) => !d.logic.in_progress.is_empty(),
        ComponentBodyMut::CraftLogic(l) => !l.in_progress.is_empty(),
        _ => false,
    })
}

fn entity_name(object: &IsoObjectRef) -> LuaResult<String> {
    let body = object.try_borrow().map_err(|_| borrowed("machine script"))?;
    let script = body.components.runtime().get_ref(ComponentType::Script).map_err(runtime_error)?;
    let name = script.and_then(|s| s.borrow().script_info().and_then(|i| i.original_script.clone()));
    Ok(name.unwrap_or_default())
}

fn slots_of_script(sm: &pz_scripts::ScriptManager, entity: &str) -> LuaResult<SavedResources> {
    let Some(script) = sm.get::<GameEntityScript>(ScriptType::Entity, entity) else { return Ok(SavedResources::default()) };
    let script = script.try_borrow().map_err(|_| borrowed("GameEntityScript"))?;
    let slots = script.component::<ResourcesScript>(ComponentType::Resources);
    Ok(slots.map(pz_entity::factory::resources_from_script).unwrap_or_default())
}

pub(super) fn read(object: &IsoObjectRef) -> LuaResult<Option<Rc<Machine>>> {
    let Some((kind, logic, resources)) = parts(object)? else { return Ok(None) };
    let (logic, wetness): (SavedLogic, Vec<f64>) = match logic.borrow_mut().typed_mut() {
        ComponentBodyMut::DryingCraftLogic(d) => (d.logic.clone(), d.wetness.clone()),
        ComponentBodyMut::CraftLogic(l) => (l.clone(), Vec::new()),
        _ => return Ok(None),
    };
    let held: SavedResources = match resources.borrow_mut().typed_mut() {
        ComponentBodyMut::Resources(r) => r.clone(),
        _ => return Ok(None),
    };
    let sm = crate::bind_registry::shared_script_manager();
    let entity = entity_name(object)?;
    let held = if held.groups.is_empty() {
        // Put up when it was still made without its slots.
        let made = slots_of_script(&sm, &entity)?;
        if let ComponentBodyMut::Resources(r) = resources.borrow_mut().typed_mut() {
            *r = made.clone();
        }
        made
    } else {
        held
    };
    let mut groups = Vec::new();
    for group in &held.groups {
        let mut slots = Vec::new();
        for r in &group.resources {
            let (capacity, stack_any, items) = match &r.body {
                ResourceBody::Item { capacity, stack_any_item, stored_items } => {
                    (*capacity as usize, *stack_any_item, read_items(stored_items)?)
                }
                _ => (0, false, Vec::new()),
            };
            slots.push((r, capacity, stack_any, items));
        }
        groups.push((group.name.clone(), slots));
    }
    let recipes = match &logic.recipe_tag_query {
        Some(query) if !query.trim().is_empty() => query_recipes(&sm, query)?,
        _ => Vec::new(),
    };
    let mut seen = None;
    let mut crafts = Vec::new();
    for (i, saved) in logic.in_progress.iter().enumerate() {
        match read_craft(saved, wetness.get(i).copied().unwrap_or(0.0), &mut seen) {
            Ok(craft) => crafts.push(Rc::new(craft)),
            // It is lost, but not the rack nor the rest.
            Err(e) => eprintln!("Majestic Z: lo que se secaba no se puede leer: {e}"),
        }
    }
    let owner = Rc::downgrade(object);
    Ok(Some(Rc::new_cyclic(|me: &Weak<Machine>| Machine {
        me: me.clone(),
        owner,
        kind,
        entity,
        query: logic.recipe_tag_query.clone(),
        start_mode: logic.start_mode,
        inputs: logic.inputs_group_name.clone(),
        outputs: logic.outputs_group_name.clone(),
        anim: logic.action_anim_override.clone(),
        groups: groups
            .into_iter()
            .map(|(name, slots)| {
                let slots = slots.into_iter().map(|(r, capacity, stack_any, items)| {
                    Rc::new(Slot {
                        id: r.id.clone(),
                        kind: r.resource_type,
                        io: r.resource_io,
                        channel: r.channel,
                        capacity,
                        stack_any,
                        locked: Cell::new(r.is_locked),
                        progress: Cell::new(r.progress),
                        items: RefCell::new(items),
                        machine: me.clone(),
                    })
                });
                (name, slots.collect())
            })
            .collect(),
        recipes,
        crafts: RefCell::new(crafts),
        chosen: RefCell::default(),
        would_make: RefCell::default(),
        start: RefCell::default(),
        stop: Cell::new(false),
        check: Cell::new(logic.start_mode == StartMode::Automatic),
        inputs_changed: Cell::new(false),
        outputs_changed: Cell::new(false),
        // Neither a percentage nor nothing: the first look puts it right.
        shown: Cell::new(-2),
        unwritten: Cell::new(0),
        seen: Cell::new(seen),
    })))
}

pub(super) fn write(m: &Machine) -> LuaResult<()> {
    let Some(owner) = m.owner.upgrade() else { return Ok(()) };
    let Some((_, logic, resources)) = parts(&owner)? else { return Ok(()) };
    let mut slots = Vec::new();
    for slot in m.slots() {
        slots.push((slot.clone(), write_items(&slot.items.borrow())?));
    }
    let crafts = m.crafts.borrow().iter().map(|c| write_craft(c)).collect::<LuaResult<Vec<_>>>()?;
    let wetness: Vec<f64> = m.crafts.borrow().iter().map(|c| c.wetness.get()).collect();
    if let ComponentBodyMut::Resources(r) = resources.borrow_mut().typed_mut() {
        for (saved, (slot, items)) in r.groups.iter_mut().flat_map(|g| g.resources.iter_mut()).zip(slots) {
            saved.is_locked = slot.locked.get();
            saved.progress = slot.progress.get();
            if let ResourceBody::Item { stored_items, .. } = &mut saved.body {
                *stored_items = items;
            }
        }
    }
    match logic.borrow_mut().typed_mut() {
        ComponentBodyMut::DryingCraftLogic(d) => {
            d.logic.in_progress = crafts;
            d.wetness = wetness;
        }
        ComponentBodyMut::CraftLogic(l) => l.in_progress = crafts,
        _ => {}
    }
    Ok(())
}

/// `SpriteOverlayConfig.setStyle(style)`: whether it is not the one it had.
pub(super) fn wear_style(object: &IsoObjectRef, style: Option<&str>) -> LuaResult<bool> {
    let config = {
        let body = object.try_borrow().map_err(|_| borrowed("machine overlay"))?;
        body.components.runtime().get_ref(ComponentType::SpriteOverlayConfig).map_err(runtime_error)?
    };
    let Some(config) = config else { return Ok(false) };
    let mut config = config.borrow_mut();
    let ComponentBodyMut::SpriteOverlayConfig(config) = config.typed_mut() else { return Ok(false) };
    if config.applied_style.as_deref() == style {
        return Ok(false);
    }
    config.applied_style = style.map(str::to_string);
    Ok(true)
}

fn read_items(list: &ItemList) -> LuaResult<Vec<ItemRef>> {
    if list.entries.is_empty() {
        return Ok(Vec::new());
    }
    let mut w = pz_entity::io::Writer::new();
    list.save(&mut w);
    let mut r = pz_inventory::io::Reader::new(&w.buf);
    pz_inventory::shared_load::load_items_ref(&mut r, VERSION, &*items_env()?).map_err(host_error)
}

fn write_items(items: &[ItemRef]) -> LuaResult<ItemList> {
    if items.is_empty() {
        return Ok(ItemList::default());
    }
    let mut w = pz_inventory::io::Writer::new();
    pz_inventory::shared_save::save_items_ref(items, &mut w, &*items_env()?, None).map_err(wrong)?;
    ItemList::load(&mut pz_entity::io::Reader::new(&w.buf)).map_err(wrong)
}

/// `CraftRecipeData.save` after the time it has been going.
fn write_craft(craft: &Craft) -> LuaResult<SavedCraft> {
    let recipe = {
        let script = craft.recipe.downcast::<CraftRecipe>().ok_or_else(npe)?;
        let version = script.borrow().base.script_version();
        (craft.recipe.full_type().map_err(|e| wrong(e.0))?, version)
    };
    let mut w = pz_entity::io::Writer::new();
    w.i32(craft.applied.len() as i32);
    for (items, moves) in craft.applied.iter().zip(&craft.moves) {
        w.bool(*moves);
        // The uses, the liquid and the power it has taken; a sample of the
        // liquid, and what drinking it would do: none of them.
        for _ in 0..3 {
            w.f32(0.0);
        }
        w.bool(false);
        w.f32(0.0);
        w.i32(0);
        w.f32(0.0);
        w.i32(0);
        w.i32(0);
        write_items(items)?.save(&mut w);
        write_items(items.last().map(std::slice::from_ref).unwrap_or_default())?.save(&mut w);
        w.bool(true);
    }
    let data = TableRef::new();
    for (k, v) in craft.mod_data.entries() {
        data.rawset(k, v);
    }
    let time = crate::bind_climate::shared_game_time();
    if let Ok(time) = time.try_borrow() {
        data.set_str(SEEN, time.world_age_hours());
    }
    w.bool(true);
    let mut bytes = Vec::new();
    save_table(&data, &mut bytes, Flavor::ByteBuffer).map_err(wrong)?;
    w.bytes(&bytes);
    w.bool(true);
    w.f32(craft.ratio);
    Ok(SavedCraft { recipe: Some(recipe), elapsed_time: craft.elapsed.get(), rest: w.buf })
}

fn read_craft(saved: &SavedCraft, wetness: f64, seen: &mut Option<f64>) -> LuaResult<Craft> {
    let (name, _) = saved.recipe.as_ref().ok_or_else(|| wrong("no recipe"))?;
    let sm = crate::bind_registry::shared_script_manager();
    let recipe = sm.get_script(ScriptType::CraftRecipe, name).ok_or_else(|| wrong(format!("no recipe {name}")))?;
    let mut r = pz_entity::io::Reader::new(&saved.rest);
    let (mut applied, mut moves) = (Vec::new(), Vec::new());
    let inputs = r.i32().map_err(wrong)?;
    for _ in 0..inputs {
        moves.push(r.bool().map_err(wrong)?);
        r.bytes(12 + 1 + 4).map_err(wrong)?;
        if r.i32().map_err(wrong)? != 0 {
            return Err(wrong("a liquid in a recipe of a machine"));
        }
        r.bytes(8).map_err(wrong)?;
        // One number for each thing that drinking it would do.
        let effects = r.i32().map_err(wrong)?.count_ones() as usize;
        r.bytes(effects * 4).map_err(wrong)?;
        applied.push(read_items(&ItemList::load(&mut r).map_err(wrong)?)?);
        ItemList::load(&mut r).map_err(wrong)?;
        r.bool().map_err(wrong)?;
    }
    let mod_data = TableRef::new();
    if r.bool().map_err(wrong)? {
        let left = &saved.rest[r.pos()..];
        let mut java = JavaReader::new(left);
        load_table(&mod_data, &mut java, VERSION, Flavor::ByteBuffer).map_err(wrong)?;
        r.bytes(java.position()).map_err(wrong)?;
    }
    if let Value::Num(hours) = mod_data.get_str(SEEN) {
        *seen = Some(hours);
        mod_data.set_str(SEEN, Value::Nil);
    }
    r.bool().map_err(wrong)?;
    let ratio = r.f32().map_err(wrong)?;
    let outputs = outputs_of_inputs(&recipe, &applied, ratio)?;
    Ok(Craft {
        recipe,
        elapsed: Cell::new(saved.elapsed_time),
        wetness: Cell::new(wetness),
        applied,
        moves,
        ratio,
        outputs,
        mod_data,
        made: RefCell::default(),
    })
}
