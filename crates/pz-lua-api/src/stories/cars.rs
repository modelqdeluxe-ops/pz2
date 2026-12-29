//! The cars of the stories: across a road, on their roof, before a house.

use pz_inventory::shared::ItemRef;
use pz_kahlua::{LuaResult, Value};
use pz_vehicles::vehicle::VehicleRef;
use pz_vehicles::{spawn, vehicle_type, BaseVehicle};
use pz_world::IsoDirections;

use super::stage::*;
use crate::bind_character_sim::LuaGameCharacterRef;

/// What car, and how it got there.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Car<'a> {
    /// Its script, or any that would be in `zone`.
    pub kind: Option<&'a str>,
    /// `junkyard` without one.
    pub zone: Option<&'a str>,
    /// What there is in it, instead of the usual.
    pub loot: Option<&'a str>,
    pub skin: Option<i32>,
    pub on_its_roof: bool,
    /// Nobody left its key in a drawer.
    pub crashed: bool,
}

impl<'a> Car<'a> {
    pub fn of(kind: &'a str) -> Self {
        Car { kind: Some(kind), ..Default::default() }
    }

    pub fn from(zone: &'a str) -> Self {
        Car { zone: Some(zone), ..Default::default() }
    }

    pub fn with(self, loot: &'a str) -> Self {
        Car { loot: Some(loot), ..self }
    }
}

