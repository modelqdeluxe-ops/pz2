//! The furniture that makes things by itself (`CraftLogic`,
//! `DryingCraftLogic`): the racks where herbs, grain and hides are left to
//! dry. It holds what has been put in its slots (`Resources`), and what is on
//! the way: what went into it, how long it has been there, and how wet the rain
//! has left it.
//!
//! A [`Machine`] is the live side of an object's saved components. It is made
//! when somebody opens its window or when a piece of the map comes back with
//! something still drying, and every change is written back to the components,
//! so that saving the map saves it as it is. [`step`] moves them on, ten times a
//! second of game time (`CraftLogicSystem`, `EntitySimulation`).
//!
//! A machine far from the player costs nothing: it says when it was last looked
//! at, and the time that has gone by is counted when its place loads again.

mod lua;
mod saved;

pub(crate) use lua::{logic_value, machine_arg, register, resources_value, slot_arg, titled_tooltip};
pub(crate) use saved::is_making;

use super::handcraft::{DataState, OutputItem, RecipeData};
use super::item_status::CraftItem;
use super::{call_on_test, query_recipes, LuaCraftItem, RecipeCharacter};
use crate::bind_items::ItemRef;
use crate::bind_world_object::{borrowed, host_error, object_value, runtime_error};
use crate::item_tooltip::chr::call_or;
use pz_entity::components::crafting::CraftLogic as SavedLogic;
use pz_entity::components::resources::{ResourceBody, Resources as SavedResources};
use pz_entity::runtime::ComponentBodyMut;
use pz_entity::ComponentType;
use pz_inventory::ItemEnv;
use pz_kahlua::{LuaError, LuaResult, TableRef, Thread, Value};
use pz_scripts::objects::entity::components::crafting::{CraftRecipe, InputFlag, InputScript, LuaCall, OutputFlag, StartMode};
use pz_scripts::objects::entity::components::resources::{ResourceIO, ResourceType};
use pz_scripts::objects::entity::components::spriteconfig::SpriteOverlayConfigScript;
use pz_scripts::objects::entity::GameEntityScript;
use pz_scripts::{ScriptRef, ScriptType};
use pz_world::{IsoObject, IsoObjectRef};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// `EntitySimulation`: a step every 100 ms, of 2.4 seconds of the game.
const STEP_MS: i64 = 100;
const STEP_SECONDS: f64 = 2.4;
/// How many steps go by before what is on the way is written down again.
const WRITE_EVERY: u32 = 250;

thread_local! {
    static MACHINES: RefCell<Vec<Rc<Machine>>> = const { RefCell::new(Vec::new()) };
    /// Furniture that has come back with something still being made.
    static WOKEN: RefCell<Vec<Weak<RefCell<IsoObject>>>> = const { RefCell::new(Vec::new()) };
    static CLOCK: Cell<i64> = const { Cell::new(0) };
    static ITEMS: RefCell<Option<Rc<dyn ItemEnv>>> = const { RefCell::new(None) };
}

/// How the items inside are written and read (the save's own registries).
pub fn install_items(env: Option<Rc<dyn ItemEnv>>) {
    ITEMS.with(|i| *i.borrow_mut() = env);
}

/// The items of the world being played by their number, as its chunks are
/// read with.
pub(crate) fn world_items() -> Option<Rc<dyn ItemEnv>> {
    ITEMS.with(|i| i.borrow().clone())
}

fn items_env() -> LuaResult<Rc<dyn ItemEnv>> {
    world_items().ok_or_else(|| LuaError::runtime("machine: no save registries"))
}

/// Leaves the game: nothing of this world is kept.
pub fn reset() {
    MACHINES.with(|m| m.borrow_mut().clear());
    WOKEN.with(|w| w.borrow_mut().clear());
    CLOCK.with(|c| c.set(0));
    install_items(None);
}

/// A slot of a machine (`ResourceItem`).
pub(crate) struct Slot {
    id: String,
    kind: i8,
    io: i8,
    channel: i8,
    capacity: usize,
    stack_any: bool,
    locked: Cell<bool>,
    progress: Cell<f64>,
    items: RefCell<Vec<ItemRef>>,
    machine: Weak<Machine>,
}

fn full_type(item: &ItemRef) -> String {
    item.borrow().get_full_type()
}

impl Slot {
    fn is_item(&self) -> bool {
        self.kind == ResourceType::Item.id()
    }

    fn free(&self) -> usize {
        self.capacity.saturating_sub(self.items.borrow().len())
    }

    /// `acceptsItem(item, ignoreFilters)`.
    fn accepts(&self, item: &ItemRef) -> bool {
        let items = self.items.borrow();
        if !self.is_item() || self.locked.get() || items.len() >= self.capacity {
            return false;
        }
        if items.iter().any(|i| Rc::ptr_eq(i, item)) {
            return false;
        }
        self.stack_any || items.last().is_none_or(|top| full_type(top) == full_type(item))
    }
}

