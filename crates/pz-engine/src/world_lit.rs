//! What glows because it has power, and the time the clocks show: which of
//! the things drawn show their lit picture (`IsoObject.shouldShowOnOverlay`
//! and those of `IsoLightSwitch`, `IsoStove` and `IsoGenerator`), and where
//! the hands of the clocks are (`IsoObject.renderClockHands`).
//!
//! The original asks each thing every frame it is drawn. Here the chunks take
//! turns, a few a frame, and the chunks' pictures are only made again when
//! something goes on or off.

use std::collections::HashMap;
use std::rc::Rc;

use pz_iso_render::chunk::dirty;
use pz_iso_render::cutaways::CutawayWorld;
use pz_iso_render::lit::{Clock, ClockLook, Hand};
use pz_kahlua::Value;
use pz_scripts::objects::models::clock::{ClockScript, HandScript};
use pz_scripts::ScriptType;
use pz_world::objects::{ObjectKind, ObjectSprite};
use pz_world::world_state::WorldState;
use pz_world::{IsoGridSquare, IsoObject};
use rustc_hash::FxHashMap;

use crate::world_render::WorldRender;

/// Each chunk is looked at once in so many frames.
const TURNS: u32 = 8;
/// And one that is not on the screen, so many times less often.
const FAR: u32 = 4;

/// The hour of a clock that never had power.
const STOPPED: f32 = 7.0;

/// Where a clock keeps the hour it stopped at.
const LAST_TIME: &str = "LastTimeofDay";

/// A thing with a lit picture, or a clock.
struct Thing {
    at: (i32, i32, i32),
    id: u32,
    clock: Option<Rc<ClockLook>>,
}

#[derive(Default)]
pub(crate) struct WorldLit {
    /// Each drawn chunk's things, and the renderer's revision of the chunk
    /// they were looked for at.
    chunks: FxHashMap<(i32, i32), (u64, Vec<Thing>)>,
    /// The kinds of clock with hands, by the name of their sprite.
    clocks: Option<HashMap<String, Rc<ClockLook>>>,
    turn: u32,
}

/// What each clock is drawn as without its painted hands, by sprite.
pub(crate) fn blank_clocks() -> HashMap<String, String> {
    scripts(|name, c| Some((name.to_string(), c.replacement_sprite.clone()?)))
}

fn scripts<T>(mut f: impl FnMut(&str, &ClockScript) -> Option<(String, T)>) -> HashMap<String, T> {
    let sm = pz_lua_api::bind_registry::shared_script_manager();
    sm.get_all::<ClockScript>(ScriptType::Clock)
        .iter()
        .filter_map(|c| {
            let c = c.try_borrow().ok()?;
            let name = c.base.script_object_name().to_string();
            f(&name, &c)
        })
        .collect()
}

fn hand(h: &HandScript) -> Option<Hand> {
    let texture = pz_render::get_shared_texture(h.texture.as_deref()?)?;
    let (mut forward, mut backward, mut thickness) = (h.length, 0.0, h.thickness);
    if !h.texture_axis_x.is_nan() && !h.texture_axis_y.is_nan() {
        forward = h.length * h.texture_axis_y;
        backward = h.length * (1.0 - h.texture_axis_y);
        thickness = texture.width as f32 * (h.length / texture.height as f32);
    }
    Some(Hand { texture, forward, backward, thickness, rgba: [h.r, h.g, h.b, h.a] })
}

fn clock_looks() -> HashMap<String, Rc<ClockLook>> {
    scripts(|name, c| {
        (!c.replacement_only).then(|| {
            let look = ClockLook { offset: [c.hand_x, c.hand_y, c.hand_z], north: c.north, hour: hand(&c.hour_hand), minute: hand(&c.minute_hand) };
            (name.to_string(), Rc::new(look))
        })
    })
}

