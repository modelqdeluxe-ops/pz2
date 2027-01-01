//! The sounds of the vehicles near the players (`VehicleSounds`): the
//! running engine, the horn, the reverse beeper, the siren, the alarm and
//! the chime of an open door last as long as the state they belong to, with
//! the FMOD parameters of their vehicle; so do the hand brake and the rain
//! on the roof. The rest is played once when it happens.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use pz_lua_api::bind_audio::sound_system;
use pz_sound::emitter::ParentObject;
use pz_sound::params::FmodParameter;
use pz_sound::world_emitters::EmitterRef;
use pz_vehicles::engine::EngineState;
use pz_vehicles::{BaseVehicle, VehicleRef};

/// How far from every player each lasting sound is still played, and how
/// far the rain on the roof starts.
const HEARD: [f32; LOOPS] = [200.0, 500.0, 150.0, 500.0, 500.0, 50.0, 200.0];
const RAIN_HEARD: f32 = 20.0;
const RAIN: &str = "VehicleAmbiance";
/// The seconds before the rain on a roof, and any other lasting sound, is
/// asked for again when it does not play.
const RAIN_REST: f32 = 2.0;
const SOUND_REST: f32 = 0.1;
/// The seconds between two noises of a horn, for the zombies.
const HORN_EVERY: f32 = 1.0;

/// The parameters of a vehicle's sounds, in order.
const PARAMETERS: [&str; 10] = [
    "VehicleBrake",
    "VehicleEngineCondition",
    "VehicleGear",
    "VehicleLoad",
    "VehicleRoadMaterial",
    "VehicleRPM",
    "VehicleSkid",
    "VehicleSpeed",
    "VehicleSteer",
    "VehicleTireMissing",
];

/// The lasting sounds, in order: the engine, the horn, the beeper, the
/// siren, the alarm, the door and the plants it drives through.
const LOOPS: usize = 7;
const ENGINE: usize = 0;
const PLANTS: usize = 6;

type Values = Rc<Cell<[f32; PARAMETERS.len()]>>;

struct Playing {
    emitter: EmitterRef,
    values: Values,
    /// The name and the handle of each lasting sound.
    loops: [(Option<String>, i64); LOOPS],
    /// Whether the hand brake is on, and its sound.
    hand_brake: (bool, i64),
    horn: f32,
    /// How long until what does not play is asked for again: each lasting
    /// sound and the rain. Of each only the few nearest play at once (two
    /// engines, four wet roofs), and the others asked in every frame.
    rest: [f32; LOOPS + 1],
    seen: bool,
}

/// What a vehicle sounds like once: what stops for it, and what plays.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Once {
    pub stops: Option<String>,
    pub plays: Option<String>,
    /// The music's event if zombies are after who is inside.
    pub music: Option<&'static str>,
}

/// What of the world the vehicles sound like.
pub struct Around<'a> {
    /// How hard it rains or snows.
    pub rain: f32,
    pub indoors: &'a dyn Fn((i32, i32, i32)) -> bool,
    /// `ParameterVehicleRoadMaterial.getMaterial`.
    pub ground: &'a dyn Fn((i32, i32, i32)) -> u8,
}

/// One emitter for every vehicle that sounds.
#[derive(Default)]
pub struct VehicleSounds {
    playing: HashMap<i16, Playing>,
}

/// `VehicleSkid`: the original takes the least of nothing and what each wheel
/// grips, so it never moves from here, and the brakes screech whenever they
/// are used at speed.
const SKID: f32 = 1.0;

/// `VehicleRPM`: idling is always at 800, however fast this engine idles.
fn rpm(engine_speed: f32, idle: f32) -> f32 {
    let speed = engine_speed.clamp(0.0, 7000.0);
    let idle = (idle * 1.1).clamp(1.0, 6999.0);
    let v = if speed < idle { speed / idle * 800.0 } else { 800.0 + (speed - idle) / (7000.0 - idle) * 6200.0 };
    (v / 50.0).ceil() * 50.0
}

