//! Playing with others: see `docs/MULTIJUGADOR.md`.
//!
//! One of the players hosts the game and plays in it as always
//! ([`host::Host`]); the others play in a copy of it that follows it
//! ([`guest::Guest`]). For every copy the players that are somewhere else
//! are characters of the world ([`people`]) that their own copies move.

pub mod guest;
pub mod horde;
pub mod host;
pub mod messages;
pub mod people;
pub mod wire;

use std::cell::{Cell, RefCell};
use std::time::Duration;

/// The port of a game when nobody says another: the original's.
pub const PORT: u16 = 16261;
/// Who hosts and three more: the characters the world has room for.
pub const ROOM: usize = 3;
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

thread_local! {
    static PLAN: RefCell<Option<Plan>> = const { RefCell::new(None) };
    static ROLE: RefCell<Option<Role>> = const { RefCell::new(None) };
    /// Of [`ROLE`], which is away while it works.
    static GUEST: Cell<bool> = const { Cell::new(false) };
}

pub fn set_plan(plan: Option<Plan>) {
    PLAN.with(|p| *p.borrow_mut() = plan);
}

pub fn plan() -> Option<Plan> {
    PLAN.with(|p| p.borrow().clone())
}

/// Whether the world is somebody else's.
pub fn is_guest() -> bool {
    GUEST.with(Cell::get)
}

/// Whether there is, or may be, somebody else in the game: it does not stop
/// for anybody.
pub fn is_shared() -> bool {
    ROLE.with(|r| {
        r.try_borrow().is_ok_and(|r| match &*r {
            Some(Role::Host(h)) => h.has_company(),
            Some(Role::Guest(_)) => true,
            None => false,
        })
    })
}

/// Whether this copy hosts and there is somebody else in its world.
pub(crate) fn has_others() -> bool {
    !is_guest() && (0..pz_lua_api::bind_players::MAX_PLAYERS).any(|i| pz_lua_api::bind_players::other(i).is_some())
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
    GUEST.with(|g| g.set(true));
    ROLE.with(|r| *r.borrow_mut() = Some(Role::Guest(guest)));
}

/// It is over: whoever is at the other end is told.
pub fn close() {
    GUEST.with(|g| g.set(false));
    pz_lua_api::bind_zombie::forget_noises();
    horde::deeds();
    let old = ROLE.with(|r| r.borrow_mut().take());
    drop(old);
}

/// The game has begun: it opens to others if it was started for that.
pub(crate) fn game_begins() {
    let Some(Plan::Host { port, password, name }) = plan() else { return };
    if ROLE.with(|r| r.borrow().is_some()) {
        return;
    }
    match host::Host::open(port, &password, name) {
        Ok(h) => {
            println!("Partida abierta a otros en el puerto {}", h.port());
            ROLE.with(|r| *r.borrow_mut() = Some(Role::Host(h)));
        }
        Err(e) => eprintln!("No se pudo abrir la partida a otros en el puerto {port}: {e}"),
    }
}

impl crate::iso_world::IsoWorld {
    /// What has come since the last frame, before the world moves.
    pub(crate) fn net_before(&mut self, lua: &mut pz_lua_api::LuaManager) {
        // The role is out meanwhile: what it asks of the world may ask it.
        let Some(mut role) = ROLE.with(|r| r.try_borrow_mut().ok()?.take()) else { return };
        match &mut role {
            Role::Host(h) => h.hear(self, lua),
            Role::Guest(g) => g.hear(self, lua),
        }
        ROLE.with(|r| *r.borrow_mut() = Some(role));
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
