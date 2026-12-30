//! Live views of the current cell's actual shared-item process queues.
//! Retained collection values keep their original backing after cell replacement.

use crate::bind_items::{item_arg_value, item_value};
use crate::bind_java_util::{JavaList, JavaMap};
use pz_inventory::shared::ItemRef;
use pz_kahlua::value::LuaObject;
use pz_kahlua::{LuaError, LuaResult, Value};
use pz_world::process_items::{same_item, ProcessItemEntries};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

thread_local! {
    static VIEWS: RefCell<HashMap<(usize, bool), Weak<dyn LuaObject>>> = RefCell::default();
}

pub(crate) fn decode(v: &Value) -> LuaResult<Option<ItemRef>> {
    if v.is_nil() {
        Ok(None)
    } else {
        item_arg_value(v)
            .map(Some)
            .ok_or_else(|| LuaError::Runtime {
                message: format!(
                    "class {} cannot be cast to class zombie.inventory.InventoryItem",
                    pz_kahlua::stdlib::java_class_name(v)
                ),
                class: "java.lang.ClassCastException",
            })
    }
}

/// The item and ArrayList overloads; both original methods accept null.
pub(crate) fn argument_values(v: &Value) -> Vec<Value> {
    if let Value::Object(o) = v {
        if let Some(list) = o.as_any().downcast_ref::<JavaList>() {
            return list.snapshot();
        }
    }
    vec![v.clone()]
}

pub(crate) fn queue_value(entries: &ProcessItemEntries, set: bool) -> Value {
    let key = (Rc::as_ptr(entries) as usize, set);
    VIEWS.with(|views| {
        let mut views = views.borrow_mut();
        if let Some(view) = views.get(&key).and_then(Weak::upgrade) {
            return Value::Object(view);
        }
        let reader = entries.clone();
        let read = move || {
            reader
                .borrow()
                .iter()
                .map(|v| v.as_ref().map_or(Value::Nil, item_value))
                .collect()
        };
        let writer = entries.clone();
        let write = Box::new(move |values: Vec<Value>| {
            let mut next = Vec::new();
            for v in &values {
                let item = decode(v)?;
                if !set || !next.iter().any(|i| same_item(i, &item)) {
                    next.push(item);
                }
            }
            let old = std::mem::replace(&mut *writer.borrow_mut(), next);
            drop(old);
            Ok(())
        });
        let view: Rc<dyn LuaObject> = if set {
            Rc::new(JavaMap::live_set(read, Some(write)).with_transient_snapshots())
        } else {
            Rc::new(JavaList::live(read, Some(write)).with_transient_snapshots())
        };
        views.retain(|_, v| v.strong_count() > 0);
        views.insert(key, Rc::downgrade(&view));
        Value::Object(view)
    })
}

/// `ItemContainer.addItemsToProcessItems`, also used by IngameState.enter.
pub fn add_container_items(container: &pz_inventory::shared::ContainerRef) -> LuaResult<()> {
    let items = container.borrow().items.clone();
    let client = crate::bind_core::shared_core().borrow().is_client;
    crate::bind_world::look_at_world(|world| -> LuaResult<()> {
        let cell = world
            .cell
            .as_ref()
            .ok_or_else(|| LuaError::runtime("java.lang.NullPointerException"))?;
        cell.process_items.add_all(items, client);
        Ok(())
    })
}

/// Both container branches queue the same live items for cell removal.
/// Only non-floor containers remove their item-sound ownership: the
/// floor inventory is a transient UI proxy over actual world items.
pub fn remove_container_items(container: &pz_inventory::shared::ContainerRef) -> LuaResult<()> {
    let (items, floor) = {
        let container = container.borrow();
        (container.items.clone(), container.kind == "floor")
    };
    crate::bind_world::look_at_world(|world| -> LuaResult<()> {
        let cell = world
            .cell
            .as_ref()
            .ok_or_else(|| LuaError::runtime("java.lang.NullPointerException"))?;
        cell.process_items.queue_remove_all(items.iter().cloned());
        Ok(())
    })?;
    if !floor {
        crate::item_sound::remove_items(items);
    }
    Ok(())
}

/// The items `IsoChunk.removeFromWorld` takes off the list with some parts of
/// the map: those in their furniture, in their corpses and on their floor.
/// They are made again when those parts are read again.
pub fn remove_items_of(chunks: &[(i32, i32)]) {
    if chunks.is_empty() {
        return;
    }
    let size = pz_world::chunk::CHUNK_WIDTH;
    let queues = crate::bind_world::look_at_world(|w| w.cell.as_ref().map(|c| c.process_items.clone()));
    let Some(queues) = queues else { return };
    let listed = queues.items.borrow().clone();
    let gone: Vec<_> = listed
        .into_iter()
        .flatten()
        .filter(|item| {
            let square = match pz_inventory::shared::outermost_container_of(item) {
                Some(c) if crate::bind_item_container::parent_is_character(&c) => None,
                Some(c) => crate::bind_world::square_coords(&crate::bind_item_container::source_grid(&c)),
                None => crate::bind_world_object::world_item_square(item),
            };
            square.is_some_and(|(x, y, _)| chunks.contains(&(x.div_euclid(size), y.div_euclid(size))))
        })
        .collect();
    if !gone.is_empty() {
        queues.queue_remove_all(gone.iter().cloned());
        crate::item_sound::remove_items(gone);
    }
}

