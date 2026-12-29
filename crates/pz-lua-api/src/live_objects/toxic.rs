//! Buildings full of the fumes of a generator that runs inside
//! (`IsoBuilding.isToxic`). It is not saved: a running generator fills its
//! building again within the hour.

use super::*;
use crate::expose::{bool_arg, expose_class};
use std::collections::HashSet;

thread_local! {
    static TOXIC: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
}

fn building((x, y, z): (i32, i32, i32)) -> Option<u64> {
    crate::bind_world::look_at_world(|w| {
        let (cell, meta) = (w.cell.as_ref()?, w.meta_grid.as_ref()?);
        let square = cell.get_grid_square(x, y, z)?;
        let square = square.try_borrow().ok()?;
        Some(u64::from(square.room_def(meta)?.building?.0))
    })
}

/// Whether a mod keeps the fumes out of it.
fn kept_clear(building: u64) -> bool {
    pz_core::supply::in_use()
        && crate::bind_world::look_at_world(|w| {
            let def = w.meta_grid.as_ref()?.building_defs.get(building as usize)?;
            Some(pz_core::supply::is_fume_free(def.x, def.y))
        })
        .unwrap_or(false)
}

fn put(building: u64, on: bool) {
    let on = on && !kept_clear(building);
    TOXIC.with(|t| {
        let mut t = t.borrow_mut();
        if on { t.insert(building); } else { t.remove(&building); }
    });
}

pub(super) fn set(at: (i32, i32, i32), on: bool) {
    if let Some(b) = building(at) {
        put(b, on);
    }
}

/// Whether there are fumes in a building (`BuildingIdx`).
pub fn is_toxic(building: u64) -> bool {
    TOXIC.with(|t| t.borrow().contains(&building))
}

pub(super) fn reset() {
    TOXIC.with(|t| t.borrow_mut().clear());
}

pub(super) fn register(t: &mut Thread) {
    let b = expose_class(t, "zombie.iso.areas.IsoBuilding", None);
    b.method("isToxic", |c| {
        let v = crate::bind_world::building_index(&c.arg(0)).is_some_and(is_toxic);
        Ok(c.push(v))
    });
    b.method("setToxic", |c| {
        let on = bool_arg(c, 1);
        if let Some(b) = crate::bind_world::building_index(&c.arg(0)) {
            put(b, on);
        }
        Ok(0)
    });
}