/// `ItemContainer.isSquarePowered(square, true)`.
fn square_powered(ws: &WorldState<'_>, sq: &IsoGridSquare) -> bool {
    let grid = ws.has_grid_power(sq);
    let next_to_a_room = || {
        [(0, -1), (0, 1), (-1, 0), (1, 0)]
            .iter()
            .any(|(dx, dy)| ws.cell.get_grid_square(sq.x + dx, sq.y + dy, sq.z).is_some_and(|s| s.try_borrow().is_ok_and(|s| s.room_id != -1)))
    };
    grid && sq.room_id != -1 || ws.have_electricity(sq) || grid && next_to_a_room()
}

/// `checkObjectPowered()`: `o` on `sq`, or another piece of the same thing
/// (`getSpriteGridObjects`), has power.
fn powered(ws: &WorldState<'_>, sq: &IsoGridSquare, o: &IsoObject, night: bool) -> bool {
    if o.says("unplugged") {
        return false;
    }
    let ObjectSprite::Tile(index) = o.sprite else { return square_powered(ws, sq) };
    let Some(sprite) = ws.sprites.sprites.get(index) else { return false };
    let has = |key: &str| sprite.properties.has_name(&ws.sprites.alias, key);
    if has("streetlight") {
        return night && ws.has_grid_power(sq);
    }
    // A petrol pump stands outside.
    if has("fuelAmount") {
        return ws.have_electricity(sq) || ws.has_grid_power(sq);
    }
    if square_powered(ws, sq) {
        return true;
    }
    let Some(grid) = sprite.sprite_grid.map(|g| &ws.sprites.grids[g]) else { return false };
    let Some((x, y, z)) = grid.sprite_pos(index) else { return false };
    let pieces = grid.sprites.iter().flatten().filter(|&&s| s != index);
    pieces.filter_map(|&s| Some((s, grid.sprite_pos(s)?))).any(|(s, (px, py, pz))| {
        let there = ws.cell.get_grid_square(sq.x + px - x, sq.y + py - y, sq.z + pz - z);
        there.is_some_and(|there| {
            there.try_borrow().is_ok_and(|there| {
                let piece = |o: &pz_world::ObjectSlot| o.try_borrow().is_ok_and(|o| matches!(o.sprite, ObjectSprite::Tile(i) if i == s));
                there.objects.iter().any(piece) && square_powered(ws, &there)
            })
        })
    })
}

/// `shouldShowOnOverlay()`, but for the square having been seen.
fn glows(ws: &WorldState<'_>, sq: &IsoGridSquare, o: &IsoObject, night: bool) -> bool {
    if !o.on_overlay.0.is_nil() {
        return false;
    }
    match &o.kind {
        ObjectKind::Generator(g) => g.activated,
        ObjectKind::Stove(s) => s.activated,
        // Theirs are flames.
        ObjectKind::Fireplace(_) | ObjectKind::Barbecue(_) => false,
        ObjectKind::LightSwitch(s) => {
            let mains = ws.has_electricity_around(sq, s);
            let battery = s.use_battery && s.has_battery && s.power > 0.0;
            let on = s.activated && (battery || !s.use_battery && mains);
            // The switch of a room glows while the room is dark.
            let on = if s.light_room { !on && mains } else { on };
            on && (!s.street_light || night && ws.has_grid_power(sq))
        }
        _ => powered(ws, sq, o, night),
    }
}

/// The hour a clock shows: the time of day while it has power, else the hour
/// it stopped at.
fn clock_time(ws: &WorldState<'_>, sq: &IsoGridSquare, o: &mut IsoObject, now: f32) -> f32 {
    let inside = sq.room_id != -1 || sq.associated_building.is_some();
    let runs = inside && ws.has_grid_power(sq) || ws.have_electricity(sq);
    let last = |o: &mut IsoObject| o.install_runtime_mod_data().ok().and_then(|t| t.get_str(LAST_TIME).as_num()).map(|t| t as f32);
    if !runs {
        // Not to give mod data to every clock that never ran.
        return if o.has_mod_data().unwrap_or(false) { last(o).unwrap_or(STOPPED) } else { STOPPED };
    }
    if last(o).is_none_or(|t| (t - now).abs() > 0.2) {
        if let Ok(t) = o.install_runtime_mod_data() {
            t.set_str(LAST_TIME, Value::Num(now as f64));
        }
    }
    now
}