/// Something being made (`CraftRecipeData` in progress).
pub(crate) struct Craft {
    recipe: ScriptRef,
    elapsed: Cell<f64>,
    /// 0 to 1: what the rain has wetted has to dry again first.
    wetness: Cell<f64>,
    /// What went into it, line by line of the recipe.
    applied: Vec<Vec<ItemRef>>,
    /// Lines whose items come out with what is made.
    moves: Vec<bool>,
    ratio: f32,
    /// The full types of what will come out.
    outputs: Vec<String>,
    mod_data: TableRef,
    /// The items it has made (`getAllCreatedItems`).
    made: RefCell<Vec<ItemRef>>,
}

impl Craft {
    fn time(&self) -> f64 {
        self.recipe.downcast::<CraftRecipe>().map_or(0.0, |r| f64::from(r.borrow().time()))
    }

    /// `getProgress(data)`: 0 to 1.
    fn progress(&self) -> f64 {
        let (elapsed, time) = (self.elapsed.get(), self.time());
        if elapsed <= 0.0 {
            0.0
        } else if elapsed >= time {
            1.0
        } else {
            elapsed / time
        }
    }

    fn inputs(&self) -> impl Iterator<Item = &ItemRef> {
        self.applied.iter().flatten()
    }

    /// What went in by the lines of the recipe that pass `keep`.
    fn of_lines(&self, keep: impl Fn(&InputScript) -> bool) -> LuaResult<Vec<ItemRef>> {
        let recipe = self.recipe.downcast::<CraftRecipe>().ok_or_else(npe)?;
        let recipe = recipe.borrow();
        let lines = recipe.inputs().zip(&self.applied).filter(|(line, _)| keep(line));
        Ok(lines.flat_map(|(_, items)| items.iter().cloned()).collect())
    }
}

pub(crate) struct Machine {
    me: Weak<Machine>,
    owner: Weak<RefCell<IsoObject>>,
    kind: ComponentType,
    /// The full type of its entity script.
    entity: String,
    query: Option<String>,
    start_mode: StartMode,
    inputs: Option<String>,
    outputs: Option<String>,
    anim: Option<String>,
    groups: Vec<(String, Vec<Rc<Slot>>)>,
    recipes: Vec<ScriptRef>,
    crafts: RefCell<Vec<Rc<Craft>>>,
    /// The recipe the window has chosen (`getCraftTestData().getRecipe()`),
    /// and what it would make with what there is.
    chosen: RefCell<Option<ScriptRef>>,
    would_make: RefCell<Vec<String>>,
    start: RefCell<Option<Value>>,
    stop: Cell<bool>,
    check: Cell<bool>,
    inputs_changed: Cell<bool>,
    outputs_changed: Cell<bool>,
    shown: Cell<i32>,
    unwritten: Cell<u32>,
    /// When what it has been read from was written, in hours of the world.
    seen: Cell<Option<f64>>,
}

/// What a recipe takes of what it is offered.
struct Attempt {
    applied: Vec<Vec<ItemRef>>,
    moves: Vec<bool>,
    ratio: f32,
    outputs: Vec<String>,
}

/// A machine works for nobody: no skills, no light, no queue of actions.
struct Nobody;

impl RecipeCharacter for Nobody {
    fn perk_level(&self, _perk: &str) -> i32 {
        0
    }
    fn is_player(&self) -> bool {
        false
    }
    fn is_know_all_recipes(&self) -> bool {
        true
    }
    fn knows(&self, _name: &str) -> bool {
        true
    }
    fn item_queued_amount(&self, _item: &dyn CraftItem, _ratio: f32) -> LuaResult<f32> {
        Ok(0.0)
    }
}

fn npe() -> LuaError {
    LuaError::Runtime { message: String::new(), class: "java.lang.NullPointerException" }
}

fn key(item: &ItemRef) -> usize {
    Rc::as_ptr(item) as *const () as usize
}

/// Runs `f` on a recipe's data over `items`, for a machine.
fn with_recipe<R>(
    mut t: Option<&mut Thread>,
    recipe: &ScriptRef,
    items: &[ItemRef],
    state: Option<DataState>,
    f: impl FnOnce(&mut RecipeData<'_>, &[usize], &mut super::handcraft::OnTest<'_>) -> LuaResult<R>,
) -> LuaResult<R> {
    let sm = crate::bind_registry::shared_script_manager();
    let known = items.iter().map(|i| LuaCraftItem::new(&sm, i.clone(), &Value::Nil)).collect::<LuaResult<Vec<_>>>()?;
    let values: Vec<(usize, Value)> = known.iter().map(|i| (i.key(), i.value.clone())).collect();
    let keys: Vec<usize> = items.iter().map(key).collect();
    let as_items: Vec<&dyn CraftItem> = known.iter().map(|i| i as &dyn CraftItem).collect();
    let script = recipe.downcast::<CraftRecipe>().ok_or_else(npe)?;
    let script = script.borrow();
    let nobody = Nobody;
    let state = state.unwrap_or_else(|| DataState::new(&script));
    let mut data = RecipeData::with_state(&script, &as_items, &nobody, state);
    data.automation = true;
    let mut on_test = |name: &str, k: usize| {
        let item = values.iter().find(|(x, _)| *x == k).map_or(Value::Nil, |(_, v)| v.clone());
        t.as_deref_mut().is_none_or(|t| call_on_test(t, name, &item, &Value::Nil))
    };
    f(&mut data, &keys, &mut on_test)
}

