//! Playing with others: see `docs/MULTIJUGADOR.md`.
//!
//! One of the players hosts the game and plays in it as always
//! ([`host::Host`]); the others play in a copy of it that follows it
//! ([`guest::Guest`]). For every copy the players that are somewhere else
//! are characters of the world ([`people`]) that their own copies move.

pub mod animals;
pub mod cars;
pub mod guest;
pub mod horde;
pub mod host;
pub(crate) mod house;
mod marks;
pub mod lobby;
pub mod messages;
pub mod people;
pub mod sky;
pub mod sounds;
pub mod squares;
pub(crate) mod talk;
pub mod wire;
pub mod wounds;

use std::cell::RefCell;
use std::time::{Duration, Instant};

use pz_lua_api::bind_players;

/// The port of a game when nobody says another: the original's.
pub const PORT: u16 = 16261;
/// Those who may play in a game besides who hosts it.
pub const ROOM: usize = bind_players::SEATS - 1;
/// How often everybody says where they are.
pub(crate) const BEAT: Duration = Duration::from_millis(100);

/// What this copy of the game was started for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    /// To open its games to others.
    Host { port: u16, password: String, name: String },
    /// To join somebody's.
    Join { address: String, password: String, name: String },
}

enum Role {
    Host(host::Host),
    Guest(guest::Guest),
}

impl Role {
    fn has_company(&self) -> bool {
        match self {
            Role::Host(h) => h.has_company(),
            Role::Guest(_) => true,
        }
    }

    /// The name of who plays in this copy.
    fn name(&self) -> &str {
        match self {
            Role::Host(h) => h.name(),
            Role::Guest(g) => g.name(),
        }
    }
}

thread_local! {
    static PLAN: RefCell<Option<Plan>> = const { RefCell::new(None) };
    static ROLE: RefCell<Option<Role>> = const { RefCell::new(None) };
    static GOES_ON_EMPTY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn set_plan(plan: Option<Plan>) {
    PLAN.with(|p| *p.borrow_mut() = plan);
}

pub fn plan() -> Option<Plan> {
    PLAN.with(|p| p.borrow().clone())
}

/// Whether the world is somebody else's.
pub fn is_guest() -> bool {
    // Of `ROLE`, which is away while it works.
    pz_lua_api::shared_world::is_guest()
}

/// Whether there is, or may be, somebody else in the game: it does not stop
/// for anybody.
pub fn is_shared() -> bool {
    ROLE.with(|r| {
        r.try_borrow().is_ok_and(|r| r.as_ref().is_some_and(Role::has_company))
    })
}

/// Whether a world where nobody plays in this computer stops until somebody
/// comes (`ServerOptions.PauseEmpty`).
pub fn waits_for_somebody() -> bool {
    pz_lua_api::shared_world::is_dedicated() && !GOES_ON_EMPTY.with(std::cell::Cell::get) && !is_shared()
}

/// The world goes on, or not, while there is nobody in it.
pub fn set_goes_on_empty(goes_on: bool) {
    GOES_ON_EMPTY.with(|g| g.set(goes_on));
}

/// What went wrong with what somebody else did: it is told and goes on.
pub(super) fn fault<T>(what: &str, done: pz_kahlua::LuaResult<T>) -> Option<T> {
    done.map_err(|e| eprintln!("{what}: {e}")).ok()
}

/// What crosses, told in the log when `PZ_NET_TRACE` asks for it.
pub(super) fn trace(what: impl FnOnce() -> String) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("PZ_NET_TRACE").is_some()) {
        eprintln!("RED {}", what());
    }
}

/// Whether this copy hosts and there is somebody else in its world.
pub(crate) fn has_others() -> bool {
    !is_guest() && (0..pz_lua_api::bind_players::SEATS).any(|i| pz_lua_api::bind_players::other(i).is_some())
}

pub(crate) fn with_guest<R>(f: impl FnOnce(&mut guest::Guest) -> R) -> Option<R> {
    ROLE.with(|r| match r.try_borrow_mut().ok()?.as_mut() {
        Some(Role::Guest(g)) => Some(f(g)),
        _ => None,
    })
}

