//! Whose the world is, when it is played with others: some things are only
//! decided where it lives.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};

pub mod healing;
pub(crate) mod role;

/// Where, and whether it strikes, lights and rumbles
/// (`ThunderStorm.triggerThunderEvent`).
pub type Thunder = (i32, i32, bool, bool, bool);

/// Something that has gone off, or that is to go off where the world lives.
#[derive(Clone, Debug, PartialEq)]
pub struct Blast {
    pub at: (i32, i32, i32),
    /// The type of the bomb.
    pub item: String,
    /// It lies there, and has not just been thrown.
    pub lies: bool,
    /// The place of the player whose it is.
    pub by: Option<u8>,
}

thread_local! {
    static GUEST: Cell<bool> = const { Cell::new(false) };
    static COMPANY: Cell<bool> = const { Cell::new(false) };
    static THUNDERS: RefCell<Vec<Thunder>> = const { RefCell::new(Vec::new()) };
    static BLASTS: RefCell<Vec<Blast>> = const { RefCell::new(Vec::new()) };
}

/// Nobody plays in this computer: the world is here for those who come to it.
static DEDICATED: AtomicBool = AtomicBool::new(false);

/// From here on, and for good, nobody plays in this computer.
pub fn set_dedicated() {
    DEDICATED.store(true, Ordering::Relaxed);
}

pub fn is_dedicated() -> bool {
    DEDICATED.load(Ordering::Relaxed)
}

/// There is somebody else in the world: it does not stop, and time goes by
/// for all of them alike.
pub fn set_company(company: bool) {
    if COMPANY.with(|c| c.replace(company)) != company && company {
        crate::hud::set_game_speed(1);
    }
}

pub fn has_company() -> bool {
    COMPANY.with(Cell::get)
}

/// A thunder of this world, for the others.
pub(crate) fn thunders(thunder: Thunder) {
    if has_company() && !is_guest() {
        THUNDERS.with(|t| t.borrow_mut().push(thunder));
    }
}

pub fn take_thunders() -> Vec<Thunder> {
    THUNDERS.with(|t| std::mem::take(&mut *t.borrow_mut()))
}

pub(crate) fn blasts(blast: Blast) {
    if has_company() || is_guest() {
        BLASTS.with(|b| b.borrow_mut().push(blast));
    }
}

pub fn take_blasts() -> Vec<Blast> {
    BLASTS.with(|b| std::mem::take(&mut *b.borrow_mut()))
}

/// The world is somebody else's, and this is a copy of it.
pub fn set_guest(guest: bool) {
    GUEST.with(|g| g.set(guest));
    pz_world::save::set_is_copy(guest);
}

pub fn is_guest() -> bool {
    GUEST.with(Cell::get)
}

/// The scripts that make fires, crops, barrels and traps go on by
/// themselves; what they do comes with the squares.
const OF_THE_HOST: [&str; 4] = ["SCampfireSystem.lua", "SFarmingSystem.lua", "SRainBarrelSystem.lua", "STrapSystem.lua"];

/// Whether a callback of `file` for `event` is not for this copy.
pub(crate) fn is_for_the_host(event: &str, file: Option<&str>) -> bool {
    event.starts_with("Every") && file.is_some_and(|f| OF_THE_HOST.iter().any(|n| f.ends_with(n)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crops_grow_where_the_world_lives() {
        assert!(is_for_the_host("EveryTenMinutes", Some("SFarmingSystem.lua")));
        assert!(!is_for_the_host("EveryTenMinutes", Some("XpUpdate.lua")));
        assert!(!is_for_the_host("OnTick", Some("STrapSystem.lua")));
        assert!(!is_for_the_host("EveryDays", None));
    }
}
