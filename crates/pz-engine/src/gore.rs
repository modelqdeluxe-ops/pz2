//! What a fight leaves to be seen: blood on clothes, walls and floor, bits
//! that fly, the flash of a gun and the trace of its bullets
//! (`IsoGameCharacter.addBlood`, `IsoGridSquare.splatBlood`,
//! `IsoZombieGiblets`, `EffectsManager`, `IsoBulletTracerEffects`).
//!
//! The simulation says what happened; [`IsoWorld::update_gore`] moves it on
//! each frame and the renderer draws it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use pz_characters::character::context::{GibletKind, SimContext, SimEvent};
use pz_iso_render::Camera;
use pz_lua_api::bind_character_sim::{character_value, LuaGameCharacterRef};
use pz_lua_api::LuaManager;
use pz_scripts::objects::items::Item;
use pz_scripts::ScriptType;
use pz_render::{gl, iso, DrawCmd, DrawList, Rgba, Sprite, Texture, WorldShader};
use pz_world_render::lighting::CellLight;

use crate::iso_world::IsoWorld;

mod tracer;
#[cfg(test)]
mod tests;

use tracer::Tracer;

/// How long a gun flashes, in seconds.
const FLASH: f32 = 0.04;
/// Pictures of the flash.
const FLASHES: i32 = 6;

/// `IsoZombieGiblets`.
struct Bit {
    at: [f32; 3],
    speed: [f32; 3],
    /// In seconds: it fades in one.
    age: f32,
    /// Most only drip.
    unseen: bool,
    kind: GibletKind,
}

/// The gun of a character that is firing.
#[derive(Clone)]
struct Flash {
    model: Option<Rc<str>>,
    age: f32,
}

#[derive(Default)]
struct Gore {
    bits: Vec<Bit>,
    tracers: Vec<Tracer>,
    flashes: HashMap<i32, Flash>,
    lights: Vec<CellLight>,
    pictures: HashMap<&'static str, Vec<Texture>>,
}

thread_local! {
    static GORE: RefCell<Gore> = RefCell::new(Gore::default());
}

/// The world is gone.
pub(crate) fn clear() {
    GORE.with(|g| *g.borrow_mut() = Gore::default());
}

/// The lights of this frame's shots, for the lighting.
pub(crate) fn take_lights() -> Vec<CellLight> {
    GORE.with(|g| std::mem::take(&mut g.borrow_mut().lights))
}

/// The flash `id`'s gun shows in this frame: its model and its texture.
pub(crate) fn flash_of(id: i32) -> Option<(Rc<str>, String)> {
    GORE.with(|g| {
        let g = g.borrow();
        let model = g.flashes.get(&id)?.model.clone()?;
        let picture = pz_core::random::next(FLASHES);
        Some((model, format!("weapons/firearm/fx/muzzle_flash_0{picture}")))
    })
}

/// `IsoPhysicsObject.update` for one frame of `m` thirtieths of a second.
/// `blocked(from, step)`: a wall; `floor(at)`: something to fall on.
fn fly(bit: &mut Bit, m: f32, blocked: &dyn Fn((i32, i32, i32), (i32, i32)) -> bool, floor: &dyn Fn((i32, i32, i32)) -> bool) {
    let keeps = 0.9f32.powf(m);
    let was = bit.speed;
    bit.speed[0] *= keeps;
    bit.speed[1] *= keeps;
    bit.speed[2] = (bit.speed[2] - 0.005 * m).max(-0.05);
    let square = |at: [f32; 3]| (at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
    let here = square(bit.at);
    let mut go = [(was[0] - bit.speed[0]) * 2.7, (was[1] - bit.speed[1]) * 2.7];
    let steps = go[0].hypot(go[1]).ceil().clamp(1.0, 8.0);
    go = go.map(|g| g / steps);
    for _ in 0..steps as i32 {
        for axis in 0..2 {
            let from = square(bit.at);
            let mut to = bit.at;
            to[axis] += go[axis];
            let there = square(to);
            let step = (there.0 - from.0, there.1 - from.1);
            if step != (0, 0) && blocked(from, step) {
                bit.speed[axis] *= -0.5;
                go[axis] = 0.0;
            } else {
                bit.at = to;
            }
        }
    }
    let level = bit.at[2].floor();
    let over = floor(here) || floor(square(bit.at));
    bit.at[2] += bit.speed[2] * 0.4 * m;
    if bit.at[2] < -32.0 {
        bit.at[2] = -32.0;
        bit.speed[2] *= -0.5;
    }
    if bit.at[2].floor() < level && over {
        bit.at[2] = level;
        bit.speed[2] *= -0.5;
    }
    for v in &mut bit.speed[..2] {
        if v.abs() < 1.0e-4 {
            *v = 0.0;
        }
    }
}

impl Bit {
    fn rests(&self) -> bool {
        self.speed[0] == 0.0 && self.speed[1] == 0.0 && self.at[2] == self.at[2].floor()
    }

    fn name(&self) -> &'static str {
        match self.kind {
            GibletKind::A => "Giblet_00",
            GibletKind::B => "Giblet_01",
            GibletKind::Eye => "Eyeball_00",
        }
    }
}