pub(crate) fn with_host<R>(f: impl FnOnce(&mut host::Host) -> R) -> Option<R> {
    ROLE.with(|r| match r.try_borrow_mut().ok()?.as_mut() {
        Some(Role::Host(h)) => Some(f(h)),
        _ => None,
    })
}

pub fn set_guest(guest: guest::Guest) {
    pz_lua_api::shared_world::set_guest(true);
    ROLE.with(|r| *r.borrow_mut() = Some(Role::Guest(guest)));
}

/// It is over: whoever is at the other end is told.
pub fn close() {
    pz_lua_api::shared_world::set_guest(false);
    pz_lua_api::shared_world::set_company(false);
    pz_lua_api::bind_zombie::forget_noises();
    horde::deeds();
    cars::forget();
    talk::forget();
    pz_lua_api::bind_eat::elsewhere::alone();
    let old = ROLE.with(|r| r.borrow_mut().take());
    drop(old);
}

/// A game is about to open: whoever joined somebody and then opened a game of
/// their own is not a guest any more.
pub(crate) fn opens_a_game(save_dir: &std::path::Path) {
    if with_guest(|g| !g.is_of(save_dir)) == Some(true) {
        println!("Es otra partida: se deja la del otro ordenador");
        close();
    }
}

/// The game has begun: it opens to others if it was started for that.
pub(crate) fn game_begins() {
    let Some(Plan::Host { port, password, name }) = plan() else { return };
    if ROLE.with(|r| r.borrow().is_some()) {
        return;
    }
    let opened = if pz_lua_api::shared_world::is_dedicated() {
        opens_the_port_of_a_server(port, &password)
    } else {
        host::Host::open(port, &password, name, None)
    };
    match opened {
        Ok(h) => {
            println!("Partida abierta a otros en el puerto {}", h.port());
            ROLE.with(|r| *r.borrow_mut() = Some(Role::Host(h)));
        }
        Err(e) => eprintln!("No se pudo abrir la partida a otros en el puerto {port}: {e}"),
    }
}

/// Until now who watches over the server has answered in it: it is asked to
/// leave, which takes it a moment.
fn opens_the_port_of_a_server(port: u16, password: &str) -> std::io::Result<host::Host> {
    crate::served::say("fase", &["puerto"]);
    let start = Instant::now();
    loop {
        match host::Host::open(port, password, String::new(), crate::served::house()) {
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && start.elapsed() < Duration::from_secs(10) => {
                std::thread::sleep(Duration::from_millis(50));
            }
            done => return done,
        }
    }
}

impl crate::iso_world::IsoWorld {
    /// What has come since the last frame, before the world moves.
    pub(crate) fn net_before(&mut self, lua: &mut pz_lua_api::LuaManager) {
        // The role is out meanwhile: what it asks of the world may ask it.
        let Some(mut role) = ROLE.with(|r| r.try_borrow_mut().ok()?.take()) else { return };
        match &mut role {
            Role::Host(h) => h.hear(self, lua),
            Role::Guest(g) => {
                g.hear(self, lua);
                if let Some(why) = g.ended() {
                    lobby::tells_it_is_over(lua, &why);
                }
            }
        }
        if role.has_company() {
            talk::turn(lua, role.name());
        }
        cars::share_out();
        ROLE.with(|r| *r.borrow_mut() = Some(role));
        pz_lua_api::shared_world::set_company(is_shared());
        crate::guard::times::of("guardar", || self.saves_on(lua));
    }

    /// What the others have to know, once the world has moved.
    pub(crate) fn net_after(&mut self) {
        let Some(mut role) = ROLE.with(|r| r.try_borrow_mut().ok()?.take()) else { return };
        match &mut role {
            Role::Host(h) => h.tell(self),
            Role::Guest(g) => g.tell(self),
        }
        ROLE.with(|r| *r.borrow_mut() = Some(role));
    }
}
