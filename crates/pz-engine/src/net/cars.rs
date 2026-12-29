//! The cars of a shared world. Who drives one works out in their copy how it
//! goes, and who hosts all the others; the rest have it follow what they are
//! told ([`pz_vehicles::elsewhere`]). What the cars are like, their doors,
//! parts and boots, may be changed by anybody, as the squares are: each copy
//! looks for what has changed and tells it.

use pz_inventory::io::{Reader, Writer};
use pz_inventory::shared::ContainerRef;
use pz_lua_api::bind_vehicles::seats::{seated_character, SeatedCharacter};
use pz_lua_api::{bind_players, LuaManager};
use pz_vehicles::elsewhere::{Motion, Pedals};
use pz_vehicles::vehicle::VehicleCharacter;
use pz_vehicles::{cell_link, manager, PartRef, VehicleRef};
use pz_world::chunk::CHUNK_WIDTH;
use pz_world::save::{vehicle as saved, WORLD_VERSION};
use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::RefCell;

use super::marks::{self, Ids};
use super::squares::Merge;
use super::wire::{wire_struct, Bytes, Wire};
use crate::iso_world::IsoWorld;

type Chunk = (i32, i32);

wire_struct! {
    /// A car as it is now in the copy that tells of it.
    #[derive(Clone, Debug, PartialEq)]
    pub struct CarNow {
        /// `getId()`: the same in all copies.
        pub id: i16,
        /// `getSqlId()`, which who tows it goes by.
        pub sql: i32,
        /// All of it, for who did not have it.
        pub whole: bool,
        /// Its switches, marks and colours have changed too.
        pub body: bool,
        /// What is no longer in it, and what is new.
        pub gone: Vec<i64>,
        pub fresh: Vec<i64>,
        /// `BaseVehicle.save`, with the parts that have changed.
        pub data: Bytes,
    }
}

wire_struct! {
    /// A car crashes: who sits there is hurt, or, with no seat, it is heard.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Crash {
        pub car: i16,
        pub seat: i32,
        pub damage: f32,
    }
}

fn whole(v: f32, step: f32) -> i16 {
    (v / step).round().clamp(-32767.0, 32767.0) as i16
}

impl Wire for Motion {
    fn put(&self, out: &mut Vec<u8>) {
        for v in self.at {
            v.put(out);
        }
        self.rotation.iter().for_each(|v| whole(*v, 1.0 / 32767.0).put(out));
        self.velocity.iter().for_each(|v| whole(*v, 0.005).put(out));
        whole(self.kmh, 0.01).put(out);
        (self.engine, self.reason, self.gear).put(out);
        whole(self.rpm, 1.0).put(out);
        whole(self.throttle, 0.001).put(out);
        let p = &self.pedals;
        let bits = [p.gas, p.gas_back, p.brake, p.hand_brake, p.stoplights, p.braking, p.alarm];
        out.push(bits.iter().enumerate().map(|(i, b)| u8::from(*b) << i).sum());
        for w in &self.wheels {
            whole(w[0], 0.0005).put(out);
            // How far it has turned grows with the road.
            whole(w[1] % std::f32::consts::TAU, 0.0005).put(out);
            whole(w[2], 0.001).put(out);
            whole(w[3], 0.0005).put(out);
        }
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        let mut at = [0.0; 3];
        for v in &mut at {
            *v = f32::get(from)?;
        }
        fn next(from: &mut &[u8], step: f32) -> Option<f32> {
            Some(f32::from(i16::get(from)?) * step)
        }
        let mut rotation = [0.0; 4];
        for v in &mut rotation {
            *v = next(from, 1.0 / 32767.0)?;
        }
        let mut velocity = [0.0; 3];
        for v in &mut velocity {
            *v = next(from, 0.005)?;
        }
        let kmh = next(from, 0.01)?;
        let (engine, reason, gear) = Wire::get(from)?;
        let rpm = next(from, 1.0)?;
        let throttle = next(from, 0.001)?;
        let bits = u8::get(from)?;
        let is = |i: u8| bits & (1 << i) != 0;
        let pedals = Pedals {
            gas: is(0),
            gas_back: is(1),
            brake: is(2),
            hand_brake: is(3),
            stoplights: is(4),
            braking: is(5),
            alarm: is(6),
        };
        let mut wheels = [[0.0; 4]; 4];
        for w in &mut wheels {
            *w = [next(from, 0.0005)?, next(from, 0.0005)?, next(from, 0.001)?, next(from, 0.0005)?];
        }
        let fine = at.iter().all(|v| v.is_finite());
        fine.then_some(Motion { at, rotation, velocity, kmh, engine, reason, rpm, throttle, gear, pedals, wheels })
    }
}

