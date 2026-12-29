//! What moving vehicles do to the people and the things in their way, once
//! a tick after the vehicles moved, and the events of the vehicles that
//! need the world: noises for the zombies, crash injuries, damaged
//! objects.

use pz_characters::character::state::{StateCx, StateResult};
use pz_characters::character::vehicles::VehicleHit;
use pz_characters::character::{SimContext, SimEvent};
use pz_lua_api::bind_character_sim::LuaGameCharacter;
use pz_lua_api::bind_vehicles::seats::{noise, play_at, seated_character};
use pz_lua_api::LuaManager;
use pz_vehicles::contact::CharacterHit;
use pz_vehicles::{manager, VehicleRef};
use pz_world_states::{Plant, StatesWorldAdapter, VehicleBlow, VehicleObstacle};

use super::VehicleNews;
use crate::iso_world::IsoWorld;
use crate::sim::FrameSim;
use crate::world_update::{died_since, local_players, with_states, with_states_and_characters};

/// How far from a vehicle's middle anything can touch it.
const REACH: f32 = 6.0;
/// The size of a body next to a car.
const BODY_RADIUS: f32 = 0.3;

/// A body a vehicle touched this tick.
struct Touched {
    id: i32,
    vehicle: usize,
    hit: CharacterHit,
    /// Where it is left: off the vehicle's side, or under a wheel.
    at: (f32, f32),
}

/// `testCollideWithVehicles(vehicle)`: whether it touches this body, and
/// how hard. One on the ground is only hurt by a wheel of somebody's.
fn touches(v: &VehicleRef, c: &LuaGameCharacter) -> Option<(CharacterHit, (f32, f32))> {
    let (x, y) = (c.vars.x, c.vars.y);
    if !c.is_prone() {
        let dist = ((x - v.x()).powi(2) + (y - v.y()).powi(2)).sqrt();
        let at = v.test_collision_with_character(c.vars.next_x, c.vars.next_y, dist, BODY_RADIUS)?;
        return Some((v.hit_character(c.id, (x, y), false, 1.0)?, at));
    }
    let (at, heard) = v.roll_over((x, y), (c.vars.forward_x, c.vars.forward_y))?;
    if heard {
        play_over(v, (x, y));
    }
    if v.driver_regardless_of_tow().is_none() || !v.is_engine_running() {
        return None;
    }
    Some((v.hit_character(c.id, (x, y), true, 1.0)?, at))
}

fn play_over(v: &VehicleRef, (x, y): (f32, f32)) {
    pz_lua_api::bind_audio::sound_system().borrow_mut().play_for_all("VehicleRunOverBody", [x, y, v.z()], true);
}

/// `playSoundVehicleHitCharacter(chr)`, and what the driver's music makes
/// of it.
fn blow_heard(v: &VehicleRef, hit: &CharacterHit, (x, y): (f32, f32)) {
    if let Some(place) = hit.sound {
        let sounds = pz_lua_api::bind_audio::sound_system();
        let mut sounds = sounds.borrow_mut();
        let (emitter, sound) = sounds.play_for_all("VehicleHitCharacter", [x, y, v.z()], true);
        sounds.with(|_, ctx| {
            let mut e = emitter.borrow_mut();
            e.set_parameter_value_by_name(sound, "VehicleHitLocation", place as f32, ctx);
            e.set_parameter_value_by_name(sound, "VehicleSpeed", v.current_absolute_speed_kmh(), ctx);
        });
    }
    music(v, "VehicleHitCharacter");
}

/// `driver.triggerMusicIntensityEvent(name)`.
fn music(v: &VehicleRef, name: &str) {
    let Some(driver) = v.driver_regardless_of_tow().as_ref().and_then(seated_character) else { return };
    let Ok(driver) = driver.try_borrow() else { return };
    if driver.is_player() {
        pz_lua_api::bind_audio::intensity_config().borrow().trigger(Some(name), &driver.player.music_intensity_events);
    }
}

fn driver_id(v: &VehicleRef) -> Option<i32> {
    let chr = seated_character(&v.driver_regardless_of_tow()?)?;
    let id = chr.try_borrow().ok()?.id;
    Some(id)
}

/// The character that drives the vehicle with this id.
pub(crate) fn driver_of(vehicle: i16) -> Option<i32> {
    driver_id(&manager::vehicle_by_id(vehicle)?)
}

