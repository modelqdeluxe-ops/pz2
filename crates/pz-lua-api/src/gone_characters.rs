//! The animals and the players of elsewhere that have left the world. Their
//! Lua objects and what they carry hold them, so they are let go here, when
//! no script has them. An animal that is carried, or in a trailer, keeps
//! being itself. (Zombies: `zombies_at_hand`.)

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use crate::bind_character_sim::{let_go, LuaGameCharacter, LuaGameCharacterRef};

/// Frames until one that a script has is asked about again, and then twice
/// as many each time.
const ASK_AGAIN: u64 = 600;
const LONGEST: u64 = ASK_AGAIN << 6;
/// How many are looked at on a frame.
const AT_ONCE: usize = 8;

type Left = Weak<RefCell<LuaGameCharacter>>;

#[derive(Default)]
struct Gone {
    /// By the frame they are asked about and what they waited for it.
    left: BTreeMap<(u64, u64), Vec<Left>>,
    frame: u64,
}

thread_local! {
    static GONE: RefCell<Gone> = RefCell::default();
}

pub(crate) fn add(chr: &LuaGameCharacterRef) {
    // Not on this frame: whoever takes it out still has things to do to it.
    GONE.with_borrow_mut(|g| {
        let at = g.frame + 2;
        g.left.entry((at, ASK_AGAIN / 2)).or_default().push(Rc::downgrade(chr));
    });
}

/// Lets some of them go. Called with nothing of the world borrowed.
pub fn step() {
    let (due, wait) = {
        let taken = GONE.with_borrow_mut(|g| {
            g.frame += 1;
            let mut first = g.left.first_entry().filter(|first| first.key().0 <= g.frame)?;
            let (wait, all) = (first.key().1, first.get_mut());
            let due = all.split_off(all.len().saturating_sub(AT_ONCE));
            if all.is_empty() {
                first.remove();
            }
            Some((due, wait))
        });
        let Some(taken) = taken else { return };
        taken
    };
    let animals = crate::live_animals::current();
    let wait = (wait * 2).min(LONGEST);
    for left in due {
        let Some(chr) = left.upgrade() else { continue };
        // It has come back: it will be told again when it leaves.
        if animals.as_ref().is_some_and(|a| a.has(&chr)) || crate::bind_players::everyone().any(|p| Rc::ptr_eq(&p, &chr)) {
            continue;
        }
        if !let_go(&chr) {
            GONE.with_borrow_mut(|g| g.left.entry((g.frame + wait, wait)).or_default().push(left));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bind_character_sim::character_value;
    use crate::bind_players::set_other;

    fn somebody() -> (LuaGameCharacterRef, Left) {
        let sm = crate::bind_registry::shared_script_manager();
        let chr = Rc::new(RefCell::new(LuaGameCharacter::new(&sm, pz_characters::character::CharacterKind::Player)));
        let left = Rc::downgrade(&chr);
        (chr, left)
    }

    /// What a frame lets go when it ends.
    fn frames(n: u64) {
        for _ in 0..n {
            pz_inventory::component_host::drain_retired_components();
            step();
        }
    }

    #[test]
    fn who_leaves_goes_with_their_objects() {
        let (chr, left) = somebody();
        drop(character_value(&chr));
        set_other(5, Some(chr.clone()));
        drop(chr);
        // Told again, as they are when they change: they are still here.
        set_other(5, left.upgrade());
        frames(5);
        assert!(left.strong_count() != 0);
        set_other(5, None);
        assert!(left.strong_count() != 0, "their objects hold them");
        frames(5);
        assert_eq!(left.strong_count(), 0);
    }

    #[test]
    fn one_that_a_script_has_stays_who_they_are() {
        let (chr, left) = somebody();
        let value = character_value(&chr);
        set_other(6, Some(chr));
        set_other(6, None);
        frames(5);
        let chr = left.upgrade().unwrap();
        assert!(character_value(&chr).raw_equals(&value));
        let inventory = chr.borrow().items.inventory.clone();
        assert!(crate::bind_item_container::parent_of(&inventory.borrow()).raw_equals(&value));
        drop((chr, value));
        frames(ASK_AGAIN + 5);
        assert_eq!(left.strong_count(), 0);
    }
}