/// Whether who follows it has to be told.
fn moved(a: &Motion, b: &Motion) -> bool {
    let far = |a: &[f32], b: &[f32], by: f32| a.iter().zip(b).any(|(a, b)| (a - b).abs() > by);
    far(&a.at, &b.at, 0.003)
        || far(&a.rotation, &b.rotation, 0.001)
        || (a.engine, a.gear, a.pedals) != (b.engine, b.gear, b.pedals)
        || (a.kmh - b.kmh).abs() > 0.1
        || (a.rpm - b.rpm).abs() > 25.0
        || a.wheels.iter().zip(&b.wheels).any(|(a, b)| (a[0] - b[0]).abs() > 0.01)
}

/// A car as all copies had it when they last agreed.
struct Agreed {
    script: String,
    body: u64,
    parts: Vec<(u64, Ids)>,
    motion: Option<Motion>,
    /// It was still going when it was last told.
    going: bool,
}

impl Agreed {
    fn of(v: &VehicleRef) -> Self {
        Agreed { script: v.script_name(), body: marks::car(v), parts: v.parts().iter().map(|p| part(p)).collect(), motion: None, going: false }
    }
}

fn part(p: &PartRef) -> (u64, Ids) {
    let mut ids = Ids::new();
    let mark = marks::car_part(p, &mut ids);
    (mark, ids)
}

/// The cars others have too.
#[derive(Default)]
pub(crate) struct Cars {
    known: FxHashMap<i16, Agreed>,
    turn: usize,
    /// Those that wait for their piece of map, and what has been told of
    /// them meanwhile.
    later: FxHashMap<i16, (CarNow, Motion, Vec<CarNow>)>,
}

/// A car near somebody is looked over every so many frames, and another.
/// How many go in a datagram.
pub(super) const IN_ONE: usize = 14;

const NEAR: f32 = 12.0;
const NEAR_IN: usize = 4;
const REST_IN: usize = 40;

thread_local! {
    static GONE: RefCell<Vec<i16>> = const { RefCell::new(Vec::new()) };
    static CRASHES: RefCell<Vec<Crash>> = const { RefCell::new(Vec::new()) };
}

fn is_shared() -> bool {
    super::is_guest() || super::has_others()
}

/// `permanentlyRemove()`: the car is no more.
pub(crate) fn gone(id: i16) {
    if is_shared() {
        GONE.with(|g| g.borrow_mut().push(id));
    }
}

pub(crate) fn crashes(car: i16, seat: i32, damage: f32) {
    if is_shared() {
        CRASHES.with(|c| c.borrow_mut().push(Crash { car, seat, damage }));
    }
}

pub(super) fn take_crashes() -> Vec<Crash> {
    CRASHES.with(|c| std::mem::take(&mut *c.borrow_mut()))
}

pub(super) fn forget() {
    GONE.with(|g| g.borrow_mut().clear());
    CRASHES.with(|c| c.borrow_mut().clear());
}

fn chunk_at(x: f32, y: f32) -> Chunk {
    ((x.floor() as i32).div_euclid(CHUNK_WIDTH), (y.floor() as i32).div_euclid(CHUNK_WIDTH))
}