impl IsoWorld {
    /// A bit of somebody in the air.
    pub(crate) fn bit_flies(&mut self, at: [f32; 3], speed: (f32, f32), unseen: bool, kind: GibletKind) {
        GORE.with(|g| g.borrow_mut().bits.push(Bit { at, speed: [speed.0, speed.1, 0.0], age: 0.0, unseen, kind }));
    }

    /// One frame of what flies and shines.
    pub(crate) fn update_gore(&mut self, lua: &mut LuaManager) {
        let multiplier = pz_lua_api::live_objects::multiplier();
        let (m, seconds) = (multiplier / 1.6, multiplier / 48.0);
        if m <= 0.0 {
            return;
        }
        let (mut bits, mut tracers) = GORE.with(|g| {
            let mut g = g.borrow_mut();
            g.flashes.retain(|_, f| {
                f.age += seconds;
                f.age < FLASH + seconds
            });
            (std::mem::take(&mut g.bits), std::mem::take(&mut g.tracers))
        });
        if !bits.is_empty() {
            let drips = ((12.0 / m) as i32).max(1);
            let mut drops = Vec::new();
            pz_lua_api::bind_world::look_at_world(|w| {
                let (Some(cell), Some(meta)) = (w.cell.as_ref(), w.meta_grid.as_ref()) else { return };
                let Some(sprites) = self.sprites.as_ref().and_then(|s| s.try_borrow().ok()) else { return };
                let blocked = |(x, y, z): (i32, i32, i32), (dx, dy): (i32, i32)| {
                    cell.get_grid_square(x, y, z).is_some_and(|sq| sq.borrow().test_collide_adjacent(meta, dx, dy, 0))
                };
                let floor = |(x, y, z): (i32, i32, i32)| {
                    cell.get_grid_square(x, y, z).is_some_and(|sq| sq.borrow().treat_as_solid_floor(&sprites))
                };
                for bit in &mut bits {
                    if pz_core::random::next(drips) == 0 && bit.at[2] > bit.at[2].floor() {
                        drops.push(bit.at);
                    }
                    fly(bit, m, &blocked, &floor);
                    bit.age += seconds;
                }
            });
            for [x, y, z] in drops {
                let square = (x.floor() as i32, y.floor() as i32, z.floor() as i32);
                let kind = pz_core::random::next(8);
                if let Err(e) = self.splat_blood_floor_kind(Some(square), x, y, z.floor(), kind) {
                    self.log_update_error(format!("IsoZombieGiblets: {e:?}"));
                }
            }
            bits.retain(|b| !b.rests() && b.age < 10.0);
        }
        let mut landed = Vec::new();
        tracers.retain_mut(|t| {
            let flies = t.go(m);
            landed.extend(t.lands());
            flies
        });
        GORE.with(|g| {
            let mut g = g.borrow_mut();
            // Lua may have fired another shot meanwhile: it goes after.
            bits.append(&mut g.bits);
            tracers.append(&mut g.tracers);
            g.bits = bits;
            g.tracers = tracers;
        });
        for hit in landed {
            if let Err(e) = pz_lua_api::live_objects::bullet_lands(&mut lua.thread, hit.square, hit.at, hit.shell) {
                self.log_update_error(format!("CombatManager.hitIsoGridSquare: {e}"));
            }
        }
    }

