//! What is heard from far away: the helicopter, the shots and cries of the
//! first days, and the thunder.
use crate::iso_world::IsoWorld;
use crate::sim::FrameSim;
use pz_audio::world_sound::SoundSource;
use pz_characters::character::context::WorldSoundRequest;
use pz_core::random::{next, next_float};
use pz_core::save_trackers::MetaTracker;
use pz_kahlua::Value;
use pz_lua_api::bind_climate::{self, FarSound};
use pz_lua_api::bind_zombie::{emit_world_sound, NoiseKind};
use pz_lua_api::{bind_audio, bind_players, bind_world::look_at_world, LuaManager};
use pz_sound::backend::InstanceHandle;
use pz_sound::emitter::Ctx;
use std::rc::Rc;

type Player = pz_lua_api::bind_character_sim::LuaGameCharacterRef;

const ARRIVING: i32 = 0;
const HOVERING: i32 = 1;
const SEARCHING: i32 = 2;
const LEAVING: i32 = 3;

/// How far it is heard, in squares.
const LISTENER_RANGE: f32 = 1000.0;
/// How long it stays over somebody, in seconds.
const STAY: f32 = 60.0;

/// What the helicopter is about. Whether there is one, where and what it does
/// is what the save keeps ([`MetaTracker::helicopter`]).
#[derive(Default)]
pub(crate) struct Helicopter {
    target: Option<Player>,
    /// Where it is going, and how far it goes in a thirtieth of a second.
    goal: (f32, f32),
    step: (f32, f32),
    since_seen: f32,
    hovering: f32,
    searching: f32,
    since_noise: f32,
    next_noise: f32,
    instance: InstanceHandle,
    playing: bool,
    volume: Option<f32>,
    occlusion: f32,
}

fn distance_squared(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0) * (a.0 - b.0) + (a.1 - b.1) * (a.1 - b.1)
}

fn at(player: &Player) -> (f32, f32) {
    let p = player.borrow();
    (p.vars.x, p.vars.y)
}

fn alive(player: &Player) -> bool {
    !player.borrow().is_dead()
}

/// All who are in the world, also from other computers.
fn everybody() -> Vec<Player> {
    crate::net::people::everyone().into_iter().flatten().collect()
}

/// Those who listen here.
fn players() -> Vec<Player> {
    let count = bind_players::num_players().clamp(0, bind_players::MAX_PLAYERS as i32);
    (0..count as usize).filter_map(bind_players::player).collect()
}

/// One of the players who are alive.
fn anybody() -> Option<Player> {
    let mut living: Vec<Player> = everybody().into_iter().filter(alive).collect();
    (!living.is_empty()).then(|| living.swap_remove(next(living.len() as i32) as usize))
}

/// Somewhere `far` squares away from `from`, in any direction.
fn around(from: (f32, f32), far: f32) -> (f32, f32) {
    let angle = next_float(-std::f32::consts::PI, std::f32::consts::PI);
    (from.0 + angle.cos() * far, from.1 + angle.sin() * far)
}

fn noise(lua: &mut LuaManager, (x, y): (f32, f32), radius: i32) {
    let request = WorldSoundRequest::<SoundSource> {
        source: None,
        x: x.floor() as i32,
        y: y.floor() as i32,
        z: 0,
        radius,
        volume: radius,
        stress_humans: false,
        zombie_ignore_dist: 0.0,
        stress_mod: 1.0,
    };
    if let Err(error) = emit_world_sound(&mut lua.thread, request, Value::Nil, NoiseKind::Once) {
        eprintln!("[sonido lejano] {error}");
    }
}

