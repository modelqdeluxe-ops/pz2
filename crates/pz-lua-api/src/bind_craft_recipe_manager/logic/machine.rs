//! `CraftLogicUILogic`: the window of the furniture that makes things by
//! itself (the drying racks). It is the logic of the crafting window with the
//! recipes of the machine, and what is asked of it is asked of the machine.

use super::super::machine::{self, Machine};
use super::recipe::{key, with_data};
use super::*;
use crate::bind_items::{item_arg, try_item_value};
use crate::item_tooltip::chr::call_or;
use pz_ui::tooltip::Layout;

pub(super) const UI_LOGIC_CLASS: &str = "zombie.entity.components.crafting.CraftLogicUILogic";

const MACHINE_EVENTS: [&str; 6] = [
    "onRecipeChanged",
    "onRebuildInputItemNodes",
    "onInputsChanged",
    "onUpdateRecipeList",
    "onShowManualSelectChanged",
    "onResourceSlotContentsChanged",
];

/// What only the window of a machine has.
pub(super) struct View {
    machine: Rc<Machine>,
    entity: Value,
    component: Value,
    /// What has been chosen from what is at hand, to go in when it starts.
    chosen: Vec<ItemRef>,
    /// The table of the slot being filled by hand.
    slot: Value,
    can_start: Option<bool>,
    count: Option<i32>,
}

/// Runs `f` on the machine side of the logic.
fn view<R>(o: &Rc<dyn LuaObject>, f: impl FnOnce(&mut View) -> R) -> LuaResult<R> {
    state(o).borrow_mut().view.as_mut().map(f).ok_or_else(class_cast)
}

fn machine_of(o: &Rc<dyn LuaObject>) -> LuaResult<Rc<Machine>> {
    view(o, |v| v.machine.clone())
}

fn build(c: &mut NativeCall<'_>, sm: &Rc<ScriptManager>, chars: &Rc<RefCell<Characters>>) -> LuaResult<usize> {
    let (player, entity, component) = (c.arg(0), c.arg(1), c.arg(2));
    let machine = machine::machine_arg(&component)?;
    let mut st = State::new(Kind::Machine, player, entity.clone(), Value::Nil)?;
    st.panel = Rc::from(machine.entity());
    st.events = MACHINE_EVENTS.iter().map(|&name| (name, Vec::new())).collect();
    st.complete_recipe_list = machine.recipes().to_vec();
    st.view = Some(View {
        machine: machine.clone(),
        entity,
        component,
        chosen: Vec::new(),
        slot: Value::Nil,
        can_start: None,
        count: None,
    });
    let mode = st.recipe_sort_mode()?;
    st.set_sort_mode_internal(&mode);
    let o: Rc<dyn LuaObject> =
        Rc::new(HandcraftLogicObject { kind: Kind::Machine, state: RefCell::new(st), sm: sm.clone(), chars: chars.clone() });
    filter_recipe_list(c.thread, &o, None, None, true)?;
    let recipe = machine.current_recipe().or_else(|| state(&o).borrow().filtered.all_recipes().into_iter().next());
    machine.choose(recipe.clone());
    set_data(&o, recipe)?;
    Ok(c.push(Value::Object(o)))
}

/// The data of the recipe chosen, with nothing in it yet.
fn set_data(o: &Rc<dyn LuaObject>, recipe: Option<ScriptRef>) -> LuaResult<()> {
    let data = match &recipe {
        Some(r) => DataState::new(&r.downcast::<CraftRecipe>().ok_or_else(class_cast)?.borrow()),
        None => DataState::empty(Vec::new()),
    };
    let mut st = state(o).borrow_mut();
    (st.data, st.recipe) = (data, recipe);
    Ok(())
}