    /// Where character `id` is: the square it is on and the point.
    fn whereabouts(&self, chr: Option<&LuaGameCharacterRef>, id: i32) -> Option<(Option<(i32, i32, i32)>, [f32; 3])> {
        let of = |c: &pz_lua_api::bind_character_sim::LuaGameCharacter| (c.path.current_square, [c.vars.x, c.vars.y, c.vars.z]);
        if let Some(c) = self.somebody(chr, id) {
            return Some(of(&c.borrow()));
        }
        self.zombies.iter().find(|z| z.id == id).map(|z| of(z))
    }

    /// The player or animal `id`.
    fn somebody(&self, chr: Option<&LuaGameCharacterRef>, id: i32) -> Option<LuaGameCharacterRef> {
        chr.filter(|c| c.borrow().id == id)
            .cloned()
            .or_else(|| (0..4).filter_map(pz_lua_api::bind_players::player).find(|p| p.borrow().id == id))
            .or_else(|| self.live_animals().and_then(|live| live.by_id(id)))
    }

    /// `chr.addBlood(part, scratched, bitten, allLayers)`: on what it wears
    /// and on the weapon in its hand.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn blood_on(&mut self, lua: &mut LuaManager, chr: Option<&LuaGameCharacterRef>, id: i32, sim: &dyn SimContext, part: i32, scratched: bool, bitten: bool, all_layers: bool) {
        let part = usize::try_from(part).ok();
        if let Some(actor) = self.somebody(chr, id) {
            if actor.borrow().is_animal() {
                return;
            }
            let sm = pz_lua_api::bind_registry::shared_script_manager();
            let chars = pz_lua_api::bind_characters::shared_characters();
            actor.borrow_mut().add_blood_part(&sm, &chars.borrow(), sim, part, scratched, bitten, all_layers);
            if actor.borrow().is_player() {
                lua.trigger_event("OnClothingUpdated", &[character_value(&actor)]);
            }
            return;
        }
        let Some(z) = self.zombies.iter_mut().find(|z| z.id == id) else { return };
        let done = crate::zombie_dress::with_wardrobe(&lua.thread, |cx| {
            z.add_blood(part, scratched, bitten, all_layers, cx);
            Ok(())
        });
        if let Err(e) = done {
            self.log_update_error(format!("IsoGameCharacter.addBlood: {e}"));
        }
    }

    /// `chr.spikePart(part)`: as if an ice pick had been driven in.
    pub(crate) fn spikes_hurt(&mut self, chr: Option<&LuaGameCharacterRef>, id: i32, sim: &dyn SimContext, part: i32) {
        let Some(pick) = pz_lua_api::bind_items::create_item("Base.IcePick", 1.0) else { return };
        let sm = pz_lua_api::bind_registry::shared_script_manager();
        if let Some(actor) = self.somebody(chr, id).filter(|a| a.borrow().is_player()) {
            let chars = pz_lua_api::bind_characters::shared_characters();
            let done = actor.borrow_mut().damage_from_weapon(&sm, &chars.borrow(), sim, &pick.borrow(), None, part);
            if let Err(e) = done {
                self.log_update_error(format!("IsoGameCharacter.spikePart: {e}"));
            }
            return;
        }
        sim.event(SimEvent::CharacterSplatBloodFloorBig { chr: id });
        let Some(z) = self.zombies.iter_mut().find(|z| z.id == id) else { return };
        z.state.action_context.report_event(None, "wasHit");
        let sound = sm
            .get::<Item>(ScriptType::Item, &pick.borrow().get_full_type())
            .and_then(|s| s.borrow().hit_sound.clone());
        if let Some(sound) = sound {
            sim.event(SimEvent::CharacterSound { chr: id, name: sound });
        }
    }

    /// `createFallingItem` for something a zombie wore.
    pub(crate) fn clothes_fall(&mut self, id: i32, visual: pz_inventory::visual::ItemVisual) {
        let Some((square, at)) = self.whereabouts(None, id) else { return };
        let square = square.unwrap_or((at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32));
        let Some(item) = pz_lua_api::bind_items::create_item(&visual.full_type, 1.0) else { return };
        item.borrow_mut().visual = Some(visual);
        if let Err(e) = pz_lua_api::bind_item_visual::synch_with_visual(&item) {
            self.log_update_error(format!("InventoryItem.synchWithVisual: {e}"));
        }
        self.falls_off(square, &item);
        let Some(z) = self.zombies.iter_mut().find(|z| z.id == id) else { return };
        let outfit = &mut z.zombie.persistent_outfit_id;
        *outfit = pz_characters::population::persistent_outfits::PersistentOutfits::with_fallen_hat(*outfit, true);
    }

    /// `chr.splatBlood(reach, alpha)`: on the walls near it.
    pub(crate) fn blood_on_walls(&mut self, chr: Option<&LuaGameCharacterRef>, id: i32, reach: i32) {
        let Some((Some(from), _)) = self.whereabouts(chr, id) else { return };
        let Some(sprites) = self.sprites.clone() else { return };
        let Ok(sprites) = sprites.try_borrow() else { return };
        let age = pz_lua_api::bind_climate::shared_game_time().borrow().world_age_hours() as f32;
        pz_lua_api::bind_world::look_at_world(|w| {
            let (Some(cell), Some(meta)) = (w.cell.as_ref(), w.meta_grid.as_ref()) else { return };
            for pos in pz_world::wall_blood::splat(cell, meta, &sprites, from, reach, age, &mut pz_core::random::next) {
                w.geometry.repaint(pos);
            }
        });
    }

    /// `EffectsManager.startMuzzleFlash`.
    pub(crate) fn gun_flashes(&mut self, chr: Option<&LuaGameCharacterRef>, id: i32) {
        let Some(shooter) = self.somebody(chr, id) else { return };
        let shooter = shooter.borrow();
        let (x, y, z) = (shooter.vars.x.floor() as i32, shooter.vars.y.floor() as i32, shooter.vars.z.floor() as i32);
        let mut dark = pz_lua_api::bind_climate::shared_game_time().borrow().climate.get_night_strength() * 0.8;
        if shooter.environment.square_room.is_some() {
            dark = dark.max(1.0 - pz_lua_api::bind_world::square_queries::square_lighting(0, x, y, z).light_level);
        }
        let dark = dark.max(0.2);
        let sm = pz_lua_api::bind_registry::shared_script_manager();
        let model = shooter.items.primary_hand_item().and_then(|item| {
            let item = item.borrow();
            let script = sm.get::<Item>(ScriptType::Item, &item.get_full_type())?;
            let key = script.borrow().muzzle_flash_model_key.clone();
            key.map(|k| Rc::from(k.as_str()))
        });
        GORE.with(|g| {
            let mut g = g.borrow_mut();
            let mut light = CellLight::new(x, y, z, 0.8 * dark, 0.8 * dark, 0.6 * dark, 18);
            light.life = 6;
            g.lights.push(light);
            g.flashes.insert(id, Flash { model, age: 0.0 });
        });
    }

    /// `IsoBulletTracerEffects.addEffect`.
    pub(crate) fn bullet_flies(&mut self, chr: Option<&LuaGameCharacterRef>, id: i32, range: f32, end: Option<(f32, f32, f32)>, square: Option<(i32, i32, i32)>) {
        let Some(shooter) = self.somebody(chr, id) else { return };
        let shooter = shooter.borrow();
        let Some(from) = shooter.ballistics_controller.as_ref().map(|b| b.muzzle_position) else { return };
        let ammo = shooter.items.primary_hand_item().and_then(|i| i.borrow().template.ammo_type.as_ref().map(|k| k.to_string()));
        let (fx, fy) = (shooter.vars.forward_x, shooter.vars.forward_y);
        let to = end.map_or([from[0] + fx * range, from[1] + fy * range, from[2]], |(x, y, z)| [x, y, z]);
        let look = tracer::look_of(&self.game_dir, ammo.as_deref().unwrap_or_default());
        GORE.with(|g| g.borrow_mut().tracers.push(Tracer::new(look, from, to, end.and(square))));
    }
}