/// The full types of what a recipe's data says will come out.
fn outputs_of(data: &DataState) -> Vec<String> {
    data.to_output
        .iter()
        .filter_map(|o| match o {
            OutputItem::Script(item) => Some(item.borrow().full_name()),
            _ => None,
        })
        .collect()
}

/// What `recipe` would take of `items` and make of it; `None` when they are
/// not enough.
fn attempt(t: &mut Thread, recipe: &ScriptRef, items: &[ItemRef]) -> LuaResult<Option<Attempt>> {
    if items.is_empty() {
        return Ok(None);
    }
    with_recipe(Some(t), recipe, items, None, |data, keys, on_test| {
        if !data.consume_inputs_internal(true, Some(keys), false, true, on_test)? || !data.create_outputs_internal(true)? {
            return Ok(None);
        }
        let find = |k: &usize| items.iter().find(|i| key(i) == *k).cloned();
        Ok(Some(Attempt {
            applied: data.st.inputs.iter().map(|i| i.cache.applied.iter().filter_map(find).collect()).collect(),
            moves: data.st.inputs.iter().map(|i| i.cache.move_to_outputs).collect(),
            ratio: data.variable_input_ratio(),
            outputs: outputs_of(&data.st),
        }))
    })
}

/// What the lines of a recipe ask of each thing made, and which of the items
/// inside those take after.
type Asked = (Vec<(Vec<OutputFlag>, i32)>, Vec<(InputFlag, ItemRef)>);

fn what_it_asks(craft: &Craft) -> LuaResult<Asked> {
    let (items, state) = inside(&craft.recipe, &craft.applied, craft.ratio)?;
    with_recipe(None, &craft.recipe, &items, Some(state), |data, _, _| {
        data.create_outputs_internal(false)?;
        let asked = data.st.to_output.iter().filter_map(|o| match o {
            OutputItem::Create(_, flags, split) => Some((flags.clone(), *split)),
            _ => None,
        });
        let asked = asked.collect();
        let find = |k: usize| items.iter().find(|i| key(i) == k).cloned();
        let sources = data.inherit_sources().into_iter().filter_map(|(flag, k)| Some((flag, find(k)?))).collect();
        Ok((asked, sources))
    })
}

/// What comes out of what is already inside (`createRecipeOutputs(true)`).
fn outputs_of_inputs(recipe: &ScriptRef, applied: &[Vec<ItemRef>], ratio: f32) -> LuaResult<Vec<String>> {
    let (items, state) = inside(recipe, applied, ratio)?;
    with_recipe(None, recipe, &items, Some(state), |data, _, _| {
        data.create_outputs_internal(true)?;
        Ok(outputs_of(&data.st))
    })
}

/// The state of a recipe whose things went in already.
fn inside(recipe: &ScriptRef, applied: &[Vec<ItemRef>], ratio: f32) -> LuaResult<(Vec<ItemRef>, DataState)> {
    let items: Vec<ItemRef> = applied.iter().flatten().cloned().collect();
    let state = {
        let script = recipe.downcast::<CraftRecipe>().ok_or_else(npe)?;
        let mut st = DataState::new(&script.borrow());
        for (input, items) in st.inputs.iter_mut().zip(applied) {
            input.cache.applied = items.iter().map(key).collect();
        }
        (st.calculated_ratio, st.target_ratio) = (ratio, ratio);
        st.has_tested_inputs = true;
        st
    };
    Ok((items, state))
}

/// The live machine of an object; `None` when it is not one.
pub(crate) fn machine_of(object: &IsoObjectRef) -> LuaResult<Option<Rc<Machine>>> {
    let known = MACHINES.with(|m| {
        m.borrow().iter().find(|m| m.owner.upgrade().is_some_and(|o| Rc::ptr_eq(&o, object))).cloned()
    });
    if known.is_some() {
        return Ok(known);
    }
    let Some(machine) = saved::read(object)? else { return Ok(None) };
    MACHINES.with(|m| m.borrow_mut().push(machine.clone()));
    Ok(Some(machine))
}

/// A piece of the map has come back with something still being made: it goes on
/// from where it was.
pub(crate) fn wake(object: &IsoObjectRef) {
    WOKEN.with(|w| w.borrow_mut().push(Rc::downgrade(object)));
}

