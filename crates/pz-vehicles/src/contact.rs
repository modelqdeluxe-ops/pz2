//! What a moving vehicle does to people and things in its way, what that
//! does to the vehicle, and what a zombie standing next to it reaches.

use crate::jmath::Vector3f;
use crate::part::PartRef;
use crate::rand;
use crate::vehicle::{BaseVehicle, VehicleImpulse};

/// What a person weighs for the vehicle that runs into them (`getMass()`).
const BODY_MASS: f32 = 100.0;
/// Speeds above this (squares a second) hit like this one.
const MAX_IMPACT: f32 = 15.0;
/// Seconds after which a body that was touched may be hit anew.
const CONTACT_LASTS: f32 = 3.5;
const SOUND_LASTS: f32 = 0.5;

/// A body the vehicle ran into.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharacterHit {
    /// How hard, in squares a second: its speed and what the engine pushes.
    pub speed: f32,
    /// Away from the vehicle, three at full speed.
    pub dir: (f32, f32),
    /// Not one that is being pushed along since before.
    pub first: bool,
    /// A blow to be heard: where it lands, front, rear or side.
    pub sound: Option<i32>,
}

/// Who touches the vehicle (`VehiclePedestrianContactTracking`).
#[derive(Clone, Debug, Default)]
pub struct Contacts {
    now: f32,
    /// The bodies of late, and when each was last touched.
    known: Vec<(i32, f32)>,
    touched: Vec<i32>,
    /// What the new ones of this tick do to the front and to the rear.
    harm: (i32, i32),
    /// When the last blows sounded, and the last bump of each wheel.
    blows: Vec<f32>,
    bumps: [Option<f32>; 4],
}

impl Contacts {
    pub fn knows(&self, id: i32) -> bool {
        self.known.iter().any(|(i, _)| *i == id)
    }

    /// No more than five blows sound at once.
    fn blow_sounds(&mut self) -> bool {
        let now = self.now;
        self.blows.retain(|at| now - at < SOUND_LASTS);
        let sounds = self.blows.len() < 5;
        if sounds {
            self.blows.push(now);
        }
        sounds
    }

    fn bump_sounds(&mut self, wheel: usize) -> bool {
        let sounds = self.bumps[wheel].map_or(true, |at| self.now - at > SOUND_LASTS);
        if sounds {
            self.bumps[wheel] = Some(self.now);
        }
        sounds
    }

    /// The tick is over: what the new contacts do to the front and the rear.
    fn end_tick(&mut self, seconds: f32) -> (i32, i32) {
        self.now += seconds;
        for id in std::mem::take(&mut self.touched) {
            match self.known.iter_mut().find(|(i, _)| *i == id) {
                Some((_, at)) => *at = self.now,
                None => self.known.push((id, self.now)),
            }
        }
        let now = self.now;
        self.known.retain(|(_, at)| now - at <= CONTACT_LASTS);
        std::mem::take(&mut self.harm)
    }
}

/// How a zombie next to a vehicle can get at who sits in `seat`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AttackView {
    /// `isCharacterAdjacentTo(zombie)`.
    pub adjacent: bool,
    /// `getScript().isSmallVehicle()`.
    pub small: bool,
    /// Nothing between the zombie and the passenger: the door or its
    /// window is open, broken or missing.
    pub exposed: bool,
}

impl BaseVehicle {
    /// `shouldCollideWithCharacters()`: it moves (one without its engine on
    /// only once it rolls).
    pub fn should_collide_with_characters(&self) -> bool {
        if let Some(front) = self.vehicle_towed_by() {
            return front.should_collide_with_characters();
        }
        if !self.has_controller() {
            return false;
        }
        self.speed_2d() > if self.is_engine_running() { 0.05 } else { 1.0 }
    }

    /// `shouldCollideWithObjects()`.
    pub fn should_collide_with_objects(&self) -> bool {
        match self.vehicle_towed_by() {
            Some(front) => front.should_collide_with_objects(),
            None => self.has_controller() && self.is_engine_running(),
        }
    }

    /// The impulse of something in the way, pushing the vehicle back along
    /// the line between them (`ApplyImpulse(obj, mul)`).
    pub fn apply_impulse_from(&self, x: f32, y: f32, mul: f32) {
        if self.st().ctrl.is_none() || mul <= 0.0 {
            return;
        }
        let mut impulse = Vector3f::new(self.x() - x, 0.0, self.y() - y);
        let len = impulse.length();
        if len < 1.0e-4 {
            return;
        }
        impulse.mul(mul / len);
        let rel_pos = Vector3f::new(x - self.x(), 0.0, y - self.y());
        self.st_mut().impulses_from_hit_objects.push(VehicleImpulse {
            impulse,
            rel_pos,
            enable: true,
            applied: false,
        });
    }