/// An event of the game's catalogue, ready to be placed, and its volume.
fn event(name: &str, ctx: &mut Ctx) -> Option<(InstanceHandle, f32)> {
    let sound = ctx.sounds.get_or_create_sound(name, ctx.backend, ctx.media_file_exists)?;
    let clips = sound.borrow().game_sound.clips.len();
    if clips == 0 {
        return None;
    }
    let clip = (ctx.rand_next)(clips as i32) as usize;
    let volume = {
        let sound = sound.borrow();
        pz_sound::game_sounds::effective_volume(&ctx.sounds.env, &sound.game_sound, &sound.game_sound.clips[clip])
    };
    let description = ctx.sounds.clip_events(&sound).get(clip)?.description.clone()?;
    ctx.backend.load_event_sample_data(&description);
    let instance = ctx.backend.create_event_instance(&description);
    (instance > 0).then_some((instance, volume))
}

impl Helicopter {
    fn head_for(&mut self, from: (f32, f32), goal: (f32, f32), speed: f32) {
        self.goal = goal;
        let (x, y) = (goal.0 - from.0, goal.1 - from.1);
        let far = (x * x + y * y).sqrt();
        self.step = if far > 0.0 { (x / far * speed, y / far * speed) } else { (0.0, 0.0) };
    }

    fn silence(&mut self) {
        if self.playing {
            self.playing = false;
            bind_audio::sound_system().borrow_mut().backend.instance_stop(self.instance, false);
        }
    }

    /// `deactivate()`.
    fn leave(&mut self, tracker: &mut MetaTracker) {
        if tracker.helicopter.active {
            tracker.helicopter.active = false;
            self.silence();
        }
    }

    /// `pickRandomTarget()`: it comes from far away for one of the players.
    fn come(&mut self, tracker: &mut MetaTracker) {
        let Some(target) = anybody() else {
            self.leave(tracker);
            self.target = None;
            return;
        };
        let goal = at(&target);
        let from = (goal.0 + LISTENER_RANGE, goal.1 + LISTENER_RANGE);
        self.target = Some(target);
        self.head_for(from, goal, 0.5);
        let h = &mut tracker.helicopter;
        (h.x, h.y, h.state) = (from.0, from.1, ARRIVING);
        if !h.active {
            h.active = true;
            self.since_noise = 0.0;
            self.next_noise = 0.0;
        }
    }

    /// Whether the one it looks for is out in the open, not under trees.
    fn sees(target: &Player) -> bool {
        let Some((x, y, z)) = target.borrow().current_square_xyz() else { return false };
        look_at_world(|w| {
            let Some(square) = w.cell.as_ref().and_then(|c| c.get_grid_square(x, y, z)) else { return false };
            exterior().is_some_and(|flag| square.borrow().has(flag)) && !zone_type(w.meta_grid.as_ref(), (x, y, z), |t| t == "Forest" || t == "DeepForest")
        })
    }

    /// What it does now. `None`: it is out of earshot and gone.
    fn think(&mut self, state: i32, from: (f32, f32), seconds: f32) -> Option<i32> {
        if state == LEAVING {
            let heard = everybody().iter().any(|p| distance_squared(from, at(p)) < LISTENER_RANGE * LISTENER_RANGE);
            return heard.then_some(LEAVING);
        }
        let Some(target) = self.target.clone().filter(alive) else { return Some(LEAVING) };
        let arrived = distance_squared(from, self.goal) < 1.0;
        let look_about = |this: &mut Self, reach: i32| {
            if arrived {
                let near = at(&target);
                let goal = (near.0 + (next(reach * 2) - reach) as f32, near.1 + (next(reach * 2) - reach) as f32);
                this.head_for(from, goal, 0.5);
            }
        };
        match state {
            HOVERING => {
                self.hovering += seconds;
                if self.hovering + self.searching > STAY {
                    return Some(LEAVING);
                }
                if !Self::sees(&target) {
                    self.since_seen += seconds;
                    if self.since_seen > 15.0 {
                        return Some(SEARCHING);
                    }
                }
                look_about(self, 50);
                Some(HOVERING)
            }
            SEARCHING => {
                self.searching += seconds;
                if self.hovering + self.searching > STAY {
                    return Some(LEAVING);
                }
                if Self::sees(&target) {
                    self.since_seen = 0.0;
                    return Some(HOVERING);
                }
                look_about(self, 100);
                Some(SEARCHING)
            }
            _ if distance_squared(from, self.goal) < 4.0 => {
                self.hovering = 0.0;
                self.searching = 0.0;
                self.since_seen = 0.0;
                Some(HOVERING)
            }
            _ => {
                self.head_for(from, at(&target), 0.75);
                Some(ARRIVING)
            }
        }
    }