/// Everything the machine held, for whoever empties or breaks it.
pub(crate) fn take_everything(object: &IsoObjectRef) -> LuaResult<Vec<ItemRef>> {
    let Some(machine) = machine_of(object)? else { return Ok(Vec::new()) };
    let mut out: Vec<ItemRef> = Vec::new();
    for craft in machine.crafts.borrow_mut().drain(..) {
        out.extend(craft.inputs().cloned());
    }
    for slot in machine.slots() {
        out.extend(slot.items.borrow_mut().drain(..));
    }
    machine.show(None)?;
    machine.write()?;
    Ok(out)
}

/// Moves the machines on by the time of this frame.
pub fn step(t: &mut Thread) {
    let woken = WOKEN.with(|w| std::mem::take(&mut *w.borrow_mut()));
    for object in woken.iter().filter_map(Weak::upgrade) {
        if let Err(e) = machine_of(&object).and_then(|m| m.map_or(Ok(()), |m| m.catch_up(t))) {
            (t.log)(&format!("machine: {e}"));
        }
    }
    let passed = (crate::bind_climate::game_time_delta() * 1000.0) as i64;
    let steps = CLOCK.with(|c| {
        let ms = c.get() + passed.max(0);
        c.set(ms % STEP_MS);
        ms / STEP_MS
    });
    if steps == 0 || MACHINES.with(|m| m.borrow().is_empty()) {
        return;
    }
    let machines = MACHINES.with(|m| m.borrow().clone());
    for machine in machines {
        if !machine.is_in_the_world() {
            MACHINES.with(|m| m.borrow_mut().retain(|m| !Rc::ptr_eq(m, &machine)));
            continue;
        }
        for _ in 0..steps {
            if !machine.is_busy() {
                break;
            }
            if let Err(e) = machine.tick(t) {
                (t.log)(&format!("machine {}: {e}", machine.entity));
                break;
            }
        }
    }
}

impl Machine {
    fn slots(&self) -> impl Iterator<Item = &Rc<Slot>> {
        self.groups.iter().flat_map(|(_, slots)| slots)
    }

    fn group(&self, name: Option<&str>) -> &[Rc<Slot>] {
        let found = name.and_then(|name| self.groups.iter().find(|(n, _)| n == name));
        found.map_or(&[], |(_, slots)| slots)
    }

    fn input_slots(&self) -> &[Rc<Slot>] {
        self.group(self.inputs.as_deref())
    }

    fn output_slots(&self) -> &[Rc<Slot>] {
        self.group(self.outputs.as_deref())
    }

    pub(super) fn input_items(&self) -> Vec<ItemRef> {
        self.input_slots().iter().flat_map(|s| s.items.borrow().clone()).collect()
    }

    fn owner_value(&self) -> LuaResult<Value> {
        self.owner.upgrade().map_or(Ok(Value::Nil), |o| object_value(&o))
    }

    /// Where it stands.
    fn place(&self) -> Option<(i32, i32, i32)> {
        let owner = self.owner.upgrade()?;
        let owner = owner.try_borrow().ok()?;
        let square = owner.square_slot()?.try_borrow().ok()?;
        Some((square.x, square.y, square.z))
    }

    fn is_in_the_world(&self) -> bool {
        let (Some(owner), Some((x, y, z))) = (self.owner.upgrade(), self.place()) else { return false };
        // A square in use this very moment is there all the same.
        crate::bind_world::with_cell_square(x, y, z, |s| s.objects.iter().any(|o| Rc::ptr_eq(&o.ref_handle(), &owner)))
            .unwrap_or(false)
    }

    fn is_busy(&self) -> bool {
        !self.crafts.borrow().is_empty()
            || self.start.borrow().is_some()
            || self.stop.get()
            || self.start_mode == StartMode::Automatic && (self.check.get() || self.inputs_changed.get())
            || self.outputs_changed.get()
    }

    fn is_using(&self, player: &Value) -> LuaResult<bool> {
        let owner = self.owner_value()?;
        Ok(crate::bind_loose_ends::is_using_player(&owner, player))
    }

    /// `getFreeOutputSlotCount()`.
    pub(super) fn free_outputs(&self) -> i32 {
        let free: usize = self.output_slots().iter().map(|s| s.free()).sum();
        let coming: usize = self.crafts.borrow().iter().map(|c| c.outputs.len()).sum();
        free as i32 - coming as i32
    }

    /// Whether the slots have room for what comes out
    /// (`distributeItemsToResources`): with what they already hold first, then
    /// in the empty ones.
    fn fits(&self, outputs: &[String]) -> bool {
        self.placed(outputs).is_some()
    }

    /// The slot each of the outputs goes to.
    fn placed(&self, outputs: &[String]) -> Option<Vec<usize>> {
        let slots = self.output_slots();
        let mut held: Vec<(usize, Option<String>)> =
            slots.iter().map(|s| (s.items.borrow().len(), s.items.borrow().last().map(full_type))).collect();
        let mut out = Vec::with_capacity(outputs.len());
        for name in outputs {
            let takes = |i: usize, held: &[(usize, Option<String>)]| {
                let (count, top) = &held[i];
                slots[i].is_item()
                    && *count < slots[i].capacity
                    && (slots[i].stack_any || top.as_ref().is_none_or(|t| t == name))
            };
            let with_some = (0..slots.len()).find(|&i| held[i].0 > 0 && takes(i, &held));
            let i = with_some.or_else(|| (0..slots.len()).find(|&i| held[i].0 == 0 && takes(i, &held)))?;
            held[i] = (held[i].0 + 1, Some(name.clone()));
            out.push(i);
        }
        Some(out)
    }