    /// `applyImpulseFromHitPlant(obj, mul)`: it takes a part of the speed
    /// away.
    pub fn apply_impulse_from_plant(&self, x: f32, y: f32, mul: f32) {
        if self.st().ctrl.is_none() {
            return;
        }
        let mut impulse = self.linear_velocity();
        impulse.mul(-mul * self.fudged_mass());
        let rel_pos = Vector3f::new(x - self.x(), 0.0, y - self.y());
        self.st_mut().impulses_from_hit_objects.push(VehicleImpulse { impulse, rel_pos, enable: true, applied: false });
    }

    /// `isPositionOnLeftOrRight(x, y)`.
    pub fn is_at_a_side(&self, x: f32, y: f32) -> bool {
        let Some((ext, com)) = self.script_extents() else { return false };
        let x = self.local_pos(x, y, 0.0).x;
        x < (com.x - ext.x / 2.0) * 0.98 || x > (com.x + ext.x / 2.0) * 0.98
    }

    /// `getImpactVelocity()`.
    pub fn impact_velocity(&self) -> f32 {
        self.speed_2d().min(MAX_IMPACT)
    }

    /// `applyImpulseFromHitPedestrian(chr)`: a person slows it down by
    /// their weight, one on the ground by little of it.
    fn slow_on(&self, x: f32, y: f32, prone: bool) {
        let mut v = self.linear_velocity();
        v.y = 0.0;
        let speed = v.length();
        let (dx, dy) = (x - self.x(), y - self.y());
        let far = dx * dx + dy * dy;
        if speed < 1.0e-5 || far < 1.0e-5 {
            return;
        }
        let far = far.sqrt();
        let (ix, iy) = (-dx / far, -dy / far);
        let dot = (v.x * ix + v.z * iy) / speed;
        if dot > 0.0 {
            return;
        }
        let strength = -dot * BODY_MASS * if prone { 0.2 } else { 0.8 } * speed;
        self.st_mut().impulses_from_hit_objects.push(VehicleImpulse {
            impulse: Vector3f::new(ix * strength, 0.0, iy * strength),
            rel_pos: Vector3f::new(dx, 0.0, dy),
            enable: true,
            applied: false,
        });
    }

    /// `hitCharacter(chr, ...)`, the vehicle's part of it: who `id` at
    /// `(x, y)` is hit how, and what it does to the vehicle at the end of
    /// the tick. `heavy` is how much worse than a person an animal is.
    pub fn hit_character(&self, id: i32, (x, y): (f32, f32), prone: bool, heavy: f32) -> Option<CharacterHit> {
        let (dx, dy) = (x - self.x(), y - self.y());
        if dx.abs() < 0.01 || dy.abs() < 0.01 {
            return None;
        }
        let speed = self.impact_velocity();
        if speed < 0.05 {
            return None;
        }
        self.slow_on(x, y, prone);
        let far = (dx * dx + dy * dy).sqrt();
        let push = 3.0 * speed / MAX_IMPACT / far;
        let engine = self.st().ctrl.as_ref().map_or(0.0, |c| c.client_force) / self.fudged_mass().max(1.0);
        let first = !self.st().contacts.knows(id);
        if first {
            let front = self.local_pos(x, y, self.z()).z > 0.0;
            let harm = self.harm_of_hitting(heavy);
            let mut st = self.st_mut();
            let side = if front { &mut st.contacts.harm.0 } else { &mut st.contacts.harm.1 };
            *side += harm;
        }
        self.st_mut().contacts.touched.push(id);
        let sound = first && !prone && self.st_mut().contacts.blow_sounds();
        Some(CharacterHit {
            speed: speed + engine,
            dir: (dx * push, dy * push),
            first,
            sound: sound.then(|| self.hit_location(x, y)),
        })
    }

