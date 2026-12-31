//! Who hosts: it lets the others in, gives them the world and tells each
//! what the rest do.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Instant;

use pz_lua_api::LuaManager;
use pz_network::door::{Door, Opening};
use pz_network::host::{HostEvent, PeerId};
use pz_network::link::{Table, Way};
use pz_network::sign::{Board, Sign};

use super::sky::{Clock, Sky, Thunder};
use pz_lua_api::shared_world::Blast;
use super::squares::SquareNow;
use pz_lua_api::chat::company::Said;
use pz_lua_api::shared_world::healing::{self, Care, Medical};

use super::messages::{why, Here, ToGuest, ToHost, MOST, VERSION};
use super::wire::{Bytes, Wire};
use super::house::House;
use super::{BEAT, ROOM};
use crate::iso_world::IsoWorld;

/// The files of a save that are not for the others: each has their own, or
/// the host alone needs them.
const NOT_THEIRS: [&str; 7] = ["players.db", "vehicles.db", "thumb.png", "map_visited.bin", "WorldDictionaryReadable.lua", "reanimated.bin", "statistics.bin"];
/// Nor these folders: the map goes chunk by chunk and the zombies are run
/// here.
const NOT_THEIR_FOLDERS: [&str; 4] = ["map", "zpop", "apop", "chunkdata"];

/// Chunks sent in a frame at most, and bytes on their way before more go.
const CHUNKS: usize = 4;
const ON_THE_WAY: usize = 256 << 10;
/// Cars that are new to somebody, in a beat.
const NEW_CARS: usize = 6;
/// How long somebody who is put out has to be told why.
const TO_HEAR: std::time::Duration = std::time::Duration::from_millis(600);
/// Beats between two looks at the tracks around each.
const TRACKS_IN: u32 = 50;

struct Visitor {
    peer: PeerId,
    /// Where they call from.
    from: std::net::IpAddr,
    name: String,
    /// Their place among the players, from 1 on, once they have said hello.
    place: Option<usize>,
    /// The chunks they asked for and have not been sent.
    wanted: VecDeque<(i32, i32)>,
    has: rustc_hash::FxHashSet<(i32, i32)>,
    /// The cars they have.
    cars: rustc_hash::FxHashSet<i16>,
    car_turn: u32,
    /// Their character, as it last came; the others get it too.
    person: Option<Bytes>,
    turn: u32,
    /// The zombies they know of.
    flock: super::horde::Flock,
}

pub struct Host {
    table: Table,
    /// It has a password.
    locked: bool,
    /// The mods it is played with, and what hangs at the port, for who asks
    /// without coming in.
    mods: Vec<String>,
    board: Board,
    hung: Instant,
    name: String,
    visitors: Vec<Visitor>,
    turn: u32,
    beat: Instant,
    /// When the weather was last told, and whether it has to be told now.
    sky: Instant,
    sky_for_all: bool,
    /// The host's own character, as it was last sent.
    own: Option<(u64, Bytes)>,
    looked: Instant,
    zones: super::animals::Zones,
    bodies: super::wounds::Bodies,
    /// What is to go off once it is here, and since when.
    to_go_off: Vec<(Blast, Instant)>,
    /// The router is asked to let others in.
    router: Option<Opening>,
    door: Door,
    /// How many may play besides who hosts.
    room: usize,
    /// Who may come and who rules, in a server.
    pub(crate) house: Option<House>,
    /// The others hear a helicopter.
    helicopter: bool,
    /// Those who have been put out, until they have had time to hear why.
    dismissed: Vec<(PeerId, Instant)>,
    /// The files being made ready for those who have just come.
    packing: Vec<(PeerId, Packing)>,
}

/// What is missing for somebody to have the files of the world.
enum Packing {
    /// That the save with this number is made.
    Saving(u32),
    Reading(Receiver<std::io::Result<Vec<(String, Bytes)>>>),
}

impl Packing {
    /// The files, or why there are none, once it is known.
    fn goes_on(&mut self, world: &IsoWorld) -> Option<Result<Vec<(String, Bytes)>, String>> {
        if let Self::Saving(number) = self {
            let read = world.has_saved(*number)?.and_then(|()| world.files_for_a_visitor(&NOT_THEIRS, &NOT_THEIR_FOLDERS));
            match read {
                Ok(files) => *self = Self::Reading(files),
                Err(e) => return Some(Err(e)),
            }
        }
        let Self::Reading(files) = self else { return None };
        match files.try_recv() {
            Ok(files) => Some(files.map_err(|e| e.to_string())),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("the thread that read them fell".into())),
        }
    }
}