pub(super) fn values(v: &BaseVehicle, before: &[f32; PARAMETERS.len()], around: &Around) -> [f32; PARAMETERS.len()] {
    let st = v.st();
    let pedals = st.ctrl.as_ref().map_or((false, false), |c| (c.is_gas || c.is_gas_r, c.is_break));
    let gear = st.transmission_number.index() as f32 + 1.0;
    let place = st.current;
    let mut turned = 0.0f32;
    let script = v.script();
    let script = script.as_ref().map(|s| s.borrow());
    let wheels = script.as_ref().map_or(0, |s| s.wheel_count());
    for w in st.wheel_info.iter().take(wheels) {
        turned = turned.max(w.steering.abs());
    }
    drop(st);
    let missing = script.as_ref().is_some_and(|s| {
        (0..s.wheel_count()).any(|i| {
            let id = format!("Tire{}", s.wheel(i).id.as_deref().unwrap_or_default());
            !v.part_by_id(&id).is_some_and(|p| p.has_item())
        })
    });
    let running = v.is_engine_running();
    [
        f32::from(pedals.1),
        v.engine_condition().clamp(0, 100) as f32,
        gear,
        f32::from(pedals.0),
        match place {
            Some(at) if running => f32::from((around.ground)(at)),
            _ if running => 0.0,
            _ => before[4],
        },
        rpm(v.engine_speed() as f32, script.as_ref().map_or(750.0, |s| s.engine_idle_speed())),
        SKID,
        v.current_absolute_speed_kmh().floor(),
        if running { (turned.clamp(0.0, 1.0) * 100.0).floor() / 100.0 } else { 0.0 },
        f32::from(missing),
    ]
}

/// `isDoorAlarmSounding`: somebody's door is open with the engine on.
fn a_door_is_open(v: &BaseVehicle) -> bool {
    (0..v.max_passengers()).filter_map(|seat| v.passenger_door(seat)).any(|door| {
        !door.is_inventory_item_uninstalled() && door.st().door.is_some_and(|d| d.open)
    })
}

/// What each lasting sound of the vehicle plays now, this far from who hears
/// best.
fn loops(v: &BaseVehicle, away: f32) -> [Option<String>; LOOPS] {
    let script = v.script();
    let Some(script) = script.as_ref() else { return Default::default() };
    let s = script.borrow();
    let sounds = s.sounds();
    let st = v.st();
    let (horn, back, siren, alarm, scrapes) =
        (st.sound_horn_on, st.sound_back_move_on, st.lightbar_siren_mode, st.alarm.sound_on, st.hitting_plant);
    drop(st);
    let powered = v.battery_charge() > 0.0;
    let siren = (siren > 0 && powered && !v.siren_shutoff_time_expired())
        .then(|| match siren {
            1 => s.lightbar().sound_siren0.clone(),
            2 => s.lightbar().sound_siren1.clone(),
            _ => s.lightbar().sound_siren2.clone(),
        });
    let running = v.is_engine_running();
    // Starting is the beginning of the engine's own sound, in most.
    let sounding = running || v.engine_state() == EngineState::StartingSuccess && is_the_engine(v, sounds.engine_start.as_deref());
    // A script without one of them says "".
    let wanted = [
        sounding.then(|| engine_name(sounds)),
        (horn && sounds.horn_enable).then(|| sounds.horn.clone()).flatten(),
        (back && sounds.back_signal_enable).then(|| sounds.back_signal.clone()).flatten(),
        siren,
        (alarm && powered).then(|| v.chosen_alarm_sound()).flatten(),
        (running && away < HEARD[5] && a_door_is_open(v)).then(|| "VehicleDoorAlarm".into()),
        (scrapes && running).then(|| "VehicleScrapePastPlant".into()),
    ];
    let mut reach = HEARD.iter();
    wanted.map(|name| name.filter(|n| *reach.next().unwrap_or(&0.0) > away && !n.is_empty()))
}

fn engine_name(sounds: &pz_scripts::objects::vehicles::Sounds) -> String {
    sounds.engine.clone().unwrap_or_else(|| "VehicleEngineDefault".into())
}

/// `isCombinedWithEngineSound`: the engine's sound has this one in it.
fn is_the_engine(v: &BaseVehicle, name: Option<&str>) -> bool {
    name.is_some_and(|n| !n.trim().is_empty() && v.script().is_some_and(|s| engine_name(s.borrow().sounds()) == n))
}