    /// `willInputsAccommodate(items)`.
    pub(super) fn will_inputs_accommodate(&self, items: &[ItemRef]) -> bool {
        let slots = self.input_slots();
        let mut held: Vec<(usize, Option<String>)> =
            slots.iter().map(|s| (s.free(), s.items.borrow().last().map(full_type))).collect();
        items.iter().all(|item| {
            let name = full_type(item);
            let found = held.iter_mut().zip(slots).find(|((free, top), slot)| {
                *free > 0 && (slot.stack_any || top.as_ref().is_none_or(|t| *t == name))
            });
            found.map(|((free, _), _)| *free -= 1).is_some()
        })
    }

    /// Whether `recipe` can be made of the slots and of `extra`, and with what:
    /// every slot that holds something has to be part of it.
    fn could_make(&self, t: &mut Thread, recipe: &ScriptRef, extra: &[ItemRef]) -> LuaResult<Option<Attempt>> {
        let mut items = self.input_items();
        items.extend(extra.iter().cloned());
        let Some(found) = attempt(t, recipe, &items)? else { return Ok(None) };
        let used = |list: &[ItemRef]| {
            list.is_empty() || list.iter().any(|i| found.applied.iter().flatten().any(|a| Rc::ptr_eq(a, i)))
        };
        let all_used = self.input_slots().iter().all(|s| used(&s.items.borrow())) && used(extra);
        Ok((all_used && self.fits(&found.outputs)).then_some(found))
    }

    /// `canStart(player)` and `canStartWithInventoryItems(player, items)`.
    pub(super) fn can_start(&self, t: &mut Thread, player: &Value, extra: &[ItemRef]) -> LuaResult<bool> {
        self.would_make.borrow_mut().clear();
        if self.start_mode == StartMode::Passive || self.start_mode == StartMode::Manual && !self.is_using(player)? {
            return Ok(false);
        }
        let Some(recipe) = self.chosen.borrow().clone() else { return Ok(false) };
        if !extra.is_empty() && !self.will_inputs_accommodate(extra) {
            return Ok(false);
        }
        let Some(found) = self.could_make(t, &recipe, extra)? else { return Ok(false) };
        let room = self.free_outputs() >= found.outputs.len() as i32;
        *self.would_make.borrow_mut() = found.outputs;
        Ok(room)
    }

    fn tick(self: &Rc<Self>, t: &mut Thread) -> LuaResult<()> {
        let result = self.tick_crafts(t);
        self.outputs_changed.set(false);
        self.inputs_changed.set(false);
        result
    }

    fn tick_crafts(self: &Rc<Self>, t: &mut Thread) -> LuaResult<()> {
        let crafts = self.crafts.borrow().clone();
        for craft in &crafts {
            if self.outputs_changed.get() && !self.fits(&craft.outputs) {
                return self.end(t, craft, true);
            }
            if craft.elapsed.get() >= craft.time() {
                return self.end(t, craft, false);
            }
            self.go_on(craft);
            self.lua_call(t, craft, LuaCall::OnUpdate)?;
        }
        if let Some(first) = crafts.first() {
            self.show(Some((first.progress() * 100.0) as i32))?;
            self.unwritten.set(self.unwritten.get() + 1);
            if self.unwritten.get() >= WRITE_EVERY {
                self.write()?;
            }
        }
        if self.stop.replace(false) {
            for craft in crafts.iter().rev() {
                self.end(t, craft, true)?;
            }
        }
        let asked = self.start.borrow_mut().take();
        if let Some(player) = asked {
            self.begin(t, &player)?;
        } else if self.start_mode == StartMode::Automatic && (self.check.replace(false) || self.inputs_changed.get()) {
            self.begin(t, &Value::Nil)?;
        }
        Ok(())
    }

    /// `DryingCraftLogic.onUpdate`: a step of time. What is wet does not get on.
    fn go_on(&self, craft: &Craft) {
        if self.kind != ComponentType::DryingCraftLogic {
            craft.elapsed.set((craft.elapsed.get() + STEP_SECONDS).min(craft.time()));
            return;
        }
        let factor = self.drying_factor();
        let (rain, snow) = {
            let time = crate::bind_climate::shared_game_time();
            let Ok(time) = time.try_borrow() else { return };
            (f64::from(time.climate.get_precipitation_intensity()), time.climate.get_precipitation_is_snow())
        };
        let rain = if self.is_outside() { rain * if snow { 0.5 } else { 1.0 } } else { 0.0 };
        let (elapsed, wetness) = dried(craft.elapsed.get(), craft.wetness.get(), factor, rain);
        craft.elapsed.set(elapsed.min(craft.time()));
        craft.wetness.set(wetness);
    }

