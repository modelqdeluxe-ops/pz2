//! What is done with a mannequin: dressing it, turning it, picking it up.

use super::*;
use crate::bind_character_sim::control::direction_arg;
use crate::bind_item_container as container;
use crate::bind_items::item_arg_value;
use crate::bind_world_object::{borrowed as busy, receiver_object, ISO_OBJECT};
use crate::item_tooltip::chr::instance_of;
use crate::expose::{expose_class, int_arg, num_arg, str_arg, ClassBuilder};
use moveable::{read_settings, start, write_settings};
use pz_kahlua::{LuaError, LuaResult, NativeCall, Value};

pub(crate) const CLASS: &str = "zombie.iso.objects.IsoMannequin";

fn direction_value(d: IsoDirections) -> Value {
    crate::expose::enum_value(crate::bind_iso_enums::ISO_DIRECTIONS, &format!("{d:?}"))
}

fn failed(e: impl std::fmt::Display) -> LuaError {
    LuaError::runtime(format!("IsoMannequin: {e}"))
}

/// Runs `f` on a mannequin.
pub(super) fn with<R>(object: &IsoObjectRef, f: impl FnOnce(&mut IsoMannequin) -> R) -> LuaResult<R> {
    let mut object = object.try_borrow_mut().map_err(|_| busy("IsoMannequin"))?;
    match &mut object.kind {
        ObjectKind::Mannequin(m) => Ok(f(m)),
        _ => Err(LuaError::runtime("Expected an IsoMannequin")),
    }
}

/// `resetMannequin()`: as if it had just been made.
pub(super) fn strip(m: &mut IsoMannequin) {
    let mut visual = std::mem::replace(&mut m.human_visual, pz_inventory::visual::HumanVisual::new(0));
    visual.clear();
    let (container, worn) = (m.runtime_container.take(), m.runtime_worn_items.take());
    *m = IsoMannequin { human_visual: visual, ..IsoMannequin::new(0) };
    m.runtime_container = container;
    if let Some(worn) = &worn {
        worn.borrow_mut().clear();
    }
    m.runtime_worn_items = worn;
}

/// `setMannequinScriptName(name)`: another mannequin, dressed as that one is.
fn becomes(t: &mut Thread, object: &IsoObjectRef, name: &str) -> LuaResult<()> {
    let known = crate::bind_registry::shared_script_manager().get::<MannequinScript>(ScriptType::Mannequin, name).is_some();
    if name.trim().is_empty() || !known {
        return Ok(());
    }
    with(object, strip)?;
    start(t, object, InitialSettings::Script(name))
}

/// `wearItem(item, chr)`: it wears something it holds. What that takes the
/// place of goes to whoever has put it on.
fn wears(t: &mut Thread, object: &IsoObjectRef, item: &ItemRef, by: &Value) -> LuaResult<()> {
    if !wear_item_for_save(object, item).map_err(failed)? {
        return Ok(());
    }
    let Some(own) = with(object, |m| m.runtime_container.clone())? else { return Ok(()) };
    if by.is_nil() {
        return Ok(());
    }
    let theirs = crate::item_tooltip::chr::call_or(t, by, "getInventory", &[], Value::Nil)?;
    let Some(theirs) = container::container_of_value(&theirs) else { return Ok(()) };
    let held = own.borrow().items.clone();
    for item in held {
        let worn = with(object, |m| m.runtime_worn_items.clone())?;
        if worn.is_some_and(|w| w.borrow().contains(&item)) {
            continue;
        }
        container::remove(t, &own, &item)?;
        container::add_item(t, &theirs, Some(item))?;
    }
    Ok(())
}

/// `checkClothing(removed)`: it does not wear what it no longer holds.
pub(super) fn looks_over(object: &IsoObjectRef) -> LuaResult<()> {
    let (own, worn) = with(object, |m| (m.runtime_container.clone(), m.runtime_worn_items.clone()))?;
    let Some(worn) = worn else { return Ok(()) };
    let gone: Vec<ItemRef> = {
        let own = own.as_ref().map(|c| c.borrow());
        let holds = |item: &ItemRef| own.as_ref().is_some_and(|c| c.items.iter().any(|i| Rc::ptr_eq(i, item)));
        worn.borrow().items().iter().map(|w| w.item.clone()).filter(|i| !holds(i)).collect()
    };
    if gone.is_empty() {
        return Ok(());
    }
    for item in &gone {
        worn.borrow_mut().remove(item);
    }
    sync_visuals(object).map_err(failed)
}

fn item(c: &NativeCall<'_>, i: usize) -> Option<ItemRef> {
    item_arg_value(&c.arg(i))
}

/// The square of arguments 1 to 3.
fn place(c: &NativeCall<'_>) -> (i32, i32, i32) {
    (num_arg(c, 1) as i32, num_arg(c, 2) as i32, num_arg(c, 3) as i32)
}