/// The bits in the air, among the things of the world.
pub(crate) fn draw_bits(cam: &Camera, out: &mut Vec<DrawCmd>) {
    GORE.with(|g| {
        let g = &mut *g.borrow_mut();
        if g.bits.iter().all(|b| b.unseen) {
            return;
        }
        out.push(DrawCmd::GlEnable(gl::DEPTH_TEST));
        out.push(DrawCmd::DepthFunc(gl::LEQUAL));
        out.push(DrawCmd::DepthMask(false));
        out.push(DrawCmd::BlendFunc(gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA));
        for bit in g.bits.iter().filter(|b| !b.unseen && b.age < 1.0) {
            let name = bit.name();
            let pictures = g.pictures.entry(name).or_insert_with(|| {
                (0..3).filter_map(|n| pz_render::get_shared_texture(&format!("{name}_{n}"))).collect()
            });
            if pictures.is_empty() {
                continue;
            }
            let tex = &pictures[(bit.age * 60.0) as usize % pictures.len()];
            let [x, y, z] = bit.at;
            let left = iso::x_to_screen(x, y) - cam.off_x as f32 + tex.offset_x;
            let top = iso::y_to_screen(x, y, z, 0) - cam.off_y as f32 + tex.offset_y;
            let (w, h) = (tex.width as f32, tex.height as f32);
            let depth = iso::square_depth(iso::fastfloor(cam.x), iso::fastfloor(cam.y), x, y, z) * 2.0 - 1.0;
            let c = pz_render::color_to_abgr(0.5, 0.5, 0.5, 1.0 - bit.age);
            out.push(DrawCmd::WorldSprite(
                Sprite {
                    texture: Some(tex.clone()),
                    x: [left, left + w, left + w, left],
                    y: [top, top, top + h, top + h],
                    u: [tex.x_start, tex.x_end, tex.x_end, tex.x_start],
                    v: [tex.y_start, tex.y_start, tex.y_end, tex.y_end],
                    color: [c; 4],
                    flipped: false,
                },
                WorldShader::Default { z: depth },
            ));
        }
        out.push(DrawCmd::DepthMask(true));
    });
}