    fn is_outside(&self) -> bool {
        let Some((x, y, z)) = self.place() else { return false };
        crate::bind_world::square_queries::square_is_outside(x, y, z).unwrap_or(false)
    }

    /// `getDryingFactor()`: 1 at 20 degrees, twice as fast at 40, nothing at 0.
    fn drying_factor(&self) -> f64 {
        let query = self.place().map(|(x, y, z)| pz_core::weather::AirTemperatureQuery {
            in_room: crate::bind_world::with_cell_square(x, y, z, |s| s.room_id != -1).unwrap_or(false),
            z,
            vehicle_inside_temperature: None,
            hydro_power_on: crate::bind_world::power::hydro_power_on(),
            heat_source_highest: None,
        });
        let time = crate::bind_climate::shared_game_time();
        let Ok(time) = time.try_borrow() else { return 1.0 };
        factor_at(time.climate.get_air_temperature_for_square(query.as_ref(), false))
    }

    /// The time that went by while its piece of the map was not there, out in
    /// the open (`MetaEntity`): the rain of those hours is not known.
    fn catch_up(self: &Rc<Self>, _t: &mut Thread) -> LuaResult<()> {
        let Some(seen) = self.seen.take() else { return Ok(()) };
        let (now, minutes_per_day, outdoors) = {
            let time = crate::bind_climate::shared_game_time();
            let Ok(time) = time.try_borrow() else { return Ok(()) };
            let air = time.climate.get_air_temperature_for_square(None, false);
            (time.world_age_hours(), f64::from(time.minutes_per_day), factor_at(air))
        };
        let hours = now - seen;
        if hours <= 0.0 {
            return Ok(());
        }
        // A step is of real time: 24 seconds of the game each second, however
        // long the day is.
        let seconds = hours * minutes_per_day * 60.0;
        let factor = if self.kind == ComponentType::DryingCraftLogic { outdoors } else { 1.0 };
        for craft in self.crafts.borrow().iter() {
            let mut left = seconds;
            if craft.wetness.get() > 0.0 {
                let to_dry = if factor > 0.0 { craft.wetness.get() / (DRIES * factor) } else { f64::INFINITY };
                let drying = to_dry.min(left);
                craft.wetness.set((craft.wetness.get() - DRIES * factor * drying).max(0.0));
                left -= drying;
            }
            craft.elapsed.set((craft.elapsed.get() + left * factor).min(craft.time()));
        }
        self.write()
    }

    /// `CraftLogicSystem.start`.
    fn begin(self: &Rc<Self>, t: &mut Thread, player: &Value) -> LuaResult<()> {
        // `getPossibleRecipe()`: the chosen one, or the first that can be made.
        let chosen = self.chosen.borrow().clone();
        let mut found = None;
        for recipe in chosen.iter().chain(&self.recipes) {
            if let Some(attempt) = self.could_make(t, recipe, &[])? {
                if self.free_outputs() >= attempt.outputs.len() as i32 {
                    found = Some((recipe.clone(), attempt));
                    break;
                }
            }
        }
        let Some((recipe, attempt)) = found else { return Ok(()) };
        for slot in self.input_slots() {
            slot.items.borrow_mut().retain(|i| !attempt.applied.iter().flatten().any(|a| Rc::ptr_eq(a, i)));
        }
        let craft = Rc::new(Craft {
            recipe: recipe.clone(),
            elapsed: Cell::new(0.0),
            wetness: Cell::new(0.0),
            applied: attempt.applied,
            moves: attempt.moves,
            ratio: attempt.ratio,
            outputs: attempt.outputs,
            mod_data: TableRef::new(),
            made: RefCell::default(),
        });
        self.crafts.borrow_mut().push(craft.clone());
        self.show(Some(0))?;
        self.write()?;
        self.lua_call(t, &craft, LuaCall::OnStart)?;
        if !player.is_nil() {
            let name = recipe.downcast::<CraftRecipe>().and_then(|r| r.borrow().name().map(str::to_string));
            super::logic::add_to_craft_history(player, name.as_deref().unwrap_or_default())?;
        }
        Ok(())
    }

