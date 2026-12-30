//! The players who play on other computers, as characters of this world:
//! where they are and what they do comes from their copies, and here they
//! only show it.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use pz_characters::character::save::SaveEnv;
use pz_lua_api::bind_character_sim::LuaGameCharacterRef;
use pz_lua_api::{bind_players, LuaManager};

use super::messages::{doing, Here, Look, Loud};
use super::wire::Bytes;
use crate::iso_world::IsoWorld;
use crate::sim::FrameSim;

/// How often somebody's things are looked at, to tell the others when they
/// change.
pub(crate) const LOOK_AGAIN: Duration = Duration::from_millis(500);
/// Further than this from where they should be, somebody jumps there.
const JUMP: f32 = 6.0;

/// Somebody who plays on another computer.
struct Other {
    here: Here,
    /// Where they were when `here` came, and how long ago that was.
    from: (f32, f32, f32),
    since: f32,
    /// How long it takes to get there: what went by between the last two.
    span: f32,
    /// `here.look` has not been shown yet.
    new: bool,
}

/// By place among the players; the first is this copy's own.
pub(crate) struct Others([Option<Other>; bind_players::SEATS]);

impl Default for Others {
    fn default() -> Self {
        Self([const { None }; bind_players::SEATS])
    }
}

/// Every player in the world, those of this computer and the others.
pub(crate) fn everyone() -> [Option<LuaGameCharacterRef>; bind_players::SEATS] {
    std::array::from_fn(|i| bind_players::player(i).or_else(|| bind_players::other(i)))
}

fn places(who: impl Iterator<Item = LuaGameCharacterRef>) -> Vec<[f32; 3]> {
    who.filter_map(|p| p.try_borrow().ok().map(|p| [p.vars.x, p.vars.y, p.vars.z])).collect()
}

pub(super) fn where_we_are() -> Vec<[f32; 3]> {
    places(crate::world_update::local_players().into_iter().flatten())
}

pub(super) fn where_all_are() -> Vec<[f32; 3]> {
    places(everyone().into_iter().flatten())
}

/// The noises this copy's players have made for the zombies, which live in
/// another.
pub(super) fn own_noises() -> Vec<Loud> {
    use pz_lua_api::bind_zombie::NoiseKind;
    pz_lua_api::bind_zombie::noises_made()
        .into_iter()
        .filter(|(r, _)| r.source.is_none_or(|s| s.is_player || s.is_vehicle))
        .map(|(r, kind)| Loud {
            at: (r.x, r.y, r.z),
            radius: r.radius,
            volume: r.volume,
            stress: r.stress_humans,
            ignore: r.zombie_ignore_dist,
            stress_mod: r.stress_mod,
            own: r.source.is_some_and(|s| s.is_player),
            repeating: kind == NoiseKind::Repeating,
        })
        .collect()
}

/// The save's files from `folder` down, but those in `not` and the folders
/// in `not_folders`.
fn files_in(root: &Path, not: &[&str], not_folders: &[&str]) -> std::io::Result<Vec<(String, Vec<u8>)>> {
    let mut found = Vec::new();
    let mut folders = vec![(root.to_path_buf(), String::new())];
    while let Some((folder, name)) = folders.pop() {
        for entry in std::fs::read_dir(&folder)? {
            let entry = entry?;
            let Ok(own) = entry.file_name().into_string() else { continue };
            let full = if name.is_empty() { own.clone() } else { format!("{name}/{own}") };
            if entry.file_type()?.is_dir() {
                if !not_folders.contains(&full.as_str()) {
                    folders.push((entry.path(), full));
                }
            } else if !not.contains(&full.as_str()) && !own.ends_with("-journal") {
                found.push((full, std::fs::read(entry.path())?));
            }
        }
    }
    found.sort();
    Ok(found)
}