impl Host {
    pub fn open(port: u16, password: &str, name: String, house: Option<House>) -> std::io::Result<Self> {
        let room = house.as_ref().map_or(ROOM, House::room);
        let table = Table::open(port, password.as_bytes(), room)?;
        let now = Instant::now();
        // Who watches over a server asks for it, once for all its turns.
        let router = house.is_none().then(|| Opening::ask(table.port()));
        let mut host = Self { table, locked: !password.is_empty(), mods: pz_lua_api::savefile::active_mods_by_id("currentGame").mods, board: Board::default(), hung: now, room, house, router, door: Door::Asking, helicopter: false, name, visitors: Vec::new(), turn: 0, beat: now, sky: now, sky_for_all: true, own: None, looked: now, zones: Default::default(), bodies: Default::default(), to_go_off: Vec::new(), dismissed: Vec::new(), packing: Vec::new() };
        host.hang();
        Ok(host)
    }

    fn hang(&mut self) {
        self.hung = Instant::now();
        // Who hosts from their own game plays too.
        let own = u32::from(self.house.is_none());
        let name = match &self.house {
            Some(house) => house.name().to_string(),
            None if self.name.is_empty() => "Partida de un amigo".into(),
            None => format!("Partida de {}", self.name),
        };
        let here = self.visitors.iter().filter(|v| v.place.is_some()).count() as u32;
        let sign = Sign { name, resting: false, playing: here + own, room: self.room as u32 + own, locked: self.locked };
        let board = Board::new(&sign, &self.mods);
        if self.board != board {
            self.board = board.clone();
            self.table.hang(board);
        }
    }

