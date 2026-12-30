//! The animals of a shared world. They live in the copy of who hosts; in
//! the others each is a puppet that stands and moves as it is told, like
//! the zombies ([`super::horde`]). How one is (its wool, its rope, whom it
//! trusts) may be changed by whoever is with it: each copy looks for what
//! has changed and tells it. What it is ordered to do is asked where it
//! lives ([`pz_lua_api::live_animals::Asked`]).

use std::time::{Duration, Instant};

use pz_anim::player::mirror::TrackLook;
use pz_characters::character::animal::hurt::AnimalAttack;
use pz_characters::character::elsewhere::{Puppet, Whereabouts};
use pz_lua_api::bind_designation::shared::{self, ZoneNow};
use pz_lua_api::bind_character_sim::{LuaGameCharacter, LuaGameCharacterRef};
use pz_lua_api::live_animals::{self, settle, trailer, Asked, LiveAnimals, Told};
use pz_lua_api::{bind_players, LuaManager};
use pz_world::save::movers::AnimalTracks;
use rustc_hash::FxHashMap;

use super::marks;
use super::wire::{wire_struct, Bytes, Wire};
use crate::iso_world::IsoWorld;
use crate::sim::FrameSim;

/// One nobody else has given a number yet.
const NOBODYS: u16 = u16::MAX;
/// What comes from the host this soon after we changed it is older.
const LATE: Duration = Duration::from_millis(300);
/// How long a bite takes.
const EATS: Duration = Duration::from_secs(4);
/// Those this near are looked at in every frame, the rest every so many.
const NEAR: f32 = 12.0;
const REST_IN: u32 = 15;
/// `20 + 2 * Tracking`, and what somebody runs meanwhile.
const TRACKS: i32 = 60;

/// Who is who here: the character of the player in a place of the game.
pub(super) type Who<'a> = &'a dyn Fn(u8) -> Option<LuaGameCharacterRef>;

wire_struct! {
    /// How an animal is.
    #[derive(Clone, Debug, PartialEq)]
    pub struct AnimalNow {
        /// `getAnimalID()`: the same in all copies.
        pub id: i32,
        /// It did not exist in the others.
        pub new: bool,
        /// `IsoAnimal.save`.
        pub data: Bytes,
        /// The places of who has its rope and of whom it follows for food.
        pub rope: Option<u8>,
        pub lured: Option<u8>,
        /// The trailer it is in.
        pub vehicle: Option<i16>,
        /// `setBlockMovement`, when it has changed.
        pub still: Option<bool>,
        /// `idleAction`, when somebody has set it or cleared it.
        pub idle: Option<String>,
    }
}

wire_struct! {
    /// One a guest did not know of, or that is not as it was.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Arrival {
        pub number: u16,
        pub is: Whereabouts,
        pub tracks: Vec<TrackLook>,
        pub now: AnimalNow,
    }
}

impl Wire for Told {
    fn put(&self, out: &mut Vec<u8>) {
        match self {
            Told::Nil => out.push(0),
            Told::Bool(b) => (1u8, *b).put(out),
            Told::Number(n) => (2u8, *n).put(out),
            Told::Text(s) => (3u8, s.clone()).put(out),
            Told::Square(x, y, z) => (4u8, (*x, *y, *z)).put(out),
            Told::Person(p) => (5u8, *p).put(out),
            Told::Animal(id) => (6u8, *id).put(out),
            Told::Object(x, y, z, class) => (7u8, (*x, *y, *z), class.clone()).put(out),
        }
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        Some(match u8::get(from)? {
            0 => Told::Nil,
            1 => Told::Bool(Wire::get(from)?),
            2 => Told::Number(Wire::get(from)?),
            3 => Told::Text(Wire::get(from)?),
            4 => {
                let (x, y, z) = Wire::get(from)?;
                Told::Square(x, y, z)
            }
            5 => Told::Person(Wire::get(from)?),
            6 => Told::Animal(Wire::get(from)?),
            7 => {
                let ((x, y, z), class) = Wire::get(from)?;
                Told::Object(x, y, z, class)
            }
            _ => return None,
        })
    }
}