    /// `hitAnimal(animal)`: like a person, but it stops the vehicle as much
    /// as one that weighs like it would.
    pub fn hit_animal(&self, id: i32, at: (f32, f32), weight: f32) -> Option<CharacterHit> {
        let pushes = self.st().impulses_from_hit_objects.len();
        let hit = self.hit_character(id, at, false, (weight / 50.0).min(1.5));
        self.st_mut().impulses_from_hit_objects.truncate(pushes);
        let hit = hit?;
        let mut v = self.linear_velocity();
        v.y = 0.0;
        let speed = v.length();
        let (dx, dy) = (at.0 - self.x(), at.1 - self.y());
        let far = (dx * dx + dy * dy).sqrt();
        let dot = (v.x * dx + v.z * dy) / (speed * far);
        if dot > 0.0 {
            self.apply_impulse_from(at.0, at.1, self.fudged_mass() * 7.0 * speed.min(MAX_IMPACT) / MAX_IMPACT * dot);
        }
        Some(hit)
    }

    /// `ParameterVehicleHitLocation.calculateLocation`: 0 is the front, 1
    /// the rear and 2 a side.
    fn hit_location(&self, x: f32, y: f32) -> i32 {
        let Some(script) = self.script() else { return 0 };
        let along = self.local_pos(x, y, self.z()).z;
        let s = script.borrow();
        let (half, middle) = (s.extents().z / 2.0, s.center_of_mass_offset().z);
        if along >= (middle - half) * 0.9 && along <= (middle + half) * 0.9 {
            2
        } else if along > 0.0 {
            0
        } else {
            1
        }
    }

    /// `calculateDamageWithCharacter(chr)`.
    fn harm_of_hitting(&self, heavy: f32) -> i32 {
        let kmh = self.current_absolute_speed_kmh();
        if kmh < 5.0 {
            return 0;
        }
        let a = ((kmh - 5.0) / 155.0).clamp(0.0, 1.0);
        (60.0 * heavy * a * a).round() as i32
    }

    /// The tick is over: whoever was not being pushed already has left
    /// their mark on it (`applyDamageFromHitCharacters`).
    pub fn end_contacts(&self, seconds: f32) {
        let (front, rear) = self.st_mut().contacts.end_tick(seconds);
        if self.is_elsewhere() {
            return;
        }
        if front > 0 {
            self.harm_front(front);
        }
        if rear > 0 {
            self.harm_rear(rear);
        }
    }

    fn harm_part(&self, id: &str, min: i32, max: i32) {
        if let Some(p) = self.part_by_id(id).filter(|p| p.has_item()) {
            p.damage(rand::next_range(min, max));
        }
    }

    /// `damageHeadlight(id, dmg)`: a broken one falls off.
    fn harm_light(&self, id: &str) {
        if let Some(p) = self.part_by_id(id).filter(|p| p.has_item()) {
            p.damage(rand::next_range(1, 4));
            if p.condition() <= 0 {
                p.set_inventory_item(None, 0);
            }
        }
    }

    fn unharmed(&self, dmg: i32) -> bool {
        self.driver_regardless_of_tow().is_some_and(|d| d.is_god_mod()) || (dmg < 4 && rand::next(7) == 0)
    }

    /// `addDamageFrontHitAChr(dmg)`.
    fn harm_front(&self, dmg: i32) {
        if self.unharmed(dmg) {
            return;
        }
        let (min, max) = (1.max(dmg - 10), dmg + 3);
        self.harm_part("EngineDoor", min, max);
        let open = self.part_by_id("EngineDoor").is_some_and(|p| p.condition() <= 0 || !p.has_item());
        if open && rand::next(4) == 0 {
            if let Some(engine) = self.part_by_id("Engine") {
                engine.damage(rand::next_range(2, 4));
            }
        }
        if dmg > 12 {
            self.harm_part("Windshield", min, max);
        }
        if rand::next(5) < dmg {
            self.harm_part(if rand::next(2) == 0 { "TireFrontLeft" } else { "TireFrontRight" }, 1, 3);
        }
        for light in ["HeadlightLeft", "HeadlightRight"] {
            if rand::next(7) < dmg {
                self.harm_light(light);
            }
        }
        self.bloody("Front");
    }

    /// `addDamageRearHitAChr(dmg)`.
    fn harm_rear(&self, dmg: i32) {
        if self.unharmed(dmg) {
            return;
        }
        let (min, max) = (1.max(dmg - 10), dmg + 3);
        if let Some(bed) = self.part_by_id("TruckBed").filter(|p| p.has_item()) {
            bed.set_condition(bed.condition() - rand::next_range(min, max));
        }
        self.harm_part("DoorRear", min, max);
        self.harm_part("TrunkDoor", min, max);
        if dmg > 12 {
            if let Some(glass) = self.part_by_id("WindshieldRear").filter(|p| p.has_item()) {
                glass.damage(dmg);
            }
        }
        if rand::next(5) < dmg {
            self.harm_part(if rand::next(2) == 0 { "TireRearLeft" } else { "TireRearRight" }, 1, 3);
        }
        for light in ["HeadlightRearLeft", "HeadlightRearRight"] {
            if rand::next(7) < dmg {
                self.harm_light(light);
            }
        }
        if rand::next(6) < dmg {
            self.harm_part("GasTank", 1, 3);
        }
        self.bloody("Rear");
    }