/// The first of those that tow it, or itself.
fn front(v: &VehicleRef) -> VehicleRef {
    let mut v = v.clone();
    for _ in 0..8 {
        match v.vehicle_towed_by() {
            Some(by) => v = by,
            None => break,
        }
    }
    v
}

/// Whoever drives it, or tows it, from another computer.
fn driven_elsewhere(v: &VehicleRef) -> Option<bool> {
    let driver = seated_character(&front(v).driver()?)?;
    let elsewhere = driver.try_borrow().ok()?.player.elsewhere;
    Some(elsewhere)
}

/// Each car is worked out in the copy of who drives it; the others, where
/// the world is.
pub(super) fn share_out() {
    let guest = super::is_guest();
    for v in manager::cell_vehicles() {
        v.set_elsewhere(driven_elsewhere(&v).unwrap_or(guest));
    }
}

/// Which cars are in `chunks`, or have the player `place` in them.
pub(super) fn around(chunks: &FxHashSet<Chunk>, place: usize) -> FxHashSet<i16> {
    let own = bind_players::other(place).and_then(|p| p.try_borrow().ok()?.path.vehicle);
    let own = own.and_then(manager::vehicle_by_id);
    let mut with: Vec<i16> = own.iter().flat_map(|v| [v.vehicle_towing(), v.vehicle_towed_by(), Some(v.clone())]).flatten().map(|v| v.id()).collect();
    with.extend(manager::with_cell_vehicles(|all| {
        all.iter().filter(|v| chunks.contains(&chunk_at(v.x(), v.y()))).map(|v| v.id()).collect::<Vec<_>>()
    }));
    with.into_iter().filter(|id| *id >= 0).collect()
}

/// Whether the player `place` moves the car.
pub(super) fn is_driven_by(id: i16, place: usize) -> bool {
    let driver = || {
        let driver = seated_character(&front(&manager::vehicle_by_id(id)?).driver()?)?;
        let other = bind_players::other(place)?;
        Some(std::rc::Rc::ptr_eq(&driver, &other))
    };
    driver().unwrap_or(false)
}

/// Out of the car they are in, if any.
pub(super) fn out(chr: &pz_lua_api::bind_character_sim::LuaGameCharacterRef) {
    let Some(id) = chr.try_borrow().ok().and_then(|c| c.path.vehicle) else { return };
    let who = SeatedCharacter::handle(chr);
    if !manager::vehicle_by_id(id).is_some_and(|v| v.exit(&who)) {
        who.exited_vehicle();
    }
}

/// `chr`, who plays elsewhere, sits where they say. Whether they can.
pub(super) fn sit(chr: &pz_lua_api::bind_character_sim::LuaGameCharacterRef, seat: Option<(i16, i32)>) -> bool {
    let has = chr.borrow().path.vehicle.map(|v| (v, chr.borrow().path.vehicle_seat));
    if has == seat {
        return true;
    }
    let Some((id, seat)) = seat else {
        out(chr);
        return true;
    };
    // One that is not here yet will come.
    let Some(v) = manager::vehicle_by_id(id) else { return true };
    if seat < 0 || seat >= v.max_passengers() {
        return true;
    }
    let who = SeatedCharacter::handle(chr);
    if has.is_some_and(|(car, _)| car == id) {
        return v.character(seat).is_none() && v.switch_seat(&who, seat);
    }
    out(chr);
    v.character(seat).is_none() && v.enter(seat, who, None)
}

impl IsoWorld {
    /// From now on the car is the same in another copy.
    fn car_is_shared(&mut self, v: &VehicleRef) {
        self.cars.known.entry(v.id()).or_insert_with(|| Agreed::of(v));
    }

    pub(super) fn cars_still_shared(&mut self, keep: impl Fn(i16) -> bool) {
        self.cars.known.retain(|id, _| keep(*id));
    }

