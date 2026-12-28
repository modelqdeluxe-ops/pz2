//! A vehicle under the blows and the bullets of people: which part takes
//! them and what is left of it (`BaseVehicle.processHit`).

use pz_characters::character::state::cx::{VehicleInReach, VehicleStrike, VehicleStruck};
use pz_vehicles::{manager, PartRef, VehicleRef};
use pz_world::java::GameRand;

/// A little inside of the body already counts as that side.
const EDGE: f32 = 0.98;
/// `ParameterVehicleHitLocation` calls the last tenth front or rear.
const END: f32 = 0.9;

/// What is likelier to be hit on each side, and how much.
const RIGHT: [(&str, f32); 10] = [
    ("WindowRearRight", 19.0),
    ("WindowFrontRight", 19.0),
    ("TireRearRight", 19.0),
    ("TireFrontRight", 19.0),
    ("HeadlightRight", 19.0),
    ("DoorFrontRight", 19.0),
    ("DoorRearRight", 19.0),
    ("HeadlightRearRight", 19.0),
    ("GasTank", 9.0),
    ("lightbar", 20.0),
];
const LEFT: [(&str, f32); 10] = [
    ("WindowRearLeft", 19.0),
    ("WindowFrontLeft", 19.0),
    ("TireRearLeft", 19.0),
    ("TireFrontLeft", 19.0),
    ("HeadlightLeft", 19.0),
    ("DoorFrontLeft", 19.0),
    ("DoorRearLeft", 19.0),
    ("HeadlightRearLeft", 19.0),
    ("GasTank", 9.0),
    ("lightbar", 20.0),
];
const REAR: [(&str, f32); 10] = [
    ("HeadlightRearRight", 19.0),
    ("HeadlightRearLeft", 19.0),
    ("TireRearRight", 19.0),
    ("TireRearLeft", 19.0),
    ("WindshieldRear", 19.0),
    ("TruckBed", 5.0),
    ("TrunkDoor", 10.0),
    ("DoorRear", 9.0),
    ("Muffler", 0.5),
    ("lightbar", 20.0),
];
const FRONT: [(&str, f32); 13] = [
    ("HeadlightRight", 20.0),
    ("HeadlightLeft", 20.0),
    ("TireFrontRight", 19.0),
    ("TireFrontLeft", 19.0),
    ("Engine", 5.0),
    ("EngineDoor", 10.0),
    ("Battery", 5.0),
    ("Windshield", 20.0),
    ("Heater", 2.0),
    ("Hood", 10.0),
    ("Radio", 0.5),
    ("GloveBox", 0.5),
    ("lightbar", 20.0),
];

/// The vehicles whose middle is within `radius` of a place.
pub(crate) fn near(at: [f32; 3], radius: f32) -> Vec<VehicleInReach> {
    let close = |v: &&VehicleRef| {
        let (dx, dy) = (v.x() - at[0], v.y() - at[1]);
        dx * dx + dy * dy <= radius * radius && (v.z() - at[2]).abs() < 3.0
    };
    manager::with_cell_vehicles(|all| all.iter().filter(close).map(|v| VehicleInReach { id: v.id(), at: [v.x(), v.y(), v.z()] }).collect())
}

/// `getIntersectPoint(start, end)`: where a straight way enters the body.
pub(crate) fn enters(vehicle: i16, start: [f32; 3], end: [f32; 3]) -> Option<[f32; 3]> {
    let v = manager::vehicle_by_id(vehicle)?;
    let half = {
        let script = v.script()?;
        let s = script.borrow();
        let (e, c) = (s.extents(), s.center_of_mass_offset());
        [e.x * 0.5 + c.x, e.y * 0.5 + c.y, e.z * 0.5 + c.z]
    };
    let local = |p: [f32; 3]| {
        let l = v.local_pos(p[0], p[1], p[2]);
        [l.x, l.y, l.z]
    };
    let hit = into_box(local(start), local(end), half)?;
    let w = v.world_pos(hit[0], hit[1], hit[2]);
    Some([w.x, w.y, w.z])
}

/// The first point of a way that is in the box from `-half` to `half`.
fn into_box(start: [f32; 3], end: [f32; 3], half: [f32; 3]) -> Option<[f32; 3]> {
    let (mut from, mut to) = (0.0f32, 1.0f32);
    for i in 0..3 {
        let way = end[i] - start[i];
        if way.abs() < 1.0e-6 {
            if start[i].abs() > half[i] {
                return None;
            }
            continue;
        }
        let (a, b) = ((-half[i] - start[i]) / way, (half[i] - start[i]) / way);
        from = from.max(a.min(b));
        to = to.min(a.max(b));
        if from > to {
            return None;
        }
    }
    Some(std::array::from_fn(|i| start[i] + (end[i] - start[i]) * from))
}