    fn bloody(&self, side: &str) {
        self.set_blood_intensity(side, self.blood_intensity(side) + 0.01);
        self.st_mut().do_damage_overlay = true;
    }

    /// `testCollisionWithProneCharacter`: the wheels that are on a body
    /// lying at `(x, y)` along `(fx, fy)` jump over it. Where the last of
    /// them is, and whether one of them is heard.
    pub fn roll_over(&self, (x, y): (f32, f32), (fx, fy): (f32, f32)) -> Option<((f32, f32), bool)> {
        let kmh = self.current_absolute_speed_kmh();
        if !self.has_controller() || kmh < 3.0 {
            return None;
        }
        let script = self.script()?;
        let wheels: Vec<(Vector3f, f32)> = {
            let s = script.borrow();
            let ext = s.extents();
            let reach = (ext.x / 2.0).max(ext.z / 2.0) + 1.3;
            let (dx, dy) = (x - self.x(), y - self.y());
            if dx * dx + dy * dy > reach * reach {
                return None;
            }
            (0..s.wheel_count()).map(|i| (Vector3f::new(s.wheel(i).offset.x, s.wheel(i).offset.y, s.wheel(i).offset.z), s.wheel(i).radius)).collect()
        };
        let (head, feet) = ((x + fx * 0.65, y + fy * 0.65), (x - fx * 0.65, y - fy * 0.65));
        let mut hit: Option<((f32, f32), bool)> = None;
        for (i, (offset, radius)) in wheels.iter().enumerate().take(4) {
            let hangs = self.st().wheel_info[i].suspension_length;
            if self.world_pos(offset.x, offset.y - hangs, offset.z).z > radius + 0.05 {
                continue;
            }
            let at = self.world_pos(offset.x, offset.y, offset.z);
            if dist_to_segment_sq((at.x, at.y), head, feet) > radius * radius {
                continue;
            }
            let up = 0.065 * self.fudged_mass() * (kmh.max(10.0) / 10.0);
            let rel_pos = Vector3f::new(at.x - self.x(), 0.0, at.y - self.y());
            self.st_mut().impulses_from_squished_bodies[i] =
                Some(VehicleImpulse { impulse: Vector3f::new(0.0, up, 0.0), rel_pos, enable: true, applied: false });
            let heard = kmh > 10.0 && self.st_mut().contacts.bump_sounds(i);
            hit = Some(((at.x, at.y), heard || hit.is_some_and(|(_, heard)| heard)));
        }
        hit
    }

    /// The window of a door part, or the part itself if it is a window.
    fn window_of(&self, part: &PartRef) -> Option<PartRef> {
        if part.st().window.is_some() {
            return Some(part.clone());
        }
        part.child_window()
    }

    /// The door and the window between the outside and `seat`; `Err` when
    /// nothing is.
    fn seat_barrier(&self, seat: i32) -> Result<PartRef, ()> {
        let door = self.passenger_door(seat).ok_or(())?;
        let closed = door.has_item() && door.st().door.is_some_and(|d| !d.open);
        if !closed {
            return Err(());
        }
        match self.window_of(&door) {
            // A door without a window (a van's side) is itself the wall.
            None => Ok(door),
            Some(w) if w.window_is_hittable() => Ok(w),
            Some(_) => Err(()),
        }
    }

    /// Whether the zombie at `(x, y)` is where it reaches who is in `seat`.
    fn at_seat(&self, seat: i32, x: f32, y: f32) -> bool {
        self.passenger_area(seat).is_some_and(|a| self.is_in_area(&a, x, y))
    }

    /// `AttackVehicleState.isPassengerExposed(zombie)` and what goes with
    /// it.
    pub fn attack_view(&self, seat: i32, x: f32, y: f32, z: f32) -> AttackView {
        let adjacent = self.is_character_adjacent_to(x, y, z);
        AttackView {
            adjacent,
            small: self.script().is_some_and(|s| s.borrow().is_small_vehicle),
            exposed: adjacent && self.at_seat(seat, x, y) && self.seat_barrier(seat).is_err(),
        }
    }

