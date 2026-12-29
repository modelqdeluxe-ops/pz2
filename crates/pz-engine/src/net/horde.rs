//! The zombies of a shared game. They live in the copy of who hosts, which
//! tells the others of those around them ([`Flock`]); there each is a
//! [`Puppet`], and what is done to one goes back ([`Deed`]).

use std::cell::RefCell;
use std::rc::Rc;

use pz_anim::player::mirror::TrackLook;
use pz_characters::character::animal::hurt::AnimalAttack;
use pz_characters::character::elsewhere::{Blow, Grab, Puppet, Push, Whereabouts, DOING, VOICES};
use pz_characters::character::state::{StateCx, StateWorld};
use pz_characters::character::zombie::ZombieSpawn;
use pz_characters::character::{GameCharacter, SimEvent};
use pz_inventory::io::{Reader, Writer};
use pz_inventory::visual::{HumanVisual, ItemVisual};
use pz_lua_api::bind_character_sim::{LuaGameCharacter, LuaGameCharacterRef};
use pz_lua_api::bind_characters::LuaItem;
use pz_lua_api::{bind_players, LuaManager};
use rustc_hash::{FxHashMap, FxHashSet};

use super::animals::Arrival;
use super::messages::{Noise, ToGuest, DATAGRAM};
use super::wire::{get_angle, put_angle, wire_struct, Bytes, Wire};
use crate::iso_world::IsoWorld;
use crate::sim::FrameSim;
use crate::world_update::{died_since, with_states_characters_and_path, LentModels};

/// What was done here that happens in another copy.
#[derive(Debug)]
pub(crate) enum Deed {
    Blow(Blow),
    Push(Push),
    /// The zombie `zombie` has got hold of the player `who`: their ids.
    Grab { who: i32, zombie: i32, how: Grab },
    /// The player `who` has killed one with a car.
    Kill { who: i32 },
    /// An animal has hit the player `who`.
    Ram { who: i32, attack: AnimalAttack },
}

thread_local! {
    static DEEDS: RefCell<Vec<Deed>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn deeds() -> Vec<Deed> {
    DEEDS.with(|d| std::mem::take(&mut *d.borrow_mut()))
}

pub(crate) fn kills(who: i32) {
    DEEDS.with(|d| d.borrow_mut().push(Deed::Kill { who }));
}

pub(crate) fn rams(who: i32, attack: AnimalAttack) {
    DEEDS.with(|d| d.borrow_mut().push(Deed::Ram { who, attack }));
}

/// Keeps `e` for the others if it is for them.
pub(crate) fn is_for_others(e: &SimEvent) -> bool {
    let deed = match e {
        SimEvent::BlowElsewhere(b) => Deed::Blow((**b).clone()),
        SimEvent::PushElsewhere(p) => Deed::Push((**p).clone()),
        SimEvent::GrabElsewhere { who, zombie, how } => Deed::Grab { who: *who, zombie: *zombie, how: how.clone() },
        _ => return false,
    };
    super::trace(|| format!("hecho {deed:?}"));
    DEEDS.with(|d| d.borrow_mut().push(deed));
    true
}

/// Zombies told of to one guest at each beat, new ones and bytes of them on
/// their way.
const NEW: usize = 40;
pub(super) const NEW_ON_THE_WAY: usize = 64 << 10;
/// Bytes of gestures in a beat.
const GESTURES: usize = 9000;
/// Beats after which one is told of though nothing has changed.
const AGAIN: u32 = 20;

/// How a guest has been told of a zombie.
struct Shown {
    number: u16,
    /// When it was last told where it is, and what.
    told: u32,
    is: Whereabouts,
    /// [`gestures_mark`], and when they were sent.
    gestures: u64,
    gestured: u32,
    looks: u64,
    /// It is still around.
    here: bool,
}

/// The zombies a guest knows of.
#[derive(Default)]
pub(super) struct Flock {
    shown: FxHashMap<i32, Shown>,
    ids: FxHashMap<u16, i32>,
    next: u16,
    beat: u32,
}

/// What the guest has to be told at a beat.
#[derive(Default)]
pub(super) struct Tidings {
    /// In order, none may be lost.
    pub sure: Vec<ToGuest>,
    pub now: Vec<ToGuest>,
}

wire_struct! {
    /// A zombie the guest did not know of, or one that looks different.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Newcomer {
        pub number: u16,
        pub female: bool,
        pub skeleton: bool,
        pub outfit: i32,
        pub speed: i32,
        pub voice: String,
        /// `HumanVisual.save` and the `ItemVisual`s.
        pub looks: Bytes,
        /// Where and what: the weapons stuck in it.
        pub attached: Vec<(String, String)>,
        pub is: Whereabouts,
        pub tracks: Vec<TrackLook>,
    }
}