    /// `CraftLogicSystem.stop`: what it was for, or what went in given back.
    fn end(self: &Rc<Self>, t: &mut Thread, craft: &Rc<Craft>, cancelled: bool) -> LuaResult<()> {
        self.crafts.borrow_mut().retain(|c| !Rc::ptr_eq(c, craft));
        if cancelled {
            for item in craft.inputs() {
                self.give_back(t, item)?;
            }
            self.lua_call(t, craft, LuaCall::OnFailed)?;
            self.show(None)?;
        } else {
            let mut made = Vec::new();
            let (asked, sources) = what_it_asks(craft)?;
            for (i, name) in craft.outputs.iter().enumerate() {
                match crate::bind_items::try_create_item(name, 1.0)? {
                    Some(item) => {
                        crate::bind_items::initialise_item(t, &item);
                        if let Some((flags, split)) = asked.get(i) {
                            super::logic::finish_made(t, &Value::Nil, &item, flags, *split, &sources)?;
                        }
                        made.push(item);
                    }
                    None => (t.log)(&format!("machine {}: {name} could not be made", self.entity)),
                }
            }
            *craft.made.borrow_mut() = made.clone();
            for (items, moves) in craft.applied.iter().zip(&craft.moves) {
                if *moves {
                    made.extend(items.iter().cloned());
                }
            }
            for item in &made {
                let slot = self.placed(&[full_type(item)]).and_then(|at| at.first().copied());
                match slot {
                    Some(i) => self.output_slots()[i].items.borrow_mut().push(item.clone()),
                    None => self.drop_beside(t, item)?,
                }
            }
            self.lua_call(t, craft, LuaCall::OnCreate)?;
            self.show(Some(100))?;
        }
        self.check.set(self.start_mode == StartMode::Automatic);
        self.write()
    }

    /// `returnConsumedItemsToResourcesOrSquare`.
    fn give_back(&self, t: &mut Thread, item: &ItemRef) -> LuaResult<()> {
        let slot = self.input_slots().iter().chain(self.output_slots()).find(|s| s.accepts(item));
        match slot {
            Some(slot) => slot.items.borrow_mut().push(item.clone()),
            None => self.drop_beside(t, item)?,
        }
        Ok(())
    }

    fn drop_beside(&self, t: &mut Thread, item: &ItemRef) -> LuaResult<()> {
        let Some((x, y, z)) = self.place() else { return Ok(()) };
        let square = crate::bind_world::square_value(x, y, z);
        let item = crate::bind_items::try_item_value(item)?;
        let at = [item, Value::Num(0.5), Value::Num(0.5), Value::Num(0.0)];
        call_or(t, &square, "AddWorldInventoryItem", &at, Value::Nil)?;
        Ok(())
    }

    fn lua_call(self: &Rc<Self>, t: &mut Thread, craft: &Rc<Craft>, which: LuaCall) -> LuaResult<()> {
        let name = {
            let script = craft.recipe.downcast::<CraftRecipe>().ok_or_else(npe)?;
            let script = script.borrow();
            if !script.has_lua_call(which) {
                return Ok(());
            }
            script.lua_call_string(which).unwrap_or_default().to_string()
        };
        let f = crate::bind_item_container::function_object(t, &name);
        if !f.is_nil() {
            crate::global_objects::pcall_logged(t, &f, &[Value::Object(craft.clone()), Value::Nil]);
        }
        Ok(())
    }

    /// A slot has got something or lost it: it is written, and an empty machine
    /// shows nothing.
    fn touched(&self, slot: &Slot) -> LuaResult<()> {
        if slot.io == ResourceIO::Output.id() { &self.outputs_changed } else { &self.inputs_changed }.set(true);
        let empty = |s: &&Rc<Slot>| s.io != ResourceIO::Output.id() || s.items.borrow().is_empty();
        if self.crafts.borrow().is_empty() && self.slots().all(|s| empty(&s)) {
            self.show(None)?;
        }
        self.write()
    }

    /// `isCraftingMixedRecipes()`: what it makes and what it has made are not
    /// all the same thing.
    fn is_mixed(&self) -> bool {
        let made: Vec<String> = self.output_slots().iter().flat_map(|s| s.items.borrow().clone()).map(|i| full_type(&i)).collect();
        let crafts = self.crafts.borrow();
        let coming = crafts.iter().flat_map(|c| c.outputs.iter());
        let first = made.first().or_else(|| crafts.first().and_then(|c| c.outputs.first()));
        let mixed = first.is_some_and(|first| made.iter().chain(coming).any(|n| n != first));
        mixed || crafts.windows(2).any(|w| !w[0].recipe.ptr_eq(&w[1].recipe))
    }