fn get(b: &ClassBuilder, name: &'static str, f: fn(&IsoMannequin) -> Value) {
    b.method(name, move |c| {
        let v = with(&receiver_object(c)?, |m| f(m))?;
        Ok(c.push(v))
    });
}

fn text(s: &Option<String>) -> Value {
    s.as_deref().map(Value::str).unwrap_or_default()
}

pub(crate) fn register(t: &mut Thread) {
    let b = &expose_class(t, CLASS, Some(ISO_OBJECT));
    get(b, "getMannequinScriptName", |m| text(&m.mannequin_script_name));
    get(b, "getPose", |m| text(&m.pose));
    get(b, "getAnimSetName", |m| text(&m.anim_set));
    get(b, "getAnimStateName", |m| text(&m.anim_state));
    get(b, "isFemale", |m| Value::Bool(m.female));
    get(b, "isZombie", |m| Value::Bool(m.zombie));
    get(b, "isSkeleton", |m| Value::Bool(m.skeleton));
    b.method("getObjectName", |c| Ok(c.push(Value::str("Mannequin"))));
    for name in ["getDir", "getForwardIsoDirection"] {
        get(b, name, |m| direction_value(IsoDirections::ALL[(m.dir & 7) as usize]));
    }
    for name in ["setDir", "setForwardIsoDirection", "rotate"] {
        b.method(name, |c| {
            if !c.arg(1).is_nil() {
                let dir = direction_arg(c, 1)?;
                with(&receiver_object(c)?, |m| m.dir = dir as i8)?;
            }
            Ok(0)
        });
    }
    b.method("getWornItems", |c| {
        let worn = with(&receiver_object(c)?, |m| m.runtime_worn_items.clone())?;
        Ok(c.push(worn.map(crate::bind_characters::held_worn_items).unwrap_or_default()))
    });
    b.method("setMannequinScriptName", |c| {
        let object = receiver_object(c)?;
        let name = str_arg(c, 1).map(|s| s.to_string()).unwrap_or_default();
        becomes(c.thread, &object, &name)?;
        Ok(0)
    });
    b.method("wearItem", |c| {
        let object = receiver_object(c)?;
        if let Some(item) = item(c, 1) {
            let by = c.arg(2);
            wears(c.thread, &object, &item, &by)?;
        }
        Ok(0)
    });
    // Clothes, and the bags that are worn.
    b.method("isItemAllowedInContainer", |c| {
        let item = c.arg(2);
        let asks = |t: &mut Thread, name: &str| crate::item_tooltip::chr::call_or(t, &item, name, &[], Value::Nil);
        let clothing = instance_of(&item, "zombie.inventory.types.Clothing") && !asks(c.thread, "getBodyLocation")?.is_nil();
        let bag = instance_of(&item, "zombie.inventory.types.InventoryContainer") && !asks(c.thread, "canBeEquipped")?.is_nil();
        Ok(c.push(clothing || bag))
    });
    b.method("checkClothing", |c| {
        looks_over(&receiver_object(c)?)?;
        Ok(0)
    });
    b.method("setCustomSettingsToItem", |c| {
        let object = receiver_object(c)?;
        if let Some(item) = item(c, 1) {
            write_settings(&object, &item)?;
        }
        Ok(0)
    });
    b.method("getCustomSettingsFromItem", |c| {
        let object = receiver_object(c)?;
        if let Some(item) = item(c, 1) {
            read_settings(&object, &item)?;
        }
        Ok(0)
    });
    // ---- where one is about to be put ----
    b.static_fn("isMannequinSprite", |c| {
        let name = crate::item_tooltip::chr::call_or(c.thread, &c.arg(0), "getName", &[], Value::Nil)?;
        Ok(c.push(name.as_str().is_some_and(shown::is_mannequin)))
    });
    b.static_fn("renderMoveableItem", |c| {
        let at = place(c);
        let dir = if c.arg(4).is_nil() { None } else { Some(direction_arg(c, 4)?) };
        if let Some(object) = item(c, 0).map(|i| shown::of_item(c.thread, &i)).transpose()?.flatten() {
            shown::show(object, at, dir);
        }
        Ok(0)
    });
    b.static_fn("renderMoveableObject", |c| {
        if !c.arg(4).is_nil() {
            let dir = direction_arg(c, 4)?;
            if let Some(object) = crate::bind_world_object::object_from_value(&c.arg(0)) {
                shown::turn(object.object.clone(), place(c), dir);
            }
        }
        Ok(0)
    });
    b.static_fn("getDirectionFromItem", |c| {
        let _player = int_arg(c, 1);
        let object = item(c, 0).map(|i| shown::of_item(c.thread, &i)).transpose()?.flatten();
        let dir = match object {
            Some(object) => with(&object, |m| IsoDirections::ALL[(m.dir & 7) as usize])?,
            None => IsoDirections::S,
        };
        Ok(c.push(direction_value(dir)))
    });
}