    /// A zombie at `(x, y)` strikes at what is between it and who is in
    /// `seat` (`AttackVehicleState`'s `ThumpFrame`): whether it was a
    /// window, and what side of the vehicle.
    pub fn attack_from(&self, seat: i32, x: f32, y: f32, strength: i32) -> (bool, i32) {
        let target = if self.at_seat(seat, x, y) {
            self.seat_barrier(seat).ok()
        } else {
            self.nearest_bodywork_part(x, y).map(|p| self.window_of(&p).filter(|w| w.window_is_hittable()).unwrap_or(p))
        };
        self.set_add_thump_world_sound(true);
        let place = self.hit_location(x, y);
        let Some(target) = target else { return (false, place) };
        if target.st().window.is_some() {
            target.window_damage(strength);
            if let Some(id) = target.id() {
                self.set_blood_intensity(&id, self.blood_intensity(&id) + 0.025);
            }
            return (true, place);
        }
        if target.condition() > 0 {
            target.set_condition(target.condition() - strength);
            let item = target.st().item.clone();
            target.do_inventory_item_stats(item.as_ref(), 0);
        }
        (false, place)
    }

    /// How many windows are broken or nearly, for the glass in the wounds of
    /// who sits inside.
    pub fn broken_windows(&self) -> usize {
        self.parts().iter().filter(|p| p.st().window.is_some() && p.condition() < 15).count()
    }
}

fn dist_to_segment_sq(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx * dx + dy * dy;
    let t = if len <= 1.0e-6 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len).clamp(0.0, 1.0) };
    let (x, y) = (p.0 - (a.0 + dx * t), p.1 - (a.1 + dy * t));
    x * x + y * y
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wheel_is_over_a_body_when_it_touches_the_line_from_head_to_feet() {
        let (head, feet) = ((10.0, 10.0), (11.0, 10.0));
        assert!(dist_to_segment_sq((10.5, 10.2), head, feet) < 0.05);
        assert!((dist_to_segment_sq((12.0, 10.0), head, feet) - 1.0).abs() < 1e-5);
        assert!((dist_to_segment_sq((9.0, 9.0), head, feet) - 2.0).abs() < 1e-5);
    }

    #[test]
    fn a_parked_car_hits_nobody() {
        let v = BaseVehicle::new();
        v.set_position(10.0, 10.0, 0.0);
        assert!(!v.should_collide_with_characters());
        assert_eq!(v.hit_character(1, (11.0, 10.5), false, 1.0), None);
        assert!(v.st().impulses_from_hit_objects.is_empty());
    }

    #[test]
    fn a_body_is_thrown_away_from_the_car_and_hit_once() {
        let v = BaseVehicle::new();
        v.set_position(10.0, 10.0, 0.0);
        v.st_mut().jni_linear_velocity = Vector3f::new(20.0, 0.0, 0.0);
        let hit = v.hit_character(7, (13.0, 14.0), false, 1.0).expect("it moves");
        // No faster than the cap, and away from the middle of the car.
        assert!((hit.speed - 15.0).abs() < 1e-4 && hit.first);
        assert!((hit.dir.0 - 1.8).abs() < 1e-4 && (hit.dir.1 - 2.4).abs() < 1e-4);
        // It weighs on the car against the way it goes.
        let push = v.st().impulses_from_hit_objects[0].impulse;
        assert!((push.length() - 0.6 * 100.0 * 0.8 * 20.0).abs() < 0.1 && push.x < 0.0);
        v.end_contacts(0.1);
        assert!(!v.hit_character(7, (13.0, 14.0), false, 1.0).unwrap().first, "it is pushed along");
        assert!(v.hit_character(8, (13.0, 14.0), false, 1.0).unwrap().first);
        v.end_contacts(0.1);
        v.end_contacts(3.6);
        assert!(v.hit_character(7, (13.0, 14.0), false, 1.0).unwrap().first);
        // Behind the car nobody slows it down.
        let before = v.st().impulses_from_hit_objects.len();
        assert!(v.hit_character(9, (7.0, 6.0), false, 1.0).is_some());
        assert_eq!(v.st().impulses_from_hit_objects.len(), before);
    }

    #[test]
    fn without_a_door_the_passenger_is_exposed() {
        let v = BaseVehicle::new();
        assert_eq!(v.seat_barrier(0).err(), Some(()));
    }
}