impl VehicleSounds {
    /// Starts, moves and stops the lasting sounds, and plays those of
    /// `once`. `ears`: where the players are. Answers which vehicles make a
    /// noise with the horn now.
    pub fn update(&mut self, vehicles: &[VehicleRef], ears: &[(f32, f32)], once: Vec<(i16, Once)>, around: &Around, seconds: f32) -> Vec<VehicleRef> {
        let mut noises = Vec::new();
        for p in self.playing.values_mut() {
            p.seen = false;
        }
        let sound = sound_system();
        let Ok(mut sound) = sound.try_borrow_mut() else { return noises };
        for v in vehicles {
            let known = self.playing.contains_key(&v.id());
            let away = ears.iter().map(|e| (v.x() - e.0).hypot(v.y() - e.1)).fold(f32::MAX, f32::min);
            let st = v.st();
            let quiet = !st.sound_horn_on && !st.sound_back_move_on && st.lightbar_siren_mode == 0 && !st.alarm.sound_on;
            let place = st.current;
            drop(st);
            let mut once = once.iter().filter(|o| o.0 == v.id()).map(|o| &o.1).peekable();
            let wet = around.rain > 0.0 && (known || away < RAIN_HEARD) && !place.is_some_and(around.indoors);
            // A parked car costs nothing.
            if !known && quiet && !wet && once.peek().is_none() && v.engine_state() == EngineState::Idle {
                continue;
            }
            let wanted = loops(v, away);
            if !known && !wet && once.peek().is_none() && wanted.iter().all(Option::is_none) {
                continue;
            }
            let p = self.playing.entry(v.id()).or_insert_with(|| {
                let shared: Values = Default::default();
                let emitter = sound.with_world_emitters(|pool, ctx| {
                    let e = pool.get_free();
                    pool.take_ownership(&e);
                    let mut em = e.borrow_mut();
                    for (i, name) in PARAMETERS.iter().enumerate() {
                        let description = ctx.backend.parameter_description(name);
                        let shared = shared.clone();
                        em.add_parameter(FmodParameter::local(name, description, Box::new(move || shared.get()[i])));
                    }
                    drop(em);
                    e
                });
                Playing { emitter, values: shared, loops: Default::default(), hand_brake: (false, 0), horn: 0.0, rest: [0.0; LOOPS + 1], seen: true }
            });
            p.values.set(values(v, &p.values.get(), around));
            p.rest.iter_mut().for_each(|r| *r -= seconds);
            if wanted[1].is_some() {
                p.horn -= seconds;
                if p.horn <= 0.0 {
                    p.horn = HORN_EVERY;
                    noises.push(v.clone());
                }
            } else {
                p.horn = 0.0;
            }
            let braked = v.is_engine_running() && v.driver().is_some() && v.st().ctrl.as_ref().is_some_and(|c| c.client_controls.brake);
            sound.with_world_emitters(|_, ctx| {
                let mut e = p.emitter.borrow_mut();
                e.set_pos(v.x(), v.y(), v.z());
                for one in once {
                    if let Some(name) = &one.stops { e.stop_sound_by_name(name, ctx); }
                    if let Some(name) = &one.plays { e.play_sound_impl(name, ParentObject::None, ctx); }
                }
                for (n, (slot, want)) in p.loops.iter_mut().zip(wanted).enumerate() {
                    if slot.0 != want {
                        match std::mem::take(&mut slot.1) {
                            0 => {}
                            // Turning it off is the end of its own sound.
                            old if n == ENGINE && e.has_sustain_points(old, ctx.sounds) => e.trigger_cue(old, ctx),
                            old if n == PLANTS => e.stop_or_trigger_sound(old, ctx),
                            old => {
                                e.stop_sound(old, ctx);
                            }
                        }
                        slot.0 = want;
                        p.rest[n] = 0.0;
                    }
                    if let Some(name) = &slot.0 {
                        if (slot.1 == 0 || !e.is_playing(slot.1)) && p.rest[n] <= 0.0 {
                            slot.1 = e.play_sound_looped_impl(name, ctx);
                            p.rest[n] = SOUND_REST;
                        }
                    }
                }
                if braked != p.hand_brake.0 {
                    if braked {
                        if !e.is_playing(p.hand_brake.1) { p.hand_brake.1 = e.play_sound_impl(&hand_brake(v), ParentObject::None, ctx); }
                    } else if e.is_playing(p.hand_brake.1) {
                        e.stop_or_trigger_sound(std::mem::take(&mut p.hand_brake.1), ctx);
                    }
                    p.hand_brake.0 = braked;
                }
                match e.is_playing_name(RAIN) {
                    true if !wet => e.stop_or_trigger_sound_by_name(RAIN, ctx),
                    false if wet && away < RAIN_HEARD && p.rest[LOOPS] <= 0.0 => {
                        e.play_ambient_looped_impl(RAIN, ctx);
                        p.rest[LOOPS] = RAIN_REST;
                    }
                    _ => {}
                }
                e.tick(ctx);
                // Until the last of it has been heard.
                p.seen = !e.is_empty() || p.loops.iter().any(|l| l.0.is_some());
            });
        }
        // Silent, gone or far away.
        self.playing.retain(|_, p| {
            if !p.seen {
                sound.with_world_emitters(|pool, ctx| {
                    p.emitter.borrow_mut().stop_all(ctx);
                    pool.return_ownership(p.emitter.clone());
                });
            }
            p.seen
        });
        noises
    }