impl Wire for Asked {
    fn put(&self, out: &mut Vec<u8>) {
        (self.animal, self.behavior, self.what.clone()).put(out);
        self.args.put(out);
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        let (animal, behavior, what) = Wire::get(from)?;
        Some(Asked { animal, behavior, what, args: Wire::get(from)? })
    }
}

/// The zones for animals, as all the copies have them.
#[derive(Default)]
pub(super) struct Zones(Option<Vec<ZoneNow>>);

wire_struct! {
    /// Those that are new or are not as they were, and those taken away.
    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct ZonesNow {
        pub now: Vec<ZoneNow>,
        pub gone: Vec<f64>,
    }
}

impl Wire for ZoneNow {
    fn put(&self, out: &mut Vec<u8>) {
        (self.id, self.kind.clone(), self.name.clone()).put(out);
        self.place.iter().for_each(|n| n.put(out));
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        let (id, kind, name) = Wire::get(from)?;
        let mut place = [0; 5];
        for n in &mut place {
            *n = Wire::get(from)?;
        }
        Some(ZoneNow { id, kind, name, place })
    }
}

impl Zones {
    /// What has changed here since this was last asked.
    pub fn changed(&mut self) -> Option<ZonesNow> {
        let now = shared::zones_now();
        let before = self.0.replace(now.clone())?;
        let news = ZonesNow {
            now: now.iter().filter(|z| !before.contains(z)).cloned().collect(),
            gone: before.iter().map(|z| z.id).filter(|id| !now.iter().any(|z| z.id == *id)).collect(),
        };
        (news != ZonesNow::default()).then_some(news)
    }

    /// What has changed in another copy.
    pub fn told(&mut self, news: &ZonesNow) {
        super::trace(|| format!("zonas {news:?}"));
        for done in news.now.iter().map(shared::zone_is).chain(news.gone.iter().map(|id| shared::zone_gone(*id))) {
            if let Err(e) = done {
                eprintln!("Una zona de otro: {e}");
            }
        }
        self.0 = Some(shared::zones_now());
    }
}

/// How an animal is as this guest and the host agreed.
struct Agreed {
    mark: u64,
    still: bool,
    idle: String,
    told: Option<Instant>,
}

/// What a guest keeps of the animals.
#[derive(Default)]
pub(crate) struct Herd {
    known: FxHashMap<i32, Agreed>,
    turn: u32,
}

fn animal_id(a: &LuaGameCharacter) -> Option<i32> {
    Some(a.animal_fields()?.animal.animal_id)
}

fn person(id: Option<pz_characters::pz_animals::env::ObjectRef>, place: &dyn Fn(i32) -> Option<u8>) -> Option<u8> {
    live_animals::view::character_id(id?).and_then(place)
}

/// `a` as the others are told of it. `place` is that of a player among
/// those of the game, by the id of their character here.
fn now(live: &LiveAnimals, animal: &LuaGameCharacterRef, place: &dyn Fn(i32) -> Option<u8>) -> Option<AnimalNow> {
    let data = match live_animals::saved_form(live, animal) {
        Ok(data) => Bytes(data),
        Err(e) => {
            eprintln!("Un animal no se puede contar a los otros: {e}");
            return None;
        }
    };
    let a = animal.try_borrow().ok()?;
    let f = a.animal_fields()?;
    Some(AnimalNow {
        id: f.animal.animal_id,
        new: false,
        data,
        rope: person(f.animal.data.attached_player, place),
        lured: f.lured_by.and_then(place),
        vehicle: live.vehicles.borrow().get(&a.id).copied(),
        still: None,
        idle: None,
    })
}

/// `animal`, which the host calls `number`, for a guest.
pub(super) fn arrival(
    live: &LiveAnimals,
    animal: &LuaGameCharacterRef,
    (number, is, tracks): (u16, Whereabouts, Vec<TrackLook>),
    place: &dyn Fn(i32) -> Option<u8>,
) -> Option<Arrival> {
    Some(Arrival { number, is, tracks, now: now(live, animal, place)? })
}

