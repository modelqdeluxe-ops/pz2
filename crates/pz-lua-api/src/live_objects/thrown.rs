//! What is in the air: a bottle, a pipe bomb, a noise maker, from the hand
//! that throws it to where it breaks (`IsoGameCharacter.Throw`,
//! `IsoMolotovCocktail`).

use super::*;
use crate::bind_character_sim::{chr_from_value, LuaGameCharacter, LuaGameCharacterRef};
use crate::bind_items::item_arg_value;
use pz_inventory::shared::ItemRef;

/// How fast it may fall.
const FALL: f32 = -0.02;

struct Flying {
    item: ItemRef,
    by: Weak<RefCell<LuaGameCharacter>>,
    x: f32,
    y: f32,
    z: f32,
    vx: f32,
    vy: f32,
    vz: f32,
    /// Thirtieths of a second until it goes off by itself; none: at the
    /// first blow.
    fuse: Option<f32>,
}

thread_local! {
    static AIR: RefCell<Vec<Flying>> = const { RefCell::new(Vec::new()) };
}

/// What is flying and where, to draw it.
pub fn in_the_air() -> Vec<(ItemRef, [f32; 3])> {
    AIR.with(|a| a.borrow().iter().map(|f| (f.item.clone(), [f.x, f.y, f.z])).collect())
}

pub(super) fn reset() {
    AIR.with(|a| a.borrow_mut().clear());
}

/// The blow of a weapon that is thrown or used up: the item leaves the hand
/// towards `target` (a square of the thrower's level).
pub fn swing(t: &mut Thread, chr: &Value, weapon: &Value, target: Option<(f32, f32)>) -> LuaResult<()> {
    let Some(item) = item_arg_value(weapon) else { return Ok(()) };
    let told = trap::script(&item.borrow(), |s| (s.physics_object.is_some(), s.use_self, s.other_hand_use));
    let Some((flies, use_self, use_other)) = told else { return Ok(()) };
    if flies {
        if let Some(by) = chr_from_value(chr) {
            launch(&item, &by, target);
        }
    }
    if use_self {
        call_or(t, weapon, "Use", &[], Value::Nil)?;
    }
    if use_other {
        let other = call_or(t, chr, "getSecondaryHandItem", &[], Value::Nil)?;
        call_or(t, &other, "Use", &[], Value::Nil)?;
    }
    Ok(())
}

pub(super) fn launch(item: &ItemRef, by: &LuaGameCharacterRef, target: Option<(f32, f32)>) {
    let copy = item.borrow().clone();
    let (range, fuse) = {
        let range = match &copy.kind {
            pz_inventory::item::ItemKind::Weapon(w) => w.max_range,
            _ => 8.0,
        };
        (range, trap::script(&copy, |s| s.trigger_explosion_timer).unwrap_or(0))
    };
    let (x, y, z, fx, fy) = {
        let b = by.borrow();
        (b.vars.x, b.vars.y, b.vars.z, b.vars.forward_x, b.vars.forward_y)
    };
    let (tx, ty) = target.unwrap_or((x + fx * range, y + fy * range));
    let (dx, dy) = (
        (tx.floor() - x).clamp(-range, range),
        (ty.floor() - y).clamp(-range, range),
    );
    // Each one goes a little to its side, always the same.
    let spread = |salt: u32| {
        let h = (copy.id as u32 ^ salt).wrapping_mul(0x9E37_79B1);
        (h >> 16) as f32 / 65_535.0 * 0.4 - 0.2
    };
    let flying = Flying {
        x,
        y,
        z: z + 0.6,
        vx: dx * 0.4 + spread(0),
        vy: dy * 0.4 + spread(0x5bd1),
        vz: 0.0,
        fuse: (fuse > 0).then_some(fuse as f32),
        item: Rc::new(RefCell::new(copy)),
        by: Rc::downgrade(by),
    };
    AIR.with(|a| a.borrow_mut().push(flying));
}