impl Wire for Whereabouts {
    fn put(&self, out: &mut Vec<u8>) {
        (self.at[0], self.at[1], self.at[2]).put(out);
        self.put_rest(out);
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        let (x, y, z) = Wire::get(from)?;
        Self::get_rest([x, y, z], from)
    }
}

trait Rest: Sized {
    fn put_rest(&self, out: &mut Vec<u8>);
    fn get_rest(at: [f32; 3], from: &mut &[u8]) -> Option<Self>;
}

impl Rest for Whereabouts {
    /// All but where.
    fn put_rest(&self, out: &mut Vec<u8>) {
        put_angle(self.angle, out);
        self.doing.put(out);
        let bits = [self.on_floor, self.crawls, self.runs, self.fake_dead, self.dead];
        let bits: u16 = bits.iter().enumerate().map(|(i, b)| u16::from(*b) << i).sum();
        let after = self.after.map_or(0, |a| u16::from(a.min(Whereabouts::ANOTHER)) + 1);
        (bits | after << 5 | u16::from(self.voice & 15) << 8 | u16::from(self.burns) << 15).put(out);
    }
    fn get_rest(at: [f32; 3], from: &mut &[u8]) -> Option<Self> {
        let angle = get_angle(from)?;
        let doing = u8::get(from)?;
        let bits = u16::get(from)?;
        let is = |i: u16| bits & (1 << i) != 0;
        let after = (bits >> 5 & 7) as u8;
        Some(Whereabouts {
            at,
            angle,
            doing: doing.min(DOING.len() as u8 - 1),
            burns: is(15),
            voice: ((bits >> 8) as u8 & 15).min(VOICES.len() as u8 - 1),
            on_floor: is(0),
            crawls: is(1),
            runs: is(2),
            fake_dead: is(3),
            dead: is(4),
            after: after.checked_sub(1),
        })
    }
}

/// Bytes [`put_move`] takes.
const MOVE: usize = 13;

/// `is` in few bytes, from the square `base`.
fn put_move(number: u16, is: &Whereabouts, base: (i32, i32), out: &mut Vec<u8>) {
    number.put(out);
    for v in [(is.at[0] - base.0 as f32) * 100.0, (is.at[1] - base.1 as f32) * 100.0, is.at[2] * 256.0] {
        (v.round() as i16).put(out);
    }
    is.put_rest(out);
}

pub(super) fn get_move(base: (i32, i32), from: &mut &[u8]) -> Option<(u16, Whereabouts)> {
    let number = u16::get(from)?;
    let x = f32::from(i16::get(from)?) / 100.0 + base.0 as f32;
    let y = f32::from(i16::get(from)?) / 100.0 + base.1 as f32;
    let z = f32::from(i16::get(from)?) / 256.0;
    Some((number, Whereabouts::get_rest([x, y, z], from)?))
}

/// Tells when the tracks are others: the clips and, roughly, how much each
/// weighs and how fast it goes.
fn gestures_mark(player: &pz_anim::AnimationPlayer) -> u64 {
    use std::hash::Hasher;
    let mut h = rustc_hash::FxHasher::default();
    for t in player.shown_tracks() {
        if let Some(clip) = &t.current_clip {
            h.write_usize(Rc::as_ptr(clip) as *const u8 as usize);
            h.write_u8((t.blend_weight() * 3.0).round() as u8);
            h.write_i32((t.speed_delta() * 8.0).round() as i32);
        }
    }
    h.finish()
}

/// Tells when somebody who looks at `z` would see another body.
fn looks_mark(z: &LuaGameCharacter) -> u64 {
    use std::hash::{Hash, Hasher};
    if z.is_animal() {
        return super::marks::animal(z);
    }
    let mut h = rustc_hash::FxHasher::default();
    (z.zombie.item_visuals.len(), z.zombie.attached_items.len(), z.health.to_bits()).hash(&mut h);
    h.finish()
}

