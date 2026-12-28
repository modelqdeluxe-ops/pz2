//! What a bullet does where it ends: bottles and cans it knocks out, lamps
//! it puts out, and how the thing it hits sounds
//! (`CombatManager.hitIsoGridSquare`, `SoundManager.playImpactSound`).

use super::*;
use pz_world::objects::ObjectKind;
use std::time::{Duration, Instant};

/// `BulletHitSurface` of the impact sound, by material.
const SURFACES: [&str; 27] = [
    "Default", "Flesh", "Flesh_Hollow", "Concrete", "Plaster", "Stone", "Wood", "Wood_Solid", "Brick", "Metal",
    "Metal_Large", "Metal_Light", "Metal_Solid", "Glass", "Glass_Light", "Glass_Solid", "Cinderblock", "Plastic",
    "Ceramic", "Rubber", "Fabric", "Carpet", "Dirt", "Grass", "Gravel", "Sand", "Snow",
];

/// The pellets of a shot sound once on each square.
const TOGETHER: Duration = Duration::from_millis(100);

type Pos = (i32, i32, i32);

thread_local! {
    static HEARD: RefCell<Vec<(Pos, String, Instant)>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn reset() {
    HEARD.with(|h| h.borrow_mut().clear());
}

fn surface(material: &str) -> f32 {
    SURFACES.iter().position(|s| *s == material).unwrap_or(0) as f32
}

/// The impact on `material` heard at `at`. `once`: not again right after.
fn sounds(at: Pos, material: &str, once: bool) {
    if material.trim().is_empty() {
        return;
    }
    if once {
        let now = Instant::now();
        let heard = HEARD.with(|h| {
            let mut h = h.borrow_mut();
            h.retain(|(_, _, when)| now.duration_since(*when) < TOGETHER);
            let there = h.iter().any(|(p, m, _)| *p == at && m == material);
            if !there {
                h.push((at, material.to_string(), now));
            }
            there
        });
        if heard {
            return;
        }
    }
    let system = crate::bind_audio::sound_system();
    let Ok(mut system) = system.try_borrow_mut() else { return };
    system.with_world_emitters(|pool, ctx| {
        let emitter = pool.get_free();
        let mut e = emitter.borrow_mut();
        e.set_pos(at.0 as f32 + 0.5, at.1 as f32 + 0.5, at.2 as f32);
        let h = e.play_sound_impl("BulletImpact", pz_sound::emitter::ParentObject::None, ctx);
        e.set_parameter_value_by_name(h, "BulletHitSurface", surface(material), ctx);
    });
}

/// A bullet that ends at the point `to`, on the square `at`. `shell`: one of
/// the many of a shotgun's.
pub fn lands(t: &mut Thread, at: Pos, to: [f32; 3], shell: bool) -> LuaResult<()> {
    let square = crate::bind_world::square_value(at.0, at.1, at.2);
    if square.is_nil() {
        return Ok(());
    }
    let (lamps, nearest) = crate::bind_world::look_at_world(|w| {
        let sq = w.cell.as_ref()?.get_grid_square(at.0, at.1, at.2)?;
        let sq = sq.try_borrow().ok()?;
        let mut lamps = Vec::new();
        let mut nearest: Option<(f32, IsoObjectRef, String)> = None;
        for slot in &sq.objects {
            let handle = slot.ref_handle();
            let Ok(o) = handle.try_borrow() else { continue };
            match &o.kind {
                ObjectKind::LightSwitch(l) if !l.light_room && l.bulb_item.is_some() => lamps.push(handle.clone()),
                ObjectKind::WorldInventory(wio) => {
                    let wio = wio.borrow();
                    let Some(made_of) = wio.item.item_slot().and_then(|i| crate::item_tooltip::components::made_of(i)) else { continue };
                    let there = [at.0 as f32 + wio.xoff, at.1 as f32 + wio.yoff, at.2 as f32 + wio.zoff];
                    let d: f32 = there.iter().zip(to).map(|(a, b)| (a - b) * (a - b)).sum();
                    if nearest.as_ref().is_none_or(|(best, ..)| d < *best) {
                        nearest = Some((d, handle.clone(), made_of));
                    }
                }
                _ => {}
            }
        }
        Some((lamps, nearest))
    })
    .unwrap_or_default();
    for lamp in lamps {
        sounds(at, "Glass_Solid", false);
        sound_there(at, "SmashWindow");
        let lamp = crate::bind_world_object::object_value(&lamp)?;
        call_or(t, &lamp, "setBulbItemRaw", &[Value::Nil], Value::Nil)?;
        call_or(t, &lamp, "syncCustomizedSettings", &[Value::Nil], Value::Nil)?;
    }
    match nearest {
        Some((_, thing, made_of)) => {
            sounds(at, &made_of, false);
            let thing = crate::bind_world_object::object_value(&thing)?;
            call_or(t, &square, "transmitRemoveItemFromSquare", &[thing], Value::Nil)?;
        }
        None => {
            let kind = call_or(t, &square, "getProperties", &[], Value::Nil)?;
            let kind = call_or(t, &kind, "get", &[Value::from("MaterialType")], Value::Nil)?;
            sounds(at, &kind.as_str().map(|s| s.to_string()).unwrap_or_default(), shell);
        }
    }
    Ok(())
}