/// Whether something flying can go from a square to the one next to it.
fn passes(t: &mut Thread, from: (i32, i32, i32), to: (i32, i32, i32)) -> LuaResult<bool> {
    let (a, b) = (crate::bind_world::square_value(from.0, from.1, from.2), crate::bind_world::square_value(to.0, to.1, to.2));
    if a.is_nil() || b.is_nil() {
        return Ok(true);
    }
    if call_or(t, &a, "isBlockedTo", &[b.clone()], Value::Bool(false))?.truthy() {
        return Ok(false);
    }
    Ok(!truthy(t, &b, "isSolid")?)
}

fn has_floor(t: &mut Thread, (x, y, z): (i32, i32, i32)) -> LuaResult<bool> {
    let square = crate::bind_world::square_value(x, y, z);
    truthy(t, &square, "TreatAsSolidFloor")
}

/// One frame of `f`. True when it has hit something it breaks against.
fn fly(t: &mut Thread, f: &mut Flying) -> LuaResult<bool> {
    let m = multiplier() / 1.6;
    if m <= 0.0 {
        return Ok(false);
    }
    let keeps = 0.9f32.powf(m);
    let (was_x, was_y) = (f.vx, f.vy);
    f.vx *= keeps;
    f.vy *= keeps;
    let (mx, my) = ((was_x - f.vx) * 2.7, (was_y - f.vy) * 2.7);
    let mut blow = false;
    let steps = mx.hypot(my).ceil().clamp(1.0, 8.0) as i32;
    let (mut mx, mut my) = (mx / steps as f32, my / steps as f32);
    for _ in 0..steps {
        let z = f.z.floor() as i32;
        let here = (f.x.floor() as i32, f.y.floor() as i32, z);
        let ahead = ((f.x + mx).floor() as i32, here.1, z);
        if ahead != here && !passes(t, here, ahead)? {
            (mx, f.vx, blow) = (0.0, -f.vx * 0.5, true);
        }
        f.x += mx;
        let here = (f.x.floor() as i32, f.y.floor() as i32, z);
        let ahead = (here.0, (f.y + my).floor() as i32, z);
        if ahead != here && !passes(t, here, ahead)? {
            (my, f.vy, blow) = (0.0, -f.vy * 0.5, true);
        }
        f.y += my;
        if blow && f.fuse.is_none() {
            return Ok(true);
        }
    }
    f.vz = (f.vz - 0.005 * m).max(FALL);
    let before = f.z;
    f.z += f.vz * 0.4 * m;
    let level = before.floor() as i32;
    let ground = (f.z.floor() as i32) < level && has_floor(t, (f.x.floor() as i32, f.y.floor() as i32, level))?;
    if ground || f.z < -32.0 {
        f.z = level as f32;
        f.vz = -f.vz * 0.5;
        blow = true;
    }
    match &mut f.fuse {
        None => Ok(blow),
        Some(left) => {
            *left -= m;
            Ok(*left <= 0.0)
        }
    }
}

pub(super) fn update(t: &mut Thread) -> LuaResult<()> {
    let mut air = AIR.with(|a| std::mem::take(&mut *a.borrow_mut()));
    if air.is_empty() {
        return Ok(());
    }
    let mut i = 0;
    let mut result = Ok(());
    while i < air.len() {
        match fly(t, &mut air[i]) {
            Ok(false) => i += 1,
            Ok(true) => {
                let f = air.remove(i);
                let at = (f.x.floor() as i32, f.y.floor() as i32, f.z.floor() as i32);
                // Out of the loaded map it is lost.
                if !crate::bind_world::square_value(at.0, at.1, at.2).is_nil() {
                    let r = trap::land(t, &f.item, f.by.upgrade().as_ref(), at);
                    result = result.and(r);
                }
            }
            Err(e) => {
                air.remove(i);
                result = Err(e);
            }
        }
    }
    // What was thrown meanwhile goes after the rest.
    AIR.with(|a| {
        let mut a = a.borrow_mut();
        air.append(&mut a);
        *a = air;
    });
    result
}
