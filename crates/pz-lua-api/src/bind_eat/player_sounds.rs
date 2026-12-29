//! What a local player sounds like beside footsteps: the live parameters
//! of its sounds (`IsoPlayer.initFMODParameters`), the heart when there is
//! panic, bursts of automatic fire (`LoopedRangedWeaponSounds`) and a body
//! dragged along.

use std::cell::Cell;

use pz_characters::character::player::PlayerInput;
use pz_sound::emitter::ParentObject;
use pz_sound::params::FmodParameter;

use super::*;

/// Those `footsteps::play` gives each step are not here.
const PARAMETERS: [&str; 17] = [
    "CharacterMoving",
    "CharacterOnFire",
    "CharacterVoiceType",
    "CharacterVoicePitch",
    "Deaf",
    "DragMaterial",
    "Elevation",
    "EquippedBaggageContainer",
    "Exercising",
    "FirearmDistance",
    FIREARM_INSIDE,
    FIREARM_ROOM_SIZE,
    "IsStashTile",
    "LocalPlayer",
    "OverlapFoliageType",
    "PlayerHealth",
    "CharacterMovementSpeed",
];
const FIREARM_INSIDE: &str = "FirearmInside";
const FIREARM_ROOM_SIZE: &str = "FirearmRoomSize";
/// The loose tile that hides something.
const STASH_TILE: &str = "floors_interior_tilesandwood_01_62";
/// `ParameterDragMaterial.DragMaterial.Concrete`.
const CONCRETE: f32 = 2.0;
pub(super) const HEART: &str = "HeartBeat";
const DRAG: &str = "CorpseDrag";
const DRAG_TURN: &str = "CorpseDragTurn";
/// `getBeenMovingFor() > 20`: not with the first step.
const DRAG_AFTER: f32 = 20.0;
/// A sound is never farther than this.
const FARTHEST: f32 = 1000.0;

type Values = Rc<Cell<[f32; PARAMETERS.len()]>>;

/// `LoopedRangedWeaponSounds.Sound`.
struct Burst {
    emitter: EmitterRef,
    /// What is heard now, and what was before and can still be cut.
    playing: Option<(String, i64)>,
    before: i64,
}

struct Heart {
    instance: i64,
    /// Thirtieths of a second to the next beat.
    wait: f32,
}

struct Voice {
    owner: Weak<RefCell<crate::bind_character_sim::LuaGameCharacter>>,
    values: Values,
    burst: Burst,
    heart: Heart,
}

thread_local! {
    static VOICES: RefCell<Vec<Voice>> = const { RefCell::new(Vec::new()) };
}

/// The sounds of `chr`, its emitters listening to [`PARAMETERS`] from the
/// first time on.
fn with_voice<R>(chr: &LuaGameCharacterRef, f: impl FnOnce(&mut Voice) -> R) -> R {
    let known = VOICES.with(|v| v.borrow().iter().any(|v| std::ptr::eq(v.owner.as_ptr(), Rc::as_ptr(chr))));
    if !known {
        let values: Values = Rc::new(Cell::new([0.0; PARAMETERS.len()]));
        let (voice, steps) = with_audio(chr, |a| (a.emitter.clone(), a.footsteps.clone()));
        let burst = crate::bind_audio::sound_system().borrow_mut().with_world_emitters(|pool, ctx| {
            let own = pool.new_emitter();
            for (emitter, own_of_a_step) in [(&voice, true), (&own, true), (&steps, false)] {
                let mut emitter = emitter.borrow_mut();
                for (i, name) in PARAMETERS.iter().enumerate() {
                    // A step has its own from `footsteps::play`.
                    if own_of_a_step || !matches!(*name, "EquippedBaggageContainer" | "CharacterMovementSpeed") {
                        let values = values.clone();
                        let description = ctx.backend.parameter_description(name);
                        emitter.add_parameter(FmodParameter::local(name, description, Box::new(move || values.get()[i])));
                    }
                }
            }
            own
        });
        VOICES.with(|v| {
            let mut v = v.borrow_mut();
            v.retain(|v| v.owner.strong_count() > 0);
            v.push(Voice {
                owner: Rc::downgrade(chr),
                values,
                burst: Burst { emitter: burst, playing: None, before: 0 },
                heart: Heart { instance: 0, wait: 0.0 },
            });
        });
    }
    VOICES.with(|v| f(v.borrow_mut().iter_mut().find(|v| std::ptr::eq(v.owner.as_ptr(), Rc::as_ptr(chr))).expect("just made")))
}