    /// Stops everything (`IngameState.exit`).
    pub fn stop(&mut self) {
        self.update(&[], &[], Vec::new(), &Around { rain: 0.0, indoors: &|_| false, ground: &|_| 0 }, 0.0);
    }

    #[cfg(test)]
    pub fn playing_on(&self, vehicle: i16) -> Vec<String> {
        self.playing.get(&vehicle).map_or(Vec::new(), |p| p.loops.iter().filter_map(|l| l.0.clone()).collect())
    }
}

fn hand_brake(v: &BaseVehicle) -> String {
    v.script().and_then(|s| s.borrow().sounds().hand_brake.clone()).unwrap_or_else(|| "VehicleHandBrake".into())
}

/// What an engine sounds like when it changes to another state
/// (`onEngineStateChanged`): `engineSound` and what happened to it. What the
/// engine's own sound has already is not played again.
pub fn engine(v: &BaseVehicle, what: &str) -> Option<Once> {
    let what = what.strip_prefix("engineSound ")?;
    let script = v.script();
    let script = script.as_ref().map(|s| s.borrow());
    let of = |f: fn(&pz_scripts::objects::vehicles::Sounds) -> &Option<String>, usual: &str| {
        script.as_ref().and_then(|s| f(s.sounds()).clone()).unwrap_or_else(|| usual.to_string())
    };
    let fail = of(|s| &s.ignition_fail, "VehicleFailingToStart");
    let fails = Some("VehicleFailsToStartWithZombiesTargeting");
    let again = |name: String| Once { stops: Some(name.clone()), plays: Some(name), music: fails };
    let unless_its_own = |name: String| (!is_the_engine(v, Some(&name))).then_some(name);
    Some(match what {
        "start" => Once { stops: Some(fail), plays: unless_its_own(of(|s| &s.engine_start, "VehicleStarted")), music: Some("VehicleStartsWithZombiesTargeting") },
        "turnOff" => Once { stops: None, plays: unless_its_own(of(|s| &s.engine_turn_off, "VehicleTurnedOff")), music: None },
        "outOfGas" => Once { stops: None, plays: Some("VehicleRunningOutOfGas".into()), music: fails },
        "broken" => Once { stops: None, plays: Some("VehicleEngineFailureDamage".into()), music: fails },
        "fail outOfGas" => again("VehicleRunningOutOfGas".into()),
        "fail broken" => again("VehicleEngineFailureDamage".into()),
        "fail noPower" => again(of(|s| &s.ignition_fail_no_power, "VehicleIgnitionFailDefault")),
        _ => again(fail),
    })
}

/// The name of a sound that something else of the vehicle makes once.
pub fn once(what: &str) -> Option<&str> {
    match what {
        "VehicleWindowSmash" => Some(what),
        _ => what.strip_prefix("playSound "),
    }
}

#[cfg(test)]
mod tests {
    use super::rpm;

    #[test]
    fn every_engine_idles_at_the_same_parameter() {
        assert_eq!(rpm(0.0, 750.0), 0.0);
        assert_eq!(rpm(825.0, 750.0), 800.0);
        assert_eq!(rpm(1100.0, 1000.0), 800.0);
        assert_eq!(rpm(7000.0, 750.0), 7000.0);
        assert!(rpm(3000.0, 750.0) > rpm(2000.0, 750.0));
    }
}