    pub fn port(&self) -> u16 {
        self.table.port()
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    pub fn has_company(&self) -> bool {
        self.visitors.iter().any(|v| v.place.is_some())
    }

    fn say(&self, to: PeerId, way: Way, what: &ToGuest) {
        self.table.send(to, way, what.to_bytes());
    }

    /// To all who are in the game but `except`.
    fn say_all(&self, except: Option<PeerId>, way: Way, what: &ToGuest) {
        let bytes = what.to_bytes();
        for v in self.visitors.iter().filter(|v| v.person.is_some() && Some(v.peer) != except) {
            self.table.send(v.peer, way, bytes.clone());
        }
    }

    /// To who plays at `place`.
    fn say_to(&self, place: usize, what: &ToGuest) {
        if let Some(v) = self.visitors.iter().find(|v| v.place == Some(place)) {
            self.say(v.peer, Way::Sure, what);
        }
    }

    /// Something said, to all or to whom it is for.
    fn pass_on(&self, from: Option<PeerId>, said: Said) {
        match &said.to {
            None => self.say_all(from, Way::Sure, &ToGuest::Says { said }),
            Some(to) => {
                let whom = self.visitors.iter().find(|v| v.place.is_some() && v.name.eq_ignore_ascii_case(to));
                if let Some(peer) = whom.map(|v| v.peer) {
                    self.say(peer, Way::Sure, &ToGuest::Says { said });
                }
            }
        }
    }

    /// `from` asks to look at somebody's wounds, or answers: the other hears.
    fn check(&self, lua: Option<&mut LuaManager>, patient: usize, doctor: usize, what: Medical, from: Option<usize>) {
        let to = if from == Some(patient) { doctor } else { patient };
        match (to, lua) {
            (0, Some(lua)) => healing::check(&mut lua.thread, patient, doctor, what),
            (0, None) => {}
            (to, _) => self.say_to(to, &ToGuest::Check { patient: patient as u8, doctor: doctor as u8, what }),
        }
    }

    /// Said by the server to all.
    pub(crate) fn announces(&self, text: &str) {
        self.say_all(None, Way::Sure, &ToGuest::Tells { text: text.into() });
    }

    /// Puts `name` out, who is told why. Whether there was somebody called so.
    pub(crate) fn dismisses(&mut self, name: &str, why: &str) -> bool {
        let Some(v) = self.visitors.iter().find(|v| v.name.eq_ignore_ascii_case(name)) else { return false };
        self.say(v.peer, Way::Sure, &ToGuest::Out { why: why.into() });
        self.dismissed.push((v.peer, Instant::now()));
        true
    }

    /// An option of the sandbox is like that from now on.
    pub(crate) fn rule_is(&self, name: &str, value: &str) {
        self.say_all(None, Way::Sure, &ToGuest::Rule { name: name.into(), value: value.into() });
    }

    /// Who is in the game: their name, their ping and where they are.
    pub(crate) fn who_plays(&self) -> Vec<(String, Option<f64>, Option<(f32, f32)>)> {
        let of = |v: &Visitor| {
            let place = v.place?;
            let at = pz_lua_api::bind_players::other(place).and_then(|p| p.try_borrow().ok().map(|p| (p.vars.x, p.vars.y)));
            Some((v.name.clone(), self.table.ping(v.peer), at))
        };
        self.visitors.iter().filter_map(of).collect()
    }

    pub(super) fn hear(&mut self, world: &mut IsoWorld, lua: &mut LuaManager) {
        let door = self.router.as_ref().map_or(Door::Asking, Opening::door);
        if std::mem::replace(&mut self.door, door) != door {
            super::lobby::tells_the_door(lua, door, self.port());
        }
        if self.hung.elapsed().as_secs() >= 2 {
            self.hang();
        }
        for news in self.table.news() {
            match news {
                HostEvent::Joined(peer, from) => self.visitors.push(Visitor {
                    peer,
                    from: from.ip(),
                    name: String::new(),
                    place: None,
                    wanted: VecDeque::new(),
                    has: Default::default(),
                    cars: Default::default(),
                    car_turn: 0,
                    person: None,
                    turn: 0,
                    flock: Default::default(),
                }),
                HostEvent::Left(peer, _) => self.goes(peer, world),
                HostEvent::Message(peer, data) => match ToHost::from_bytes(&data) {
                    Some(m) => self.answer(peer, m, world, lua),
                    None => eprintln!("Un mensaje de {peer} no se entiende ({} bytes)", data.len()),
                },
            }
        }
        let out: Vec<PeerId> = self.dismissed.iter().filter(|d| d.1.elapsed() > TO_HEAR).map(|d| d.0).collect();
        for peer in out {
            self.dismissed.retain(|d| d.0 != peer);
            self.table.dismiss(peer);
            self.goes(peer, world);
        }
        // It may come before the square where it was put.
        self.to_go_off.retain(|(blast, since)| {
            let done = super::fault("Una bomba de otro", pz_lua_api::live_objects::set_off(&mut lua.thread, blast));
            done == Some(false) && since.elapsed().as_secs() < 5
        });
    }

    fn goes(&mut self, peer: PeerId, world: &mut IsoWorld) {
        let Some(i) = self.visitors.iter().position(|v| v.peer == peer) else { return };
        let v = self.visitors.remove(i);
        let Some(place) = v.place else { return };
        println!("{} ha salido de la partida", v.name);
        if self.house.is_some() {
            crate::served::say("sale", &[&v.name]);
        }
        world.other_leaves(place);
        self.say_all(None, Way::Sure, &ToGuest::Gone { who: place as u8 });
    }

    fn answer(&mut self, peer: PeerId, what: ToHost, world: &mut IsoWorld, lua: &mut LuaManager) {
        let Some(i) = self.visitors.iter().position(|v| v.peer == peer) else { return };
        match what {
            ToHost::Hello { version, name, key } => {
                if self.visitors[i].place.is_some() {
                    return;
                }
                if let Err(why) = self.welcome(i, version, name, &key, world) {
                    self.say(peer, Way::Sure, &ToGuest::No { why });
                    self.visitors[i].place = None;
                }
            }
            ToHost::Enter { wx, wy } => {
                if let Some(place) = self.visitors[i].place {
                    world.other_enters(place, (wx, wy));
                }
            }
            ToHost::Want { wx, wy } => {
                let v = &mut self.visitors[i];
                if v.place.is_some() && !v.wanted.contains(&(wx, wy)) {
                    v.wanted.push_back((wx, wy));
                }
            }
            ToHost::Left { wx, wy } => {
                let v = &mut self.visitors[i];
                v.has.remove(&(wx, wy));
                v.wanted.retain(|c| *c != (wx, wy));
            }
            ToHost::Person { data } => self.person(i, data, world),
            ToHost::Here { here } => {
                let v = &mut self.visitors[i];
                if let (Some(place), true) = (v.place, here.turn > v.turn) {
                    v.turn = here.turn;
                    world.other_is(place, here);
                }
            }
            ToHost::Noticed { list } => {
                let v = &self.visitors[i];
                let ids: Vec<i32> = list.iter().filter_map(|n| v.flock.id(*n)).collect();
                if let (Some(place), false) = (v.place, ids.is_empty()) {
                    world.noticed_from_elsewhere(place, &ids, BEAT.as_secs_f32());
                }
            }
            ToHost::Struck { blow } => {
                let v = &self.visitors[i];
                if let (Some(place), Some(id)) = (v.place, v.flock.id(blow.target)) {
                    if world.struck_from_elsewhere(lua, place, id, &blow) {
                        self.say(peer, Way::Sure, &ToGuest::Killed {});
                    }
                }
            }
            ToHost::Pushed { push } => {
                let v = &self.visitors[i];
                if let (Some(place), Some(id)) = (v.place, v.flock.id(push.target)) {
                    world.pushed_from_elsewhere(place, id, &push);
                }
            }
            ToHost::Loud { noise } => {
                if let Some(place) = self.visitors[i].place {
                    world.loud_from_elsewhere(lua, place, &noise);
                }
            }
            ToHost::Square { now } => {
                if !self.visitors[i].has.contains(&now.chunk()) {
                    return;
                }
                let ids = world.square_is(lua, &now);
                if !ids.is_empty() {
                    self.say(peer, Way::Long, &ToGuest::NotYours { ids });
                }
                self.say_square(Some(peer), now);
            }
            ToHost::Car { now } => {
                if !self.visitors[i].cars.contains(&now.id) {
                    return;
                }
                let ids = world.car_is(lua, &now, None);
                if !ids.is_empty() {
                    self.say(peer, Way::Long, &ToGuest::NotYours { ids });
                }
                self.say_car(Some(peer), now.id, Way::Long, &ToGuest::Car { now, motion: None });
            }
            ToHost::NoCar { id } => {
                if self.visitors[i].cars.contains(&id) {
                    world.no_car(id);
                    self.no_car(Some(peer), id);
                }
            }
            ToHost::Drive { turn, list } => {
                let v = &mut self.visitors[i];
                if let (Some(place), true) = (v.place, turn >= v.car_turn) {
                    v.car_turn = turn;
                    world.cars_go(&list, Some(place));
                }
            }
            ToHost::WhichCar { id } => {
                self.visitors[i].cars.remove(&id);
            }
            ToHost::Crashes { crash } => {
                if self.visitors[i].cars.contains(&crash.car) && !world.car_crashes(&crash) {
                    self.say_car(Some(peer), crash.car, Way::Sure, &ToGuest::Crashes { crash });
                }
            }
            ToHost::Animal { now } => {
                if self.visitors[i].person.is_none() {
                    return;
                }
                let who = |place: u8| super::people::everyone().get(usize::from(place)).cloned().flatten();
                if let Some((id, looks)) = world.animal_changed_elsewhere(&now, &who) {
                    self.visitors[i].flock.knows(id, looks);
                }
            }
            ToHost::NoAnimal { id } => world.animal_taken(id),
            ToHost::Asks { asked } => world.animal_asked(lua, &asked),
            ToHost::Blasts { blast } if blast.lies => self.to_go_off.push((blast, Instant::now())),
            ToHost::Blasts { blast } => {
                super::fault("Una explosión de otro", pz_lua_api::live_objects::has_gone_off(&mut lua.thread, &blast));
                self.say_all(Some(peer), Way::Sure, &ToGuest::Blasts { blast });
            }
            ToHost::Says { said } => {
                let said = super::talk::said_by(&self.visitors[i].name, said);
                if said.to.as_ref().is_none_or(|to| to.eq_ignore_ascii_case(&self.name)) {
                    super::fault("La charla", pz_lua_api::chat::company::hears(&mut lua.thread, &said));
                }
                self.pass_on(Some(peer), said);
            }
            ToHost::Body { body } => {
                if let Some(place) = self.visitors[i].place {
                    self.bodies.is(place, &body);
                    self.say_all(Some(peer), Way::Sure, &ToGuest::Body { who: place as u8, body });
                }
            }
            ToHost::Check { patient, doctor, what } => {
                self.check(Some(lua), usize::from(patient), usize::from(doctor), what, self.visitors[i].place);
            }
            ToHost::Treats { patient: 0, part, treatment } => {
                if let Some(me) = pz_lua_api::bind_players::player(0) {
                    super::wounds::is_treated(&me, usize::from(part), &treatment);
                }
            }
            ToHost::Treats { patient, part, treatment } => {
                self.say_to(usize::from(patient), &ToGuest::Treats { part, treatment });
            }
            ToHost::Heard { heard } => {
                if let Some(place) = self.visitors[i].place {
                    self.say_all(Some(peer), Way::Sure, &ToGuest::Heard { who: place as u8, heard: heard.clone() });
                    pz_lua_api::bind_eat::elsewhere::hear(place, heard);
                }
            }
            ToHost::Done { done } => {
                super::sounds::done(&done);
                self.say_all(Some(peer), Way::Sure, &ToGuest::Done { done });
            }
            ToHost::Command { line } => {
                if let Some(name) = self.visitors[i].place.map(|_| self.visitors[i].name.clone()) {
                    self.commands(peer, &name, &line);
                }
            }
            ToHost::Zones { zones } => {
                self.zones.told(&zones);
                self.say_all(Some(peer), Way::Sure, &ToGuest::Zones { zones });
            }
        }
    }

    /// A line that began with a bar: who rules may do with it what is done
    /// from the launcher.
    fn commands(&mut self, peer: PeerId, name: &str, line: &str) {
        let Some(house) = &self.house else { return };
        let answer = if house.rules(name) {
            println!("{name}: {line}");
            super::house::obeys(line)
        } else {
            "Solo quien administra el servidor puede hacer eso.".into()
        };
        self.say(peer, Way::Sure, &ToGuest::Tells { text: answer });
    }

    /// To those who have the car, but `except`.
    fn say_car(&self, except: Option<PeerId>, id: i16, way: Way, what: &ToGuest) {
        let bytes = what.to_bytes();
        for v in self.visitors.iter().filter(|v| v.cars.contains(&id) && Some(v.peer) != except) {
            self.table.send(v.peer, way, bytes.clone());
        }
    }

    fn no_car(&mut self, except: Option<PeerId>, id: i16) {
        self.say_car(except, id, Way::Long, &ToGuest::NoCar { id });
        self.visitors.iter_mut().for_each(|v| {
            v.cars.remove(&id);
        });
    }

    /// Lets visitor `i` in: their place and the save as it is now.
    fn welcome(&mut self, i: usize, version: u32, name: String, key: &str, world: &mut IsoWorld) -> Result<(), u8> {
        if version != VERSION {
            return Err(why::VERSION);
        }
        if let Some(house) = &mut self.house {
            house.may_come(&name, key, self.visitors.iter().filter(|v| v.place.is_some()).map(|v| v.name.as_str()))?;
        }
        let place = (1..=self.room).find(|p| !self.visitors.iter().any(|v| v.place == Some(*p))).ok_or(why::FULL)?;
        let taken: Vec<String> = std::iter::once(self.name.clone()).chain(self.visitors.iter().map(|v| v.name.clone())).collect();
        let name = super::talk::name_apart(&name, &taken);
        let v = &mut self.visitors[i];
        println!("{name} entra en la partida");
        if self.house.is_some() {
            crate::served::say("entra", &[&name, &v.from.to_string()]);
        }
        (v.name, v.place) = (name.clone(), Some(place));
        self.packing.push((v.peer, Packing::Saving(world.saves_gently(false))));
        Ok(())
    }

    /// The files that are ready, for whom they were made if they are still
    /// here.
    fn send_files(&mut self, world: &IsoWorld) {
        let mut ready = Vec::new();
        self.packing.retain_mut(|(peer, packing)| match packing.goes_on(world) {
            None => true,
            Some(files) => {
                ready.push((*peer, files));
                false
            }
        });
        for (peer, files) in ready {
            let Some(i) = self.visitors.iter().position(|v| v.peer == peer) else { continue };
            let Some(place) = self.visitors[i].place else { continue };
            let who = self.visitors[i].name.clone();
            let files = match files {
                Ok(files) => files,
                Err(e) => {
                    eprintln!("No se pudo preparar la partida para {who}: {e}");
                    self.say(peer, Way::Sure, &ToGuest::No { why: why::NOT_NOW });
                    self.visitors[i].place = None;
                    continue;
                }
            };
            let bytes = files.iter().map(|f| f.1 .0.len() as u32).sum();
            let (mode, game, mark) = world.which_game();
            let width = world.streamer.as_ref().map_or(0, |s| s.width);
            self.say(peer, Way::Sure, &ToGuest::Welcome { place: place as u8, who, mode, world: game, mark, bytes, width });
            for (name, data) in files {
                self.say(peer, Way::Long, &ToGuest::File { name, data });
            }
            self.say(peer, Way::Long, &ToGuest::AllThere {});
        }
    }

    /// Visitor `i`'s character, new or as it is now.
    fn person(&mut self, i: usize, data: Bytes, world: &mut IsoWorld) {
        let v = &mut self.visitors[i];
        let Some(place) = v.place else { return };
        let Some(bytes) = data.unpacked(MOST) else { return };
        if let Err(e) = world.put_other(place, &v.name, &bytes) {
            eprintln!("El personaje de {} no se puede poner: {e}", v.name);
            return;
        }
        let new = v.person.replace(data.clone()).is_none();
        self.sky_for_all |= new;
        let (peer, name) = (v.peer, v.name.clone());
        self.say_all(Some(peer), Way::Long, &ToGuest::Person { who: place as u8, name, data });
        if new {
            if let Some(text) = self.house.as_ref().and_then(House::greeting) {
                self.say(peer, Way::Sure, &ToGuest::Tells { text: text.into() });
            }
            // And those who were here.
            if let Some((_, own)) = &self.own {
                self.say(peer, Way::Long, &ToGuest::Person { who: 0, name: self.name.clone(), data: own.clone() });
            }
            for o in self.visitors.iter().filter(|o| o.peer != peer) {
                if let (Some(place), Some(data)) = (o.place, &o.person) {
                    self.say(peer, Way::Long, &ToGuest::Person { who: place as u8, name: o.name.clone(), data: data.clone() });
                }
            }
        }
    }

    /// To those who have it, but `except`.
    fn say_square(&self, except: Option<PeerId>, now: SquareNow) {
        let chunk = now.chunk();
        let bytes = ToGuest::Square { now }.to_bytes();
        for v in self.visitors.iter().filter(|v| v.has.contains(&chunk) && Some(v.peer) != except) {
            self.table.send(v.peer, Way::Long, bytes.clone());
        }
    }

    pub(super) fn tell(&mut self, world: &mut IsoWorld) {
        if !self.has_company() {
            return;
        }
        self.send_files(world);
        // The squares first: a chunk sent now has them as they are.
        for now in world.changed_squares(&super::people::where_all_are()) {
            self.say_square(None, now);
        }
        self.send_chunks(world);
        for now in world.changed_cars(&super::people::where_all_are()) {
            self.say_car(None, now.id, Way::Long, &ToGuest::Car { now, motion: None });
        }
        for id in world.gone_cars() {
            self.no_car(None, id);
        }
        for crash in super::cars::take_crashes() {
            self.say_car(None, crash.car, Way::Sure, &ToGuest::Crashes { crash });
        }
        self.tell_deeds();
        for said in pz_lua_api::chat::company::take_said() {
            self.pass_on(None, said);
        }
        for care in healing::take_cares() {
            match care {
                Care::Check { patient, doctor, what } => self.check(None, patient, doctor, what, Some(0)),
                Care::Treated { patient, part } => {
                    if let Some(treatment) = self.bodies.treats(patient, part) {
                        self.say_to(patient, &ToGuest::Treats { part: part as u8, treatment });
                    }
                }
            }
        }
        let (heard, done) = super::sounds::news();
        if !heard.is_empty() {
            self.say_all(None, Way::Sure, &ToGuest::Heard { who: 0, heard });
        }
        if !done.is_empty() {
            self.say_all(None, Way::Sure, &ToGuest::Done { done });
        }
        if let Some(body) = self.bodies.news() {
            self.say_all(None, Way::Sure, &ToGuest::Body { who: 0, body });
        }
        for blast in pz_lua_api::shared_world::take_blasts() {
            self.say_all(None, Way::Sure, &ToGuest::Blasts { blast });
        }
        // The host's own character when something about it has changed.
        if self.own.is_none() || self.looked.elapsed() >= super::people::LOOK_AGAIN {
            self.looked = Instant::now();
            let last = self.own.as_ref().map(|o| o.0);
            if let Some((mark, data)) = world.own_person(last) {
                if let Some(data) = data.map(|b| Bytes::packed(&b)) {
                    self.say_all(None, Way::Long, &ToGuest::Person { who: 0, name: self.name.clone(), data: data.clone() });
                    self.own = Some((mark, data));
                }
            }
        }
        if self.beat.elapsed() < BEAT {
            return;
        }
        self.beat = Instant::now();
        self.turn += 1;
        self.tell_of_zombies(world);
        self.tell_of_cars(world);
        self.tell_the_time(world);
        if let Some(zones) = self.zones.changed() {
            self.say_all(None, Way::Sure, &ToGuest::Zones { zones });
        }
        world.chunks_still_shared(|c| self.visitors.iter().any(|v| v.has.contains(&c)));
        let mut all: Vec<(u8, Here)> = Vec::new();
        all.extend(world.own_here(self.turn).map(|h| (0, h)));
        for v in self.visitors.iter().filter(|v| v.person.is_some()) {
            let Some(place) = v.place else { continue };
            all.extend(world.last_here(place).map(|h| (place as u8, Here { turn: self.turn, ..h })));
        }
        for v in self.visitors.iter().filter(|v| v.person.is_some()) {
            let others = all.iter().filter(|(who, _)| Some(usize::from(*who)) != v.place);
            for one in others {
                self.say(v.peer, Way::Now, &ToGuest::Others { list: vec![one.clone()] });
            }
        }
    }

    /// To each, the cars around them and how they go.
    fn tell_of_cars(&mut self, world: &mut IsoWorld) {
        for place in world.seat_others() {
            if let Some(v) = self.visitors.iter().find(|v| v.place == Some(place)) {
                self.say(v.peer, Way::Sure, &ToGuest::NoSeat {});
            }
        }
        for i in 0..self.visitors.len() {
            let v = &self.visitors[i];
            let (peer, Some(place)) = (v.peer, v.place.filter(|_| v.person.is_some())) else { continue };
            let now = super::cars::around(&v.has, place);
            let left: Vec<i16> = v.cars.difference(&now).copied().collect();
            let new: Vec<i16> = now.difference(&v.cars).copied().take(NEW_CARS).collect();
            for id in left {
                self.visitors[i].cars.remove(&id);
                self.say(peer, Way::Long, &ToGuest::NoCar { id });
            }
            if self.table.waiting(peer) > ON_THE_WAY {
                continue;
            }
            for id in new {
                if let Some((now, motion)) = world.car_for_a_visitor(id) {
                    self.visitors[i].cars.insert(id);
                    self.say(peer, Way::Long, &ToGuest::Car { now, motion: Some(motion) });
                }
            }
        }
        world.cars_still_shared(|id| self.visitors.iter().any(|v| v.cars.contains(&id)));
        let (going, rest) = world.cars_that_move();
        for v in self.visitors.iter().filter(|v| !v.cars.is_empty()) {
            let theirs = |all: &[(i16, pz_vehicles::elsewhere::Motion)]| -> Vec<_> {
                let own = |id: i16| v.place.is_some_and(|place| super::cars::is_driven_by(id, place));
                all.iter().filter(|(id, _)| v.cars.contains(id) && !own(*id)).copied().collect()
            };
            for some in theirs(&going).chunks(super::cars::IN_ONE) {
                self.say(v.peer, Way::Now, &ToGuest::Drive { turn: self.turn, list: some.to_vec() });
            }
            let rest = theirs(&rest);
            if !rest.is_empty() {
                self.say(v.peer, Way::Sure, &ToGuest::Rest { list: rest });
            }
        }
    }

    fn tell_the_time(&mut self, world: &IsoWorld) {
        let time = pz_lua_api::bind_climate::shared_game_time();
        let Ok(time) = time.try_borrow() else { return };
        let clock = ToGuest::Time { clock: Clock::of(&time) };
        for (name, at) in super::sky::take_far() {
            self.say_all(None, Way::Sure, &ToGuest::Far { name, at });
        }
        let helicopter = world.where_the_helicopter_is();
        if helicopter.is_some() || self.helicopter {
            // Once more when it has gone.
            self.helicopter = helicopter.is_some();
            self.say_all(None, Way::Sure, &ToGuest::Helicopter { at: helicopter });
        }
        let thunders = pz_lua_api::shared_world::take_thunders();
        let sky = (self.sky.elapsed() >= super::sky::SKY || self.sky_for_all).then(|| ToGuest::Weather { sky: Sky::of(&time) });
        for v in self.visitors.iter().filter(|v| v.person.is_some()) {
            self.say(v.peer, Way::Now, &clock);
            if let Some(sky) = &sky {
                self.say(v.peer, Way::Sure, sky);
            }
            for (x, y, strike, lightning, rumble) in &thunders {
                let thunder = Thunder { at: (*x, *y), strike: *strike, lightning: *lightning, rumble: *rumble };
                self.say(v.peer, Way::Sure, &ToGuest::Thunders { thunder });
            }
        }
        if sky.is_some() {
            (self.sky, self.sky_for_all) = (Instant::now(), false);
        }
    }

    /// What the zombies here have done to those who play elsewhere.
    fn tell_deeds(&self) {
        for deed in super::horde::deeds() {
            use super::horde::Deed;
            let (Deed::Grab { who, .. } | Deed::Kill { who } | Deed::Ram { who, .. }) = deed else { continue };
            let is_them = |v: &&Visitor| v.place.and_then(pz_lua_api::bind_players::other).is_some_and(|p| p.borrow().id == who);
            let Some(v) = self.visitors.iter().find(is_them) else { continue };
            match deed {
                Deed::Grab { zombie, how, .. } => {
                    if let Some(zombie) = v.flock.number(zombie) {
                        self.say(v.peer, Way::Sure, &ToGuest::Grab { zombie, how });
                    }
                }
                Deed::Ram { attack, .. } => self.say(v.peer, Way::Sure, &ToGuest::Rammed { attack }),
                _ => self.say(v.peer, Way::Sure, &ToGuest::Killed {}),
            }
        }
    }

    /// To each, of the zombies around them.
    fn tell_of_zombies(&mut self, world: &mut IsoWorld) {
        for i in 0..self.visitors.len() {
            let v = &self.visitors[i];
            let (peer, Some(at)) = (v.peer, v.place.filter(|_| v.person.is_some()).and_then(|p| world.last_here(p)).map(|h| h.at)) else { continue };
            let busy = self.table.waiting(peer) > super::horde::NEW_ON_THE_WAY;
            let v = &mut self.visitors[i];
            let news = v.flock.tell(world, (at.0, at.1), &v.has, busy);
            for m in news.sure {
                self.say(peer, Way::Sure, &m);
            }
            for m in news.now {
                self.say(peer, Way::Now, &m);
            }
            if self.turn % TRACKS_IN == i as u32 {
                let data = world.tracks_for((at.0, at.1));
                self.say(peer, Way::Sure, &ToGuest::Tracks { data });
            }
            let noises = world.noises_near([at.0, at.1, at.2]);
            for some in noises.chunks(20) {
                self.say(peer, Way::Now, &ToGuest::Noises { list: some.to_vec() });
            }
        }
        world.zombie_sounds.for_others.clear();
    }

    /// The chunks that are ready of those they asked for.
    fn send_chunks(&mut self, world: &mut IsoWorld) {
        let mut left = CHUNKS;
        for i in 0..self.visitors.len() {
            let peer = self.visitors[i].peer;
            if self.table.waiting(peer) > ON_THE_WAY {
                continue;
            }
            while left > 0 {
                let v = &mut self.visitors[i];
                let Some(at) = v.wanted.iter().position(|c| world.chunk_is_ready(*c)) else { break };
                let Some((wx, wy)) = v.wanted.remove(at) else { break };
                left -= 1;
                match world.chunk_for_a_visitor((wx, wy)) {
                    Ok(bytes) => {
                        world.chunk_is_shared((wx, wy));
                        v.has.insert((wx, wy));
                        self.say(peer, Way::Long, &ToGuest::Chunk { wx, wy, data: Bytes::packed(&bytes) });
                    }
                    Err(e) => {
                        eprintln!("El trozo {wx},{wy} no se puede mandar: {e}");
                        self.say(peer, Way::Long, &ToGuest::Chunk { wx, wy, data: Bytes::default() });
                    }
                }
            }
        }
    }
}
