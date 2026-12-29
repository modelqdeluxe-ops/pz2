//! Everything the sound code needs in one place, for callers (the game
//! loop, the Lua bindings) that hold a single shared sound system.

use crate::backend::{AudioBackend, SilentBackend};
use crate::emitter::{Ctx, EmitterWorld};
use crate::game_sounds::{GameSounds, SoundEnv};
use crate::sound_manager::SoundManager;

/// A world with no players or squares (the main menu).
pub struct EmptyWorld;

impl EmitterWorld for EmptyWorld {}

pub struct SoundSystem {
    pub backend: Box<dyn AudioBackend>,
    pub sounds: GameSounds,
    pub manager: SoundManager,
    pub world_emitters: crate::world_emitters::WorldEmitters,
    pub world: Box<dyn EmitterWorld>,
    /// `Rand.Next(n)`.
    pub rand_next: Box<dyn FnMut(i32) -> i32>,
    /// `ZomboidFileSystem.getAbsolutePath(path) != null`.
    pub media_file_exists: Box<dyn Fn(&str) -> bool>,
    /// What the others in the world are to hear, while there are any.
    pub told: Option<Vec<(String, [f32; 3])>>,
}

impl SoundSystem {
    pub fn new(backend: Box<dyn AudioBackend>, env: SoundEnv, parameter_count: usize) -> Self {
        SoundSystem {
            backend,
            sounds: GameSounds::new(env),
            manager: SoundManager::new(parameter_count),
            world_emitters: crate::world_emitters::WorldEmitters::new(parameter_count),
            world: Box::new(EmptyWorld),
            // Install the game's Rand; until then the first clip is always chosen.
            rand_next: Box::new(|_| 0),
            media_file_exists: Box::new(|_| false),
            told: None,
        }
    }

    /// A system that plays nothing (sound disabled or headless).
    pub fn silent() -> Self {
        Self::new(
            Box::new(SilentBackend),
            SoundEnv {
                sound_disabled: true,
                ..Default::default()
            },
            0,
        )
    }

    /// Run `f` with the manager and a context over the rest.
    pub fn with<R>(&mut self, f: impl FnOnce(&mut SoundManager, &mut Ctx) -> R) -> R {
        let SoundSystem {
            backend,
            sounds,
            manager,
            world,
            rand_next,
            media_file_exists,
            ..
        } = self;
        let mut ctx = Ctx {
            backend: backend.as_mut(),
            sounds,
            world: world.as_ref(),
            rand_next: rand_next.as_mut(),
            media_file_exists: media_file_exists.as_ref(),
        };
        f(manager, &mut ctx)
    }

    /// SoundListener.tick uses the isometric forward vector and triples the
    /// map floor for FMOD. A deaf local player listens far outside the map.
    pub fn update_player_listener(&mut self, index: i32, position: [f32; 3], deaf: bool) {
        if self.sounds.env.sound_disabled || self.sounds.env.server
            || (self.sounds.env.client && self.manager.sound_volume <= 0.0) { return; }
        let [x, y, z] = position;
        let at = if deaf { [-1000.0, -1000.0, 0.0] } else { [x, y, z * 3.0] };
        let d = -std::f32::consts::FRAC_1_SQRT_2;
        self.backend.listener_3d(index, at, [0.0; 3], [d, d, 0.0], [0.0, 0.0, 1.0]);
    }

    /// A positioned IsoWorld emitter remains on the world's update list.
    /// Local playback uses playSoundImpl and bypasses network forwarding.
    pub fn play_world_clip(&mut self, name: &str, pos: [f32; 3], local: bool)
        -> (crate::world_emitters::EmitterRef, i64) {
        self.with_world_emitters(|pool, ctx| {
            let owner = pool.get_free();
            let handle = {
                let mut e = owner.borrow_mut();
                e.set_pos(pos[0], pos[1], pos[2]);
                if local { e.play_sound_impl(name, crate::emitter::ParentObject::None, ctx) }
                else { e.play_sound(name, ctx) }
            };
            (owner, handle)
        })
    }

    /// [`Self::play_world_clip`] of something done in this copy of a shared
    /// world: the others will hear it too.
    pub fn play_for_all(&mut self, name: &str, pos: [f32; 3], local: bool) -> (crate::world_emitters::EmitterRef, i64) {
        if let Some(told) = &mut self.told {
            told.push((name.to_string(), pos));
        }
        self.play_world_clip(name, pos, local)
    }

    /// The same, heard from another copy. What does not end by itself is
    /// not: nobody would stop it.
    pub fn play_from_another(&mut self, name: &str, pos: [f32; 3]) {
        let (emitter, sound) = self.play_world_clip(name, pos, true);
        self.with_world_emitters(|_, ctx| {
            let mut e = emitter.borrow_mut();
            let looped = ctx.sounds.get_or_create_sound(name, ctx.backend, ctx.media_file_exists).is_some_and(|s| s.borrow().game_sound.loop_);
            if looped || e.has_sustain_points(sound, ctx.sounds) {
                e.stop_sound(sound, ctx);
            }
        });
    }

    /// Run world/item emitter work against the same real backend and sound
    /// catalog as SoundManager, without borrowing or reusing its UI emitter.
    pub fn with_world_emitters<R>(
        &mut self,
        f: impl FnOnce(&mut crate::world_emitters::WorldEmitters, &mut Ctx) -> R,
    ) -> R {
        let SoundSystem {
            backend,
            sounds,
            world_emitters,
            world,
            rand_next,
            media_file_exists,
            ..
        } = self;
        let mut ctx = Ctx {
            backend: backend.as_mut(),
            sounds,
            world: world.as_ref(),
            rand_next: rand_next.as_mut(),
            media_file_exists: media_file_exists.as_ref(),
        };
        f(world_emitters, &mut ctx)
    }
}
