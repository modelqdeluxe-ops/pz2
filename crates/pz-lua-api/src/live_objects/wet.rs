//! Wet towels and cloths, which dry by themselves wherever they are
//! (`bind_process_items`) and sooner in a dryer.

use super::*;
use crate::bind_items::item_arg_value;
use crate::expose::{expose_class, num_arg};
use pz_inventory::item::ItemKind;

const ITEM: &str = "zombie.inventory.InventoryItem";
pub(crate) fn is_wet(item: &pz_inventory::InventoryItem) -> bool {
    item.wet_cooldown >= 0.0 && trap::script(item, |s| s.is_wet).unwrap_or(false)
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