/// The things of a chunk that can glow or tell the time.
fn things(render: &WorldRender, at: (i32, i32), clocks: &HashMap<String, Rc<ClockLook>>) -> Vec<Thing> {
    let Some(&(min, max)) = render.world.chunks.get(&at) else { return Vec::new() };
    let mut found = Vec::new();
    for z in min..=max {
        for (x, y) in (0..64).map(|i| (at.0 * 8 + i % 8, at.1 * 8 + i / 8)) {
            let Some(sq) = render.world.squares.get(&(x, y, z)) else { continue };
            for o in &sq.objects {
                let Some(sprite) = o.sprite.as_ref() else { continue };
                let clock = clocks.get(&sprite.name).cloned();
                if sprite.lit.is_some() || clock.is_some() {
                    found.push(Thing { at: (x, y, z), id: o.id, clock });
                }
            }
        }
    }
    found
}

impl WorldLit {
    /// Once a frame, before the world is drawn. `now` is the time of day.
    pub fn update(&mut self, ws: &WorldState<'_>, render: &mut WorldRender, night: bool, now: f32) {
        self.turn = (self.turn + 1) % (TURNS * FAR);
        let clocks = self.clocks.get_or_insert_with(clock_looks);
        let drawn: Vec<(i32, i32)> = render.world.chunks.keys().copied().collect();
        if self.chunks.len() > drawn.len() {
            self.chunks.retain(|at, _| render.world.chunks.contains_key(at));
        }
        for at in drawn {
            let Some(revision) = render.world.revision(at.0, at.1) else { continue };
            let new = self.chunks.get(&at).is_none_or(|&(then, _)| then != revision);
            if new {
                self.chunks.insert(at, (revision, things(render, at, clocks)));
            }
            let Some((_, things)) = self.chunks.get(&at).filter(|(_, t)| !t.is_empty()) else { continue };
            let turn = (at.0.wrapping_mul(3).wrapping_add(at.1) as u32) % (TURNS * FAR);
            let its_turn = turn == self.turn || turn % TURNS == self.turn % TURNS && render.world.on_screen.binary_search(&at).is_ok();
            if new || its_turn {
                for thing in things {
                    look(thing, ws, render, night, now);
                }
            }
        }
    }
}

fn look(thing: &Thing, ws: &WorldState<'_>, render: &mut WorldRender, night: bool, now: f32) {
    let (x, y, z) = thing.at;
    let Some(sq) = ws.cell.get_grid_square(x, y, z) else { return };
    let Ok(sq) = sq.try_borrow() else { return };
    let Some(slot) = sq.objects.iter().find(|o| o.try_borrow().is_ok_and(|o| o.id == thing.id)) else { return };
    let Ok(mut o) = slot.owner_slot().try_borrow_mut() else { return };
    let time = thing.clock.as_ref().map(|look| Clock { look: look.clone(), time: clock_time(ws, &sq, &mut o, now) });
    let Some(ro) = render.world.squares.get_mut(&(x, y, z)).and_then(|s| s.objects.iter_mut().find(|r| r.id == thing.id)) else { return };
    let lit = ro.sprite.as_ref().is_some_and(|s| s.lit.is_some()) && glows(ws, &sq, &o, night);
    ro.clock = time.map(Box::new);
    // What it has attached goes over the lit picture, so out of the chunk's.
    let again = lit != ro.lit && !(ro.attached.is_empty() && ro.overlay.is_none() && ro.wall_blood.is_empty());
    ro.lit = lit;
    if again {
        render.redraw(x.div_euclid(8), y.div_euclid(8), z, dirty::REDRAW);
    }
}
