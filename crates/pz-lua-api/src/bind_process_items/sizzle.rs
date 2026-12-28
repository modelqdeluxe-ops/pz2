//! What food sounds like on the fire: of all that is frying the same way,
//! only what is nearest is heard (`ItemSoundManager`, `SoundInstanceLimiter`,
//! `Food.updateSound`). And the hiss of a lamp in the hand
//! (`updateEquippedAndActivatedSound`).

use super::turn::{Turn, COOKS};
use crate::bind_character_sim::LuaGameCharacterRef;
use crate::bind_item_container as bags;
use crate::bind_items::as_loot::script;
use crate::item_tooltip::chr::call_or;
use pz_inventory::shared::{outermost_container_of, ItemRef};
use pz_inventory::ItemKind;
use pz_kahlua::{LuaResult, Thread, Value};
use pz_sound::emitter::ParentObject;
use pz_sound::world_emitters::EmitterRef;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Default)]
struct Sounds {
    /// What is on the fire.
    frying: Vec<ItemRef>,
    /// The voice of each sound, what it plays and its "CookingState".
    voices: HashMap<String, Voice>,
    /// The lamps that hiss: whose, which item and the sound.
    lamps: Vec<(i32, i32, f64)>,
}

struct Voice {
    emitter: EmitterRef,
    playing: i64,
    state: i32,
}

thread_local! {
    static SOUNDS: RefCell<Sounds> = RefCell::default();
}

/// `ItemSoundManager.addItem(food)`.
pub(super) fn starts(item: &ItemRef) {
    let sounds = script(item, |s| s.cooking_sound.as_ref().is_some_and(|n| !n.trim().is_empty()));
    if sounds != Some(true) {
        return;
    }
    SOUNDS.with(|s| {
        let mut s = s.borrow_mut();
        if !s.frying.iter().any(|i| Rc::ptr_eq(i, item)) {
            s.frying.push(item.clone());
        }
    });
}

/// The sound `item` makes and where, while it makes any.
fn heard(turn: &mut Turn, t: &mut Thread, item: &ItemRef) -> LuaResult<Option<(String, i32, [f32; 3])>> {
    let state = {
        let Ok(i) = item.try_borrow() else { return Ok(None) };
        let ItemKind::Food(f) = &i.kind else { return Ok(None) };
        if !f.is_cookable || f.frozen || f.heat <= COOKS {
            return Ok(None);
        }
        i32::from(f.cooking_time > f.minutes_to_cook)
    };
    let Some(name) = script(item, |s| s.cooking_sound.clone()).flatten() else { return Ok(None) };
    let Some(outer) = outermost_container_of(item) else { return Ok(None) };
    let fire = bags::parent(&outer);
    let there = call_or(t, &fire, "getObjectIndex", &[], Value::Num(-1.0))?.as_num() != Some(-1.0);
    if !there || turn.heat_of(t, &outer)?.0 <= COOKS {
        return Ok(None);
    }
    let square = call_or(t, &fire, "getSquare", &[], Value::Nil)?;
    let Some((x, y, z)) = crate::bind_world::square_coords(&square) else { return Ok(None) };
    Ok(Some((name, state, [x as f32 + 0.5, y as f32 + 0.5, z as f32])))
}

fn to_the_players([x, y, z]: [f32; 3]) -> f32 {
    let far = |p: LuaGameCharacterRef| {
        let p = p.borrow();
        (p.vars.x - x).powi(2) + (p.vars.y - y).powi(2) + (p.vars.z - z).powi(2)
    };
    (0..4).filter_map(crate::bind_players::player).map(far).fold(f32::MAX, f32::min)
}

