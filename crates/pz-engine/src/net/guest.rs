//! Who joins: it gets the world from the host and plays in a copy of it.

use std::collections::{HashMap, HashSet};
use std::net::ToSocketAddrs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use pz_lua_api::shared_world::healing::{self, Care};
use pz_lua_api::bind_players::SEATS;
use pz_lua_api::shared_world::Blast;
use pz_lua_api::LuaManager;
use pz_network::link::{Seat, SeatEvent, Way};

use super::messages::{why, ToGuest, ToHost, MOST, VERSION};
use super::wire::{Bytes, Wire};
use super::{BEAT, PORT};
use crate::iso_world::IsoWorld;

/// How long the map waits for a chunk that does not come.
const PATIENCE: Duration = Duration::from_secs(40);

/// How joining goes.
#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    Connecting,
    /// The server was at rest, with nobody in it, and opens its world for us.
    GettingUp,
    /// The world comes: bytes so far and all of them.
    Fetching(u32, u32),
    /// The save is in the disk, under `Saves/<mode>/<name>`.
    Ready { mode: String, name: String },
    Playing,
    /// It is over, and why.
    Over(String),
}

pub struct Guest {
    seat: Seat,
    name: String,
    key: String,
    saves: PathBuf,
    stage: Stage,
    /// Our place among the players of the game.
    place: usize,
    /// Chunks a side of the host's map.
    width: i32,
    folder: PathBuf,
    asked: HashSet<(i32, i32)>,
    chunks: HashMap<(i32, i32), Vec<u8>>,
    /// When the last thing we waited for came.
    fed: Instant,
    /// What came while the world was loading.
    later: Vec<ToGuest>,
    turns: [u32; SEATS],
    turn: u32,
    beat: Instant,
    /// Some weather has come already.
    sky: bool,
    looked: Instant,
    /// How our own character was when it was last sent.
    own: Option<u64>,
    /// Of the zombies.
    heard: super::horde::Heard,
    /// Of the cars, and when we last asked for one that is not here.
    car_turn: u32,
    asked_for: HashMap<i16, Instant>,
    zones: super::animals::Zones,
    bodies: super::wounds::Bodies,
    /// Whoever plays knows that it is over.
    told: bool,
}

/// A name that is a good folder.
fn folder_name(world: &str, mark: u32) -> String {
    let good = |c: char| c.is_alphanumeric() || " -_.".contains(c);
    let clean: String = world.chars().filter(|c| good(*c)).take(40).collect();
    // As the game leaves the names it is given, or it would make another one.
    pz_lua_api::savefile::sanitize_world_name(&format!("{} de otro {mark:08x}", clean.trim_matches([' ', '.'])))
}

/// Whether `name` is a file inside the save and nowhere else.
fn is_inside(name: &str) -> bool {
    use std::path::Component;
    let path = Path::new(name);
    !name.is_empty() && !name.contains([':', '\\']) && path.components().all(|c| matches!(c, Component::Normal(_)))
}