thread_local! {
    /// What has gone into a bag or a cupboard since the last pass.
    static ADDED: RefCell<Vec<ItemRef>> = const { RefCell::new(Vec::new()) };
    /// The minute of the last pass.
    static MINUTE: std::cell::Cell<i32> = const { std::cell::Cell::new(-1) };
    /// The pass, and the time each share of the list has waited for its own.
    static SHARES: std::cell::Cell<(usize, [f32; SHARE])> = const { std::cell::Cell::new((0, [0.0; SHARE])) };
}

/// In how many passes a long list is gone over: what cools, dries or burns
/// down takes the time of all of them at once. Food keeps its own count.
const SHARE: usize = 8;
/// A list shorter than this is gone over whole.
const LONG: usize = 48;

/// `addToProcessItems()` of an item that has just been put somewhere: it is
/// taken up, with what it has inside, at the start of the next pass.
pub(crate) fn put_away(item: &ItemRef) {
    ADDED.with(|a| a.borrow_mut().push(item.clone()));
}

fn take_up(queues: &pz_world::process_items::ProcessItemQueues) {
    let mut new = ADDED.with(|a| std::mem::take(&mut *a.borrow_mut()));
    if new.is_empty() {
        return;
    }
    let mut at = 0;
    while let Some(item) = new.get(at).cloned() {
        at += 1;
        let inside = item.try_borrow().ok().and_then(|i| pz_inventory::shared::inventory_of(&i));
        if let Some(inside) = inside {
            new.extend(inside.borrow().items.iter().cloned());
        }
    }
    let client = crate::bind_core::shared_core().borrow().is_client;
    queues.add_all(new, client);
}

/// `IsoCell.ProcessItems()`: every item on the list does what it does by
/// itself (see [`turn`]); those that are done leave it. The lamps and the
/// like of the players run whether they are on it or not.
pub fn process_items(thread: &mut pz_kahlua::Thread, multiplier: f32) -> Vec<String> {
    /// Frames that the heat of the containers met serves for.
    const HEAT_SERVES: u8 = 8;
    thread_local! {
        static HEATS: std::cell::RefCell<(u8, std::collections::HashMap<usize, (f32, bool)>)> = std::cell::RefCell::default();
    }
    let queues = crate::bind_world::look_at_world(|w| w.cell.as_ref().map(|c| c.process_items.clone()));
    let Some(queues) = queues else {
        ADDED.with(|a| a.borrow_mut().clear());
        return Vec::new();
    };
    take_up(&queues);
    let minute = crate::bind_climate::shared_game_time().borrow().minutes();
    let mut turn = turn::Turn::new(multiplier.max(0.0), MINUTE.with(|m| m.replace(minute)) != minute);
    alarms::at(turn.hour, turn.minute);
    // A container does not warm up from one frame to the next.
    let (served, heat) = HEATS.with(|h| h.take());
    let fresh = served < HEAT_SERVES && !turn.new_minute;
    if fresh {
        turn.heat = heat;
    }
    let mut errors = Vec::new();
    let size = queues.items.borrow().len();
    let (pass, mut waited) = SHARES.get();
    waited.iter_mut().for_each(|w| *w += turn.by);
    let (now, whole) = (turn.by, size < LONG);
    // What is not on somebody of this copy goes on where the world lives.
    let guest = crate::shared_world::is_guest();
    for index in 0..size {
        let entry = queues.items.borrow().get(index).cloned().flatten();
        let Some(item) = entry else { continue };
        let Ok((share, class)) = item.try_borrow().map(|i| (i.id.rem_euclid(SHARE as i32) as usize, i.template.class)) else {
            continue;
        };
        use pz_inventory::ItemClass::{AlarmClock, AlarmClockClothing, Food};
        let food = class == Food;
        if !matches!(class, Food | AlarmClock | AlarmClockClothing) && !whole && share != pass % SHARE {
            continue;
        }
        if guest && !turn::is_on_somebody(&item) {
            continue;
        }
        turn.by = if food { now } else { waited[share] };
        match turn.update(thread, &item) {
            Ok(turn::Then::Stays) => (),
            Ok(turn::Then::Done) => queues.queue_remove(Some(item)),
            Err(e) => {
                let kind = item.try_borrow().map(|i| i.get_full_type()).unwrap_or_default();
                errors.push(format!("{kind}: {e}"));
                // Once is enough to know.
                queues.queue_remove(Some(item));
            }
        }
    }
    turn.by = now;
    for (share, w) in waited.iter_mut().enumerate() {
        if whole || share == pass % SHARE {
            *w = 0.0;
        }
    }
    SHARES.set((pass.wrapping_add(1), waited));
    for n in 0..4 {
        let Some(player) = crate::bind_players::player(n) else { continue };
        let me = crate::bind_character_sim::character_value(&player);
        if let Err(e) = turn::has_on_them(&mut turn, thread, n as i32, &me) {
            errors.push(format!("the things of player {n}: {e}"));
        }
    }
    if let Err(e) = sizzle::update(&mut turn, thread) {
        errors.push(format!("cooking sounds: {e}"));
    }
    if let Err(e) = alarms::sound(thread) {
        errors.push(format!("alarm clocks: {e}"));
    }
    HEATS.with(|h| h.replace((if fresh { served + 1 } else { 1 }, turn.heat)));
    errors
}

pub(crate) mod alarms;
pub(crate) mod cooking;
pub(crate) mod eggs;
pub(crate) mod sizzle;
mod turn;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod turn_tests;