/// `checkForIntersectingCrops`: the crops under a vehicle are ruined.
fn crush_crops(sim: &FrameSim) {
    if !crate::world_update::anything_grows() {
        return;
    }
    let crushed = manager::with_cell_vehicles(|all| {
        let mut crushed = Vec::new();
        for v in all.iter().filter(|v| v.script().is_some_and(|s| !s.borrow().not_kill_crops())) {
            let (x, y, z) = (v.xi(), v.yi(), v.zi());
            for (x, y) in [(x - 1, y - 1), (x - 1, y), (x, y - 1), (x, y)] {
                if crate::world_update::crop_at((x, y, z)) && v.is_intersecting_square(x, y, z) {
                    crushed.push((x, y, z));
                }
            }
        }
        crushed
    });
    for square in crushed {
        sim.event(SimEvent::GlobalObjectCall { system: "farming", method: "destroyPlant", square });
    }
}

/// The noise of a thing that a vehicle hits.
struct Bang {
    name: &'static str,
    at: (i32, i32, i32),
    kmh: f32,
}

impl Bang {
    fn sound(&self) {
        let sounds = pz_lua_api::bind_audio::sound_system();
        let mut sounds = sounds.borrow_mut();
        let (x, y, z) = self.at;
        let (emitter, sound) = sounds.play_world_clip(self.name, [x as f32 + 0.5, y as f32 + 0.5, z as f32], true);
        sounds.with_world_emitters(|_, ctx| {
            emitter.borrow_mut().set_parameter_value_by_name(sound, "VehicleSpeed", self.kmh, ctx);
        });
    }
}

/// `object.Collision(collision, vehicle)` of a thing the vehicle has just
/// got to, or runs into and does not go through: once for each of the two
/// properties that call it.
fn meet(w: &mut StatesWorldAdapter<'_>, v: &VehicleRef, o: &VehicleObstacle, heard: &mut Vec<Bang>) {
    let times = if o.slow.is_some() { 2 } else { i32::from(o.breaks_from_kmh.is_some()) };
    for _ in 0..times {
        let kmh = v.current_speed_kmh();
        let push = v.fudged_mass() * kmh.abs();
        if let Some(slow) = o.slow {
            v.apply_impulse_from(o.at.0, o.at.1, push * slow as f32 / 100.0);
        }
        let Some(from) = o.breaks_from_kmh else { continue };
        if kmh.abs() > from {
            if let Some(name) = w.hit_by_vehicle(o.object, push / 300.0, (v.x(), v.y()), VehicleBlow::Contact) {
                music(v, "VehicleHitObject");
                heard.push(Bang { name, at: (o.object.x, o.object.y, o.object.z), kmh });
            }
        } else if o.stops {
            v.apply_impulse_from(o.at.0, o.at.1, push * 10.0 / 200.0);
            if kmh > 3.0 {
                v.apply_impulse_from(o.at.0, o.at.1, push * 10.0 / 150.0);
            }
            v.set_speed_kmh(0.0);
        }
    }
}

/// `checkCollisionWithPlant`: whether the vehicle scrapes past the plant.
fn push_through(v: &VehicleRef, o: &VehicleObstacle) -> bool {
    let Some(plant) = o.plant else { return false };
    let kmh = v.current_absolute_speed_kmh();
    if kmh <= 1.0 {
        return false;
    }
    let Some((x, y)) = v.test_collision_with_point(o.at.0, o.at.1, BODY_RADIUS) else { return false };
    let mul = match plant {
        Plant::Small => 0.0,
        Plant::Sapling => 0.025,
        // Head on and fast it is felt.
        _ if !v.is_at_a_side(x, y) && kmh >= 10.0 => 0.1,
        _ => 0.025,
    };
    if mul > 0.0 {
        v.apply_impulse_from_plant(o.at.0, o.at.1, mul);
    }
    v.st_mut().hitting_plant = true;
    true
}

