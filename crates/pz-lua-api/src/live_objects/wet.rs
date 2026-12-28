//! Wet towels and cloths: they dry by themselves in the pockets and bags of
//! the players, and in a dryer.

use super::*;
use crate::bind_items::{item_arg_value, item_value};
use crate::expose::{expose_class, num_arg};
use pz_inventory::item::ItemKind;

const ITEM: &str = "zombie.inventory.InventoryItem";
/// How much `getMultiplier()` adds up between two looks: about a second.
const LOOK: f32 = 48.0;

thread_local! {
    static SINCE: Cell<f32> = const { Cell::new(0.0) };
}

fn is_wet(item: &pz_inventory::InventoryItem) -> bool {
    item.wet_cooldown >= 0.0 && trap::script(item, |s| s.is_wet).unwrap_or(false)
}

pub(super) fn update(t: &mut Thread) -> LuaResult<()> {
    let since = SINCE.with(|s| {
        s.set(s.get() + multiplier());
        s.get()
    });
    if since < LOOK {
        return Ok(());
    }
    SINCE.with(|s| s.set(0.0));
    for player in (0..4).filter_map(crate::bind_players::player) {
        let me = crate::bind_character_sim::character_value(&player);
        let bag = call_or(t, &me, "getInventory", &[], Value::Nil)?;
        if let Some(bag) = container_of_value(&bag) {
            dry(t, &bag, since)?;
        }
    }
    Ok(())
}

fn dry(t: &mut Thread, c: &ContainerRef, by: f32) -> LuaResult<()> {
    let mut dried = Vec::new();
    let mut bags = Vec::new();
    for item in &c.borrow().items {
        let Ok(mut body) = item.try_borrow_mut() else { continue };
        if matches!(body.kind, ItemKind::Container(_)) {
            bags.push(item.clone());
        } else if is_wet(&body) {
            body.wet_cooldown -= by;
            if body.wet_cooldown <= 0.0 {
                dried.push(item.clone());
            }
        }
    }
    for item in &dried {
        let to = trap::script(&item.borrow(), |s| s.item_when_dry.clone()).flatten();
        if let Some(to) = to {
            crate::bind_item_container::remove(t, c, item)?;
            crate::bind_item_container::add_item_type(t, c, &to)?;
        }
    }
    if !dried.is_empty() {
        crate::bind_character_sim::fire_event(t, "OnContainerUpdate", &[]);
    }
    for bag in bags {
        let inside = call_or(t, &item_value(&bag), "getInventory", &[], Value::Nil)?;
        if let Some(inside) = container_of_value(&inside) {
            dry(t, &inside, by)?;
        }
    }
    Ok(())
}

pub(super) fn register(t: &mut Thread) {
    let b = expose_class(t, ITEM, None);
    b.method("isWet", |c| {
        let v = item_arg_value(&c.arg(0)).is_some_and(|i| is_wet(&i.borrow()));
        Ok(c.push(v))
    });
    b.method("setWet", |c| {
        let wet = crate::expose::bool_arg(c, 1);
        if let Some(i) = item_arg_value(&c.arg(0)) {
            let mut i = i.borrow_mut();
            i.wet_cooldown = if wet { i.wet_cooldown.max(0.0) } else { -1.0 };
        }
        Ok(0)
    });
    b.method("setWetCooldown", |c| {
        let v = num_arg(c, 1) as f32;
        if let Some(i) = item_arg_value(&c.arg(0)) {
            i.borrow_mut().wet_cooldown = v.max(0.0);
        }
        Ok(0)
    });
    b.method("getItemWhenDry", |c| {
        let to = item_arg_value(&c.arg(0)).and_then(|i| trap::script(&i.borrow(), |s| s.item_when_dry.clone()).flatten());
        Ok(c.push(to.map_or(Value::Nil, |s| Value::str(s.as_str()))))
    });
}