    /// `updateSound()`.
    fn sound(&mut self, from: (f32, f32)) {
        let players = players();
        let inside = players.len() == 1 && {
            let square = players[0].borrow().current_square_xyz();
            square.is_some_and(|(x, y, z)| {
                look_at_world(|w| {
                    let square = w.cell.as_ref().and_then(|c| c.get_grid_square(x, y, z));
                    square.zip(exterior()).is_some_and(|(s, exterior)| !s.borrow().has(exterior))
                })
            })
        };
        let system = bind_audio::sound_system();
        let mut system = system.borrow_mut();
        if system.sounds.env.sound_disabled {
            return;
        }
        system.with(|_, ctx| {
            if self.instance <= 0 {
                let Some((instance, _)) = event("Helicopter", ctx) else { return };
                self.instance = instance;
                self.volume = None;
            }
            let volume = ctx.sounds.get_or_create_sound("Helicopter", ctx.backend, ctx.media_file_exists)
                .map_or(1.0, |s| pz_sound::game_sounds::user_volume(&ctx.sounds.env, &s.borrow().game_sound));
            if self.volume != Some(volume) {
                self.volume = Some(volume);
                ctx.backend.instance_set_volume(self.instance, volume);
            }
            ctx.backend.instance_set_3d_position(self.instance, from.0, from.1, 200.0);
            let occlusion = if inside { 1.0 } else { 0.0 };
            if self.occlusion != occlusion {
                self.occlusion = occlusion;
                ctx.backend.instance_set_parameter_by_name(self.instance, "Occlusion", occlusion);
            }
            if !self.playing {
                self.playing = true;
                ctx.backend.instance_start(self.instance);
            }
        });
    }
}

/// `IsoFlagType.exterior`.
fn exterior() -> Option<pz_world::sprite::IsoFlagType> {
    let sprites = pz_lua_api::bind_sprites::manager().ok()?;
    let sprites = sprites.try_borrow().ok()?;
    Some(sprites.tables.flag.exterior)
}

/// Whether the zone of a square is of a type.
fn zone_type(grid: Option<&pz_world::IsoMetaGrid>, (x, y, z): (i32, i32, i32), is: impl Fn(&str) -> bool) -> bool {
    grid.is_some_and(|g| g.get_zone_at(x, y, z).is_some_and(|zone| is(&g.zone_defs[zone.0 as usize].zone_type)))
}

/// `IsoGridSquare.isRuralExtraFussy()`: neither a town nor a region with a
/// name of its own.
fn in_the_country((x, y, z): (i32, i32, i32)) -> bool {
    look_at_world(|w| {
        let Some(grid) = w.meta_grid.as_ref() else { return true };
        if zone_type(Some(grid), (x, y, z), |t| matches!(t, "TownZone" | "TownZones" | "TrailerPark")) {
            return false;
        }
        grid.get_zones_at(x, y, 0).iter().map(|zone| &grid.zone_defs[zone.0 as usize])
            .find(|zone| zone.zone_type == "Region")
            .is_none_or(|zone| zone.name == "General")
    })
}

/// What cries far away at this hour; the beasts keep out of the towns during
/// the first weeks.
fn cry(hour: i32, tame: bool, mut roll: impl FnMut(i32) -> i32) -> Option<&'static str> {
    let beast = |name| (!tame).then_some(name);
    if hour > 7 && hour < 21 {
        return match roll(3) {
            0 => Some("MetaDogBark"),
            1 => Some("MetaScream"),
            _ => None,
        };
    }
    match roll(5) {
        0 => Some("MetaDogBark"),
        1 => Some("MetaScream"),
        2 => beast("MetaOwl"),
        3 => beast("MetaWolfHowl"),
        _ => None,
    }
}