impl IsoWorld {
    /// The contacts of this tick.
    pub(crate) fn vehicle_contacts(&mut self, lua: &mut LuaManager, sim: &FrameSim) -> StateResult<()> {
        let movers: Vec<VehicleRef> = manager::with_cell_vehicles(|all| {
            all.iter().filter(|v| v.should_collide_with_characters()).cloned().collect()
        });
        let before = std::mem::take(&mut self.vehicle_collisions);
        if !movers.is_empty() {
            self.vehicles_hit_characters(lua, sim, &movers)?;
            self.vehicles_hit_players(lua, sim, &movers)?;
            self.vehicles_roll_over_corpses(&movers);
        }
        // `setVehicleCollision(false)` of who is not touched any more.
        let now = &self.vehicle_collisions;
        let freed: Vec<i32> = before.into_iter().filter(|id| !now.contains(id)).collect();
        if !freed.is_empty() {
            for z in self.zombies.iter_mut().filter(|z| freed.contains(&z.id)) {
                z.vars.vehicle_collision = false;
            }
        }
        let seconds = pz_characters::SimContext::time_delta(sim);
        manager::with_cell_vehicles(|all| all.iter().for_each(|v| v.end_contacts(seconds)));
        if !crate::net::is_guest() {
            self.sirens_draw_zombies();
            crush_crops(sim);
        }
        self.vehicles_break_objects(sim);
        self.vehicle_news(lua, sim)
    }

    /// `testCollisionWithCorpse`: the vehicles jump over the dead.
    fn vehicles_roll_over_corpses(&self, movers: &[VehicleRef]) {
        for v in movers.iter().filter(|v| v.should_collide_with_objects() && v.current_absolute_speed_kmh() >= 3.0) {
            let (x, y, z) = (v.xi(), v.yi(), v.zi());
            let r = v.script().map_or(0.0, |s| {
                let s = s.borrow();
                (s.extents().x / 2.0).max(s.extents().z / 2.0) + 1.3
            });
            let r = r.ceil() as i32;
            let mut bodies = Vec::new();
            pz_lua_api::bind_world::with_world(|w| {
                let Some(cell) = w.cell.as_ref() else { return };
                for dy in -r..=r {
                    for dx in -r..=r {
                        if let Some(sq) = cell.get_grid_square(x + dx, y + dy, z) {
                            bodies.extend(sq.borrow().static_moving.iter().cloned());
                        }
                    }
                }
            });
            for body in bodies {
                let Ok(b) = body.try_borrow() else { continue };
                if let Some((_, true)) = v.roll_over((b.base.x, b.base.y), (b.angle.cos(), b.angle.sin())) {
                    play_over(v, (b.base.x, b.base.y));
                }
            }
        }
    }

    /// Who of the zombies is under or in front of a moving vehicle.
    fn vehicles_hit_characters(
        &mut self,
        lua: &mut LuaManager,
        sim: &FrameSim,
        movers: &[VehicleRef],
    ) -> StateResult<()> {
        let mut touched = Vec::new();
        // Those of a guest are somebody else's: they fall there, and here it
        // is heard and felt in the car.
        let guest = crate::net::is_guest();
        for (index, v) in movers.iter().enumerate() {
            let (vx, vy, vz) = (v.x(), v.y(), v.z());
            for z in self.zombies.iter() {
                let c = &z.vars;
                if (c.x - vx).abs() > REACH || (c.y - vy).abs() > REACH || (c.z - vz).abs() > 0.8 {
                    continue;
                }
                if !z.can_be_hit_by_vehicle() {
                    continue;
                }
                if let Some((hit, at)) = touches(v, z) {
                    if guest {
                        blow_heard(v, &hit, (c.x, c.y));
                        continue;
                    }
                    touched.push(Touched { id: z.id, vehicle: index, hit, at });
                }
            }
        }
        if touched.is_empty() {
            return Ok(());
        }
        self.vehicle_collisions.extend(touched.iter().map(|t| t.id));
        let sm = pz_lua_api::bind_registry::shared_script_manager();
        let chars = pz_lua_api::bind_characters::shared_characters();
        let mut dying = Vec::new();
        let mut killed = Vec::new();
        let mut places = Vec::new();
        let IsoWorld { sprites, states_runtime, zombies, models, floor_world, pathfind, .. } = self;
        let Some(sprites) = sprites.as_mut() else { return Ok(()) };
        let result = with_states_and_characters(
            sprites,
            states_runtime,
            models.as_mut(),
            sim,
            floor_world.as_ref(),
            Some(zombies),
            pathfind.as_mut(),
            |w| {
                let chars = chars.borrow();
                for t in &touched {
                    let Some(mut z) =
                        pz_characters::character::state::StateWorld::<pz_lua_api::bind_characters::LuaItem>::take_character(w, t.id)
                    else {
                        continue;
                    };
                    let v = &movers[t.vehicle];
                    let driver = driver_id(v);
                    let from = sim.events.borrow().len();
                    let alive = !z.is_dead();
                    let mut cx = StateCx::new(&sm, &chars, sim, &mut *w);
                    let (speed, dir, first) = (t.hit.speed, t.hit.dir, t.hit.first);
                    z.on_hit_by_vehicle(&VehicleHit { speed, dir, at: t.at, first, driver }, &mut cx);
                    places.push((z.vars.x, z.vars.y));
                    let state = cx.state_result();
                    if alive && z.is_dead() {
                        killed.push(t.id);
                    }
                    pz_characters::character::state::StateWorld::<pz_lua_api::bind_characters::LuaItem>::put_character(w, z);
                    state?;
                    if died_since(sim, from) {
                        dying.push(t.id);
                    }
                }
                Ok::<_, pz_characters::character::state::StateFailure>(())
            },
        );
        if let Some(Err(error)) = result {
            return self.finish_state_host_fault(lua, None, sim, Vec::new(), error);
        }
        for (t, place) in touched.iter().zip(places) {
            let v = &movers[t.vehicle];
            blow_heard(v, &t.hit, place);
            if killed.contains(&t.id) {
                if let Some(chr) = v.driver_regardless_of_tow().as_ref().and_then(seated_character) {
                    let mut chr = chr.borrow_mut();
                    chr.zombie_kills += 1;
                    if chr.player.elsewhere {
                        crate::net::horde::kills(chr.id);
                    }
                }
            }
        }
        self.fire_sim_events(lua, None, sim);
        self.zombies_become_corpses(lua, sim, dying)
    }

