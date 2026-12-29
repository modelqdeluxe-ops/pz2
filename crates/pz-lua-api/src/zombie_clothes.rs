//! What a zombie has on, for Lua. A zombie wears no items: it keeps only how
//! each piece looks (`IsoZombie.itemVisuals`). Scripts take that list, empty
//! it, put pieces in it, and colour them.
//!
//! Each look is lent to Lua as the look of an item of its own, and what Lua
//! did with them goes back to the zombie when the list changes or a new model
//! is asked for.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use pz_inventory::visual::ItemVisual;
use pz_kahlua::{LuaError, LuaResult, NativeCall, Thread, Value};

use crate::bind_character_sim::{LuaGameCharacter, LuaGameCharacterRef};
use crate::bind_items::ItemRef;
use crate::bind_item_visual::{visual_value, ItemVisualObject};
use crate::bind_java_util::JavaList;
use crate::item_tooltip::chr::call_or;

/// The looks a zombie lent: each item, and how it looked when both agreed.
struct Lent {
    who: Weak<RefCell<LuaGameCharacter>>,
    looks: Vec<(ItemRef, ItemVisual)>,
}

thread_local! {
    static LENT: RefCell<HashMap<i32, Lent>> = RefCell::default();
}

fn in_use() -> LuaError {
    LuaError::runtime("the clothes of the zombie are in use")
}

/// An item that looks like `look`.
fn item_like(look: &ItemVisual) -> Option<ItemRef> {
    let item = crate::bind_items::try_create_item(&look.full_type, 1.0).ok().flatten()?;
    item.try_borrow_mut().ok()?.visual = Some(look.clone());
    Some(item)
}

fn look_of(item: &ItemRef) -> Option<ItemVisual> {
    item.try_borrow().ok()?.visual.clone()
}

fn items_in(list: &[Value]) -> Vec<ItemRef> {
    let of = |v: &Value| match v {
        Value::Object(o) => o.as_any().downcast_ref::<ItemVisualObject>().map(|v| v.0.clone()),
        _ => None,
    };
    list.iter().filter_map(of).collect()
}

/// Whether they show `itemVisuals`, and not the items they wear.
pub(crate) fn has_looks_only(chr: &LuaGameCharacter) -> bool {
    chr.is_zombie() && !chr.is_using_worn_items()
}

/// The items lent for what the zombie has on now.
fn lent(chr: &LuaGameCharacterRef) -> LuaResult<Vec<ItemRef>> {
    let body = chr.try_borrow().map_err(|_| in_use())?;
    let now = &body.zombie.item_visuals;
    LENT.with_borrow_mut(|all| {
        if let Some(l) = all.get(&body.id) {
            let same = l.who.upgrade().is_some_and(|w| Rc::ptr_eq(&w, chr));
            if same && l.looks.iter().map(|(_, look)| look).eq(now.iter()) {
                return Ok(l.looks.iter().map(|(i, _)| i.clone()).collect());
            }
        }
        all.retain(|_, l| l.who.strong_count() > 0);
        let looks: Vec<_> = now.iter().filter_map(|v| Some((item_like(v)?, v.clone()))).collect();
        let items = looks.iter().map(|(i, _)| i.clone()).collect();
        // One whose item is not known could not go back: nothing is kept then.
        if looks.len() == now.len() {
            all.insert(body.id, Lent { who: Rc::downgrade(chr), looks });
        }
        Ok(items)
    })
}

/// Dresses the zombie in the looks of `items`.
fn dress(chr: &LuaGameCharacterRef, items: Vec<ItemRef>) -> LuaResult<()> {
    let looks: Vec<_> = items.into_iter().filter_map(|i| look_of(&i).map(|v| (i, v))).collect();
    let mut body = chr.try_borrow_mut().map_err(|_| in_use())?;
    body.zombie.item_visuals = looks.iter().map(|(_, v)| v.clone()).collect();
    let id = body.id;
    drop(body);
    LENT.with_borrow_mut(|all| all.insert(id, Lent { who: Rc::downgrade(chr), looks }));
    Ok(())
}

/// A new model was asked for: what Lua did to the looks it was lent is seen
/// from now on.
pub(crate) fn settle(chr: &LuaGameCharacterRef) -> LuaResult<()> {
    let Ok(id) = chr.try_borrow().map(|c| c.id) else { return Ok(()) };
    let items = LENT.with_borrow(|all| {
        let l = all.get(&id)?;
        let same = l.who.upgrade().is_some_and(|w| Rc::ptr_eq(&w, chr));
        let changed = l.looks.iter().any(|(i, v)| look_of(i).as_ref() != Some(v));
        (same && changed).then(|| l.looks.iter().map(|(i, _)| i.clone()).collect::<Vec<_>>())
    });
    // Dressed anew by the engine meanwhile: what was lent is old.
    let old = |l: &Lent| !chr.try_borrow().is_ok_and(|c| l.looks.iter().map(|(_, v)| v).eq(c.zombie.item_visuals.iter()));
    match items {
        Some(_) if LENT.with_borrow(|all| all.get(&id).is_none_or(old)) => Ok(()),
        Some(items) => dress(chr, items),
        None => Ok(()),
    }
}

