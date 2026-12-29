//! `IsoGameCharacter.Eat(item, percentage, useUtensil)` and the character's
//! sound emitter (`getEmitter`, `playSound`, `stopOrTriggerSound`) that
//! `ISEatFoodAction` plays its eating sound on.
//!
//! `Eat` splits the original in two: the character's stat, nutrition and
//! sickness changes are [`GameCharacter::eat_food`]; this file then calls
//! the food's `OnEat` function and uses the food up (or scales its values by
//! what is left), as the original does after `JustAteFood`.
//!
//! Character sounds retain their own emitter, which follows the character
//! on the world's emitter clock and stops when the owner leaves the world.

pub mod elsewhere;
mod footsteps;
pub mod player_sounds;

pub use footsteps::{road_material, step_parameters};

use crate::bind_character_sim::{character_value, chr_of, with_ctx, LuaGameCharacterRef, ISO_GAME_CHARACTER_CLASS};
use crate::bind_characters::shared_characters;
use crate::bind_items::{item_arg, item_env};
use crate::expose::{bool_arg, expose_class, num_arg, str_arg, with_this};
use pz_kahlua::value::LuaObject;
use pz_kahlua::{LuaResult, NativeCall, Thread, Value};
use pz_sound::world_emitters::EmitterRef;
use std::any::Any;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

const BASE_EMITTER_CLASS: &str = "zombie.characters.BaseCharacterSoundEmitter";
const EMITTER_CLASS: &str = "zombie.characters.CharacterSoundEmitter";

/// A character's sound emitter.
struct CharacterEmitterObject(LuaGameCharacterRef);