    /// The cars that have been taken away for good.
    pub(super) fn gone_cars(&mut self) -> Vec<i16> {
        let gone = GONE.with(|g| std::mem::take(&mut *g.borrow_mut()));
        gone.into_iter().filter(|id| self.cars.known.remove(id).is_some()).collect()
    }

    /// The whole of a car, for somebody who does not have it.
    pub(super) fn car_for_a_visitor(&mut self, id: i16) -> Option<(CarNow, Motion)> {
        let v = manager::vehicle_by_id(id)?;
        self.car_is_shared(&v);
        match self.car_now(&v, true, true, &v.parts()) {
            Ok(now) => Some((now, v.last_motion())),
            Err(e) => {
                self.log_update_error(format!("Un coche no se puede contar: {e}"));
                None
            }
        }
    }

    fn car_now(&mut self, v: &VehicleRef, whole: bool, body: bool, parts: &[PartRef]) -> Result<CarNow, String> {
        let done = self.with_stream(|_, _, ctx| {
            let mut w = Writer::new();
            let class = ctx.save_tables.class_id("Vehicle");
            pz_vehicles::vehicles_db::save_some(v, &mut w, class, ctx.save_settings.tile_scale, ctx.items, parts).map(|()| w.buf).map_err(|e| e.0)
        });
        let bytes = done.unwrap_or_else(|| Err("no hay mapa".into()))?;
        Ok(CarNow { id: v.id(), sql: v.st().sql_id, whole, body, gone: Vec::new(), fresh: Vec::new(), data: Bytes::packed(&bytes) })
    }

    /// The cars that have changed here, a frame's share of looking.
    pub(super) fn changed_cars(&mut self, people: &[[f32; 3]]) -> Vec<CarNow> {
        let mut cars = std::mem::take(&mut self.cars);
        cars.turn = cars.turn.wrapping_add(1);
        let mut found = Vec::new();
        cars.known.retain(|id, agreed| {
            let Some(v) = manager::vehicle_by_id(*id) else { return false };
            let near = people.iter().any(|p| (p[0] - v.x()).abs() < NEAR && (p[1] - v.y()).abs() < NEAR);
            let every = if near { NEAR_IN } else { REST_IN };
            if (cars.turn + *id as usize) % every != 0 {
                return true;
            }
            let script = v.script_name();
            if agreed.script != script {
                // Burnt or smashed: another car in the same place.
                *agreed = Agreed::of(&v);
                found.push((v.clone(), true, true, v.parts(), Ids::new(), Ids::new()));
                return true;
            }
            let body = marks::car(&v);
            let (mut parts, mut gone, mut fresh) = (Vec::new(), Ids::new(), Ids::new());
            for (i, p) in v.parts().iter().enumerate() {
                let now = part(p);
                let Some(known) = agreed.parts.get_mut(i) else {
                    agreed.parts.push(now);
                    continue;
                };
                if known.0 != now.0 {
                    gone.extend(known.1.iter().filter(|id| !now.1.contains(id)));
                    fresh.extend(now.1.iter().filter(|id| !known.1.contains(id)));
                    parts.push(p.clone());
                    *known = now;
                }
            }
            let own = std::mem::replace(&mut agreed.body, body) != body;
            if own || !parts.is_empty() {
                found.push((v, false, own, parts, gone, fresh));
            }
            true
        });
        self.cars = cars;
        let mut out = Vec::new();
        for (v, whole, body, parts, gone, fresh) in found {
            super::trace(|| {
                let names: Vec<_> = parts.iter().filter_map(|p| p.id()).collect();
                format!("coche {} cambia: propio {body}, piezas {names:?}, se van {gone:?}, llegan {fresh:?}", v.id())
            });
            match self.car_now(&v, whole, body, &parts) {
                Ok(now) => out.push(CarNow { gone, fresh, ..now }),
                Err(e) => self.log_update_error(format!("Un coche no se puede contar: {e}")),
            }
        }
        out
    }

