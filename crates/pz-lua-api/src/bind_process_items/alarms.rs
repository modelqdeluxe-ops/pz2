//! The clocks that wake people: `AlarmClock.update`,
//! `AlarmClockClothing.update` and their `updateSound`.

use super::turn::Then;
use crate::bind_items::{as_loot::script, item_value};
use crate::item_tooltip::chr::call_or;
use pz_characters::character::context::WorldSoundRequest;
use pz_inventory::alarm::{alarm, alarm_mut, AlarmTime};
use pz_inventory::shared::ItemRef;
use pz_inventory::ItemClass;
use pz_kahlua::{LuaResult, Thread, Value};
use pz_sound::emitter::ParentObject;
use pz_sound::world_emitters::EmitterRef;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Minutes of a day.
const DAY: i32 = 24 * 60;
/// A clock stops being heard when it is this far from everybody: where it
/// was may not be loaded any more.
const FAR: f32 = 150.0;

struct Ringing {
    item: ItemRef,
    emitter: EmitterRef,
    playing: i64,
}

thread_local! {
    static RINGING: RefCell<Vec<Ringing>> = const { RefCell::new(Vec::new()) };
    /// The minute of the day of the pass before and of this one.
    static MINUTES: Cell<(i32, i32)> = const { Cell::new((-1, -1)) };
}

/// A new pass, at this time.
pub(super) fn at(hour: i32, minute: i32) {
    let now = hour * 60 + minute;
    MINUTES.with(|m| m.set((m.get().1, now)));
}

/// Whether the time of a clock set for `alarm` has come since the pass
/// before. While everybody sleeps, more than a minute may go by.
fn has_come(alarm: i32, before: i32, now: i32) -> bool {
    let went_by = (now - before).rem_euclid(DAY);
    alarm == now || before >= 0 && went_by < 60 && (now - alarm).rem_euclid(DAY) < went_by
}

/// `getAlarmSquare()`.
fn square_of(t: &mut Thread, item: &ItemRef) -> LuaResult<Option<(i32, i32, i32)>> {
    let square = call_or(t, &item_value(item), "getAlarmSquare", &[], Value::Nil)?;
    Ok(crate::bind_world::square_coords(&square))
}

pub(super) fn update(t: &mut Thread, item: &ItemRef) -> LuaResult<Then> {
    let (before, now) = MINUTES.get();
    let (set_for, ringing) = {
        let Ok(i) = item.try_borrow() else { return Ok(Then::Stays) };
        let Some(a) = alarm(&i).filter(|a| a.alarm_set) else { return Ok(Then::Done) };
        (a.alarm_hour * 60 + a.alarm_minutes, a.is_ringing())
    };
    let come = has_come(set_for, before, now);
    let at = if come { set_for } else { now };
    let square = if come || ringing { square_of(t, item)? } else { None };
    let time = AlarmTime {
        hour: at / 60,
        minutes: at % 60,
        world_age_hours: crate::bind_climate::shared_game_time().borrow().world_age_hours(),
        multiplayer: false,
        server: false,
        client: false,
    };
    let does = {
        let Ok(mut i) = item.try_borrow_mut() else { return Ok(Then::Stays) };
        let Some(a) = alarm_mut(&mut i) else { return Ok(Then::Done) };
        a.update(&time, square.is_some())
    };
    let Some((x, y, z)) = square else { return Ok(Then::Stays) };
    if does.world_sound {
        let request = WorldSoundRequest {
            source: None,
            x,
            y,
            z,
            radius: radius_of(item),
            volume: 3,
            stress_humans: false,
            zombie_ignore_dist: 0.0,
            stress_mod: 1.0,
        };
        crate::bind_zombie::emit_world_sound(t, request, Value::Nil, crate::bind_zombie::NoiseKind::Repeating)?;
    }
    if does.item_sound {
        rings(item);
    }
    Ok(Then::Stays)
}

fn radius_of(item: &ItemRef) -> i32 {
    script(item, |s| s.sound_radius).unwrap_or(0)
}

/// `ItemSoundManager.addItem(clock)`.
fn rings(item: &ItemRef) {
    RINGING.with(|r| {
        if r.borrow().iter().any(|r| Rc::ptr_eq(&r.item, item)) {
            return;
        }
        let system = crate::bind_audio::sound_system();
        let Ok(mut system) = system.try_borrow_mut() else { return };
        let emitter = system.with_world_emitters(|pool, _| {
            let emitter = pool.get_free();
            pool.take_ownership(&emitter);
            emitter
        });
        r.borrow_mut().push(Ringing { item: item.clone(), emitter, playing: 0 });
    });
}