fn newcomer(number: u16, z: &LuaGameCharacter, is: Whereabouts, tracks: Vec<TrackLook>) -> Option<Newcomer> {
    let mut w = Writer::new();
    z.human_visual.as_ref()?.save(&mut w);
    w.i32(z.zombie.item_visuals.len() as i32);
    z.zombie.item_visuals.iter().for_each(|v| v.save(&mut w));
    Some(Newcomer {
        number,
        female: z.zombie.female,
        skeleton: z.zombie.is_skeleton,
        outfit: z.zombie.persistent_outfit_id,
        speed: z.zombie.speed_type,
        voice: z.voice_prefix(),
        looks: Bytes(w.buf),
        attached: z.zombie.attached_items.iter().map(|(at, item)| (at.clone(), item.get_full_type())).collect(),
        is,
        tracks,
    })
}

/// How many beats go by between two news of a zombie `away` squares from
/// who is told.
fn every(away: f32) -> u32 {
    match away {
        a if a < 15.0 => 1,
        a if a < 30.0 => 2,
        a if a < 50.0 => 4,
        _ => 8,
    }
}

impl Flock {
    /// The zombie the guest calls `number`.
    pub fn id(&self, number: u16) -> Option<i32> {
        self.ids.get(&number).copied()
    }

    pub fn number(&self, id: i32) -> Option<u16> {
        self.shown.get(&id).map(|s| s.number)
    }

    /// The guest itself has made the animal `id` look like this.
    pub fn knows(&mut self, id: i32, looks: u64) {
        if let Some(s) = self.shown.get_mut(&id) {
            s.looks = looks;
        }
    }

    fn free_number(&mut self) -> u16 {
        // The last is that of those without one.
        while self.next == u16::MAX || self.ids.contains_key(&self.next) {
            self.next = self.next.wrapping_add(1);
        }
        let number = self.next;
        self.next = self.next.wrapping_add(1);
        number
    }