/// `processHit(chr, weapon, damage)`: a blow lands on the nearest door or
/// piece of bodywork, a bullet on any part of the side it comes from.
pub(crate) fn strike(vehicle: i16, strike: &VehicleStrike, rand: &mut dyn GameRand) -> Option<VehicleStruck> {
    let v = manager::vehicle_by_id(vehicle)?;
    let [x, y, _] = strike.from;
    let part = match strike.shot {
        None => v.nearest_bodywork_part(x, y)?,
        Some((start, end)) => {
            enters(vehicle, start, end)?;
            part_by_direction(&v, x, y, rand)?
        }
    };
    let glass = damage_part(&part, strike);
    Some(VehicleStruck { glass, side: hit_location(&v, x, y) })
}

/// `applyDamageToPart(chr, weapon, part, damage)`: whether it was glass.
fn damage_part(part: &PartRef, strike: &VehicleStrike) -> bool {
    let durability = part.st().durability;
    let loss = if durability == 0.0 {
        strike.door_damage as f32
    } else if strike.damage <= 0.0 || strike.door_damage == 0 {
        0.0
    } else {
        strike.damage * 50.0 * (strike.door_damage as f32 / 10.0) / durability
    } as i32;
    if part.st().light.is_some() {
        part.set_condition(part.condition() - loss);
        return true;
    }
    let own = part.st().window.is_some().then(|| part.clone());
    match part.child_window().or(own).filter(|w| w.window_is_hittable()) {
        Some(window) => {
            window.window_damage(loss);
            true
        }
        None => {
            part.set_condition(part.condition() - loss);
            false
        }
    }
}

/// The body of a vehicle along its two axes: its middle and half its size.
fn body(v: &VehicleRef) -> Option<[(f32, f32); 2]> {
    let script = v.script()?;
    let s = script.borrow();
    let (e, c) = (s.extents(), s.center_of_mass_offset());
    Some([(c.x, e.x * 0.5), (c.z, e.z * 0.5)])
}

/// `ParameterVehicleHitLocation.calculateLocation`: front 0, rear 1, side 2.
fn hit_location(v: &VehicleRef, x: f32, y: f32) -> i32 {
    let Some([_, (middle, half)]) = body(v) else { return 0 };
    let along = v.local_pos(x, y, v.z()).z;
    if along >= (middle - half) * END && along <= (middle + half) * END {
        2
    } else if along > 0.0 {
        0
    } else {
        1
    }
}

/// `getPartByDirection(x, y, z)`.
fn part_by_direction(v: &VehicleRef, x: f32, y: f32, rand: &mut dyn GameRand) -> Option<PartRef> {
    let [(across, width), (along, length)] = body(v)?;
    let at = v.local_pos(x, y, v.z());
    if at.x < (across - width) * EDGE {
        pick(v, |id| id.contains("Right") || v.fuel_sides().1, &RIGHT, rand)
    } else if at.x > (across + width) * EDGE {
        pick(v, |id| id.contains("Left") || v.fuel_sides().0, &LEFT, rand)
    } else if at.z < (along - length) * EDGE {
        pick(v, |id| id.contains("Rear"), &REAR, rand)
    } else if at.z > (along + length) * EDGE {
        pick(v, |id| id.contains("Front"), &FRONT, rand)
    } else {
        let whole: Vec<PartRef> = v.parts().into_iter().filter(|p| p.condition() != 0).collect();
        let n = rand.next(whole.len() as i32) as usize;
        whole.get(n).cloned()
    }
}

/// `getWeightedRandomSidePart` and the like: any part of that side, those
/// of the list more often.
fn pick(v: &VehicleRef, on_side: impl Fn(&str) -> bool, likelier: &[(&str, f32)], rand: &mut dyn GameRand) -> Option<PartRef> {
    let any = v.parts().into_iter().filter(|p| p.st().script_part.as_ref().and_then(|s| s.id.clone()).is_some_and(|id| on_side(&id)));
    let mut parts: Vec<(PartRef, f32)> = any.map(|p| (p, 1.0)).collect();
    parts.extend(likelier.iter().filter_map(|&(id, weight)| Some((v.part_by_id(id)?, weight))));
    parts.retain(|(p, _)| p.condition() != 0);
    let mut left = rand.next_float() * parts.iter().map(|(_, w)| w).sum::<f32>();
    parts
        .into_iter()
        .find(|(_, weight)| {
            left -= weight;
            left <= 0.0
        })
        .map(|(p, _)| p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bullet_enters_by_the_near_face() {
        let half = [1.0, 0.5, 2.0];
        assert_eq!(into_box([-3.0, 0.0, 0.0], [3.0, 0.0, 0.0], half), Some([-1.0, 0.0, 0.0]));
        assert_eq!(into_box([0.0, 0.0, 9.0], [0.0, 0.0, 1.0], half), Some([0.0, 0.0, 2.0]));
        // Beside it, and short of it.
        assert_eq!(into_box([-3.0, 0.0, 2.5], [3.0, 0.0, 2.5], half), None);
        assert_eq!(into_box([-3.0, 0.0, 0.0], [-1.5, 0.0, 0.0], half), None);
    }
}