pub(super) fn reset() {
    let retired = VOICES.with(|v| v.take());
    crate::bind_audio::sound_system().borrow_mut().with_world_emitters(|_, ctx| {
        for v in retired {
            v.burst.emitter.borrow_mut().stop_all(ctx);
        }
    });
}

/// The room of a square, the map's or one that players built, and how many
/// squares it has.
fn room(at: Option<(i32, i32, i32)>) -> Option<(i64, f32)> {
    let (x, y, z) = at?;
    crate::bind_world::read_world(|w| {
        let square = w.cell.as_ref()?.get_grid_square(x, y, z)?;
        let square = square.try_borrow().ok()?;
        if let Some(room) = w.meta_grid.as_ref().and_then(|m| square.room_def(m)) {
            return Some((room.id, room.area as f32));
        }
        let regions = w.regions.as_ref()?.try_borrow().ok()?;
        let region = square.get_iso_world_region(&regions).filter(|&r| regions.is_player_room(r))?;
        let region = regions.world_region(region);
        // The rooms of the map have positive numbers.
        Some((-1 - i64::from(region.id()), region.square_size() as f32))
    })
    .flatten()
}

/// Is there a tree or a bush on the square; does it hide a stash.
fn growing_and_hidden(at: Option<(i32, i32, i32)>) -> (bool, bool) {
    let Some((x, y, z)) = at else { return (false, false) };
    let Ok(sprites) = crate::bind_sprites::manager() else { return (false, false) };
    let Ok(sprites) = sprites.try_borrow() else { return (false, false) };
    crate::bind_world::read_world(|w| {
        let square = w.cell.as_ref()?.get_grid_square(x, y, z)?;
        let square = square.try_borrow().ok()?;
        let (mut growing, mut hidden) = (false, false);
        for o in &square.objects {
            let Ok(o) = o.try_borrow() else { continue };
            growing |= matches!(o.kind, pz_world::ObjectKind::Tree(_));
            let Some(sprite) = o.sprite.tile_projection().map(|i| &sprites.sprites[i]) else { continue };
            growing |= sprite.properties.get(&sprites.alias, "Bush").is_some() || sprite.name().starts_with("f_bushes_");
            hidden |= sprite.name().eq_ignore_ascii_case(STASH_TILE);
        }
        Some((growing, hidden))
    })
    .flatten()
    .unwrap_or_default()
}

fn locals() -> impl Iterator<Item = LuaGameCharacterRef> {
    (0..crate::bind_players::num_players().max(0) as usize).filter_map(crate::bind_players::player)
}

fn deaf(chr: &crate::bind_character_sim::LuaGameCharacter) -> bool {
    chr.has_trait(&crate::bind_registry::shared_script_manager(), "DEAF").unwrap_or(false)
}

/// What [`PARAMETERS`] are now.
fn measure(chr: &LuaGameCharacterRef) -> [f32; PARAMETERS.len()] {
    let c = chr.borrow();
    let at = c.path.current_square;
    let yes = |b: bool| f32::from(u8::from(b));
    let here = room(at);
    let unseen = c.is_ghost_mode(&*crate::bind_character_sim::current_sim_context());
    let (growing, hidden) = growing_and_hidden(at);
    let (voice_type, pitch) = c.descriptor.as_ref().map_or((0, 0.0), |d| {
        let d = d.borrow();
        (d.voice_type, d.voice_pitch)
    });
    let exercising = c.is_current_state_id(pz_characters::character::states::ids::FITNESS) && c.variable_boolean("ExerciseStarted");
    let (dragging, health) = (c.is_dragging_corpse(), c.health);
    let fields = (c.vars.is_player_moving, c.vars.on_fire, deaf(&c), c.vars.z);
    let (bag, speed) = (c.player.sound_baggage_container, c.player.sound_movement_speed);
    let is_here = !c.player.elsewhere;
    drop(c);
    let drags_over = if dragging { footsteps::material(chr) } else { CONCRETE };
    [
        yes(fields.0),
        yes(fields.1),
        voice_type as f32,
        pitch,
        yes(fields.2),
        drags_over,
        fields.3,
        f32::from(bag),
        yes(exercising),
        nearest_ear(chr),
        // Whoever hears it best is who shoots.
        yes(here.is_some()),
        here.map_or(0.0, |(_, size)| size),
        yes(hidden),
        yes(is_here),
        yes(growing && !unseen),
        (health / 100.0).clamp(0.0, 1.0),
        f32::from(speed),
    ]
}

