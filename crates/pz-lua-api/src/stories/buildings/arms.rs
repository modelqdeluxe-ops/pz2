//! Where the special police keep their guns.

use pz_inventory::shared::ItemRef;
use pz_kahlua::{LuaResult, Value};

use super::super::stage::*;
use crate::bind_items::item_value;

/// Each with its weight.
const RIFLES: [(&str, i32); 3] = [("Base.AssaultRifle", 40), ("Base.JS3T_Shotgun", 80), ("Base.MSR7T_Rifle", 60)];
const AMMUNITION: [(&str, i32); 5] = [
    ("Base.Bag_AmmoBox", 20),
    ("Base.Bag_AmmoBox_45", 20),
    ("Base.Bag_AmmoBox_308", 60),
    ("Base.Bag_AmmoBox_9mm", 60),
    ("Base.Bag_AmmoBox_ShotgunShells", 80),
];

fn weighted(list: &[(&'static str, i32)]) -> &'static str {
    let mut n = roll(list.iter().map(|w| w.1).sum());
    for &(kind, weight) in list {
        n -= weight;
        if n < 0 {
            return kind;
        }
    }
    list[0].0
}

pub(super) fn station(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    super::each(s, h, &["policeswat"], |s, at, here| {
        let named = |o: &Thing, what: &str| o.prop("CustomName").is_some_and(|n| n.contains(what));
        let covered = here.iter().any(|o| ["Phone", "Lamp", "Radio"].iter().any(|w| named(o, w)));
        for o in here {
            let group = o.prop("GroupName");
            let of = |what: &str| group.as_ref().is_some_and(|g| g.contains(what));
            if named(o, "Gun") {
                gun_rack(s, at, o.facing == Some(E))?;
            } else if covered {
                continue;
            } else if of("Oak") && one_in(5) {
                armour(s, at, o.facing == Some(S), true)?;
            } else if of("Smooth") && one_in(5) {
                armour(s, at, o.facing == Some(E), false)?;
            } else if of("Smooth") && one_in(4) {
                kit(s, at, o.facing == Some(E))?;
            } else if o.holds("locker") && (group.is_none() || of("Green")) {
                ammunition(s, at, o.facing)?;
            }
        }
        Ok(())
    })
}

/// Lays it down turned some degrees around each axis.
fn lay(s: &mut Stage<'_>, item: &ItemRef, at: At, place: (f32, f32, f32), turned: [f32; 3], full: bool) -> LuaResult<()> {
    {
        let mut i = item.borrow_mut();
        [i.world_x_rotation, i.world_y_rotation, i.world_z_rotation] = turned;
    }
    s.lay(item, at, place, full)
}

fn rifle(s: &mut Stage<'_>) -> LuaResult<Option<ItemRef>> {
    let kind = weighted(&RIFLES);
    let Some(gun) = s.make(kind)? else { return Ok(None) };
    let value = item_value(&gun);
    if kind == "Base.MSR7T_Rifle" {
        if let Some(scope) = s.make(if percent(60) { "Base.x4Scope" } else { "Base.x8Scope" })? {
            s.call(&value, "attachWeaponPart", &[item_value(&scope)])?;
        }
    }
    if s.call(&value, "usesExternalMagazine", &[])?.truthy() {
        s.call(&value, "setContainsClip", &[Value::Bool(true)])?;
    }
    Ok(Some(gun))
}

fn gun_rack(s: &mut Stage<'_>, at: At, east: bool) -> LuaResult<()> {
    let (x, y, turned) = if east { (0.12, 0.56, [90.0, 90.0, 180.0]) } else { (0.56, 0.12, [270.0, 0.0, 0.0]) };
    for hook in 0..4 {
        if percent(20) {
            if let Some(gun) = rifle(s)? {
                lay(s, &gun, at, (x, y, 0.48 + 0.08 * hook as f32), turned, false)?;
            }
        }
    }
    Ok(())
}

/// Two vests and two helmets on a table; `lengthwise` when it runs from
/// north to south.
fn armour(s: &mut Stage<'_>, at: At, lengthwise: bool, oak: bool) -> LuaResult<()> {
    let (vest, helmet, top) = match (oak, lengthwise) {
        (true, true) => ((0.64, 0.28), (0.32, 0.28), 0.33),
        (true, false) => ((0.42, 0.68), (0.48, 0.4), 0.33),
        (false, true) => ((0.62, 0.32), (0.32, 0.38), 0.25),
        (false, false) => ((0.32, 0.64), (0.38, 0.32), 0.25),
    };
    let turned = if lengthwise { [270.0, 0.0] } else { [0.0, 90.0] };
    for (kind, (x, y), turned) in [("Base.Vest_BulletSWAT", vest, turned[0]), ("Base.Hat_SWAT", helmet, turned[1])] {
        for i in 0..2 {
            let along = 0.36 * i as f32;
            let (x, y) = if lengthwise { (x, y + along) } else { (x + along, y) };
            if let Some(item) = s.make(kind)? {
                lay(s, &item, at, (x, y, top), [0.0, 0.0, turned], false)?;
            }
        }
    }
    Ok(())
}

/// A gun and the bag to go with it.
fn kit(s: &mut Stage<'_>, at: At, east: bool) -> LuaResult<()> {
    if let Some(gun) = rifle(s)? {
        let (x, y, turned) = if east { (0.64, 0.52, 270.0) } else { (0.54, 0.72, 0.0) };
        lay(s, &gun, at, (x, y, 0.25), [0.0, 0.0, turned], false)?;
    }
    if let Some(bag) = s.make("Base.Bag_SWAT")? {
        let (x, y, turned) = if east { (0.32, 0.56, 0.0) } else { (0.52, 0.4, 90.0) };
        lay(s, &bag, at, (x, y, 0.25), [0.0, 0.0, turned], true)?;
    }
    Ok(())
}

/// Boxes of rounds in a row on top of the lockers.
fn ammunition(s: &mut Stage<'_>, at: At, facing: Option<pz_world::IsoDirections>) -> LuaResult<()> {
    let (x, y, turned) = match facing {
        Some(E) => (0.34, 0.2, 90.0),
        Some(W) => (0.82, 0.2, 270.0),
        Some(N) => (0.2, 0.82, 0.0),
        _ => (0.2, 0.34, 180.0),
    };
    let sideways = matches!(facing, Some(E | W));
    for i in 0..between(1, 7) {
        let along = 0.14 * i as f32;
        let (x, y) = if sideways { (x, y + along) } else { (x + along, y) };
        if let Some(case) = s.make(weighted(&AMMUNITION))? {
            lay(s, &case, at, (x, y, 0.52), [0.0, 0.0, turned], true)?;
        }
    }
    Ok(())
}