impl IsoWorld {
    /// An animal is what another copy says: the one here, or one that is
    /// made as it says. `at` is where one that is made stands, if not where
    /// it says itself.
    fn animal_is(&mut self, now: &AnimalNow, who: Who<'_>, may_make: bool) -> Result<Option<LuaGameCharacterRef>, String> {
        let Some(live) = self.live_animals() else { return Ok(None) };
        let fault = |e: pz_kahlua::LuaError| format!("{e}");
        let new = live_animals::read_or_why(&live, &now.data.0).map_err(fault)?.map_err(|why| {
            format!("no se entiende ({why}): {}", String::from_utf8_lossy(&now.data.0).chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(300).collect::<String>())
        })?;
        let mut here = live.by_animal_id(now.id);
        if let Some(old) = &here {
            let (id, same) = {
                let a = old.try_borrow().map_err(|_| "ocupado")?;
                (a.id, a.animal_fields().is_some_and(|f| f.animal.animal_type == new.animal.animal_type))
            };
            if !same {
                // It has grown up.
                live.leaves(id);
                here = None;
            }
        } else if !may_make {
            return Ok(None);
        }
        let (rope, lured) = (now.rope.and_then(who), now.lured.and_then(who));
        let animal = match here {
            Some(animal) => {
                settle::becomes(&animal, new, rope.as_ref(), lured.as_ref()).map_err(fault)?;
                animal
            }
            None => {
                let id = self.new_object_id();
                let animal = settle::embody(&live, new, id).map_err(fault)?;
                settle::come_to_life(&live, &animal).map_err(fault)?;
                settle::holds(&animal, rope.as_ref()).map_err(fault)?;
                settle::follows(&animal, lured.as_ref()).map_err(fault)?;
                animal
            }
        };
        let id = animal.borrow().id;
        let is_in = live.vehicles.borrow().get(&id).copied();
        if is_in != now.vehicle {
            match now.vehicle.and_then(pz_vehicles::manager::vehicle_by_id) {
                Some(v) => trailer::board(&live, &animal, &v).map_err(fault)?,
                None => {
                    let (x, y, z) = { let v = &animal.borrow().vars; (v.x, v.y, v.z) };
                    trailer::leave(&live, &animal, x, y, z).map_err(fault)?;
                }
            }
        }
        Ok(Some(animal))
    }

    // ---- where they live ----

    /// What a guest has done to an animal: its character here and how it is
    /// now, or nothing if there is no such animal any more.
    pub(super) fn animal_changed_elsewhere(&mut self, now: &AnimalNow, who: Who<'_>) -> Option<(i32, u64)> {
        super::trace(|| format!("animal {} de otro: nuevo {}, cuerda {:?}, comida {:?}, quieto {:?}, {:?}", now.id, now.new, now.rope, now.lured, now.still, now.idle));
        let animal = match self.animal_is(now, who, now.new) {
            Ok(animal) => animal?,
            Err(e) => {
                self.log_update_error(format!("El animal {} de otro: {e}", now.id));
                return None;
            }
        };
        let mut a = animal.borrow_mut();
        if let Some(still) = now.still {
            if let Some(f) = a.animal_fields_mut() {
                f.animal.behavior.block_movement = still;
            }
        }
        if let Some(idle) = &now.idle {
            match idle.as_str() {
                "" => a.clear_var("idleAction"),
                idle => a.set_var_str("idleAction", idle),
            }
        }
        Some((a.id, marks::animal(&a)))
    }

    /// It is in somebody's hands, or nowhere.
    pub(super) fn animal_taken(&mut self, id: i32) {
        super::trace(|| format!("animal {id} se lo lleva otro"));
        let Some(live) = self.live_animals() else { return };
        if let Some(animal) = live.by_animal_id(id) {
            let id = animal.borrow().id;
            live.leaves(id);
        }
    }

    pub(super) fn animal_asked(&mut self, lua: &mut LuaManager, asked: &Asked) {
        super::trace(|| format!("orden {asked:?}"));
        if let Err(e) = live_animals::ask_there(&mut lua.thread, asked) {
            self.log_update_error(format!("Lo que otro pide a un animal: {e}"));
        }
    }