impl LuaObject for CharacterEmitterObject {
    fn class_name(&self) -> &str {
        EMITTER_CLASS
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(crate) use player_sounds::{burst_goes_on, shot, start_burst};

struct CharacterAudio {
    owner: Weak<RefCell<crate::bind_character_sim::LuaGameCharacter>>,
    emitter: EmitterRef,
    footsteps: EmitterRef,
    steps: [i64; 2],
    handle: Weak<CharacterEmitterObject>,
}

thread_local! {
    static EMITTERS: RefCell<Vec<CharacterAudio>> = const { RefCell::new(Vec::new()) };
}

/// The extra emitter of CharacterSoundEmitter, independent of the world pool.
fn with_audio<R>(chr: &LuaGameCharacterRef, f: impl FnOnce(&mut CharacterAudio) -> R) -> R {
    EMITTERS.with(|all| {
        let mut all = all.borrow_mut();
        if let Some(entry) = all.iter_mut().find(|a| std::ptr::eq(a.owner.as_ptr(), Rc::as_ptr(chr))) {
            return f(entry);
        }
        let sound = crate::bind_audio::sound_system();
        let system = sound.borrow();
        let emitter = system.world_emitters.new_emitter();
        let footsteps = system.world_emitters.new_emitter();
        drop(system);
        emitter.borrow_mut().emitter_type = pz_sound::emitter::EmitterType::Extra;
        let actor = chr.borrow();
        let parent = if actor.is_player() { pz_sound::emitter::ParentObject::Player { local: actor.in_players } }
            else { pz_sound::emitter::ParentObject::MovingObject };
        drop(actor);
        footsteps.borrow_mut().parent = parent.clone();
        emitter.borrow_mut().parent = parent;
        all.push(CharacterAudio { owner: Rc::downgrade(chr), emitter, footsteps, steps: [0; 2], handle: Weak::new() });
        f(all.last_mut().unwrap())
    })
}

pub fn update_emitters(due: bool) {
    EMITTERS.with(|all| {
        crate::bind_audio::sound_system().borrow_mut().with_world_emitters(|_, ctx| {
            all.borrow_mut().retain(|a| {
                let owner = a.owner.upgrade();
                for emitter in [&a.emitter, &a.footsteps] {
                    let mut e = emitter.borrow_mut();
                    if let Some(owner) = &owner {
                        if !e.is_empty() && (due || e.has_sounds_to_start()) {
                            let actor = owner.borrow();
                            e.set_pos(actor.vars.x, actor.vars.y, actor.vars.z);
                            drop(actor);
                            e.tick(ctx);
                        }
                    } else {
                        e.stop_all(ctx);
                    }
                }
                owner.is_some()
            });
        });
    });
}

pub fn reset_emitters() {
    player_sounds::reset();
    let retired = EMITTERS.with(|all| all.take());
    crate::bind_audio::sound_system().borrow_mut().with_world_emitters(|_, ctx| {
        for entry in &retired {
            for e in [&entry.emitter, &entry.footsteps] { e.borrow_mut().stop_all(ctx); }
        }
    });
}

fn emitter_chr(c: &NativeCall<'_>) -> LuaResult<LuaGameCharacterRef> {
    with_this::<CharacterEmitterObject, _>(c, |o| o.0.clone())
}

/// `f` on the character's emitter, ticked afterwards.
fn with_emitter<R>(
    chr: &LuaGameCharacterRef,
    f: impl FnOnce(&mut pz_sound::emitter::FmodSoundEmitter, &mut pz_sound::emitter::Ctx) -> R,
) -> R {
    let emitter = with_audio(chr, |a| a.emitter.clone());
    crate::bind_audio::sound_system().borrow_mut().with_world_emitters(|_, ctx| {
        let mut e = emitter.borrow_mut();
        let r = f(&mut e, ctx);
        e.tick(ctx);
        r
    })
}

fn for_emitters(chr: &LuaGameCharacterRef,
    mut f: impl FnMut(&mut pz_sound::emitter::FmodSoundEmitter, &mut pz_sound::emitter::Ctx)) {
    let emitters = with_audio(chr, |a| [a.emitter.clone(), a.footsteps.clone()]);
    crate::bind_audio::sound_system().borrow_mut().with_world_emitters(|_, ctx| {
        for e in emitters { f(&mut e.borrow_mut(), ctx); }
    });
}

/// `getEmitter().playSound(name)`: a handle, 0 when the sound is unknown.
pub fn play(chr: &LuaGameCharacterRef, name: &str) -> i64 {
    let (x, y, z) = {
        let c = chr.borrow();
        if c.is_ghost_mode(&*crate::bind_character_sim::current_sim_context())
            && !pz_core::debug::debug_options().borrow().get_boolean("Character.Debug.PlaySoundWhenInvisible") {
            return 0;
        }
        (c.vars.x, c.vars.y, c.vars.z)
    };
    with_emitter(chr, |e, ctx| {
        e.set_pos(x, y, z);
        e.play_sound(name, ctx)
    })
}

/// Apply the character-owned audio events after releasing the simulation's
/// mutable character and world borrows.
pub fn apply_audio_event(chr: &LuaGameCharacterRef, event: &pz_characters::character::SimEvent) -> LuaResult<bool> {
    use pz_characters::character::SimEvent;
    match event {
        SimEvent::PlayerFootstep => footsteps::play(chr, "HumanFootstepsCombined")?,
        SimEvent::PlaySound(name) | SimEvent::EmitterPlaySound(name) => { play(chr, name); }
        SimEvent::JumpScare => {
            let loud = crate::bind_core::shared_core().try_borrow().map_or(10, |c| c.get_option_jump_scare_volume());
            let sound = play(chr, "ZombieSurprisedPlayer");
            with_emitter(chr, |e, _| e.set_volume(sound, loud as f32 / 10.0));
        }
        SimEvent::PlayerVoiceSound(name) => { voice(chr, name); }
        SimEvent::PlayerVoiceSoundNamed(name) => { voice(chr, name); }
        SimEvent::StopSoundNamed(name) => {
            for_emitters(chr, |e, ctx| e.stop_or_trigger_sound_by_name(name, ctx));
        }
        SimEvent::PlayerVoiceSoundAnew(name) => {
            stop_voice(chr, name);
            voice(chr, name);
        }
        SimEvent::StopPlayerVoiceSound(name) => stop_voice(chr, name),
        SimEvent::StopSound(name) => {
            for_emitters(chr, |e, ctx| e.stop_or_trigger_sound_by_name(name, ctx));
        }
        SimEvent::ObstacleSound { name, parameter, value, movement_speed } => {
            let actor = chr.borrow();
            if actor.is_player() && actor.vars.remote && actor.is_ghost_mode(&*crate::bind_character_sim::current_sim_context()) {
                return Ok(true);
            }
            let (x, y, z) = (actor.vars.x, actor.vars.y, actor.vars.z);
            let speed = actor.player.sound_movement_speed;
            drop(actor);
            with_emitter(chr, |e, ctx| {
                e.set_pos(x, y, z);
                let h = e.play_sound_impl(name, pz_sound::emitter::ParentObject::None, ctx);
                e.set_parameter_value_by_name(h, parameter, *value, ctx);
                if *movement_speed { e.set_parameter_value_by_name(h, "CharacterMovementSpeed", f32::from(speed), ctx); }
            });
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// The sound of a voice line: `VoiceMalePainFromBite`.
fn voice_name(chr: &LuaGameCharacterRef, line: &str) -> Option<String> {
    let chr = chr.borrow();
    let descriptor = chr.descriptor.as_ref()?.borrow();
    let prefix = descriptor.voice_prefix.as_deref().unwrap_or(if descriptor.is_female() { "VoiceFemale" } else { "VoiceMale" });
    Some(format!("{prefix}{}", line.trim()))
}

/// `IsoPlayer.stopPlayerVoiceSound(line)`.
pub fn stop_voice(chr: &LuaGameCharacterRef, line: &str) {
    let Some(name) = voice_name(chr, line) else { return };
    for_emitters(chr, |e, ctx| e.stop_or_trigger_sound_by_name(&name, ctx));
}

/// `IsoPlayer.playerVoiceSound(line)`, with the voice its player chose.
pub fn voice(chr: &LuaGameCharacterRef, line: &str) -> i64 {
    let Some(name) = voice_name(chr, line) else { return 0 };
    let (at, pitch, kind) = {
        let c = chr.borrow();
        if c.is_ghost_mode(&*crate::bind_character_sim::current_sim_context()) { return 0; }
        let voice = c.descriptor.as_ref().map(|d| { let d = d.borrow(); (d.voice_pitch, d.voice_type) }).unwrap_or_default();
        ([c.vars.x, c.vars.y, c.vars.z], voice.0, voice.1)
    };
    with_emitter(chr, |e, ctx| {
        e.set_pos(at[0], at[1], at[2]);
        let h = e.play_sound_impl(&name, pz_sound::emitter::ParentObject::None, ctx);
        e.set_parameter_value_by_name(h, "CharacterVoiceType", kind as f32, ctx);
        e.set_parameter_value_by_name(h, "CharacterVoicePitch", pitch, ctx);
        h
    })
}

fn handle_arg(c: &NativeCall<'_>, i: usize) -> i64 {
    num_arg(c, i) as i64
}

pub fn register_shared(thread: &mut Thread) {
    let chars = shared_characters();
    let sm = crate::bind_registry::shared_script_manager();
    let b = expose_class(thread, ISO_GAME_CHARACTER_CLASS, None);
    b.method("getEmitter", |c| {
        let chr = chr_of(c)?;
        let o: Rc<dyn LuaObject> = with_audio(&chr, |audio| {
            if let Some(handle) = audio.handle.upgrade() { return handle; }
            let handle = Rc::new(CharacterEmitterObject(chr.clone()));
            audio.handle = Rc::downgrade(&handle);
            handle
        });
        Ok(c.push(Value::Object(o)))
    });
    b.method("playSound", |c| {
        let chr = chr_of(c)?;
        let name = str_arg(c, 1).unwrap_or_else(|| Rc::from(""));
        let h = play(&chr, &name);
        Ok(c.push(h as f64))
    });
    b.method("stopOrTriggerSound", |c| {
        let chr = chr_of(c)?;
        let h = handle_arg(c, 1);
        for_emitters(&chr, |e, ctx| e.stop_or_trigger_sound(h, ctx));
        Ok(0)
    });
    expose_class(thread, BASE_EMITTER_CLASS, None);
    let e = expose_class(thread, EMITTER_CLASS, Some(BASE_EMITTER_CLASS));
    e.method("playSound", |c| {
        let chr = emitter_chr(c)?;
        let name = str_arg(c, 1).unwrap_or_else(|| Rc::from(""));
        let h = play(&chr, &name);
        Ok(c.push(h as f64))
    });
    e.method("isPlaying", |c| {
        let chr = emitter_chr(c)?;
        let v = with_audio(&chr, |a| [&a.emitter, &a.footsteps].into_iter().any(|e| match c.arg(1) {
            Value::Str(name) => e.borrow().is_playing_name(&name),
            _ => e.borrow().is_playing(handle_arg(c, 1)),
        }));
        Ok(c.push(v))
    });
    e.method("stopOrTriggerSound", |c| {
        let chr = emitter_chr(c)?;
        let h = handle_arg(c, 1);
        for_emitters(&chr, |e, ctx| e.stop_or_trigger_sound(h, ctx));
        Ok(0)
    });
    e.method("stopAll", |c| {
        let chr = emitter_chr(c)?;
        for_emitters(&chr, |e, ctx| e.stop_all(ctx));
        Ok(0)
    });

    // What it does to all its voices at once.
    type Each = fn(&mut pz_sound::emitter::FmodSoundEmitter, i64, &mut pz_sound::emitter::Ctx);
    const EACH: [(&str, Each); 5] = [
        ("stopSound", |e, h, ctx| { e.stop_sound(h, ctx); }),
        ("stopSoundDelayRelease", |e, h, ctx| { e.stop_sound_delay_release(h, ctx); }),
        ("stopSoundLocal", |e, h, ctx| { e.stop_sound_local(h, ctx); }),
        ("stopOrTriggerSoundLocal", |e, h, ctx| { e.stop_or_trigger_sound_local(h, ctx); }),
        ("triggerCue", |e, h, ctx| { e.trigger_cue(h, ctx); }),
    ];
    for (name, f) in EACH {
        e.method(name, move |c| {
            let chr = emitter_chr(c)?;
            let h = handle_arg(c, 1);
            for_emitters(&chr, |e, ctx| if e.is_playing(h) { f(e, h, ctx) });
            Ok(c.push(0.0))
        });
    }
    e.method("stopSoundByName", |c| {
        let chr = emitter_chr(c)?;
        let name = str_arg(c, 1).unwrap_or_default();
        for_emitters(&chr, |e, ctx| { e.stop_sound_by_name(&name, ctx); });
        Ok(c.push(0.0))
    });
    e.method("stopOrTriggerSoundByName", |c| {
        let chr = emitter_chr(c)?;
        let name = str_arg(c, 1).unwrap_or_default();
        for_emitters(&chr, |e, ctx| e.stop_or_trigger_sound_by_name(&name, ctx));
        Ok(0)
    });
    for (name, pitch) in [("setVolume", false), ("setPitch", true)] {
        e.method(name, move |c| {
            let chr = emitter_chr(c)?;
            let (h, v) = (handle_arg(c, 1), num_arg(c, 2) as f32);
            for_emitters(&chr, |e, _| if pitch { e.set_pitch(h, v) } else { e.set_volume(h, v) });
            Ok(0)
        });
    }
    e.method("setParameterValueByName", |c| {
        let chr = emitter_chr(c)?;
        let (h, name, v) = (handle_arg(c, 1), str_arg(c, 2).unwrap_or_default(), num_arg(c, 3) as f32);
        for_emitters(&chr, |e, ctx| if e.is_playing(h) { e.set_parameter_value_by_name(h, &name, v, ctx); });
        Ok(0)
    });
    for name in ["set", "setPos"] {
        e.method(name, |c| {
            let chr = emitter_chr(c)?;
            let (x, y, z) = (num_arg(c, 1) as f32, num_arg(c, 2) as f32, num_arg(c, 3) as f32);
            for_emitters(&chr, |e, _| e.set_pos(x, y, z));
            Ok(0)
        });
    }
    e.method("tick", |c| {
        let chr = emitter_chr(c)?;
        for_emitters(&chr, |e, ctx| e.tick(ctx));
        Ok(0)
    });
    e.method("hasSustainPoints", |c| {
        let chr = emitter_chr(c)?;
        let (h, mut v) = (handle_arg(c, 1), false);
        for_emitters(&chr, |e, ctx| v |= e.is_playing(h) && e.has_sustain_points(h, ctx.sounds));
        Ok(c.push(v))
    });
    e.method("hasSoundsToStart", |c| {
        let chr = emitter_chr(c)?;
        let mut v = false;
        for_emitters(&chr, |e, _| v |= e.has_sounds_to_start());
        Ok(c.push(v))
    });
    for name in ["isClear", "isEmpty"] {
        e.method(name, |c| {
            let chr = emitter_chr(c)?;
            let mut v = true;
            for_emitters(&chr, |e, _| v &= e.is_empty());
            Ok(c.push(v))
        });
    }
    // Neither draws zombies nor falls silent for a ghost the player runs.
    for name in ["playSoundImpl", "playVocals"] {
        e.method(name, |c| {
            let chr = emitter_chr(c)?;
            let name = str_arg(c, 1).unwrap_or_default();
            let (x, y, z) = {
                let c = chr.borrow();
                (c.vars.x, c.vars.y, c.vars.z)
            };
            let h = with_emitter(&chr, |e, ctx| {
                e.set_pos(x, y, z);
                e.play_sound_impl(&name, pz_sound::emitter::ParentObject::None, ctx)
            });
            Ok(c.push(h as f64))
        });
    }

    e.method("playFootsteps", |c| {
        let chr = emitter_chr(c)?;
        let name = str_arg(c, 1).unwrap_or_default();
        footsteps::play(&chr, &name)?;
        Ok(0)
    });

    footsteps::register(thread);
    b.method("Eat", move |c| {
        let chr = chr_of(c)?;
        let item = item_arg(c, 1)?;
        let percentage = if c.nargs() > 2 { num_arg(c, 2) as f32 } else { 1.0 };
        let utensil = c.nargs() > 3 && bool_arg(c, 3);
        let v = character_value(&chr);
        // Everything the character changes, with no Lua running.
        let pct = {
            let chars = chars.borrow();
            let food = item.borrow();
            with_ctx(c, &v, |ctx| chr.borrow_mut().eat_food(&sm, &chars, ctx, &food, percentage, utensil))?
        };
        let Some(pct) = pct else {
            return Ok(c.push(false));
        };
        // `LuaManager.caller.pcallvoid(onEat, food, chr, (double) pct)`.
        let on_eat = item.borrow().get_on_eat().map(str::to_owned);
        if let Some(name) = on_eat {
            let f = crate::bind_item_container::function_object(c.thread, &name);
            if !matches!(f, Value::Nil) {
                let item_value = c.arg(1);
                crate::global_objects::pcall_logged(c.thread, &f, &[item_value, v.clone(), Value::Num(f64::from(pct))]);
            }
        }
        let e = item_env();
        let used_up = pct == 1.0 || {
            let (hung, thirst) = {
                let i = item.borrow();
                (i.get_hung_change(), i.get_thirst_change())
            };
            item.borrow_mut().multiply_food_values(1.0 - pct);
            let i = item.borrow();
            hung == 0.0 && thirst < 0.0 && i.get_thirst_change() > -0.01
        };
        if used_up {
            item.borrow_mut().set_hung_change(0.0);
            // `UseAndSync()`: the character applies what the use asks of
            // its inventory (the used-up food leaves it).
            let id = item.borrow().id;
            let mut floor = crate::bind_character_sim::FloorAccess::capture()
                .map_err(crate::bind_world_object::host_error)?;
            let used = with_ctx(c, &v, |ctx| {
                let cx = floor
                    .has_service()
                    .then(|| pz_characters::character::FloorCx::new(ctx, &mut floor));
                Ok(chr
                    .borrow_mut()
                    .use_held_item_with_floor(&sm, ctx, id, false, false, false, cx))
            })?;
            if used.is_none() {
                let owner = e.owner(&item);
                let out = item.borrow_mut().use_with(false, false, false, owner.as_ref(), e.context());
                crate::bind_items::outcomes::used(c.thread, &item, out)?;
            }
            return Ok(c.push(true));
        }
        // A part-eaten food with a custom weight loses weight by `pct`,
        // down to the weight of the item it leaves behind.
        let i = item.borrow();
        if i.custom_weight {
            let empty = i
                .get_replace_on_use_full_type()
                .and_then(|full| e.context().script(&full).map(|s| s.actual_weight))
                .unwrap_or(0.0);
            let weight = i.get_weight_with(e.context());
            drop(i);
            let rest = weight - empty;
            item.borrow_mut().weight = ((rest - percentage.clamp(0.0, 1.0) * rest) + empty).max(0.0);
        }
        Ok(c.push(true))
    });
}