/// `new AmbientStreamManager.Ambient(name, x, y, ..)`.
fn play_from_afar(lua: &mut LuaManager, name: &str, (x, y): (f32, f32)) {
    bind_audio::sound_system().borrow_mut().with_world_emitters(|pool, ctx| {
        let emitter = pool.get_free();
        let mut emitter = emitter.borrow_mut();
        emitter.set_pos(x, y, 0.0);
        emitter.play_ambient_sound(name, ctx);
    });
    lua.trigger_event("OnAmbientSound", &[Value::from(name), Value::Num(f64::from(x)), Value::Num(f64::from(y))]);
}

fn thunder(x: i32, y: i32, rumble: bool) {
    let system = bind_audio::sound_system();
    let mut system = system.borrow_mut();
    if system.sounds.env.sound_disabled {
        return;
    }
    let (name, high) = if rumble { ("RumbleThunder", 200.0) } else { ("Thunder", 100.0) };
    system.with(|_, ctx| {
        let Some((instance, volume)) = event(name, ctx) else { return };
        ctx.backend.instance_set_3d_position(instance, x as f32, y as f32, high);
        ctx.backend.instance_set_volume(instance, volume);
        ctx.backend.instance_start(instance);
        ctx.backend.instance_release(instance);
    });
}

impl IsoWorld {
    /// Where the helicopter is, for the other copies.
    pub(crate) fn where_the_helicopter_is(&self) -> Option<(f32, f32)> {
        let h = self.meta_tracker.borrow().helicopter;
        h.active.then_some((h.x, h.y))
    }

    /// Of somebody else's world: where its helicopter is, or that it has gone.
    pub(crate) fn helicopter_is(&mut self, at: Option<(f32, f32)>) {
        let tracker = Rc::clone(&self.meta_tracker);
        let mut tracker = tracker.borrow_mut();
        let Some(at) = at else {
            self.helicopter.leave(&mut tracker);
            return;
        };
        if !tracker.helicopter.active {
            let h = &mut tracker.helicopter;
            (h.active, h.x, h.y) = (true, at.0, at.1);
        }
        self.helicopter.goal = at;
    }

    /// Something far away in the world of who hosts.
    pub(crate) fn far_away(&mut self, lua: &mut LuaManager, name: &str, at: (f32, f32)) {
        play_from_afar(lua, name, at);
    }

    /// What the clock and the sky have made heard since the last frame.
    pub(crate) fn play_far_sounds(&mut self, lua: &mut LuaManager) {
        for sound in bind_climate::take_far_sounds() {
            // The rest of what happens far away is told by who hosts.
            if crate::net::is_guest() && !matches!(sound, FarSound::Thunder { .. }) {
                continue;
            }
            match sound {
                FarSound::Thunder { x, y, rumble } => thunder(x, y, rumble),
                FarSound::Helicopter => {
                    let tracker = Rc::clone(&self.meta_tracker);
                    self.helicopter.come(&mut tracker.borrow_mut());
                }
                FarSound::HelicopterLeaves => {
                    let tracker = Rc::clone(&self.meta_tracker);
                    self.helicopter.leave(&mut tracker.borrow_mut());
                }
                FarSound::GunFire => {
                    let Some(player) = anybody() else { continue };
                    let shot = ["MetaAssaultRifle1", "MetaPistol1", "MetaShotgun1", "MetaPistol2", "MetaPistol3", "MetaShotgun1"]
                        [next(6) as usize];
                    let from = around(at(&player), 500.0);
                    noise(lua, from, 600);
                    play_from_afar(lua, shot, from);
                    crate::net::sky::heard_far(shot, from);
                }
                FarSound::Ambient => {
                    if pz_lua_api::bind_core::shared_core().borrow().is_tutorial().unwrap_or(false) {
                        continue;
                    }
                    let Some(player) = anybody() else { continue };
                    let square = player.borrow().current_square_xyz();
                    let since = pz_lua_api::bind_sandbox::with_current(|o| o.time_since_apo()).unwrap_or(1);
                    let (hour, days) = {
                        let time = bind_climate::shared_game_time();
                        let time = time.borrow();
                        (time.time_of_day.floor() as i32, time.world_age_days_since_begin(since))
                    };
                    let tame = days < 29.0 && square.is_some_and(|at| !in_the_country(at));
                    if let Some(name) = cry(hour, tame, next) {
                        let from = around(at(&player), 1000.0);
                        play_from_afar(lua, name, from);
                        crate::net::sky::heard_far(name, from);
                    }
                }
            }
        }
    }