/// `FMODParameterUtils.getClosestListenerDistanceSquared`, not squared.
fn nearest_ear(chr: &LuaGameCharacterRef) -> f32 {
    let me = {
        let c = chr.borrow();
        [c.vars.x, c.vars.y, c.vars.z * 3.0]
    };
    let away = |p: &LuaGameCharacterRef| {
        let p = p.try_borrow().ok()?;
        if deaf(&p) || p.path.current_square.is_none() {
            return None;
        }
        let d = [p.vars.x - me[0], p.vars.y - me[1], p.vars.z * 3.0 - me[2]];
        Some(d.iter().map(|d| d * d).sum::<f32>().sqrt())
    };
    locals().filter_map(|p| away(&p)).fold(FARTHEST, f32::min)
}

/// The firearm in hand still has something to fire.
fn can_go_on_firing(chr: &LuaGameCharacterRef) -> bool {
    let c = chr.borrow();
    let Some(weapon) = c.items.primary_hand_item() else { return false };
    let weapon = weapon.borrow();
    let unlimited = c.cheats.is_set(&*crate::bind_character_sim::current_sim_context(), "UNLIMITED_AMMO");
    weapon.is_aimed_firearm() && (unlimited || weapon.current_ammo_count != 0) && !weapon.weapon_data().is_some_and(|w| w.is_jammed)
}

impl Burst {
    fn is_playing(&self) -> bool {
        self.playing.as_ref().is_some_and(|(_, i)| self.emitter.borrow().is_playing(*i))
    }

    /// `stopAttackLoopSound(cancelPrevious)`.
    fn stop(&mut self, cut_the_one_before: bool, ctx: &mut pz_sound::emitter::Ctx) {
        let mut e = self.emitter.borrow_mut();
        if cut_the_one_before && self.before != 0 {
            e.set_parameter_value_by_name(self.before, "FirearmCancelShot", 1.0, ctx);
            self.before = 0;
        }
        if let Some((_, instance)) = self.playing.take() {
            e.stop_sound_delay_release(instance, ctx);
            self.before = instance;
        }
    }
}

/// `isPlayingAttackLoopSound(name)`.
pub(crate) fn burst_goes_on(chr: &LuaGameCharacterRef, name: &str) -> bool {
    with_voice(chr, |v| v.burst.is_playing() && v.burst.playing.as_ref().is_some_and(|(n, _)| n.eq_ignore_ascii_case(name)))
}

/// `startAttackLoopSound(name)`.
pub(crate) fn start_burst(chr: &LuaGameCharacterRef, name: &str) {
    let fires = can_go_on_firing(chr);
    let values = measure(chr);
    let [x, y, z] = place(chr);
    with_voice(chr, |v| {
        v.values.set(values);
        crate::bind_audio::sound_system().borrow_mut().with_world_emitters(|_, ctx| {
            if v.burst.is_playing() || fires {
                v.burst.stop(true, ctx);
            }
            if fires {
                let mut e = v.burst.emitter.borrow_mut();
                e.set_pos(x, y, z);
                let instance = e.play_sound_impl(name, ParentObject::None, ctx);
                e.tick(ctx);
                drop(e);
                v.burst.playing = Some((name.to_string(), instance));
            }
        });
    });
}

/// `playRangedWeaponShootSound(name)`: also of who is not seen.
pub(crate) fn shot(chr: &LuaGameCharacterRef, name: &str) -> i64 {
    let values = measure(chr);
    with_voice(chr, |v| v.values.set(values));
    let [x, y, z] = place(chr);
    with_emitter(chr, |e, ctx| {
        e.set_pos(x, y, z);
        e.play_sound_impl(name, ParentObject::None, ctx)
    })
}

/// `getEmitter().stopAll()` and `unregister()`: it is not heard any more.
pub fn leaves(chr: &LuaGameCharacterRef) {
    let voice = VOICES.with(|v| {
        let mut v = v.borrow_mut();
        let i = v.iter().position(|v| std::ptr::eq(v.owner.as_ptr(), Rc::as_ptr(chr)))?;
        Some(v.swap_remove(i))
    });
    with_emitter(chr, |e, ctx| e.stop_all(ctx));
    if let Some(voice) = voice {
        crate::bind_audio::sound_system().borrow_mut().with_world_emitters(|_, ctx| voice.burst.emitter.borrow_mut().stop_all(ctx));
    }
}