/// `updateSound` of those that ring, and `wakeUpPlayers`. One that does not
/// any more is let go.
pub(super) fn sound(t: &mut Thread) -> LuaResult<()> {
    let ringing = RINGING.with(|r| std::mem::take(&mut *r.borrow_mut()));
    for mut one in ringing {
        let on = one.item.try_borrow().map_or(true, |i| alarm(&i).is_some_and(|a| a.is_ringing()));
        let square = square_of(t, &one.item)?;
        let near = square.is_some_and(|(x, y, _)| to_the_players(x, y) < FAR);
        let system = crate::bind_audio::sound_system();
        let Ok(mut system) = system.try_borrow_mut() else {
            RINGING.with(|r| r.borrow_mut().push(one));
            continue;
        };
        let Some((x, y, z)) = square.filter(|_| on && near) else {
            system.with_world_emitters(|pool, ctx| {
                one.emitter.borrow_mut().stop_all(ctx);
                pool.return_ownership(one.emitter.clone());
            });
            // Only the ones that are not worn have a sound for that.
            let stands = one.item.try_borrow().is_ok_and(|i| i.template.class == ItemClass::AlarmClock);
            if let Some((x, y, z)) = square.filter(|_| near && stands) {
                system.play_world_clip("AlarmClockRingingStop", middle(x, y, z), true);
            }
            continue;
        };
        let name = script(&one.item, |s| s.alarm_sound.clone()).flatten();
        let name = name.filter(|n| !n.is_empty()).unwrap_or_else(|| "AlarmClockLoop".into());
        system.with_world_emitters(|_, ctx| {
            let mut e = one.emitter.borrow_mut();
            let [x, y, z] = middle(x, y, z);
            e.set_pos(x, y, z);
            if one.playing == 0 || !e.is_playing(one.playing) {
                one.playing = e.play_sound_impl(&name, ParentObject::None, ctx);
            }
            e.tick(ctx);
        });
        drop(system);
        wake(t, (x, y, z), radius_of(&one.item) as f32)?;
        RINGING.with(|r| r.borrow_mut().push(one));
    }
    Ok(())
}

fn middle(x: i32, y: i32, z: i32) -> [f32; 3] {
    [x as f32 + 0.5, y as f32 + 0.5, z as f32]
}

/// Those that play in this copy.
fn players() -> impl Iterator<Item = crate::bind_character_sim::LuaGameCharacterRef> {
    (0..4).filter_map(crate::bind_players::player).filter(|p| !p.borrow().player.elsewhere)
}

fn to_the_players(x: i32, y: i32) -> f32 {
    let far = |p: crate::bind_character_sim::LuaGameCharacterRef| {
        let p = p.borrow();
        (p.vars.x - x as f32).hypot(p.vars.y - y as f32)
    };
    players().map(far).fold(f32::MAX, f32::min)
}

/// `wakeUpPlayers(square)`: who sleeps near enough, up to three floors away
/// and is not deaf.
fn wake(t: &mut Thread, (x, y, z): (i32, i32, i32), radius: f32) -> LuaResult<()> {
    for p in players() {
        let (there, asleep) = {
            let p = p.borrow();
            (p.path.current_square, p.asleep && !p.is_dead())
        };
        let Some((px, py, pz)) = there.filter(|_| asleep) else { continue };
        if !(z - 3..z + 3).contains(&pz) {
            continue;
        }
        let me = crate::bind_character_sim::character_value(&p);
        let hears = {
            let sm = crate::bind_registry::shared_script_manager();
            let p = p.borrow();
            let has = |name: &str| p.has_trait(&sm, name).unwrap_or(false);
            // `getHearDistanceModifier()`.
            let hard = if has("HARD_OF_HEARING") { 4.5 } else { 1.0 } * p.worn_items_hearing_multiplier();
            let far = ((x - px).pow(2) + (y - py).pow(2)) as f32 * hard * hard;
            !has("DEAF") && far <= radius * radius
        };
        if hears {
            call_or(t, &me, "forceAwake", &[], Value::Nil)?;
        }
    }
    Ok(())
}

/// With the world goes what was ringing.
pub(crate) fn reset() {
    MINUTES.set((-1, -1));
    let old = RINGING.with(|r| std::mem::take(&mut *r.borrow_mut()));
    if old.is_empty() {
        return;
    }
    if let Ok(mut system) = crate::bind_audio::sound_system().try_borrow_mut() {
        system.with_world_emitters(|pool, ctx| {
            for one in &old {
                one.emitter.borrow_mut().stop_all(ctx);
                pool.return_ownership(one.emitter.clone());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::has_come;

    #[test]
    fn the_time_of_a_clock_is_not_slept_through() {
        assert!(has_come(450, 449, 450));
        assert!(has_come(450, 450, 450));
        // Two minutes at once, and round midnight.
        assert!(has_come(450, 449, 451));
        assert!(has_come(0, 1439, 1));
        assert!(!has_come(450, 450, 451));
        assert!(!has_come(450, 451, 452));
        // The first pass, and a clock that was put right by hours.
        assert!(!has_come(450, -1, 451));
        assert!(!has_come(450, 300, 600));
    }
}