    /// `updateSpriteOverlay(percentage)`; `None` takes the picture off.
    fn show(&self, percentage: Option<i32>) -> LuaResult<()> {
        let now = percentage.unwrap_or(-1);
        if self.shown.replace(now) == now {
            return Ok(());
        }
        let Some(owner) = self.owner.upgrade() else { return Ok(()) };
        let sm = crate::bind_registry::shared_script_manager();
        let Some(entity) = sm.get::<GameEntityScript>(ScriptType::Entity, &self.entity) else { return Ok(()) };
        let entity = entity.try_borrow().map_err(|_| borrowed("GameEntityScript"))?;
        let Some(config) = entity.component::<SpriteOverlayConfigScript>(ComponentType::SpriteOverlayConfig) else {
            return Ok(());
        };
        let style = percentage.and_then(|p| self.best_style(p, config.all_style_names()));
        if !saved::wear_style(&owner, style.as_deref())? {
            return Ok(());
        }
        // The picture of each tile of it.
        let sprite = {
            let body = owner.try_borrow().map_err(|_| borrowed("machine overlay"))?;
            let sprites = crate::bind_sprites::manager()?;
            let sprites = sprites.try_borrow().map_err(|_| borrowed("machine sprites"))?;
            let sprite = body.sprite.try_read(&sprites).map_err(host_error)?;
            sprite.as_ref().and_then(|s| s.name.clone())
        };
        let Some((face, here, tiles)) = sprite.map(|s| crate::bind_scripts::sprite_config::face_of_tile(&s)).transpose()?.flatten()
        else {
            return Ok(());
        };
        let overlay = style.as_deref().and_then(|s| config.style(s)).and_then(|s| s.face(face));
        let Some((x, y, z)) = self.place() else { return Ok(()) };
        for (at, name) in tiles {
            let picture = overlay
                .and_then(|f| f.layer(at[2] as usize))
                .and_then(|l| l.row(at[1] as usize))
                .and_then(|r| r.tile(at[0] as usize))
                .and_then(|t| t.tile_name());
            let (dx, dy, dz) = (at[0] - here[0], at[1] - here[1], at[2] - here[2]);
            let part = if (dx, dy, dz) == (0, 0, 0) {
                Some(owner.clone())
            } else {
                object_with_sprite((x + dx, y + dy, z + dz), &name)?
            };
            if let Some(part) = part {
                crate::bind_tile_overlays::set_overlay_sprite(&part, picture)?;
            }
        }
        Ok(())
    }

    /// `getBestStyle(percentage, styles)`: the picture of what is being made that
    /// is nearest below how far it has got.
    fn best_style(&self, percentage: i32, styles: &[String]) -> Option<String> {
        const MIXED: &str = "DEFAULT";
        let name = if self.is_mixed() && styles.iter().any(|s| s.starts_with(MIXED)) {
            MIXED.to_string()
        } else {
            let crafts = self.crafts.borrow();
            let craft = crafts.first()?;
            let recipe = craft.recipe.downcast::<CraftRecipe>()?;
            let recipe = recipe.borrow();
            let mapper = recipe.overlay_mapper();
            let line = mapper.input_script().and_then(|l| recipe.io_lines().get(l)?.as_input());
            let input = line.and_then(|line| recipe.inputs().position(|i| std::ptr::eq(i, line)));
            let mapped = input.and_then(|i| craft.applied.get(i)).into_iter().flatten().find_map(|item| {
                let name = full_type(item);
                let of_it = |s: &ScriptRef| s.full_type().is_ok_and(|n| n == name);
                let style = mapper.style_map().iter().find(|(s, _)| of_it(s)).map(|(_, style)| style)?;
                styles.iter().any(|s| s.split('_').next() == Some(style)).then(|| style.clone())
            });
            mapped.or_else(|| mapper.first_available_default_style(styles).map(str::to_string))?
        };
        let progress = |s: &str| s.split('_').nth(1).and_then(|n| n.parse::<i32>().ok()).unwrap_or(0);
        styles
            .iter()
            .filter(|s| s.starts_with(&name) && progress(s) <= percentage)
            .max_by_key(|s| progress(s))
            .cloned()
    }

    fn write(&self) -> LuaResult<()> {
        self.unwritten.set(0);
        saved::write(self)
    }
}

/// A step of time: how long it has been drying and how wet it is, after it.
fn dried(elapsed: f64, wetness: f64, factor: f64, rain: f64) -> (f64, f64) {
    let wetness = if rain > 0.0 {
        (wetness + 0.001 * rain * STEP_SECONDS).min(1.0)
    } else {
        (wetness - DRIES * factor * STEP_SECONDS).max(0.0)
    };
    (if wetness > 0.0 { elapsed } else { elapsed + STEP_SECONDS * factor }, wetness)
}

/// How much of being wet goes in a second, at 20 degrees.
const DRIES: f64 = 2.0e-4;

fn factor_at(temperature: f32) -> f64 {
    let t = f64::from(temperature.clamp(0.0, 40.0) / 20.0);
    if t < 1.0 { t * t } else { t }
}

/// The object of a square whose sprite is `name`.
fn object_with_sprite((x, y, z): (i32, i32, i32), name: &str) -> LuaResult<Option<IsoObjectRef>> {
    let sprites = crate::bind_sprites::manager()?;
    let sprites = sprites.try_borrow().map_err(|_| borrowed("machine sprites"))?;
    let found = crate::bind_world::with_cell_square(x, y, z, |s| {
        s.objects.iter().map(|o| o.ref_handle()).find(|o| {
            let Ok(body) = o.try_borrow() else { return false };
            let sprite = body.sprite.try_read(&sprites).ok().flatten();
            sprite.is_some_and(|s| s.name.as_deref() == Some(name))
        })
    });
    Ok(found.flatten())
}

#[cfg(test)]
mod tests;