    /// Nobody has the ropes of the player `id`, who leaves.
    pub(super) fn lets_animals_go(&mut self, id: i32) {
        let Some(live) = self.live_animals() else { return };
        for animal in live.list() {
            let (rope, lured) = {
                let Ok(a) = animal.try_borrow() else { continue };
                let Some(f) = a.animal_fields() else { continue };
                (f.animal.data.attached_player.and_then(live_animals::view::character_id) == Some(id), f.lured_by == Some(id))
            };
            let mut done = Ok(());
            if rope {
                done = settle::holds(&animal, None);
            }
            if lured {
                done = done.and(settle::follows(&animal, None));
            }
            if let Err(e) = done {
                self.log_update_error(format!("La cuerda de quien se va: {e}"));
            }
        }
    }

    /// The tracks around a place, for a guest who may look for them.
    pub(super) fn tracks_for(&mut self, at: (f32, f32)) -> Bytes {
        let found = self.with_herds(&FrameSim::capture(), |herds, cx| {
            let found = herds.tracks_around(at.0.floor() as i32, at.1.floor() as i32, TRACKS, cx);
            let all = found.iter().take(300).filter_map(|t| {
                let mut w = pz_world::save::io::Writer::new();
                t.try_borrow().ok()?.save(&mut w);
                Some(Bytes(w.buf))
            });
            all.collect::<Vec<_>>()
        });
        Bytes::packed(&found.unwrap_or_default().to_bytes())
    }

    // ---- where they are puppets ----

    pub(super) fn animals_come(&mut self, list: Vec<Arrival>, who: Who<'_>) {
        for one in list {
            let late = |a: &Agreed| a.told.is_some_and(|t| t.elapsed() < LATE);
            if self.herd.known.get(&one.now.id).is_some_and(late) {
                self.puppet_of(one.now.id, one.number, one.is, one.tracks, who);
                continue;
            }
            match self.animal_is(&one.now, who, true) {
                Ok(Some(animal)) => {
                    let mark = marks::animal(&animal.borrow());
                    let known = self.herd.known.entry(one.now.id).or_insert(Agreed { mark, still: false, idle: String::new(), told: None });
                    known.mark = mark;
                    self.puppet_of(one.now.id, one.number, one.is, one.tracks, who);
                }
                Ok(None) => {}
                Err(e) => self.log_update_error(format!("El animal {} de quien hospeda: {e}", one.now.id)),
            }
        }
    }

    fn puppet_of(&mut self, id: i32, number: u16, is: Whereabouts, tracks: Vec<TrackLook>, who: Who<'_>) {
        let Some(animal) = self.live_animals().and_then(|l| l.by_animal_id(id)) else { return };
        let mut a = animal.borrow_mut();
        let new = a.zombie.puppet.as_ref().is_none_or(|p| p.number != number);
        if new {
            a.zombie.puppet = Some(Box::new(Puppet::new(number, is)));
            [a.vars.x, a.vars.y, a.vars.z] = is.at;
        }
        let after = is.after.and_then(who).map(|p| p.borrow().id);
        if let Some(p) = a.zombie.puppet.as_mut() {
            p.is_at(is, after);
            if !tracks.is_empty() {
                p.tracks = tracks;
                p.new = true;
            }
        }
    }

    pub(super) fn no_animals(&mut self, gone: &[u16]) {
        let Some(live) = self.live_animals() else { return };
        for animal in live.list() {
            let (id, known) = {
                let Ok(a) = animal.try_borrow() else { continue };
                if !a.zombie.puppet.as_ref().is_some_and(|p| p.number != NOBODYS && gone.contains(&p.number)) {
                    continue;
                }
                (a.id, animal_id(&a))
            };
            live.leaves(id);
            if let Some(known) = known {
                self.herd.known.remove(&known);
            }
        }
    }