    /// What a guest at `at`, whose map has the chunks `has`, does not know
    /// yet of the zombies around. `busy`: much is on its way to them.
    pub fn tell(&mut self, world: &IsoWorld, at: (f32, f32), has: &FxHashSet<(i32, i32)>, busy: bool) -> Tidings {
        self.beat += 1;
        let beat = self.beat;
        let mut out = Tidings::default();
        let Some(models) = world.models.as_ref() else { return out };
        let places: Vec<(i32, u8)> = super::people::everyone()
            .iter()
            .enumerate()
            .filter_map(|(n, p)| Some((p.as_ref()?.borrow().id, n as u8)))
            .collect();
        let place = |id: i32| places.iter().find(|p| p.0 == id).map(|p| p.1);
        let base = (at.0.floor() as i32, at.1.floor() as i32);
        let width = pz_world::chunk::CHUNK_WIDTH;
        self.shown.values_mut().for_each(|s| s.here = false);
        let mut new: Vec<(f32, usize)> = Vec::new();
        let mut moves: Vec<u8> = Vec::new();
        let mut gestures: Vec<(u16, Vec<TrackLook>)> = Vec::new();
        let mut gestured = 0;
        let mut changed: Vec<Newcomer> = Vec::new();
        let live = world.live_animals();
        let animals = live.as_ref().map(|l| l.list()).unwrap_or_default();
        let lent: Vec<_> = animals.iter().filter_map(|a| Some((a, a.try_borrow().ok()?))).collect();
        let zombies = world.zombies.iter().map(|z| (None, &**z)).filter(|(_, z)| z.is_zombie());
        let all: Vec<(Option<&LuaGameCharacterRef>, &LuaGameCharacter)> = zombies.chain(lent.iter().map(|(a, z)| (Some(*a), &**z))).collect();
        let mut arrivals: Vec<Arrival> = Vec::new();
        for (i, (animal, z)) in all.iter().enumerate() {
            let square = (z.vars.x.floor() as i32, z.vars.y.floor() as i32);
            if !has.contains(&(square.0.div_euclid(width), square.1.div_euclid(width))) {
                continue;
            }
            let away = (z.vars.x - at.0).hypot(z.vars.y - at.1);
            let Some(shown) = self.shown.get_mut(&z.id) else {
                new.push((away, i));
                continue;
            };
            shown.here = true;
            let since = beat - shown.told;
            if since < every(away) {
                continue;
            }
            let Some((player, _)) = models.animation(z.id) else { continue };
            let is = z.whereabouts(player.facing().angle, place);
            if is != shown.is || since >= AGAIN {
                shown.told = beat;
                shown.is = is;
                put_move(shown.number, &is, base, &mut moves);
            }
            let looks = looks_mark(z);
            if looks != shown.looks {
                shown.looks = looks;
                match (animal, &live) {
                    (Some(a), Some(live)) => arrivals.extend(super::animals::arrival(live, a, (shown.number, is, player.looks()), &place)),
                    _ => changed.extend(newcomer(shown.number, z, is, player.looks())),
                }
                continue;
            }
            let mark = gestures_mark(player);
            if (mark != shown.gestures || beat - shown.gestured >= AGAIN) && gestured < GESTURES {
                shown.gestures = mark;
                shown.gestured = beat;
                let looks = player.looks();
                if !looks.is_empty() {
                    gestured += looks.iter().map(|l| 16 + l.bones.len()).sum::<usize>();
                    gestures.push((shown.number, looks));
                }
            }
        }
        let mut gone = Vec::new();
        self.shown.retain(|_, s| {
            if !s.here {
                gone.push(s.number);
            }
            s.here
        });
        for number in &gone {
            self.ids.remove(number);
        }
        if !gone.is_empty() {
            out.sure.push(ToGuest::NoZombie { list: gone });
        }
        if !busy {
            if new.len() > NEW {
                new.select_nth_unstable_by(NEW, |a, b| a.0.total_cmp(&b.0));
                new.truncate(NEW);
            }
            for (_, i) in new {
                let (animal, z) = all[i];
                // Until it has a model it is not dressed either.
                let Some((player, _)) = models.animation(z.id) else { continue };
                let is = z.whereabouts(player.facing().angle, place);
                let number = self.free_number();
                match (animal, &live) {
                    (Some(a), Some(live)) => {
                        let Some(a) = super::animals::arrival(live, a, (number, is, player.looks()), &place) else { continue };
                        arrivals.push(a);
                    }
                    _ => {
                        let Some(n) = newcomer(number, z, is, player.looks()) else { continue };
                        changed.push(n);
                    }
                }
                self.ids.insert(number, z.id);
                let shown = Shown { number, told: beat, is, gestures: gestures_mark(player), gestured: beat, looks: looks_mark(z), here: true };
                self.shown.insert(z.id, shown);
            }
        }
        if !changed.is_empty() {
            out.sure.push(ToGuest::Zombies { data: Bytes::packed(&changed.to_bytes()) });
        }
        if !arrivals.is_empty() {
            out.sure.push(ToGuest::Animals { data: Bytes::packed(&arrivals.to_bytes()) });
        }
        for some in moves.chunks(DATAGRAM / MOVE * MOVE) {
            out.now.push(ToGuest::Moves { turn: beat, base, list: Bytes(some.to_vec()) });
        }
        if !gestures.is_empty() {
            out.sure.push(ToGuest::Gestures { data: Bytes::packed(&gestures.to_bytes()) });
        }
        out
    }
}

/// What a guest has heard of the zombies and not put in its world yet.
#[derive(Default)]
pub(super) struct Heard {
    moves: FxHashMap<u16, (u32, Whereabouts)>,
    gestures: FxHashMap<u16, Vec<TrackLook>>,
}

impl Heard {
    pub fn moves(&mut self, turn: u32, base: (i32, i32), list: &[u8]) {
        let mut from = list;
        while let Some((number, is)) = get_move(base, &mut from) {
            let old = self.moves.get(&number);
            if old.is_none_or(|o| o.0 <= turn) {
                self.moves.insert(number, (turn, is));
            }
        }
    }

    pub fn gestures(&mut self, data: &Bytes) {
        let Some(list) = data.unpacked(super::messages::MOST).and_then(|b| Vec::<(u16, Vec<TrackLook>)>::from_bytes(&b)) else { return };
        self.gestures.extend(list);
    }
}