    /// The cars this copy moves that go differently now, and those that have
    /// just come to rest, which must not be missed.
    pub(super) fn cars_that_move(&mut self) -> (Vec<(i16, Motion)>, Vec<(i16, Motion)>) {
        let (mut going, mut rest) = (Vec::new(), Vec::new());
        let host = !super::is_guest();
        for (id, agreed) in &mut self.cars.known {
            let Some(v) = manager::vehicle_by_id(*id) else { continue };
            // Who hosts passes on what the others say too.
            if v.is_elsewhere() && !host {
                continue;
            }
            let now = v.last_motion();
            let differs = agreed.motion.as_ref().is_none_or(|old| moved(old, &now));
            if differs {
                going.push((*id, now));
                agreed.motion = Some(now);
            } else if agreed.going {
                rest.push((*id, now));
            }
            agreed.going = differs;
        }
        (going, rest)
    }

    /// How cars moved in another copy go. Gives those that are not here.
    pub(super) fn cars_go(&mut self, list: &[(i16, Motion)], by: Option<usize>) -> Vec<i16> {
        let mut unknown = Vec::new();
        for (id, motion) in list {
            match manager::vehicle_by_id(*id) {
                Some(v) if by.is_none_or(|place| is_driven_by(*id, place)) => v.told_motion(*motion),
                Some(_) => {}
                None => match self.cars.later.get_mut(id) {
                    Some(waits) => waits.1 = *motion,
                    None => unknown.push(*id),
                },
            }
        }
        unknown
    }

    fn car_told(&mut self, now: &CarNow) -> Result<saved::BaseVehicle, String> {
        let bytes = now.data.unpacked(super::messages::MOST).ok_or("no se entiende")?;
        let done = self.with_stream(|_, _, ctx| {
            let mut r = Reader::new(&bytes);
            let scale = ctx.save_settings.tile_scale as f32;
            let head = r.bool().and_then(|_| r.i8());
            head.and_then(|_| saved::BaseVehicle::load(&mut r, WORLD_VERSION, (32.0 * scale, 96.0 * scale), ctx.items)).map_err(|e| e.0)
        });
        // Of its animals the messages about them tell.
        done.unwrap_or_else(|| Err("no hay mapa".into())).map(|v| saved::BaseVehicle { animals: vec![0], ..v })
    }

    /// A car is what another copy says. Gives what they took from it that
    /// was no longer here.
    pub(super) fn car_is(&mut self, lua: &mut LuaManager, now: &CarNow, motion: Option<Motion>) -> Vec<i32> {
        let motion = motion.or_else(|| Some(manager::vehicle_by_id(now.id)?.last_motion()));
        let done = crate::guard::part("un coche que cambia otro", || match motion {
            Some(motion) if now.whole => self.new_car(lua, now, motion).map(|()| Vec::new()),
            _ => self.make_car(lua, now),
        });
        match done {
            Some(Ok(missing)) => missing,
            Some(Err(e)) => {
                self.log_update_error(format!("El coche {} de otro: {e}", now.id));
                Vec::new()
            }
            None => Vec::new(),
        }
    }

    fn new_car(&mut self, lua: &mut LuaManager, now: &CarNow, motion: Motion) -> Result<(), String> {
        let chunk = chunk_at(motion.at[0], motion.at[1]);
        if !self.complete.contains(&chunk) {
            self.cars.later.insert(now.id, (now.clone(), motion, Vec::new()));
            return Ok(());
        }
        let saved = self.car_told(now)?;
        if let Some(old) = manager::vehicle_by_id(now.id) {
            self.take_car_away(&old);
        }
        if !manager::id_map_take(now.id) {
            return Err("ese número lo tiene otro".into());
        }
        let v = pz_vehicles::save::from_save(&saved);
        {
            let (x, y) = (motion.at[0].floor() as i32, motion.at[1].floor() as i32);
            let mut st = v.st_mut();
            st.vehicle_id = now.id;
            st.sql_id = now.sql;
            st.chunk = Some(chunk);
            st.square = Some((x, y, st.z.floor() as i32));
            st.current = st.square;
        }
        manager::id_map_put(now.id, &v);
        v.set_elsewhere(true);
        pz_lua_api::bind_world::with_world(|w| w.cell.as_mut().map(|cell| cell_link::add_to_chunk(cell, &v, chunk)));
        pz_vehicles::lua::with_thread(&mut lua.thread, || manager::add_to_world(&v));
        v.told_motion(motion);
        super::trace(|| format!("coche {} nuevo: {} en {:.1},{:.1}", now.id, v.script_name(), motion.at[0], motion.at[1]));
        self.cars.known.insert(now.id, Agreed::of(&v));
        Ok(())
    }