impl Stage<'_> {
    /// A car whose front looks along `direction` (`addVehicle`). `None` if
    /// there is no room for it.
    pub fn car(&mut self, (x, y, z): (f32, f32, f32), direction: f32, car: Car<'_>) -> LuaResult<Option<VehicleRef>> {
        if !there((x.floor() as i32, y.floor() as i32, z.floor() as i32)) {
            return Ok(None);
        }
        let v = BaseVehicle::new();
        v.st_mut().specific_distribution_id = car.loot.map(str::to_string);
        let kind = vehicle_type::random_vehicle_type(car.zone.filter(|z| !z.is_empty()).unwrap_or("junkyard"), false);
        match car.kind {
            Some(script) => {
                if pz_vehicles::vehicle::find_vehicle_script(script).is_none() {
                    return Ok(None);
                }
                v.set_script_name(script);
                pz_vehicles::lua::with_thread(self.t, || v.set_script(script));
                if let Some(skin) = car.skin {
                    v.set_skin_index(skin);
                }
            }
            None => {
                if !kind.as_ref().is_some_and(|kind| pz_vehicles::lua::with_thread(self.t, || spawn::randomize_model(&v, kind))) {
                    return Ok(None);
                }
            }
        }
        if kind.is_some_and(|kind| kind.is_special_car) {
            v.st_mut().do_color = false;
        }
        spawn::lay(&v, (x, y, z), direction, car.on_its_roof);
        if !crate::bind_spawn_debugger::enters(self.t, &v, car.crashed || car.on_its_roof) {
            return Ok(None);
        }
        self.worn(&v, 0.2)?;
        v.st_mut().rust = if percent(70) { 1.0 } else { 0.0 };
        if !car.on_its_roof {
            v.set_previously_moved(true);
            v.set_alarmed(false);
        }
        Ok(Some(v))
    }

    fn worn(&mut self, v: &VehicleRef, least: f64) -> LuaResult<()> {
        let value = pz_vehicles::lua::vehicle_value(v);
        self.call(&value, "setGeneralPartCondition", &[Value::from(least), Value::from(70.0)]).map(|_| ())
    }

    /// The same on a square, almost along a direction, or any.
    pub fn car_on(&mut self, (x, y, z): At, dir: Option<IsoDirections>, car: Car<'_>) -> LuaResult<Option<VehicleRef>> {
        let way = angle(dir.unwrap_or_else(any_way)) + if car.on_its_roof { 0.0 } else { float(-0.5, 0.5) };
        self.car((x as f32, y as f32, z as f32), way, car)
    }

    /// Left on the nearest road to a building (`spawnCarOnNearestNav`).
    pub fn car_near(&mut self, house: &House, kind: &str, loot: Option<&str>) -> LuaResult<Option<VehicleRef>> {
        let (x, y) = house.middle();
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            for i in 0..20 {
                let at = (x + dx * i, y + dy * i, 0);
                if !there(at) || self.square(at, "getZoneType", &[])?.as_str() != Some("Nav") {
                    continue;
                }
                let mut taken = false;
                for why in ["isVehicleIntersecting", "isSolid", "isSolidTrans", "HasTree"] {
                    taken |= self.square_is(at, why)?;
                }
                if taken {
                    continue;
                }
                let car = Car { kind: Some(kind), loot, crashed: dy < 0, ..Default::default() };
                if loot.is_some() {
                    return self.car_on(at, None, car);
                }
                return self.car_left(at, car);
            }
        }
        Ok(None)
    }

    /// One whose key somebody of the story has (`spawnCar`).
    fn car_left(&mut self, (x, y, z): At, car: Car<'_>) -> LuaResult<Option<VehicleRef>> {
        let Some(kind) = car.kind.filter(|k| pz_vehicles::vehicle::find_vehicle_script(k).is_some()) else { return Ok(None) };
        let v = BaseVehicle::new();
        v.set_script_name(kind);
        pz_vehicles::lua::with_thread(self.t, || v.set_script(kind));
        v.st_mut().key_spawned = 1;
        spawn::lay(&v, (x as f32 + 0.5, y as f32 + 0.5, z as f32), float(0.0, std::f32::consts::TAU), false);
        if !crate::bind_spawn_debugger::enters(self.t, &v, car.crashed) {
            return Ok(None);
        }
        self.worn(&v, 0.3)?;
        Ok(Some(v))
    }

    pub fn trailer(&mut self, car: &VehicleRef, dir: IsoDirections, what: Car<'_>) -> LuaResult<Option<VehicleRef>> {
        let (dx, dy) = match dir {
            S => (0, -3),
            N => (0, 3),
            W => (3, 0),
            E => (-3, 0),
            _ => (0, 0),
        };
        let at = (car.x().floor() as i32 + dx, car.y().floor() as i32 + dy, car.z().floor() as i32);
        let trailer = self.car_on(at, Some(dir), what)?;
        if let Some(trailer) = &trailer {
            car.position_trailer(trailer);
        }
        Ok(trailer)
    }

    pub fn car_key(&mut self, v: &VehicleRef) -> LuaResult<Option<ItemRef>> {
        crate::keys::car_key(self.t, v)
    }

    /// One of them has the key, or else it is somewhere around.
    pub fn key_on_one(&mut self, v: &VehicleRef, who: &[LuaGameCharacterRef]) -> LuaResult<()> {
        if who.is_empty() {
            return crate::keys::somewhere(self.t, v, true);
        }
        if let Some(key) = self.car_key(v)? {
            carries(&who[roll(who.len() as i32) as usize], &key);
            v.st_mut().key_spawned = 1;
        }
        Ok(())
    }

    /// The people of a car, all around it, one of them with its key
    /// (`addZombiesOnVehicle`).
    pub fn zombies_by(
        &mut self,
        v: &VehicleRef,
        n: i32,
        outfit: Option<&str>,
        female: Option<i32>,
    ) -> LuaResult<Vec<LuaGameCharacterRef>> {
        let (x, y, z) = (v.x().floor() as i32, v.y().floor() as i32, v.z().floor() as i32);
        let mut all = Vec::new();
        for _ in 0..n {
            for _ in 0..100 {
                let at = (between(x - 4, x + 4), between(y - 4, y + 4), z);
                if there(at) && self.square(at, "getVehicleContainer", &[])?.is_nil() {
                    all.extend(self.zombies_at(at, 1, outfit, female)?);
                    break;
                }
            }
        }
        let keyless = v.script().is_none_or(|s| s.borrow().never_spawn_key());
        if !self.key_given && !all.is_empty() && !keyless {
            self.key_on_one(v, &all)?;
            self.key_given = true;
        }
        Ok(all)
    }

    /// The outfit of whoever drives it, `usual` if its script names none.
    pub fn driver_of(&self, v: &VehicleRef, usual: &str) -> String {
        let own = v.script().and_then(|s| s.borrow().zombie_type().map(<[String]>::to_vec)).filter(|l| !l.is_empty());
        own.map_or_else(|| usual.to_string(), |l| l[roll(l.len() as i32) as usize].clone())
    }
}