/// Where its bursts are heard.
pub(super) fn burst_emitter(chr: &LuaGameCharacterRef) -> EmitterRef {
    with_voice(chr, |v| v.burst.emitter.clone())
}

/// What its sounds listen to is measured now.
pub(super) fn is_as_it_is(chr: &LuaGameCharacterRef) {
    let values = measure(chr);
    with_voice(chr, |v| v.values.set(values));
}

fn place(chr: &LuaGameCharacterRef) -> [f32; 3] {
    let c = chr.borrow();
    [c.vars.x, c.vars.y, c.vars.z]
}

/// How long until the next heartbeat with this much panic, in thirtieths
/// of a second.
fn beat(panic: f32) -> f32 {
    ((1.0 - panic / 100.0 * 0.7) * 25.0).trunc() * 2.0
}

/// Every frame, for a player on this machine: `updateAttackLoopSound`,
/// `updateHeartSound`, `updateDraggingCorpseSounds`.
pub fn update(chr: &LuaGameCharacterRef, input: &dyn PlayerInput, thirtieths: f32, usual_speed: bool) {
    let values = measure(chr);
    let c = chr.borrow();
    let owner = c.input_owner();
    let keys = &c.player.input;
    let holds = c.is_aiming() && keys.is_any_aim_key_down(input, owner) && keys.is_attack_button_down(input, owner) && !c.vars.do_shove;
    let (dead, asleep) = (c.is_dead(), c.asleep);
    let panic = c.stat(&shared_characters().borrow(), "PANIC").unwrap_or(0.0);
    let (mut drags, mut turns) = (false, false);
    if c.is_dragging_corpse() && !c.is_picking_up_body() && !c.is_putting_down_body() {
        drags = c.vars.is_player_moving && c.vars.been_moving_for > DRAG_AFTER;
        turns = c.vars.turning;
    }
    drop(c);
    let fires = holds && can_go_on_firing(chr);
    let [x, y, z] = place(chr);
    let emitter = with_audio(chr, |a| a.emitter.clone());
    with_voice(chr, |v| {
        v.values.set(values);
        crate::bind_audio::sound_system().borrow_mut().with_world_emitters(|_, ctx| {
            if v.burst.is_playing() && (dead || !fires) {
                v.burst.stop(false, ctx);
            }
            if !v.burst.emitter.borrow().is_empty() {
                let mut e = v.burst.emitter.borrow_mut();
                e.set_pos(x, y, z);
                e.tick(ctx);
            }
            let mut e = emitter.borrow_mut();
            let mut heard = false;
            if panic > 0.0 && !dead && !asleep && usual_speed {
                let sound = ctx.sounds.get_or_create_sound(HEART, ctx.backend, ctx.media_file_exists);
                heard = sound.is_some_and(|s| pz_sound::game_sounds::user_volume(&ctx.sounds.env, &s.borrow().game_sound) > 0.0);
            }
            v.heart.go_on(&mut e, ctx, heard.then_some(panic), thirtieths);
            if dead && v.heart.instance != 0 {
                e.stop_sound(v.heart.instance, ctx);
                v.heart.instance = 0;
            }
            for (name, wanted) in [(DRAG, drags && !dead), (DRAG_TURN, turns && !dead)] {
                match (wanted, e.is_playing_name(name)) {
                    (true, false) => drop(e.play_sound_impl(name, ParentObject::None, ctx)),
                    (false, true) => e.stop_or_trigger_sound_by_name(name, ctx),
                    _ => {}
                }
            }
        });
    });
}

impl Heart {
    /// It starts over and over, unheard until the time of the next beat.
    fn go_on(&mut self, e: &mut pz_sound::emitter::FmodSoundEmitter, ctx: &mut pz_sound::emitter::Ctx, panic: Option<f32>, thirtieths: f32) {
        let Some(panic) = panic else {
            if self.instance != 0 {
                e.set_volume(self.instance, 0.0);
            }
            return;
        };
        self.wait -= thirtieths;
        if self.instance == 0 || !e.is_playing(self.instance) {
            self.instance = e.play_sound_impl(HEART, ParentObject::None, ctx);
            e.set_volume(self.instance, 0.0);
        }
        if self.wait <= 0.0 {
            self.wait = beat(panic);
            e.set_volume(self.instance, panic / 100.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Slow without panic, more than three times as fast with all of it.
    #[test]
    fn the_heart_beats_faster_with_panic() {
        assert_eq!(beat(1.0), 48.0);
        assert_eq!(beat(100.0), 14.0);
        assert!(beat(60.0) < beat(30.0));
    }
}