    /// Those that waited for the map.
    pub(super) fn cars_come(&mut self, lua: &mut LuaManager) {
        if self.cars.later.is_empty() {
            return;
        }
        let ready: Vec<i16> = {
            let is_here = |m: &Motion| self.complete.contains(&chunk_at(m.at[0], m.at[1]));
            self.cars.later.iter().filter(|(_, w)| is_here(&w.1)).map(|(id, _)| *id).collect()
        };
        for id in ready {
            let Some((now, motion, changes)) = self.cars.later.remove(&id) else { continue };
            self.car_is(lua, &now, Some(motion));
            for now in &changes {
                self.car_is(lua, now, None);
            }
        }
    }

    pub(super) fn no_car(&mut self, id: i16) {
        self.cars.later.remove(&id);
        if let Some(v) = manager::vehicle_by_id(id) {
            super::trace(|| format!("coche {id} se va"));
            self.take_car_away(&v);
        }
    }

    fn take_car_away(&mut self, v: &VehicleRef) {
        // It is not for us to tell.
        self.cars.known.remove(&v.id());
        v.permanently_remove();
        GONE.with(|g| g.borrow_mut().retain(|id| *id != v.id()));
        if let Some(wv) = self.vehicles_runtime.as_mut() {
            wv.prune_render_and_lights();
        }
    }

    fn make_car(&mut self, lua: &mut LuaManager, now: &CarNow) -> Result<Vec<i32>, String> {
        let Some(v) = manager::vehicle_by_id(now.id) else {
            if let Some(waits) = self.cars.later.get_mut(&now.id) {
                waits.2.push(now.clone());
            }
            return Ok(Vec::new());
        };
        let saved = self.car_told(now)?;
        let before: FxHashSet<i64> = v.parts().iter().flat_map(|p| part(p).1).collect();
        let missing = now.gone.iter().filter(|id| !before.contains(id)).filter_map(|id| i32::try_from(*id).ok()).collect();
        // As an object of its own: its marks and its containers.
        let told = pz_vehicles::save::from_save(&saved);
        let theirs: Vec<(PartRef, u64, Ids)> = told
            .parts()
            .into_iter()
            .map(|p| {
                let (mark, ids) = part(&p);
                (p, mark, ids)
            })
            .collect();
        let mut merge = Merge { gone: &now.gone, fresh: &now.fresh, here: FxHashMap::default(), any: false };
        for p in v.parts() {
            if let Some(c) = &p.st().container {
                merge.is_here(c);
            }
        }
        let mut hold: Vec<(PartRef, Option<ContainerRef>)> = Vec::new();
        pz_vehicles::lua::with_thread(&mut lua.thread, || {
            if now.body {
                pz_vehicles::save::body_told(&v, &saved);
            }
            for (p, (theirs, ..)) in saved.parts.iter().zip(&theirs) {
                hold.extend(pz_vehicles::save::part_told(&v, p).map(|ours| (ours, theirs.st().container.clone())));
            }
            if !saved.parts.is_empty() {
                pz_vehicles::save::parts_told(&v);
            }
        });
        for (ours, theirs) in &hold {
            let own = ours.st().container.clone();
            match (own, theirs) {
                (Some(a), Some(b)) => merge.containers(&mut lua.thread, &a, b).map_err(|e| e.to_string())?,
                (None, Some(b)) => ours.st_mut().container = Some(b.clone()),
                _ => {}
            }
        }
        if merge.any {
            lua.trigger_event("OnContainerUpdate", &[]);
        }
        super::trace(|| format!("coche {} de otro: propio {}, piezas {}, cosas {}", now.id, now.body, hold.len(), merge.any));
        // Agreed on what they say; what differs is ours to tell.
        if let Some(agreed) = self.cars.known.get_mut(&now.id) {
            if now.body {
                agreed.body = marks::car(&v);
            }
            let all = v.parts();
            for ((ours, _), (_, mark, ids)) in hold.iter().zip(theirs) {
                let Some(i) = all.iter().position(|p| std::rc::Rc::ptr_eq(p, ours)) else { continue };
                let after = part(ours);
                let sorted = |ids: &Ids| {
                    let mut ids = ids.clone();
                    ids.sort_unstable();
                    ids
                };
                let same = sorted(&after.1) == sorted(&ids);
                if let Some(slot) = agreed.parts.get_mut(i) {
                    *slot = if same { after } else { (mark, ids) };
                }
            }
        }
        Ok(missing)
    }