    /// What has been done here to the animals, and those that are in no
    /// world any more.
    pub(super) fn animals_to_tell(&mut self, place: &dyn Fn(i32) -> Option<u8>) -> (Vec<AnimalNow>, Vec<i32>) {
        let Some(live) = self.live_animals() else { return Default::default() };
        let mut changed = Vec::new();
        if live.is_empty() && self.herd.known.is_empty() {
            return Default::default();
        }
        self.herd.turn = self.herd.turn.wrapping_add(1);
        let all_of_them = self.herd.turn % REST_IN == 0;
        let me = bind_players::player(0).map(|p| (p.borrow().vars.x, p.borrow().vars.y));
        let list = live.list();
        let mut here = Vec::with_capacity(list.len());
        for animal in &list {
            let Ok(mut a) = animal.try_borrow_mut() else { continue };
            let Some(id) = animal_id(&a) else { continue };
            here.push(id);
            let near = me.is_some_and(|(x, y)| (a.vars.x - x).abs() < NEAR && (a.vars.y - y).abs() < NEAR);
            let known = self.herd.known.get(&id);
            if known.is_some() && !near && !all_of_them {
                continue;
            }
            let mark = marks::animal(&a);
            let still = a.animal_fields().is_some_and(|f| f.animal.behavior.block_movement);
            let mut idle = a.variable_string("idleAction");
            if idle == "eat" && known.is_some_and(|k| k.idle == idle && k.told.is_none_or(|t| t.elapsed() > EATS)) {
                // It has finished: nobody else says so.
                a.clear_var("idleAction");
                idle.clear();
                if let Some(k) = self.herd.known.get_mut(&id) {
                    k.idle.clear();
                }
            }
            let known = self.herd.known.get(&id);
            let new = known.is_none();
            let moves = known.map_or(still, |k| k.still != still);
            let acts = known.map_or("", |k| &k.idle) != idle;
            if !new && !moves && !acts && known.is_some_and(|k| k.mark == mark) {
                continue;
            }
            if new && a.zombie.puppet.is_none() {
                // It waits for the host to take it.
                let is = Whereabouts { at: [a.vars.x, a.vars.y, a.vars.z], angle: a.vars.forward_y.atan2(a.vars.forward_x), ..Default::default() };
                a.zombie.puppet = Some(Box::new(Puppet::new(NOBODYS, is)));
            }
            drop(a);
            self.herd.known.insert(id, Agreed { mark, still, idle: idle.clone(), told: Some(Instant::now()) });
            if let Some(now) = now(&live, animal, place) {
                changed.push(AnimalNow { new, still: moves.then_some(still), idle: acts.then_some(idle), ..now });
            }
        }
        let gone: Vec<i32> = self.herd.known.keys().filter(|id| !here.contains(id)).copied().collect();
        for id in &gone {
            self.herd.known.remove(id);
        }
        for a in &changed {
            super::trace(|| format!("animal {} cambia: nuevo {}, cuerda {:?}, comida {:?}, quieto {:?}, {:?}", a.id, a.new, a.rope, a.lured, a.still, a.idle));
        }
        (changed, gone)
    }

    /// An animal of the host has hit our player.
    pub(super) fn rammed(&mut self, attack: AnimalAttack) {
        let (Some(live), Some(me)) = (self.live_animals(), bind_players::player(0)) else { return };
        // The next update does it.
        let me = me.borrow().id;
        live.attacks.borrow_mut().push((me, attack));
    }

    pub(super) fn tracks_are(&mut self, data: &Bytes) {
        let Some(live) = self.live_animals() else { return };
        let Some(list) = data.unpacked(super::messages::MOST).and_then(|b| Vec::<Bytes>::from_bytes(&b)) else { return };
        let read = |b: &Bytes| AnimalTracks::load(&mut pz_world::save::io::Reader::new(&b.0)).ok();
        let tracks = list.iter().filter_map(read).map(|t| std::rc::Rc::new(std::cell::RefCell::new(t))).collect();
        live.tracks.replace(tracks);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_asked_of_an_animal_arrives() {
        let args = vec![
            Told::Nil,
            Told::Bool(true),
            Told::Number(-2.5),
            Told::Text("eñe".into()),
            Told::Square(10_600, 9_400, -1),
            Told::Person(2),
            Told::Animal(77),
            Told::Object(1, 2, 0, "IsoFeedingTrough".into()),
        ];
        let asked = Asked { animal: 9, behavior: true, what: "goAttack".into(), args };
        let bytes = asked.to_bytes();
        assert_eq!(Asked::from_bytes(&bytes), Some(asked.clone()));
        for n in 0..bytes.len() {
            assert_eq!(Asked::from_bytes(&bytes[..n]), None, "{n}");
        }
        let there = asked.with_people(|p| p + 1);
        assert_eq!(there.args[5], Told::Person(3));
    }
}