impl IsoWorld {
    /// Runs `f` with every character within reach by id, the players of all
    /// the copies among them.
    fn with_everybody<R>(
        &mut self,
        sim: &FrameSim,
        f: impl FnOnce(&mut pz_world_states::StatesWorldAdapter<'_>, &pz_scripts::ScriptManager, &pz_characters::Characters) -> R,
    ) -> Option<R> {
        let sm = pz_lua_api::bind_registry::shared_script_manager();
        let chars = pz_lua_api::bind_characters::shared_characters();
        let players: Vec<_> = super::people::everyone().into_iter().flatten().collect();
        let prey = self.lend_prey();
        let lent = self.lend_players(&players);
        let IsoWorld { sprites, states_runtime, models, floor_world, zombies, pathfind, .. } = self;
        let done = sprites.as_mut().and_then(|sprites| {
            let models = LentModels::lend(models.as_mut());
            with_states_characters_and_path(sprites, states_runtime, models, sim, floor_world.as_ref(), Some(zombies), pathfind.as_mut(), None, |w| {
                f(w, &sm, &chars.borrow())
            })
        });
        self.return_players(&players, lent);
        self.return_prey(prey);
        done
    }

    /// A blow of the player in `place` on the zombie `id`: whether it died.
    pub(super) fn struck_from_elsewhere(&mut self, lua: &mut LuaManager, place: usize, id: i32, blow: &Blow) -> bool {
        let Some(player) = bind_players::other(place) else { return false };
        let by = player.borrow().id;
        let sim = FrameSim::capture();
        let done = self.with_everybody(&sim, |w, sm, chars| {
            let Some(mut wielder) = StateWorld::<LuaItem>::take_character(w, by) else { return Ok(false) };
            let Some(mut z) = StateWorld::<LuaItem>::take_character(w, id) else {
                StateWorld::<LuaItem>::put_character(w, wielder);
                return Ok(false);
            };
            let item = blow.weapon.and_then(|id| wielder.items.item(id)).map(|i| i.borrow().clone());
            let item = item.or_else(|| wielder.bare_hands_weapon(sm).1);
            let mut cx = StateCx::new(sm, chars, &sim, &mut *w);
            let done = match &item {
                Some(item) => z.take_blow(blow, item, &mut wielder, &mut cx).map_err(|e| e.to_string()),
                None => Err("sin arma".into()),
            };
            let done = done.and_then(|_| cx.state_result().map_err(|e| format!("{e:?}")));
            let dead = z.is_dead();
            StateWorld::<LuaItem>::put_character(w, z);
            StateWorld::<LuaItem>::put_character(w, wielder);
            done.map(|()| dead)
        });
        let died = died_since(&sim, 0);
        super::trace(|| format!("golpe a {id} {blow:?}: {done:?}"));
        self.fire_sim_events(lua, Some(&player), &sim);
        let is_animal = self.live_animals().is_some_and(|l| l.by_id(id).is_some());
        if died && is_animal {
            self.animals_become_corpses(lua, &sim, vec![id]);
        } else if died {
            if let Err(e) = self.zombies_become_corpses(lua, &sim, vec![id]) {
                self.log_update_error(format!("El zombi {id}: {e:?}"));
            }
        }
        match done {
            Some(Ok(dead)) => dead || died,
            Some(Err(e)) => {
                self.log_update_error(format!("El golpe de otro: {e}"));
                false
            }
            None => false,
        }
    }

    pub(super) fn pushed_from_elsewhere(&mut self, place: usize, id: i32, push: &Push) {
        let Some(by) = bind_players::other(place).map(|p| p.borrow().id) else { return };
        if let Some(z) = self.zombies.iter_mut().find(|z| z.id == id) {
            z.take_push(push, by);
        }
    }

    /// The zombies `ids` have noticed the player in `place`, `seconds` ago
    /// at most.
    pub(super) fn noticed_from_elsewhere(&mut self, place: usize, ids: &[i32], seconds: f32) {
        let Some(player) = bind_players::other(place).map(|p| p.borrow().id) else { return };
        let sim = FrameSim::capture();
        let errors = self.with_everybody(&sim, |w, sm, chars| {
            let mut errors = Vec::new();
            for id in ids {
                let Some(mut z) = StateWorld::<LuaItem>::take_character(w, *id) else { continue };
                let mut cx = StateCx::new(sm, chars, &sim, &mut *w);
                errors.extend(z.notices_from_elsewhere(player, seconds, &mut cx).err());
                errors.extend(cx.state_result().err().map(|e| pz_scripts::ScriptError::new(&format!("{e:?}"))));
                StateWorld::<LuaItem>::put_character(w, z);
            }
            errors
        });
        for e in errors.into_iter().flatten() {
            self.log_update_error(format!("Un zombi que ve a otro: {e}"));
        }
    }

    // ---- where they are puppets ----

    /// Zombies this copy did not know of, or that look different now.
    pub(super) fn new_puppets(&mut self, list: Vec<Newcomer>, who: &dyn Fn(u8) -> Option<i32>) {
        if list.is_empty() {
            return;
        }
        let mut known: FxHashMap<u16, usize> = FxHashMap::default();
        for (i, z) in self.zombies.iter().enumerate() {
            if let Some(p) = &z.zombie.puppet {
                known.insert(p.number, i);
            }
        }
        let sm = pz_lua_api::bind_registry::shared_script_manager();
        let chars = pz_lua_api::bind_characters::shared_characters();
        let ctx = FrameSim::capture();
        for n in list {
            let old = known.get(&n.number).copied();
            let i = match old {
                Some(i) => i,
                None => {
                    let made = {
                        let mut chars = chars.borrow_mut();
                        let mut create = || Ok(Rc::new(RefCell::new(chars.create_survivor(&sm)?)));
                        GameCharacter::new_zombie(&sm, &ctx, ZombieSpawn { descriptor: None, create_survivor: &mut create })
                    };
                    let mut z = match made {
                        Ok(z) => z,
                        Err(e) => {
                            self.log_update_error(format!("Un zombi de quien hospeda: {e}"));
                            continue;
                        }
                    };
                    self.next_object_id = self.next_object_id.wrapping_add(1);
                    z.id = self.next_object_id;
                    let mut p = Puppet::new(n.number, n.is);
                    p.tracks = n.tracks.clone();
                    p.new = true;
                    z.zombie.puppet = Some(Box::new(p));
                    [z.vars.x, z.vars.y, z.vars.z] = n.is.at;
                    z.zombie.persistent_outfit_init = true;
                    z.zombie.dress_in_random_outfit = false;
                    self.zombies.push(Box::new(z));
                    self.zombies.len() - 1
                }
            };
            let z = &mut self.zombies[i];
            if let Err(e) = wear(z, &n) {
                eprintln!("El aspecto de un zombi no se entiende: {e}");
            }
            if let Some(p) = z.zombie.puppet.as_mut() {
                p.is_at(n.is, n.is.after.and_then(who));
                if !n.tracks.is_empty() {
                    p.tracks = n.tracks;
                    p.new = true;
                }
            }
        }
    }

    pub(super) fn no_puppets(&mut self, gone: &[u16]) {
        let ids: Vec<i32> = self
            .zombies
            .iter()
            .filter(|z| z.zombie.puppet.as_ref().is_some_and(|p| gone.contains(&p.number)))
            .map(|z| z.id)
            .collect();
        self.zombies.retain(|z| !ids.contains(&z.id));
    }

    /// Puts what has been heard where it belongs.
    pub(super) fn puppets_hear(&mut self, heard: &mut Heard, who: &dyn Fn(u8) -> Option<i32>) {
        if heard.moves.is_empty() && heard.gestures.is_empty() {
            return;
        }
        let mut hears = |z: &mut LuaGameCharacter| {
            let Some(p) = z.zombie.puppet.as_mut() else { return };
            if let Some((turn, is)) = heard.moves.remove(&p.number) {
                if turn >= p.turn {
                    p.turn = turn;
                    p.is_at(is, is.after.and_then(who));
                }
            }
            if let Some(tracks) = heard.gestures.remove(&p.number) {
                p.tracks = tracks;
                p.new = true;
            }
        };
        self.zombies.iter_mut().for_each(|z| hears(z));
        for a in self.live_animals().map(|l| l.list()).unwrap_or_default() {
            if let Ok(mut a) = a.try_borrow_mut() {
                hears(&mut a);
            }
        }
        // What is left is of some that are not here.
        *heard = Heard::default();
    }

    /// The puppets that have noticed the player `id` since this was last
    /// asked.
    pub(super) fn puppets_that_noticed(&mut self, id: i32) -> Vec<u16> {
        let mut found = Vec::new();
        for z in self.zombies.iter_mut() {
            let Some(p) = z.zombie.puppet.as_mut() else { continue };
            if p.noticed.take() == Some(id) {
                found.push(p.number);
            }
        }
        found
    }

    /// The zombie the host calls `number` has got hold of our player.
    pub(super) fn grabbed(&mut self, lua: &mut LuaManager, number: u16, how: &Grab) {
        let Some(player) = bind_players::player(0) else { return };
        let me = player.borrow().id;
        let Some(id) = self.zombies.iter().find(|z| z.zombie.puppet.as_ref().is_some_and(|p| p.number == number)).map(|z| z.id) else { return };
        let sim = FrameSim::capture();
        let done = self.with_everybody(&sim, |w, sm, chars| {
            let Some(mut z) = StateWorld::<LuaItem>::take_character(w, id) else { return Ok(()) };
            let mut cx = StateCx::new(sm, chars, &sim, &mut *w);
            let done = z.grabs(me, how, &mut cx).map_err(|e| e.to_string());
            let done = done.and_then(|()| cx.state_result().map_err(|e| format!("{e:?}")));
            StateWorld::<LuaItem>::put_character(w, z);
            done
        });
        let died = died_since(&sim, 0);
        super::trace(|| format!("nos agarra {number} {how:?}: {done:?}"));
        self.fire_sim_events(lua, Some(&player), &sim);
        if died {
            self.player_becomes_corpse(lua, &sim, &player);
        }
        if let Some(Err(e)) = done {
            self.log_update_error(format!("El mordisco de un zombi: {e}"));
        }
    }

    /// What the zombies near the others are heard to do.
    pub(super) fn noises_near(&mut self, at: [f32; 3]) -> Vec<Noise> {
        self.zombie_sounds.for_others.iter().filter(|n| n.is_heard_at(at)).cloned().collect()
    }
}

/// Dresses the puppet `z` as `n` says.
fn wear(z: &mut LuaGameCharacter, n: &Newcomer) -> Result<(), String> {
    const PARTS: usize = pz_characters::character::items::blood_part::MAX;
    let mut r = Reader::new(&n.looks.0);
    let fault = |e: pz_inventory::io::SaveError| format!("{e:?}");
    let human = HumanVisual::load(&mut r, PARTS).map_err(fault)?;
    let many = r.i32().map_err(fault)?.clamp(0, 100);
    let mut clothes = Vec::new();
    for _ in 0..many {
        clothes.push(ItemVisual::load(&mut r, PARTS).map_err(fault)?);
    }
    z.human_visual = Some(human);
    z.zombie.item_visuals = clothes;
    z.zombie.female = n.female;
    z.zombie.is_skeleton = n.skeleton;
    z.zombie.persistent_outfit_id = n.outfit;
    z.zombie.speed_type = n.speed;
    if let Some(d) = &z.descriptor {
        let mut d = d.borrow_mut();
        d.set_female(n.female);
        d.voice_prefix = Some(n.voice.clone());
    }
    z.zombie.attached_items = n
        .attached
        .iter()
        .take(20)
        .filter_map(|(at, item)| Some((at.clone(), pz_lua_api::bind_items::create_item(item, 1.0)?.borrow().clone())))
        .collect();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_takes_few_bytes_and_arrives_as_it_was() {
        let is = Whereabouts {
            at: [10_615.37, 9_400.82, 1.5],
            angle: -2.0,
            doing: 4,
            voice: 6,
            on_floor: false,
            crawls: true,
            runs: true,
            fake_dead: false,
            dead: false,
            burns: true,
            after: Some(2),
        };
        let base = (10_500, 9_450);
        let mut out = Vec::new();
        put_move(7, &is, base, &mut out);
        put_move(8, &Whereabouts { after: None, ..is }, base, &mut out);
        assert_eq!(out.len(), 2 * MOVE);
        let mut heard = Heard::default();
        heard.moves(3, base, &out);
        heard.moves(2, base, &out[..MOVE]);
        let (turn, got) = heard.moves[&7];
        assert_eq!(turn, 3);
        assert!((0..3).all(|i| (got.at[i] - is.at[i]).abs() < 0.01), "{got:?}");
        assert!((got.angle - is.angle).abs() < 1e-3);
        assert_eq!(Whereabouts { at: is.at, angle: is.angle, ..got }, is);
        assert_eq!(heard.moves[&8].1.after, None);
    }
}