    /// A crash another copy tells of.
    pub(super) fn car_crashes(&mut self, crash: &Crash) -> bool {
        let Some(v) = manager::vehicle_by_id(crash.car) else { return false };
        let Some(wv) = self.vehicles_runtime.as_ref() else { return false };
        if crash.seat < 0 {
            crate::world_vehicles::crash_heard(&v, crash.damage);
            return false;
        }
        let ours = v.character(crash.seat).as_ref().and_then(seated_character).is_some_and(|c| !c.borrow().player.elsewhere);
        if ours {
            wv.hurt_in_a_crash(crash.car, crash.seat, crash.damage);
        }
        ours
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn motion() -> Motion {
        Motion {
            at: [10615.25, 9400.5, 0.75],
            rotation: [0.0, 0.70710677, 0.0, -0.70710677],
            velocity: [12.5, -0.25, 3.0],
            kmh: 45.5,
            engine: 5,
            reason: 255,
            rpm: 3200.0,
            throttle: 0.75,
            gear: -1,
            pedals: Pedals { gas_back: true, stoplights: true, alarm: true, ..Default::default() },
            wheels: [[0.3, 7.0, 0.9, 0.25]; 4],
        }
    }

    #[test]
    fn a_motion_travels() {
        let sent = motion();
        let bytes = sent.to_bytes();
        assert!(bytes.len() <= 70, "{} bytes", bytes.len());
        let got = Motion::from_bytes(&bytes).unwrap();
        assert_eq!((got.at, got.engine, got.reason, got.gear, got.pedals), (sent.at, 5, 255, -1, sent.pedals));
        let near = |a: f32, b: f32| (a - b).abs() < 0.01;
        assert!((0..4).all(|i| near(got.rotation[i], sent.rotation[i])) && (0..3).all(|i| near(got.velocity[i], sent.velocity[i])));
        assert!(near(got.kmh, 45.5) && near(got.rpm, 3200.0) && near(got.throttle, 0.75) && near(got.wheels[2][0], 0.3));
        assert!(near(got.wheels[0][1], 7.0 - std::f32::consts::TAU), "a turn of the wheel is the same as none");
        assert!(!moved(&sent, &got));
        assert!(moved(&sent, &Motion { gear: 1, ..got }));
    }

    #[test]
    fn a_car_travels() {
        let now = CarNow { id: 255, sql: 7, whole: false, body: true, gone: vec![4], fresh: vec![-5], data: Bytes::packed(&[1, 2]) };
        assert_eq!(CarNow::from_bytes(&now.to_bytes()), Some(now));
        let crash = Crash { car: 3, seat: -1, damage: 40.0 };
        assert_eq!(Crash::from_bytes(&crash.to_bytes()), Some(crash));
    }
}