fn can_start(t: &mut Thread, o: &Rc<dyn LuaObject>) -> LuaResult<bool> {
    let (machine, chosen, known) = view(o, |v| (v.machine.clone(), v.chosen.clone(), v.can_start))?;
    if let Some(known) = known {
        return Ok(known);
    }
    let player = state(o).borrow().player.clone();
    let v = machine.can_start(t, &player, &chosen)?;
    view(o, |view| view.can_start = Some(v))?;
    Ok(v)
}

/// `getPossibleCraftCount(force)`: how many times over what is in the slots and
/// what has been chosen would do, as far as there is room for what comes out.
fn craft_count(t: &mut Thread, o: &Rc<dyn LuaObject>, force: bool) -> LuaResult<i32> {
    let (machine, chosen, known) = view(o, |v| (v.machine.clone(), v.chosen.clone(), v.count))?;
    if let (Some(known), false) = (known, force) {
        return Ok(known);
    }
    let count = if state(o).borrow().recipe.is_some() {
        let mut items = machine.input_items();
        items.extend(chosen);
        let keys: Vec<usize> = items.iter().map(key).collect();
        let before = state(o).borrow().data.clone();
        let count = with_data(t, o, &items, |d, _, on_test| {
            d.automation = true;
            d.possible_craft_count(&keys, false, &mut Vec::new(), on_test)
        });
        state(o).borrow_mut().data = before;
        count?
    } else {
        0
    };
    let count = count.min(machine.free_outputs());
    view(o, |v| v.count = Some(count))?;
    Ok(count)
}

/// The items chosen have changed.
fn chosen_changed(t: &mut Thread, o: &Rc<dyn LuaObject>) -> LuaResult<()> {
    view(o, |v| v.can_start = None)?;
    craft_count(t, o, true)?;
    trigger_event(t, o, "onInputsChanged", &[]);
    Ok(())
}

/// What is in the slot being filled by hand.
fn slot_items(o: &Rc<dyn LuaObject>) -> LuaResult<Vec<ItemRef>> {
    let slot = view(o, |v| v.slot.clone())?;
    let Value::Table(slot) = slot else { return Ok(Vec::new()) };
    Ok(machine::slot_arg(&slot.get_str("resource")).map(|s| s.stored()).unwrap_or_default())
}