    /// `Helicopter.update()`.
    pub(crate) fn update_helicopter(&mut self, lua: &mut LuaManager, sim: &FrameSim) {
        let tracker = Rc::clone(&self.meta_tracker);
        let now = tracker.borrow().helicopter;
        if !now.active {
            return;
        }
        let from = (now.x, now.y);
        let heli = &mut self.helicopter;
        if crate::net::is_guest() {
            // Told ten times a second, and heard as if it never jumped.
            let near = (sim.multiplier / 8.0).min(1.0);
            let to = (from.0 + (heli.goal.0 - from.0) * near, from.1 + (heli.goal.1 - from.1) * near);
            {
                let h = &mut tracker.borrow_mut().helicopter;
                (h.x, h.y) = to;
            }
            heli.sound(to);
            overhead(to);
            return;
        }
        if heli.target.is_none() && now.state != LEAVING {
            // It was there when the game was saved.
            heli.target = players().into_iter().next();
            let goal = heli.target.as_ref().map_or(from, at);
            heli.head_for(from, goal, 0.5);
        }
        let thirtieths = sim.multiplier / 1.6;
        let seconds = thirtieths / 30.0;
        let Some(state) = heli.think(now.state, from, seconds) else {
            heli.leave(&mut tracker.borrow_mut());
            return;
        };
        heli.since_noise += seconds;
        let loud = heli.since_noise > heli.next_noise;
        if loud {
            heli.since_noise = 0.0;
            heli.next_noise = next_float(3.0, 15.0);
        }
        let to = (from.0 + heli.step.0 * thirtieths, from.1 + heli.step.1 * thirtieths);
        let past = state != LEAVING && distance_squared(to, heli.goal) > distance_squared(from, heli.goal);
        let to = if past { heli.goal } else { to };
        {
            let h = &mut tracker.borrow_mut().helicopter;
            (h.state, h.x, h.y) = (state, to.0, to.1);
        }
        heli.sound(to);
        if loud {
            noise(lua, from, 500);
        }
        overhead(to);
    }
}

/// The music notices a helicopter near somebody who plays here.
fn overhead(at: (f32, f32)) {
    let scripts = pz_lua_api::bind_registry::shared_script_manager();
    for player in players().iter().filter(|p| alive(p)) {
        let p = player.borrow();
        if distance_squared(at, (p.vars.x, p.vars.y)) <= 2500.0 && !p.has_trait(&scripts, "DEAF").unwrap_or(false) {
            bind_audio::intensity_config().borrow().trigger(Some("HelicopterOverhead"), &p.player.music_intensity_events);
            break;
        }
    }
}

impl Drop for Helicopter {
    fn drop(&mut self) {
        if self.instance > 0 {
            if let Ok(mut system) = bind_audio::sound_system().try_borrow_mut() {
                system.backend.instance_stop(self.instance, true);
                system.backend.instance_release(self.instance);
            }
        }
    }
}

#[cfg(test)]
mod tests;