/// `zombie.getItemVisuals()`.
pub(crate) fn looks_value(chr: &LuaGameCharacterRef) -> Value {
    let (from, to) = (chr.clone(), chr.clone());
    let read = move || lent(&from).unwrap_or_default().iter().map(visual_value).collect();
    let write = move |list: Vec<Value>| dress(&to, items_in(&list));
    Value::Object(Rc::new(JavaList::live(read, Some(Box::new(write)))))
}

/// A list of looks that somebody keeps: what is taken out of the Lua list, or
/// put in it, is there too.
pub(crate) fn list_of_looks(
    read: impl Fn() -> LuaResult<Vec<ItemVisual>> + 'static,
    write: impl Fn(Vec<ItemVisual>) -> LuaResult<()> + 'static,
) -> Value {
    let read = move || read().unwrap_or_default().iter().filter_map(item_like).map(|i| visual_value(&i)).collect();
    let write = move |list: Vec<Value>| write(items_in(&list).iter().filter_map(look_of).collect());
    Value::Object(Rc::new(JavaList::live(read, Some(Box::new(write)))))
}

/// `HumanVisual.addClothingItem(itemVisuals, scriptItem)`: the piece goes in
/// the list, in the place of the one worn there; `nil` when it is not worn.
pub(crate) fn add_clothing(c: &mut NativeCall<'_>) -> LuaResult<Value> {
    let (list, script) = (c.arg(1), c.arg(2));
    let Value::Object(o) = &list else { return Ok(Value::Nil) };
    let Some(list) = o.as_any().downcast_ref::<JavaList>() else { return Ok(Value::Nil) };
    let name = call_or(c.thread, &script, "getFullName", &[], Value::Nil)?;
    let Some(name) = name.as_str().map(|s| s.to_string()) else { return Ok(Value::Nil) };
    let scripts = crate::bind_registry::shared_script_manager();
    let Some(script) = crate::item_picker::find_item(&scripts, &name) else { return Ok(Value::Nil) };
    let items = items_in(&list.snapshot());
    let mut looks: Vec<_> = items.iter().map(look_of).collect::<Option<_>>().ok_or_else(in_use)?;
    let before = looks.clone();
    let added = crate::bind_appearance::with_dress_context(c.thread, |ctx| {
        pz_characters::population::dress::add_clothing_item_for_script(ctx, &mut looks, &script.borrow())
    });
    let Some(at) = added.transpose().map_err(LuaError::runtime)?.flatten() else { return Ok(Value::Nil) };
    let Some(new) = item_like(&looks[at]) else { return Ok(Value::Nil) };
    // Those that stay keep their items.
    let mut old = before.iter().zip(&items);
    let mut all = Vec::new();
    for (i, look) in looks.iter().enumerate() {
        if i == at {
            all.push(visual_value(&new));
        } else if let Some((_, item)) = old.find(|(was, _)| *was == look) {
            all.push(visual_value(item));
        }
    }
    list.replace_all(all)?;
    Ok(visual_value(&new))
}

/// `WornItems.setFromItemVisuals(itemVisuals)`: an item for each look, worn
/// where it goes. `who` has them with them, when the clothes are somebody's.
pub(crate) fn wear_looks(t: &mut Thread, worn: &Value, list: &Value, who: Option<Value>) -> LuaResult<()> {
    let looks = match list {
        Value::Object(o) => o.as_any().downcast_ref::<JavaList>().map(|l| items_in(&l.snapshot())).unwrap_or_default(),
        _ => Vec::new(),
    };
    call_or(t, worn, "clear", &[], Value::Nil)?;
    let bag = match who {
        Some(who) => call_or(t, &who, "getInventory", &[], Value::Nil)?,
        None => Value::Nil,
    };
    for look in looks.iter().filter_map(look_of) {
        let Some(item) = item_like(&look) else { continue };
        let item = crate::bind_items::item_value(&item);
        call_or(t, &item, "synchWithVisual", &[], Value::Nil)?;
        let mut place = call_or(t, &item, "getBodyLocation", &[], Value::Nil)?;
        if place.is_nil() {
            place = call_or(t, &item, "canBeEquipped", &[], Value::Nil)?;
        }
        if place.is_nil() {
            continue;
        }
        if !bag.is_nil() {
            call_or(t, &bag, "AddItem", &[item.clone()], Value::Nil)?;
        }
        call_or(t, worn, "setItem", &[place, item], Value::Nil)?;
    }
    Ok(())
}