impl Guest {
    /// Whether its game is the one of this folder.
    pub fn is_of(&self, save_dir: &Path) -> bool {
        self.folder.file_name() == save_dir.file_name()
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    /// Starts to join the game at `address`, with a port or without.
    /// `saves` is the folder `Saves` of this computer.
    pub fn join(address: &str, password: &str, name: String, saves: PathBuf) -> Result<Self, String> {
        let address = address.trim();
        let written = pz_network::outside::from_code(address).map(|a| a.to_string());
        let address = written.as_deref().unwrap_or(address);
        let with_port = if address.contains(':') { address.to_string() } else { format!("{address}:{PORT}") };
        let host = with_port
            .to_socket_addrs()
            .ok()
            .and_then(|mut all| all.find(|a| a.is_ipv4()))
            .ok_or_else(|| format!("«{address}» no es una dirección que se encuentre."))?;
        let seat = Seat::take(host, password.as_bytes()).map_err(|e| format!("No se pudo abrir la conexión: {e}"))?;
        let now = Instant::now();
        Ok(Self {
            seat,
            name,
            key: own_key(&saves),
            saves,
            stage: Stage::Connecting,
            place: 0,
            width: 0,
            folder: PathBuf::new(),
            asked: HashSet::new(),
            chunks: HashMap::new(),
            fed: now,
            later: Vec::new(),
            turns: [0; SEATS],
            turn: 0,
            beat: now,
            sky: false,
            looked: now,
            own: None,
            heard: Default::default(),
            car_turn: 0,
            asked_for: HashMap::new(),
            zones: Default::default(),
            bodies: Default::default(),
            told: false,
        })
    }

    pub fn stage(&self) -> &Stage {
        &self.stage
    }

    /// How many chunks a side the host has around us.
    pub fn width(&self) -> i32 {
        self.width
    }

    /// Waits until the game is in this computer: its mode and its name.
    pub fn fetch(&mut self) -> Result<(String, String), String> {
        loop {
            self.pump();
            match &self.stage {
                Stage::Over(why) => return Err(why.clone()),
                Stage::Ready { mode, name } => return Ok((mode.clone(), name.clone())),
                _ if self.is_forgotten() => return Err("Quien hospeda no contesta.".into()),
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    }

    /// Nothing has been heard of who hosts for too long.
    pub fn is_forgotten(&self) -> bool {
        self.fed.elapsed() > PATIENCE
    }

    fn say(&self, way: Way, what: &ToHost) {
        self.seat.send(way, what.to_bytes());
    }

    /// Hears what has come while there is no world yet, or it is loading.
    pub fn pump(&mut self) {
        for news in self.seat.news() {
            match news {
                SeatEvent::Joined => self.say(Way::Sure, &ToHost::Hello { version: VERSION, name: self.name.clone(), key: self.key.clone() }),
                SeatEvent::GettingUp => {
                    self.fed = Instant::now();
                    self.stage = Stage::GettingUp;
                }
                SeatEvent::Failed(e) => self.stage = Stage::Over(failure(&e)),
                SeatEvent::Left(said) => {
                    let how = if said { "Quien hospeda ha cerrado la partida." } else { "Se ha perdido la conexión con quien hospeda." };
                    self.stage = Stage::Over(how.into());
                }
                SeatEvent::Message(data) => match ToGuest::from_bytes(&data) {
                    Some(m) => self.take(m),
                    None => eprintln!("Un mensaje de quien hospeda no se entiende ({} bytes)", data.len()),
                },
            }
        }
    }

    fn take(&mut self, what: ToGuest) {
        self.fed = Instant::now();
        match what {
            ToGuest::Welcome { place, who, mode, world, mark, bytes, width } => {
                self.name = who;
                if !is_inside(&mode) || mode.contains('/') {
                    self.stage = Stage::Over("La partida no se entiende.".into());
                    return;
                }
                self.place = usize::from(place).clamp(1, SEATS - 1);
                self.width = width;
                self.folder = self.saves.join(&mode).join(folder_name(&world, mark));
                self.stage = Stage::Fetching(0, bytes);
            }
            ToGuest::No { why } => self.stage = Stage::Over(refusal(why).into()),
            ToGuest::File { name, data } => {
                let Stage::Fetching(got, _) = &mut self.stage else { return };
                *got += data.0.len() as u32;
                if let Err(e) = self.keep(&name, &data) {
                    self.stage = Stage::Over(format!("No se pudo guardar «{name}»: {e}"));
                }
            }
            ToGuest::AllThere {} => {
                if matches!(self.stage, Stage::Fetching(..)) {
                    let part = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_string_lossy().into_owned();
                    let mode = part(self.folder.parent().and_then(Path::file_name));
                    self.stage = Stage::Ready { mode, name: part(self.folder.file_name()) };
                }
            }
            ToGuest::Chunk { wx, wy, data } => {
                if self.asked.contains(&(wx, wy)) {
                    let bytes = data.unpacked(MOST).unwrap_or_default();
                    self.chunks.insert((wx, wy), bytes);
                }
            }
            other => self.later.push(other),
        }
    }

    fn keep(&self, name: &str, data: &Bytes) -> Result<(), String> {
        if !is_inside(name) {
            return Err("no es un archivo de la partida".into());
        }
        let bytes = data.unpacked(MOST).ok_or("no se entiende")?;
        let path = self.folder.join(name);
        let folder = path.parent().ok_or("no tiene carpeta")?;
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        std::fs::write(&path, bytes).map_err(|e| e.to_string())
    }

    /// The map begins around chunk `(wx, wy)`.
    pub fn enter(&mut self, wx: i32, wy: i32) {
        self.fed = Instant::now();
        self.say(Way::Sure, &ToHost::Enter { wx, wy });
        self.stage = Stage::Playing;
    }

    /// Why it is over, once.
    pub(super) fn ended(&mut self) -> Option<String> {
        match &self.stage {
            Stage::Over(why) if !std::mem::replace(&mut self.told, true) => Some(why.clone()),
            _ => None,
        }
    }

    fn over(&self) -> bool {
        matches!(self.stage, Stage::Over(_))
    }

    pub(super) fn hear(&mut self, world: &mut IsoWorld, lua: &mut LuaManager) {
        self.pump();
        world.watch_new_chunks(lua);
        let seats: [usize; SEATS] = std::array::from_fn(|who| self.seat_of(who as u8));
        let who = move |place: u8| {
            let seat = *seats.get(usize::from(place))?;
            let player = super::people::everyone()[seat].clone()?;
            let id = player.borrow().id;
            Some(id)
        };
        let mut last_clock = None;
        for what in std::mem::take(&mut self.later) {
            match what {
                ToGuest::Person { who, name, data } => {
                    let Some(bytes) = data.unpacked(MOST) else { continue };
                    if let Err(e) = world.put_other(self.seat_of(who), &name, &bytes) {
                        eprintln!("El personaje de {name} no se puede poner: {e}");
                    }
                }
                ToGuest::Others { list } => {
                    for (who, here) in list {
                        let Some(turn) = self.turns.get_mut(usize::from(who)) else { continue };
                        if here.turn > *turn {
                            *turn = here.turn;
                            world.other_is(self.seat_of(who), here);
                        }
                    }
                }
                ToGuest::Gone { who } => {
                    if let Some(turn) = self.turns.get_mut(usize::from(who)) {
                        *turn = 0;
                    }
                    world.other_leaves(self.seat_of(who));
                }
                ToGuest::Zombies { data } => {
                    let list = data.unpacked(MOST).and_then(|b| Vec::<super::horde::Newcomer>::from_bytes(&b));
                    match list {
                        Some(list) => world.new_puppets(list, &who),
                        None => eprintln!("Unos zombis de quien hospeda no se entienden"),
                    }
                }
                ToGuest::NoZombie { list } => {
                    world.no_puppets(&list);
                    world.no_animals(&list);
                }
                ToGuest::Animals { data } => {
                    let person = |place: u8| super::people::everyone()[*seats.get(usize::from(place))?].clone();
                    match data.unpacked(MOST).and_then(|b| Vec::<super::animals::Arrival>::from_bytes(&b)) {
                        Some(list) => world.animals_come(list, &person),
                        None => eprintln!("Unos animales de quien hospeda no se entienden"),
                    }
                }
                ToGuest::Rammed { attack } => world.rammed(attack),
                ToGuest::Tracks { data } => world.tracks_are(&data),
                ToGuest::Zones { zones } => self.zones.told(&zones),
                ToGuest::Body { who, body } => self.bodies.is(self.seat_of(who), &body),
                ToGuest::Check { patient, doctor, what } => {
                    healing::check(&mut lua.thread, self.seat_of(patient), self.seat_of(doctor), what);
                }
                ToGuest::Treats { part, treatment } => {
                    if let Some(me) = pz_lua_api::bind_players::player(0) {
                        super::wounds::is_treated(&me, usize::from(part), &treatment);
                    }
                }
                ToGuest::Heard { who, heard } => pz_lua_api::bind_eat::elsewhere::hear(self.seat_of(who), heard),
                ToGuest::Done { done } => super::sounds::done(&done),
                ToGuest::Says { said } => {
                    super::fault("La charla", pz_lua_api::chat::company::hears(&mut lua.thread, &said));
                }
                ToGuest::Blasts { blast } => {
                    let blast = self.seated(blast);
                    super::fault("Una explosión de otro", pz_lua_api::live_objects::has_gone_off(&mut lua.thread, &blast));
                }
                ToGuest::Moves { turn, base, list } => self.heard.moves(turn, base, &list.0),
                ToGuest::Gestures { data } => self.heard.gestures(&data),
                ToGuest::Grab { zombie, how } => world.grabbed(lua, zombie, &how),
                ToGuest::Killed {} => world.we_killed(),
                ToGuest::Square { now } => {
                    world.square_is(lua, &now);
                }
                ToGuest::Time { clock } => last_clock = Some(clock),
                ToGuest::Weather { sky } => {
                    let time = pz_lua_api::bind_climate::shared_game_time();
                    let now = pz_lua_api::player_db::current_time_millis();
                    sky.set(&mut time.borrow_mut(), now, !std::mem::replace(&mut self.sky, true));
                }
                ToGuest::Far { name, at } => world.far_away(lua, &name, at),
                ToGuest::Helicopter { at } => world.helicopter_is(at),
                ToGuest::Thunders { thunder: t } => {
                    pz_lua_api::bind_climate::thunder(&mut lua.thread, (t.at.0, t.at.1, t.strike, t.lightning, t.rumble));
                }
                ToGuest::Car { now, motion } => {
                    self.asked_for.remove(&now.id);
                    world.car_is(lua, &now, motion);
                }
                ToGuest::NoCar { id } => world.no_car(id),
                ToGuest::Drive { turn, list } => {
                    // Many come of the same turn.
                    if turn >= self.car_turn {
                        self.car_turn = turn;
                        self.cars_go(world, &list);
                    }
                }
                ToGuest::Rest { list } => self.cars_go(world, &list),
                ToGuest::Crashes { crash } => {
                    world.car_crashes(&crash);
                }
                ToGuest::NoSeat {} => {
                    if let Some(me) = pz_lua_api::bind_players::player(0) {
                        super::cars::out(&me);
                    }
                }
                ToGuest::Tells { text } => {
                    super::fault("La charla", pz_lua_api::chat::company::tells(&mut lua.thread, &text));
                }
                ToGuest::Out { why } => {
                    self.stage = Stage::Over(if why.trim().is_empty() { "Te han echado de la partida.".into() } else { format!("Te han echado de la partida: {why}") });
                }
                ToGuest::Rule { name, value } => {
                    crate::served::rule_changes(lua, &name, &value);
                }
                ToGuest::NotYours { ids } => world.not_ours(lua, &ids),
                ToGuest::Noises { list } => world.zombie_sounds.noises.extend(list.iter().filter_map(crate::zombie_sounds::Noise::heard)),
                _ => {}
            }
        }
        if let Some(clock) = last_clock {
            clock.set(&mut pz_lua_api::bind_climate::shared_game_time().borrow_mut());
        }
        world.puppets_hear(&mut self.heard, &who);
        world.cars_come(lua);
        world.seat_others();
    }

    fn cars_go(&mut self, world: &mut IsoWorld, list: &[(i16, pz_vehicles::elsewhere::Motion)]) {
        for id in world.cars_go(list, None) {
            // It may be on its way.
            let since = self.asked_for.entry(id).or_insert_with(Instant::now);
            if since.elapsed() > Duration::from_secs(3) {
                *since = Instant::now();
                self.say(Way::Sure, &ToHost::WhichCar { id });
            }
        }
    }

    /// Where the player `who` of the game is here, where the first is us.
    fn seat_of(&self, who: u8) -> usize {
        match usize::from(who) {
            0 => self.place,
            w if w == self.place => 0,
            w => w.min(SEATS - 1),
        }
    }

    /// Whose it is, where they are here or in the game: it is the same swap.
    fn seated(&self, blast: Blast) -> Blast {
        Blast { by: blast.by.map(|who| self.seat_of(who) as u8), ..blast }
    }

    pub(super) fn tell(&mut self, world: &mut IsoWorld) {
        if self.over() {
            return;
        }
        if self.own.is_none() || self.looked.elapsed() >= super::people::LOOK_AGAIN {
            self.looked = Instant::now();
            if let Some((mark, data)) = world.own_person(self.own) {
                if let Some(data) = data {
                    self.say(Way::Long, &ToHost::Person { data: Bytes::packed(&data) });
                }
                self.own = Some(mark);
            }
        }
        // What we have done to what lives there, as it happens.
        for deed in super::horde::deeds() {
            match deed {
                super::horde::Deed::Blow(blow) => self.say(Way::Sure, &ToHost::Struck { blow }),
                super::horde::Deed::Push(push) => self.say(Way::Sure, &ToHost::Pushed { push }),
                super::horde::Deed::Grab { .. } | super::horde::Deed::Kill { .. } | super::horde::Deed::Ram { .. } => {}
            }
        }
        let place = |id: i32| {
            let seat = super::people::everyone().iter().position(|p| p.as_ref().is_some_and(|p| p.borrow().id == id))?;
            Some(self.seat_of(seat as u8) as u8)
        };
        let (changed, gone) = world.animals_to_tell(&place);
        for now in changed {
            self.say(Way::Sure, &ToHost::Animal { now });
        }
        for id in gone {
            self.say(Way::Sure, &ToHost::NoAnimal { id });
        }
        for asked in pz_lua_api::live_animals::orders_for_the_host() {
            let asked = asked.with_people(|p| self.seat_of(p) as u8);
            self.say(Way::Sure, &ToHost::Asks { asked });
        }
        for now in world.changed_squares(&super::people::where_we_are()) {
            self.say(Way::Long, &ToHost::Square { now });
        }
        for now in world.changed_cars(&super::people::where_we_are()) {
            self.say(Way::Long, &ToHost::Car { now });
        }
        for id in world.gone_cars() {
            self.say(Way::Long, &ToHost::NoCar { id });
        }
        for crash in super::cars::take_crashes() {
            self.say(Way::Sure, &ToHost::Crashes { crash });
        }
        for said in pz_lua_api::chat::company::take_said() {
            self.say(Way::Sure, &ToHost::Says { said });
        }
        for line in pz_lua_api::chat::company::take_commands() {
            self.say(Way::Sure, &ToHost::Command { line });
        }
        for care in healing::take_cares() {
            match care {
                Care::Check { patient, doctor, what } => {
                    let (patient, doctor) = (self.seat_of(patient as u8) as u8, self.seat_of(doctor as u8) as u8);
                    self.say(Way::Sure, &ToHost::Check { patient, doctor, what });
                }
                Care::Treated { patient, part } => {
                    if let Some(treatment) = self.bodies.treats(patient, part) {
                        let patient = self.seat_of(patient as u8) as u8;
                        self.say(Way::Sure, &ToHost::Treats { patient, part: part as u8, treatment });
                    }
                }
            }
        }
        let (heard, done) = super::sounds::news();
        if !heard.is_empty() {
            self.say(Way::Sure, &ToHost::Heard { heard });
        }
        if !done.is_empty() {
            self.say(Way::Sure, &ToHost::Done { done });
        }
        if let Some(body) = self.bodies.news() {
            self.say(Way::Sure, &ToHost::Body { body });
        }
        for blast in pz_lua_api::shared_world::take_blasts() {
            self.say(Way::Sure, &ToHost::Blasts { blast: self.seated(blast) });
        }
        for noise in super::people::own_noises() {
            self.say(Way::Sure, &ToHost::Loud { noise });
        }
        if self.beat.elapsed() < BEAT {
            return;
        }
        self.beat = Instant::now();
        if let Some(me) = pz_lua_api::bind_players::player(0).map(|p| p.borrow().id) {
            let list = world.puppets_that_noticed(me);
            for some in list.chunks(500) {
                self.say(Way::Now, &ToHost::Noticed { list: some.to_vec() });
            }
        }
        self.turn += 1;
        if let Some(zones) = self.zones.changed() {
            self.say(Way::Sure, &ToHost::Zones { zones });
        }
        if let Some(here) = world.own_here(self.turn) {
            self.say(Way::Now, &ToHost::Here { here });
        }
        let (going, rest) = world.cars_that_move();
        for (way, list) in [(Way::Now, going), (Way::Sure, rest)] {
            if !list.is_empty() {
                self.say(way, &ToHost::Drive { turn: self.turn, list });
            }
        }
    }
}

/// What only this computer knows, made the first time: with it nobody else
/// can come to a server as us.
fn own_key(saves: &Path) -> String {
    let file = saves.parent().unwrap_or(saves).join("identidad.txt");
    let known = std::fs::read_to_string(&file).unwrap_or_default();
    let known = known.trim();
    if known.len() == 32 {
        return known.to_string();
    }
    let new: String = pz_network::chance::<16>().iter().map(|b| format!("{b:02x}")).collect();
    if let Err(e) = std::fs::write(&file, &new) {
        eprintln!("{}: {e}", file.display());
    }
    new
}

fn failure(e: &pz_network::client::ConnectError) -> String {
    use pz_network::client::ConnectError as E;
    match e {
        E::InvalidPassword => "La contraseña no es esa.".into(),
        E::Refused(_) => "La partida está llena.".into(),
        E::NoResponse => "Nadie contesta en esa dirección. ¿Está abierta la partida y el puerto?".into(),
        other => format!("No se pudo entrar: {other}"),
    }
}

fn refusal(why: u8) -> &'static str {
    match why {
        why::VERSION => "Quien hospeda tiene otra versión de Majestic Z.",
        why::FULL => "La partida está llena.",
        why::NOT_IN_THE_LIST => "Tu nombre no está en la lista de quien puede entrar en este servidor.",
        why::BANNED => "No puedes entrar en este servidor.",
        why::NAME => "En este servidor ya hay alguien con ese nombre. Elige otro.",
        _ => "Ahora no se puede entrar. Prueba otra vez en un momento.",
    }
}

/// The map of a game somebody else hosts.
pub(crate) struct FromTheHost;

impl pz_world::streamer::ChunkSupply for FromTheHost {
    fn chunk(&mut self, wx: i32, wy: i32) -> Option<Vec<u8>> {
        super::with_guest(|g| g.chunks.remove(&(wx, wy))).flatten()
    }

    fn is_here(&mut self, wx: i32, wy: i32) -> bool {
        super::with_guest(|g| {
            if g.asked.insert((wx, wy)) {
                g.say(Way::Sure, &ToHost::Want { wx, wy });
            }
            g.chunks.contains_key(&(wx, wy))
        })
        .unwrap_or(false)
    }

    fn forget(&mut self, wx: i32, wy: i32) {
        super::with_guest(|g| {
            g.chunks.remove(&(wx, wy));
            if g.asked.remove(&(wx, wy)) {
                g.say(Way::Sure, &ToHost::Left { wx, wy });
            }
        });
    }

    fn wait(&mut self) -> bool {
        std::thread::sleep(Duration::from_millis(3));
        super::with_guest(|g| {
            g.pump();
            !g.over() && g.fed.elapsed() < PATIENCE
        })
        .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_of_the_save_are_written() {
        for good in ["map_sand.bin", "radio/data.txt"] {
            assert!(is_inside(good), "{good}");
        }
        for bad in ["", "../map.bin", "/etc/passwd", "a/../../b", "C:\\x", "a\\..\\b", "c:x"] {
            assert!(!is_inside(bad), "{bad}");
        }
        let name = folder_name("../Mi: mundo.", 7);
        assert_eq!(pz_lua_api::savefile::sanitize_world_name(&name), name);
        assert!(name.starts_with("Mi") && name.ends_with("00000007") && is_inside(&name), "{name}");
    }
}