pub(super) fn register(thread: &mut Thread, sm: &Rc<ScriptManager>, chars: &Rc<RefCell<Characters>>) {
    let b = &expose_class(thread, UI_LOGIC_CLASS, Some(BASE_CRAFTING_LOGIC_CLASS));
    {
        let (sm, chars) = (sm.clone(), chars.clone());
        b.ctor(move |c| build(c, &sm, &chars));
    }
    methods(b);

    b.method("getCraftLogic", |c| {
        let v = view(&logic(c)?, |v| v.component.clone())?;
        Ok(c.push(v))
    });
    b.method("getEntity", |c| {
        let v = view(&logic(c)?, |v| v.entity.clone())?;
        Ok(c.push(v))
    });
    b.method("getEntityIcon", |c| {
        let o = logic(c)?;
        let name = machine_of(&o)?.entity().to_string();
        let script = object(&o).sm.get_script(pz_scripts::ScriptType::Entity, &name);
        let recipe = script.as_ref().and_then(crate::bind_scripts::entity_recipe);
        let v = match recipe.as_ref().and_then(|r| r.downcast::<CraftRecipe>()) {
            Some(r) => crate::bind_scripts::crafting::icon_texture_value(&r.borrow())?,
            None => Value::Nil,
        };
        Ok(c.push(v))
    });
    b.method("setRecipe", |c| {
        let o = logic(c)?;
        let recipe = recipe_arg(&c.arg(1))?;
        let same = match (&state(&o).borrow().recipe, &recipe) {
            (None, None) => true,
            (Some(a), Some(b)) => a.ptr_eq(b),
            _ => false,
        };
        if same {
            return Ok(0);
        }
        machine_of(&o)?.choose(recipe.clone());
        set_data(&o, recipe.clone())?;
        view(&o, |v| {
            v.chosen.clear();
            (v.can_start, v.count) = (None, None);
        })?;
        trigger_event(c.thread, &o, "onRecipeChanged", &[script_value(recipe.as_ref())]);
        trigger_event(c.thread, &o, "onRebuildInputItemNodes", &[]);
        Ok(0)
    });
    for name in ["cachedCanStart", "cachedCanPerformCurrentRecipe", "canPerformCurrentRecipe"] {
        b.method(name, |c| {
            let o = logic(c)?;
            let v = can_start(c.thread, &o)?;
            Ok(c.push(v))
        });
    }
    b.method("getPossibleCraftCount", |c| {
        let o = logic(c)?;
        let force = c.arg(1).truthy();
        let v = craft_count(c.thread, &o, force)?;
        Ok(c.push(v))
    });
    b.method("getItemsInProgress", |c| {
        let v = machine_of(&logic(c)?)?.items_in_progress();
        Ok(c.push(Value::Table(v)))
    });
    b.method("getStatusIconsForItemInProgress", |c| {
        let v = machine_of(&logic(c)?)?.status_icons(&c.arg(2));
        Ok(c.push(v))
    });
    b.method("getOutputItems", |c| {
        let o = logic(c)?;
        let v = if can_start(c.thread, &o)? { machine_of(&o)?.would_come_out() } else { TableRef::new() };
        Ok(c.push(Value::Table(v)))
    });
    // Whether the list of what is at hand is open: it is not asked first
    // whether the inputs are chosen by hand, as they always are.
    b.method("shouldShowManualSelectInputs", |c| {
        let v = state(&logic(c)?).borrow().show_manual_select_inputs;
        Ok(c.push(v))
    });
    b.method("setShowManualSelectInputs", |c| {
        let o = logic(c)?;
        let v = c.arg(1).truthy();
        if std::mem::replace(&mut state(&o).borrow_mut().show_manual_select_inputs, v) != v {
            trigger_event(c.thread, &o, "onShowManualSelectChanged", &[Value::Bool(v)]);
        }
        Ok(0)
    });
    b.method("getManualSelectItemSlot", |c| {
        let v = view(&logic(c)?, |v| v.slot.clone())?;
        Ok(c.push(v))
    });
    b.method("setManualSelectInputScriptFilter", |c| {
        let o = logic(c)?;
        state(&o).borrow_mut().manual_select_input_script_filter = c.arg(1);
        let slot = c.arg(2);
        view(&o, |v| v.slot = slot)?;
        trigger_event(c.thread, &o, "onRebuildInputItemNodes", &[]);
        Ok(0)
    });
    b.method("getResourceItemNodes", |c| {
        let o = logic(c)?;
        let items = slot_items(&o)?;
        let v = manual::nodes_of(c.thread, &o, &items)?;
        Ok(c.push(v))
    });
    b.method("onResourceSlotContentsChanged", |c| {
        let o = logic(c)?;
        view(&o, |v| v.can_start = None)?;
        craft_count(c.thread, &o, true)?;
        trigger_event(c.thread, &o, "onResourceSlotContentsChanged", &[]);
        Ok(0)
    });
    b.method("setCraftQuantity", |_| Ok(0));
    b.method("setContainers", |c| {
        let o = logic(c)?;
        let list = c.arg(1);
        let items = container_items(&list)?;
        let containers = match &list {
            Value::Object(l) => l.as_any().downcast_ref::<JavaList>().map(JavaList::snapshot).unwrap_or_default(),
            _ => Vec::new(),
        };
        view(&o, |v| {
            v.chosen.retain(|i| items.iter().any(|x| Rc::ptr_eq(x, i)));
            (v.can_start, v.count) = (None, None);
        })?;
        {
            let mut st = state(&o).borrow_mut();
            let still: Vec<usize> = items.iter().map(key).collect();
            for input in &mut st.data.inputs {
                input.items.retain(|k| still.contains(k));
            }
            (st.containers, st.all_items) = (containers, items);
        }
        trigger_event(c.thread, &o, "onRebuildInputItemNodes", &[]);
        Ok(0)
    });
    b.method("offerInputItem", |c| {
        let o = logic(c)?;
        let item = item_arg(c, 1)?;
        let (machine, mut items) = view(&o, |v| (v.machine.clone(), v.chosen.clone()))?;
        if items.iter().any(|i| Rc::ptr_eq(i, &item)) {
            return Ok(0);
        }
        items.push(item.clone());
        let player = state(&o).borrow().player.clone();
        if machine.will_inputs_accommodate(&items) && machine.can_start(c.thread, &player, &items)? {
            let filter = state(&o).borrow().manual_select_input_script_filter.clone();
            let input = recipe::input_data(&o, &filter)?;
            let k = key(&item);
            let taken = with_data(c.thread, &o, &[item.clone()], |d, _, t| match input {
                Some(i) => d.offer_input_item(i, k, t),
                None => d.offer_and_replace_input_item(k, t),
            })?;
            if taken {
                view(&o, |v| v.chosen.push(item))?;
                chosen_changed(c.thread, &o)?;
            }
        }
        Ok(0)
    });
    b.method("removeInputItem", |c| {
        let o = logic(c)?;
        let item = item_arg(c, 1)?;
        let k = key(&item);
        for input in &mut state(&o).borrow_mut().data.inputs {
            input.items.retain(|&i| i != k);
        }
        view(&o, |v| v.chosen.retain(|i| !Rc::ptr_eq(i, &item)))?;
        chosen_changed(c.thread, &o)?;
        Ok(0)
    });
    b.method("clearManualInputsFor", |c| {
        let o = logic(c)?;
        let gone = match recipe::input_of_data(&c.arg(1)) {
            Some(i) => {
                let mut st = state(&o).borrow_mut();
                st.data.inputs.get_mut(i).map(|input| std::mem::take(&mut input.items)).unwrap_or_default()
            }
            None => Vec::new(),
        };
        view(&o, |v| v.chosen.retain(|i| !gone.contains(&key(i))))?;
        chosen_changed(c.thread, &o)?;
        Ok(0)
    });
    b.method("getInventoryItemsToTransfer", |c| {
        let chosen = view(&logic(c)?, |v| v.chosen.clone())?;
        let table = TableRef::new();
        for (i, item) in chosen.iter().enumerate() {
            table.set_int(i as i64 + 1, try_item_value(item)?);
        }
        Ok(c.push(Value::Table(table)))
    });
    b.method("doProgressSlotTooltip", |c| {
        let machine = machine_of(&logic(c)?)?;
        let Value::Table(slot) = c.arg(1) else { return Err(npe()) };
        let data = slot.get_str("craftRecipeData");
        let title = crate::bind_text::translate("EC_CraftLogic_Progress");
        let rows = |layout: &mut Layout| {
            machine.progress_rows(layout, &data);
            Ok(())
        };
        let tooltip = c.arg(2);
        machine::titled_tooltip(c.thread, &tooltip, &title, Some(rows))?;
        Ok(0)
    });
    b.method("doPreviewSlotTooltip", |c| {
        let Value::Table(slot) = c.arg(1) else { return Err(npe()) };
        let script = slot.get_str("storedScriptItem");
        let title = match script {
            Value::Nil => crate::bind_text::translate("EC_CraftLogicTooltip_NoOutput"),
            script => match call_or(c.thread, &script, "getDisplayName", &[], Value::Nil)? {
                Value::Str(name) => name.to_string(),
                _ => String::new(),
            },
        };
        let tooltip = c.arg(2);
        machine::titled_tooltip(c.thread, &tooltip, &title, None::<fn(&mut Layout) -> LuaResult<()>>)?;
        Ok(0)
    });
}