/// The traces of the bullets, over the world.
pub(crate) fn draw_tracers(cam: &Camera, out: &mut Vec<DrawCmd>) {
    GORE.with(|g| {
        let g = g.borrow();
        if g.tracers.is_empty() {
            return;
        }
        out.push(DrawCmd::GlDisable(gl::DEPTH_TEST));
        out.push(DrawCmd::BlendFunc(gl::SRC_ALPHA, gl::ONE));
        let mut lines = DrawList::default();
        let (jx, jy) = (cam.fix_jiggly_x * cam.zoom, cam.fix_jiggly_y * cam.zoom);
        let on_screen = |[x, y, z]: [f32; 3]| {
            [iso::x_to_screen(x, y) - cam.off_x as f32 + jx, iso::y_to_screen(x, y, z, 0) - cam.off_y as f32 + jy]
        };
        for line in g.tracers.iter().flat_map(Tracer::lines) {
            let (a, b) = (on_screen(line.from), on_screen(line.to));
            let (x, y) = tapered(a, b, line.thickness);
            let [r, g, b, alpha] = line.rgba;
            lines.render4(None, x, y, Rgba(r, g, b, alpha));
        }
        out.extend(lines.cmds);
        out.push(DrawCmd::BlendFunc(gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA));
        out.push(DrawCmd::GlEnable(gl::DEPTH_TEST));
    });
}

/// `SpriteRenderer.renderlinef`: a line thicker at one end.
fn tapered([x1, y1]: [f32; 2], [x2, y2]: [f32; 2], [s, t]: [f32; 2]) -> ([f32; 4], [f32; 4]) {
    let (dx, dy) = (x2 - x1, y2 - y1);
    let long = dx.hypot(dy).max(1.0e-6);
    let (nx, ny) = (-dy / long, dx / long);
    (
        [x1 + nx * s, x2 + nx * t, x2 - nx * t, x1 - nx * s],
        [y1 + ny * s, y2 + ny * t, y2 - ny * t, y1 - ny * s],
    )
}
