//! Whose the world is, when it is played with others: some things are only
//! decided where it lives.

use std::cell::{Cell, RefCell};

/// Where, and whether it strikes, lights and rumbles
/// (`ThunderStorm.triggerThunderEvent`).
pub type Thunder = (i32, i32, bool, bool, bool);

thread_local! {
    static GUEST: Cell<bool> = const { Cell::new(false) };
    static COMPANY: Cell<bool> = const { Cell::new(false) };
    static THUNDERS: RefCell<Vec<Thunder>> = const { RefCell::new(Vec::new()) };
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