pub(super) fn update(turn: &mut Turn, t: &mut Thread) -> LuaResult<()> {
    let frying = SOUNDS.with(|s| std::mem::take(&mut s.borrow_mut().frying));
    let quiet = SOUNDS.with(|s| s.borrow().voices.is_empty());
    if frying.is_empty() && quiet {
        return Ok(());
    }
    let mut still = Vec::new();
    // What frying sounds like and what burning does are heard apart.
    let mut nearest: HashMap<String, (f32, String, i32, [f32; 3])> = HashMap::new();
    for item in frying {
        let Some((name, state, at)) = heard(turn, t, &item)? else { continue };
        still.push(item);
        let group = if state == 1 { format!("{name}Burning") } else { name.clone() };
        let far = to_the_players(at);
        if nearest.get(&group).map_or(true, |n| far < n.0) {
            nearest.insert(group, (far, name, state, at));
        }
    }
    let system = crate::bind_audio::sound_system();
    let Ok(mut system) = system.try_borrow_mut() else { return Ok(()) };
    SOUNDS.with(|s| {
        let s = &mut *s.borrow_mut();
        // Any that started meanwhile are kept.
        s.frying.splice(0..0, still);
        system.with_world_emitters(|pool, ctx| {
            for (group, (_, name, state, [x, y, z])) in &nearest {
                let voice = s.voices.entry(group.clone()).or_insert_with(|| {
                    let emitter = pool.get_free();
                    pool.take_ownership(&emitter);
                    Voice { emitter, playing: 0, state: -1 }
                });
                let mut e = voice.emitter.borrow_mut();
                e.set_pos(*x, *y, *z);
                if voice.playing == 0 || !e.is_playing(voice.playing) {
                    voice.playing = e.play_sound_impl(name, ParentObject::None, ctx);
                    voice.state = -1;
                }
                if voice.state != *state {
                    voice.state = *state;
                    e.set_parameter_value_by_name(voice.playing, "CookingState", *state as f32, ctx);
                }
                e.tick(ctx);
            }
            s.voices.retain(|group, voice| {
                let on = nearest.contains_key(group);
                if !on {
                    voice.emitter.borrow_mut().stop_all(ctx);
                    pool.return_ownership(voice.emitter.clone());
                }
                on
            });
        });
    });
    Ok(())
}

/// Starts and stops the hiss of the lamps player `n` has lit in the hands.
pub(super) fn lamps(t: &mut Thread, n: i32, player: &Value, lit: &[(i32, String)]) -> LuaResult<()> {
    let mut known = SOUNDS.with(|s| s.borrow().lamps.clone());
    if lit.is_empty() && !known.iter().any(|l| l.0 == n) {
        return Ok(());
    }
    let voice = call_or(t, player, "getEmitter", &[], Value::Nil)?;
    let mut stopped = Vec::new();
    known.retain(|&(whose, item, sound)| {
        let on = whose != n || lit.iter().any(|(id, _)| *id == item);
        if !on {
            stopped.push(sound);
        }
        on
    });
    for sound in stopped {
        call_or(t, &voice, "stopOrTriggerSound", &[Value::Num(sound)], Value::Nil)?;
    }
    for (id, name) in lit {
        let at = known.iter().position(|l| l.0 == n && l.1 == *id);
        if let Some(at) = at {
            if call_or(t, &voice, "isPlaying", &[Value::Num(known[at].2)], Value::Bool(true))?.truthy() {
                continue;
            }
            known.remove(at);
        }
        let sound = call_or(t, &voice, "playSound", &[Value::str(name.as_str())], Value::Num(0.0))?;
        known.push((n, *id, sound.as_num().unwrap_or(0.0)));
    }
    SOUNDS.with(|s| s.borrow_mut().lamps = known);
    Ok(())
}

/// With the world goes what was on the fire.
pub(crate) fn reset() {
    let old = SOUNDS.with(|s| std::mem::take(&mut *s.borrow_mut()));
    if !old.voices.is_empty() {
        if let Ok(mut system) = crate::bind_audio::sound_system().try_borrow_mut() {
            system.with_world_emitters(|pool, ctx| {
                for voice in old.voices.values() {
                    voice.emitter.borrow_mut().stop_all(ctx);
                    pool.return_ownership(voice.emitter.clone());
                }
            });
        }
    }
}