impl IsoWorld {
    /// Saves the game, and gives the files of it that somebody who joins
    /// needs. Another thread reads and packs them: they are megabytes, and
    /// the others go on playing.
    pub(super) fn files_for_a_visitor(&mut self, lua: &mut LuaManager, not: &'static [&'static str], not_folders: &'static [&'static str]) -> Result<Receiver<std::io::Result<Vec<(String, Bytes)>>>, String> {
        self.save_during_play(lua).map_err(|e| e.to_string())?;
        let (files, folder) = (self.files.clone(), self.save_dir.clone());
        let (gives, takes) = std::sync::mpsc::channel();
        let packs = move || {
            // What the save left being written.
            if let Some(files) = files {
                files.flush();
            }
            let found = files_in(&folder, not, not_folders);
            let _ = gives.send(found.map(|f| f.into_iter().map(|(name, data)| (name, Bytes::packed(&data))).collect()));
        };
        std::thread::Builder::new().name("para quien entra".into()).spawn(packs).map_err(|e| e.to_string())?;
        Ok(takes)
    }

    /// What was being written while the world went on is in its files.
    fn settles_files(&mut self) -> Result<(), String> {
        if let Some(files) = &self.files {
            files.flush();
        }
        let players = self.player_db.as_mut().and_then(|db| db.store.conn.as_mut());
        for conn in self.vehicles.conn.as_mut().into_iter().chain(players) {
            conn.flush().map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Copies the databases of the save, which has just been made, to `folder`.
    pub(crate) fn puts_databases_in(&mut self, folder: &Path) -> std::io::Result<()> {
        self.settles_files().map_err(std::io::Error::other)?;
        std::fs::create_dir_all(folder)?;
        for file in std::fs::read_dir(&self.save_dir)?.flatten().filter(|f| f.path().extension().is_some_and(|e| e == "db")) {
            std::fs::copy(file.path(), folder.join(file.file_name()))?;
        }
        Ok(())
    }

    /// The game's mode, its name, and a number that tells it from others
    /// with the same name.
    pub(super) fn which_game(&self) -> (String, String, u32) {
        let part = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_string_lossy().into_owned();
        let seed = self.world_gen_params.borrow().seed_string.clone();
        let name = part(self.save_dir.file_name());
        let mark = pz_anim::player::mirror::clip_mark(&format!("{name}/{seed}"));
        (part(self.save_dir.parent().and_then(Path::file_name)), name, mark)
    }

    /// Whether chunk `at` is as it will be when somebody gets there: loaded,
    /// with its loot.
    pub(super) fn chunk_is_ready(&self, at: (i32, i32)) -> bool {
        self.complete.contains(&at)
    }

    /// The chunk `at` as a save would have it.
    pub(super) fn chunk_for_a_visitor(&mut self, at: (i32, i32)) -> Result<Vec<u8>, String> {
        let bytes = self.with_stream(|_, cell, ctx| {
            let chunk = cell.chunks.get(&at)?;
            Some(pz_world::streamer::ChunkStreamer::chunk_bytes(chunk, ctx))
        });
        bytes.flatten().unwrap_or_else(|| Err("no está".into()))
    }

    /// Somebody is about to be around chunk `at`: the map there loads.
    pub(super) fn other_enters(&mut self, place: usize, (wx, wy): (i32, i32)) {
        let Some(s) = self.streamer.as_mut() else { return };
        while s.num_players() <= place {
            s.add_map();
        }
        s.open_map(place);
        let w = pz_world::chunk::CHUNK_WIDTH as f32;
        self.others.0[place] = Some(Other {
            here: Here {
                turn: 0,
                at: ((wx as f32 + 0.5) * w, (wy as f32 + 0.5) * w, 0.0),
                forward: (0.0, 1.0),
                doing: doing::HIDDEN,
                health: 1.0,
                reaction: String::new(),
                seat: None,
                look: Look { facing: Default::default(), tracks: Vec::new() },
            },
            from: ((wx as f32 + 0.5) * w, (wy as f32 + 0.5) * w, 0.0),
            since: 0.0,
            span: 0.1,
            new: true,
        });
    }

    pub(super) fn other_leaves(&mut self, place: usize) {
        self.others.0[place] = None;
        if let Some(chr) = bind_players::other(place) {
            super::cars::out(&chr);
            let id = chr.borrow().id;
            self.lets_animals_go(id);
        }
        bind_players::set_other(place, None);
        if !super::is_guest() && self.streamer.as_ref().is_some_and(|s| s.num_players() > place && place > 0) {
            self.with_stream(|s, cell, ctx| s.close_map(place, cell, ctx));
        }
    }

    /// Where the map has to be for those who play on other computers.
    pub(crate) fn others_positions(&self) -> [Option<(f32, f32)>; bind_players::SEATS] {
        std::array::from_fn(|i| self.others.0[i].as_ref().map(|o| (o.here.at.0, o.here.at.1)))
    }

    /// The character of somebody who plays on another computer, from what a
    /// save of it would have: new, or as it is now.
    pub(super) fn put_other(&mut self, place: usize, name: &str, bytes: &[u8]) -> Result<(), String> {
        let sm = pz_lua_api::bind_registry::shared_script_manager();
        let chars = pz_lua_api::bind_characters::shared_characters();
        let chr: LuaGameCharacterRef = Rc::new(RefCell::new(self.new_iso_player(&sm, &mut chars.borrow_mut())?));
        {
            let tables = self.save_tables.as_ref().ok_or("SaveTables")?;
            let items: &dyn pz_inventory::env::ItemEnv = self.items.as_deref().ok_or("items")?;
            let env = SaveEnv { items, tables };
            let mut r = pz_inventory::io::Reader::new(bytes);
            let ctx = pz_characters::character::context::DefaultSimContext;
            pz_characters::character::save::load_player_ref(&chr, &sm, &chars, &ctx, &env, &mut r, crate::iso_world::WORLD_VERSION, &mut |_| {})
                .map_err(|e| format!("{e:?}"))?;
        }
        let known = bind_players::other(place);
        let chr = match &known {
            None => chr,
            Some(known) => {
                pz_lua_api::bind_character_sim::becomes(known, &chr);
                let (mut now, mut was) = (known.borrow_mut(), chr.borrow_mut());
                // The same body for the models and for who looks at it, in
                // the same seat, with the same ropes.
                now.id = was.id;
                now.turn.alpha = was.turn.alpha;
                now.path.vehicle = was.path.vehicle;
                now.path.vehicle_seat = was.path.vehicle_seat;
                now.path.current_square = was.path.current_square;
                now.player.attached_animals = std::mem::take(&mut was.player.attached_animals);
                now.player.lured_animals = std::mem::take(&mut was.player.lured_animals);
                now.player.luring_animals = was.player.luring_animals;
                std::mem::swap(&mut now.chat, &mut was.chat);
                (now.vars.x, now.vars.y, now.vars.z) = (was.vars.x, was.vars.y, was.vars.z);
                drop((now, was));
                known.clone()
            }
        };
        {
            let mut c = chr.borrow_mut();
            c.player.player_index = place as i32;
            c.player.elsewhere = true;
            c.player.name_elsewhere = name.to_string();
            c.set_username(Some(name));
        }
        let new = self.others.0[place].get_or_insert_with(|| {
            let c = chr.borrow();
            let at = (c.vars.x, c.vars.y, c.vars.z);
            let look = Look { facing: Default::default(), tracks: Vec::new() };
            let here = Here { turn: 0, at, forward: (c.vars.forward_x, c.vars.forward_y), doing: 0, health: 1.0, reaction: String::new(), seat: None, look };
            Other { here, from: at, since: 0.0, span: 0.1, new: true }
        });
        if known.is_none() {
            new.from = { let c = chr.borrow(); (c.vars.x, c.vars.y, c.vars.z) };
        }
        put_in_place(&mut chr.borrow_mut(), new);
        bind_players::set_other(place, Some(chr));
        Ok(())
    }

    /// Somebody who plays on another computer is like that now.
    pub(super) fn other_is(&mut self, place: usize, here: Here) {
        let Some(other) = self.others.0[place].as_mut() else { return };
        let now = other.now();
        let far = (now.0 - here.at.0).hypot(now.1 - here.at.1) > JUMP || (now.2 - here.at.2).abs() > 1.5;
        other.from = if far { here.at } else { now };
        other.span = other.since.clamp(0.05, 0.3);
        other.since = 0.0;
        other.here = here;
        other.new = true;
    }

    /// Those who play elsewhere, in the seats they say. Gives who has found
    /// theirs taken.
    pub(super) fn seat_others(&mut self) -> Vec<usize> {
        let mut without = Vec::new();
        for (place, other) in self.others.0.iter().enumerate() {
            let (Some(other), Some(chr)) = (other, bind_players::other(place)) else { continue };
            if !super::cars::sit(&chr, other.here.seat) {
                without.push(place);
            }
        }
        without
    }

    pub(super) fn last_here(&self, place: usize) -> Option<Here> {
        self.others.0[place].as_ref().map(|o| o.here.clone())
    }

    /// A noise around the player in `place`.
    pub(super) fn loud_from_elsewhere(&mut self, lua: &mut LuaManager, place: usize, noise: &Loud) {
        use pz_lua_api::bind_zombie::{emit_world_sound, NoiseKind};
        let Some(player) = bind_players::other(place) else { return };
        let request = pz_characters::character::context::WorldSoundRequest {
            source: noise.own.then(|| player.borrow().sound_source()),
            x: noise.at.0,
            y: noise.at.1,
            z: noise.at.2,
            radius: noise.radius,
            volume: noise.volume,
            stress_humans: noise.stress,
            zombie_ignore_dist: noise.ignore,
            stress_mod: noise.stress_mod,
        };
        let kind = if noise.repeating { NoiseKind::Repeating } else { NoiseKind::Once };
        let by = if noise.own { pz_lua_api::bind_character_sim::character_value(&player) } else { pz_kahlua::Value::Nil };
        if let Err(e) = emit_world_sound(&mut lua.thread, request, by, kind) {
            self.log_update_error(format!("Un ruido de otro: {e}"));
        }
    }

    /// A zombie our player struck has died where it lives.
    pub(super) fn we_killed(&mut self) {
        let Some(player) = bind_players::player(0) else { return };
        let chars = pz_lua_api::bind_characters::shared_characters();
        let mut c = player.borrow_mut();
        c.zombie_kills += 1;
        let stress = chars.borrow().sim.character_stats.field("STRESS");
        if let Ok(stress) = stress {
            c.stats.remove(&stress, 0.02);
        }
    }

    /// Everybody else, `seconds` further on.
    pub(crate) fn move_others(&mut self, seconds: f32) {
        for (place, other) in self.others.0.iter_mut().enumerate() {
            let (Some(other), Some(chr)) = (other.as_mut(), bind_players::other(place)) else { continue };
            other.since += seconds;
            put_in_place(&mut chr.borrow_mut(), other);
        }
    }

    /// Their bodies, `dt` seconds further on.
    pub(crate) fn animate_others(&mut self, models: &mut crate::world_models::WorldModels, dt: f32, days: f32, ids: &mut Vec<i32>, errors: &mut Vec<String>) {
        for (place, other) in self.others.0.iter_mut().enumerate() {
            let (Some(other), Some(chr)) = (other.as_mut(), bind_players::other(place)) else { continue };
            let mut chr = chr.borrow_mut();
            ids.push(chr.id);
            let new = std::mem::take(&mut other.new);
            if let Err(e) = models.update_mirror(&mut chr, &other.here.look, new, dt, days) {
                errors.push(e);
            }
        }
    }

    /// The whole character of this copy's player, as a save keeps it, and
    /// what tells whether it has changed for who looks at it.
    pub(super) fn own_person(&self, last: Option<u64>) -> Option<(u64, Option<Vec<u8>>)> {
        let player = bind_players::player(0)?;
        let mark = look_mark(&player);
        if last == Some(mark) {
            return Some((mark, None));
        }
        let tables = self.save_tables.as_ref()?;
        let items: &dyn pz_inventory::env::ItemEnv = self.items.as_deref()?;
        let env = SaveEnv { items, tables };
        let sm = pz_lua_api::bind_registry::shared_script_manager();
        let chars = pz_lua_api::bind_characters::shared_characters();
        let sim = FrameSim::capture();
        match pz_lua_api::world_save::local_player_data_ref(&player, 1, &sm, &chars, &sim, &env) {
            Ok(data) => Some((mark, Some(data.bytes))),
            Err(e) => {
                eprintln!("El personaje no se puede mandar a los demás: {e}");
                Some((mark, None))
            }
        }
    }

    /// Where this copy's player is and what they do.
    pub(super) fn own_here(&self, turn: u32) -> Option<Here> {
        let player = bind_players::player(0)?;
        let c = player.borrow();
        let look = match self.models.as_ref().and_then(|m| m.animation(c.id)) {
            Some((p, _)) => Look { facing: p.facing(), tracks: p.looks() },
            None => Look { facing: Default::default(), tracks: Vec::new() },
        };
        let is = |b: bool, bit: u32| if b { bit } else { 0 };
        let doing = is(c.is_aiming(), doing::AIMING)
            | is(c.is_sneaking(), doing::SNEAKING)
            | is(c.running, doing::RUNNING)
            | is(c.environment.sprinting, doing::SPRINTING)
            | is(c.player.just_moved, doing::MOVING)
            | is(c.vars.on_floor, doing::ON_FLOOR)
            | is(c.is_asleep(), doing::ASLEEP)
            | is(c.is_sitting(), doing::SITTING)
            | is(c.is_dead(), doing::DEAD)
            | is(c.vars.died_body || self.newcomer_at().is_some(), doing::HIDDEN)
            | is(c.vars.on_fire, doing::BURNING);
        Some(Here {
            turn,
            // Who is to come next needs the map there.
            at: self.newcomer_at().map_or((c.vars.x, c.vars.y, c.vars.z), |(x, y)| (x, y, 0.0)),
            forward: (c.vars.forward_x, c.vars.forward_y),
            doing,
            health: c.body_damage.health(),
            reaction: c.vars.hit_reaction.clone(),
            seat: c.path.vehicle.map(|v| (v, c.path.vehicle_seat)),
            look,
        })
    }
}

impl Other {
    fn now(&self) -> (f32, f32, f32) {
        let part = (self.since / self.span).clamp(0.0, 1.0);
        let on = |a: f32, b: f32| a + (b - a) * part;
        (on(self.from.0, self.here.at.0), on(self.from.1, self.here.at.1), on(self.from.2, self.here.at.2))
    }
}

/// `chr` where `other` is now, doing what they do.
fn put_in_place(chr: &mut pz_lua_api::bind_character_sim::LuaGameCharacter, other: &Other) {
    let (x, y, z) = other.now();
    let is = |bit: u32| other.here.doing & bit != 0;
    // The car puts who sits in it.
    let seated = chr.path.vehicle.is_some();
    let v = &mut chr.vars;
    if !seated {
        (v.last_x, v.last_y) = (v.x, v.y);
        (v.x, v.y, v.z) = (x, y, z);
        (v.next_x, v.next_y) = (x, y);
    }
    (v.forward_x, v.forward_y) = other.here.forward;
    v.is_aiming = is(doing::AIMING);
    v.on_floor = is(doing::ON_FLOOR);
    v.died_body = is(doing::HIDDEN);
    v.hit_reaction.clone_from(&other.here.reaction);
    chr.burns_elsewhere(is(doing::BURNING));
    chr.running = is(doing::RUNNING);
    chr.environment.sneaking = is(doing::SNEAKING);
    chr.environment.sprinting = is(doing::SPRINTING);
    chr.asleep = is(doing::ASLEEP);
    chr.player.just_moved = is(doing::MOVING);
    if !seated {
        chr.path.current_square = Some((x.floor() as i32, y.floor() as i32, z.floor() as i32));
    }
    chr.health = if is(doing::DEAD) { 0.0 } else { 1.0 };
    chr.body_damage.overall_body_health = if is(doing::DEAD) { 0.0 } else { other.here.health.max(1.0) };
}

/// Changes when somebody who looks at the character would see another thing:
/// what it wears and holds, its hair, its wounds, what it carries.
fn look_mark(player: &LuaGameCharacterRef) -> u64 {
    use std::hash::{Hash, Hasher};
    let c = player.borrow();
    let mut h = rustc_hash::FxHasher::default();
    (c.items.primary_hand_item, c.items.secondary_hand_item).hash(&mut h);
    c.items.inventory.borrow().items.iter().for_each(|i| i.borrow().id.hash(&mut h));
    c.items.worn_items.iter().flat_map(|w| w.items()).for_each(|w| w.item.hash(&mut h));
    c.items.attached_items.iter().flat_map(|w| w.items()).for_each(|w| w.item().hash(&mut h));
    if let Some(v) = &c.human_visual {
        format!("{v:?}").hash(&mut h);
    }
    c.body_damage.parts.iter().for_each(|p| (p.bandaged, p.bleeding, p.bitten, p.scratched, p.cut, p.splint).hash(&mut h));
    h.finish()
}