    /// A player on foot in the way of a vehicle.
    fn vehicles_hit_players(
        &mut self,
        lua: &mut LuaManager,
        sim: &FrameSim,
        movers: &[VehicleRef],
    ) -> StateResult<()> {
        for p in local_players().into_iter().flatten() {
            let hit = {
                let c = p.borrow();
                if !c.can_be_hit_by_vehicle() {
                    continue;
                }
                let (x, y, z) = (c.vars.x, c.vars.y, c.vars.z);
                movers.iter().find_map(|v| {
                    if (v.x() - x).abs() > REACH || (v.y() - y).abs() > REACH || (v.z() - z).abs() > 0.8 {
                        return None;
                    }
                    let (hit, at) = touches(v, &c)?;
                    blow_heard(v, &hit, (x, y));
                    Some(VehicleHit { speed: hit.speed, dir: hit.dir, at, first: hit.first, driver: driver_id(v) })
                })
            };
            let Some(hit) = hit else { continue };
            self.with_player_in_world(lua, sim, &p, |c, cx| c.on_hit_by_vehicle(&hit, cx))?;
        }
        Ok(())
    }

    /// Runs `f` on a local player with the world at hand, and what follows
    /// from it: its events, and its body if it died.
    fn with_player_in_world(
        &mut self,
        lua: &mut LuaManager,
        sim: &FrameSim,
        p: &pz_lua_api::bind_character_sim::LuaGameCharacterRef,
        f: impl FnOnce(&mut LuaGameCharacter, &mut StateCx<'_, pz_lua_api::bind_characters::LuaItem>),
    ) -> StateResult<()> {
        let sm = pz_lua_api::bind_registry::shared_script_manager();
        let chars = pz_lua_api::bind_characters::shared_characters();
        let from = sim.events.borrow().len();
        let IsoWorld { sprites, states_runtime, models, floor_world, .. } = self;
        let Some(sprites) = sprites.as_mut() else { return Ok(()) };
        let result = with_states(sprites, states_runtime, models.as_mut(), sim, floor_world.as_ref(), |w| {
            let chars = chars.borrow();
            let mut cx = StateCx::new(&sm, &chars, sim, &mut *w);
            f(&mut p.borrow_mut(), &mut cx);
            cx.state_result()
        });
        let died = died_since(sim, from);
        if let Some(Err(error)) = result {
            return self.finish_state_host_fault(lua, Some(p), sim, Vec::new(), error);
        }
        self.fire_sim_events(lua, Some(p), sim);
        if died {
            self.player_becomes_corpse(lua, sim, p);
        }
        Ok(())
    }

    /// `breakingObjects()`: bushes slow the vehicles down, and what a
    /// vehicle breaks at its speed breaks.
    fn vehicles_break_objects(&mut self, sim: &FrameSim) {
        let movers: Vec<VehicleRef> = manager::with_cell_vehicles(|all| {
            all.iter()
                .filter(|v| v.should_collide_with_objects() && v.speed_2d() > 0.05 && !v.is_elsewhere())
                .cloned()
                .collect()
        });
        // One that stopped is free of what slowed it.
        manager::with_cell_vehicles(|all| {
            for v in all.iter() {
                let still = !movers.iter().any(|m| std::rc::Rc::ptr_eq(m, v));
                let mut st = v.st_mut();
                if still {
                    st.hitting_plant = false;
                    st.breaking_slow_factor = 0.0;
                    st.objects_touched.clear();
                }
            }
        });
        if movers.is_empty() {
            return;
        }
        let IsoWorld { sprites, states_runtime, zombies, models, floor_world, pathfind, .. } = self;
        let Some(sprites) = sprites.as_mut() else { return };
        let mut heard: Vec<Bang> = Vec::new();
        with_states_and_characters(
            sprites,
            states_runtime,
            models.as_mut(),
            sim,
            floor_world.as_ref(),
            Some(zombies),
            pathfind.as_mut(),
            |w| {
                let mut near: Vec<VehicleObstacle> = Vec::new();
                for v in &movers {
                    near.clear();
                    let ext = v.script_extents_xyz();
                    let r = (ext.0.max(ext.2) / 2.0 + 1.3).ceil() as i32;
                    let (x, y, z) = (v.xi(), v.yi(), v.zi());
                    for dy in -r..r {
                        for dx in -r..r {
                            w.vehicle_obstacles_on((x + dx, y + dy, z), &mut near);
                        }
                    }
                    let mut slow = None::<f32>;
                    let mut touched = std::mem::take(&mut v.st_mut().objects_touched);
                    let scraped = std::mem::take(&mut v.st_mut().hitting_plant);
                    let mut hedge = false;
                    for o in &near {
                        let key = (o.object.x, o.object.y, o.object.id);
                        if touched.contains(&key) || v.test_collision_with_point(o.at.0, o.at.1, BODY_RADIUS).is_none() {
                            continue;
                        }
                        meet(w, v, o, &mut heard);
                        if o.slow.is_some() {
                            touched.push(key);
                        }
                        hedge |= push_through(v, o) && o.plant == Some(Plant::Bush);
                    }
                    if hedge && !scraped {
                        play_at(v, "VehicleHitHedge");
                    }
                    // What it goes through is left behind a little later.
                    touched.retain(|key| {
                        let here = near.iter().find(|o| (o.object.x, o.object.y, o.object.id) == *key);
                        let here = here.filter(|o| v.test_collision_with_point(o.at.0, o.at.1, 1.0).is_some());
                        if let Some(o) = here {
                            slow = Some(slow.map_or(o.slow_factor(), |s| s.max(o.slow_factor())));
                        }
                        here.is_some()
                    });
                    let mut st = v.st_mut();
                    st.breaking_slow_factor = slow.map_or(0.0, |s| s.clamp(0.0, 34.0));
                    st.objects_touched = touched;
                }
            },
        );
        heard.iter().for_each(Bang::sound);
    }

    /// `damageObjects(damage)`: a crash is felt by what is next to it.
    fn crash_into_objects(&mut self, sim: &FrameSim, v: &VehicleRef, damage: f32) {
        if !v.is_engine_running() {
            return;
        }
        let IsoWorld { sprites, states_runtime, zombies, models, floor_world, pathfind, .. } = self;
        let Some(sprites) = sprites.as_mut() else { return };
        let kmh = v.current_speed_kmh();
        let mut heard = Vec::new();
        let ext = v.script_extents_xyz();
        let r = (ext.0.max(ext.2) / 2.0 + 1.3).ceil() as i32;
        let (x, y, z) = (v.xi(), v.yi(), v.zi());
        with_states_and_characters(
            sprites,
            states_runtime,
            models.as_mut(),
            sim,
            floor_world.as_ref(),
            Some(zombies),
            pathfind.as_mut(),
            |w| {
                let mut hit = Vec::new();
                for dy in -r..r {
                    for dx in -r..r {
                        let p = (x + dx, y + dy, z);
                        for (object, reach) in w.crash_targets_on(p) {
                            if v.test_collision_with_point(p.0 as f32 + 0.5, p.1 as f32 + 0.5, reach).is_some() {
                                hit.push(object);
                            }
                        }
                    }
                }
                for object in hit {
                    w.shake_tree(object);
                    let at = (object.x, object.y, object.z);
                    let sound = w.hit_by_vehicle(object, damage, (v.x(), v.y()), VehicleBlow::Crash);
                    heard.extend(sound.map(|name| Bang { name, at, kmh }));
                }
                if !heard.is_empty() {
                    music(v, "VehicleHitObject");
                }
            },
        );
        heard.iter().for_each(Bang::sound);
    }

    /// What the vehicles reported while they moved.
    fn vehicle_news(&mut self, lua: &mut LuaManager, sim: &FrameSim) -> StateResult<()> {
        let news = match self.vehicles_runtime.as_ref() {
            Some(wv) => wv.take_news(),
            None => return Ok(()),
        };
        for n in news {
            match n {
                VehicleNews::Noise { vehicle, radius } => {
                    if let Some(v) = manager::vehicle_by_id(vehicle) {
                        noise(&v, radius);
                    }
                }
                VehicleNews::DamageObjects { vehicle, damage } => {
                    if let Some(v) = manager::vehicle_by_id(vehicle) {
                        self.crash_into_objects(sim, &v, damage);
                    }
                }
                VehicleNews::Injury { vehicle, seat, damage } => {
                    let Some(v) = manager::vehicle_by_id(vehicle) else { continue };
                    let Some(chr) = v.character(seat).as_ref().and_then(seated_character) else { continue };
                    if chr.borrow().player.elsewhere {
                        crate::net::cars::crashes(vehicle, seat, damage);
                        continue;
                    }
                    let protection = v.script().map_or(0.0, |s| s.borrow().player_damage_protection());
                    let glass = v.broken_windows();
                    self.with_player_in_world(lua, sim, &chr, |c, cx| {
                        c.crash_injury(damage, protection, glass, cx)
                    })?;
                }
                VehicleNews::AnimalsCrash { vehicle, delta, front } => {
                    if let Some(v) = manager::vehicle_by_id(vehicle) {
                        music(&v, "VehicleCrash");
                    }
                    if let Some(live) = self.live_animals() {
                        for id in live.in_vehicle(vehicle) {
                            live.tell(id, move |a, cx| a.on_animal_car_crash(delta, front, cx));
                        }
                    }
                }
                VehicleNews::PartAnim { vehicle, part, anim } => {
                    if let (Some(v), Some(wv)) = (manager::vehicle_by_id(vehicle), self.vehicles_runtime.as_ref()) {
                        wv.play_part_anim(&v, &part, &anim);
                    }
                }
                VehicleNews::NormalSpeed => sim.events.borrow_mut().push(SimEvent::SetGameSpeed(1)),
                VehicleNews::ContainersChanged => {
                    lua.trigger_event("OnContainerUpdate", &[]);
                }
                VehicleNews::FillContainers { vehicle } => {
                    if let Some(wv) = self.vehicles_runtime.as_ref().filter(|_| !crate::net::is_guest()) {
                        wv.fill_later(vehicle);
                    }
                }
            }
        }
        self.fill_vehicles(lua);
        Ok(())
    }

    /// Puts their things in the cars that have just appeared: a street of
    /// them comes at once, so only for a moment in each frame.
    fn fill_vehicles(&mut self, lua: &mut LuaManager) {
        const FOR: std::time::Duration = std::time::Duration::from_millis(1);
        let start = std::time::Instant::now();
        while let Some(id) = self.vehicles_runtime.as_ref().and_then(|wv| wv.next_to_fill()) {
            if let Some(v) = manager::vehicle_by_id(id) {
                if let Err(e) = pz_lua_api::bind_item_picker::fill_vehicle(&mut lua.thread, &v) {
                    eprintln!("the loot of {}: {e}", v.script_name());
                }
            }
            if start.elapsed() >= FOR {
                return;
            }
        }
        // And then their keys go in them, in a house close by or on
        // somebody, and those of the houses on the dead who lived there.
        while start.elapsed() < FOR {
            let done = if let Some((v, crashed)) = manager::next_arrived() {
                Self::with_zombies_at_hand(Some(&mut *self), || pz_lua_api::keys::of_a_new_car(&mut lua.thread, &v, crashed))
                    .map(|()| true)
            } else if pz_lua_api::keys::any_newcomer() {
                Self::with_zombies_at_hand(Some(&mut *self), || pz_lua_api::keys::next_newcomer(&mut lua.thread))
            } else {
                return;
            };
            if let Err(e) = done {
                eprintln!("a key: {e}");
            }
        }
    }
}
