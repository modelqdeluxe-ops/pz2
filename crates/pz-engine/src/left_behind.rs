//! The squares of the chunks that the players leave behind.
//!
//! A square and what is on it point at each other: when its chunk leaves the
//! map, once it is saved, somebody has to part them or they stay in the
//! memory for as long as the game is open, and driving for an hour fills it.
//! The original leaves that to Java, which stops everything now and then to
//! look for what nobody can reach. Here each square is ended by itself, some
//! on each frame.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Weak;
use std::time::{Duration, Instant};

use pz_world::square_slot::SquareSlot;
use pz_world::IsoGridSquare;

type Left = Weak<RefCell<IsoGridSquare>>;

/// The squares that are ended together, and at least these on a frame.
const GROUP: usize = 32;

/// How long the frame at hand gives to them, by how many wait: a car leaves
/// some five thousand of them a second.
const fn time_for(waiting: usize) -> Duration {
    Duration::from_micros(match waiting {
        0..=5_000 => 150,
        5_001..=20_000 => 400,
        _ => 1_500,
    })
}

/// One that somebody holds, a script for instance, is asked about again
/// after this many frames, and then after twice as many each time.
const ASK_AGAIN: u64 = 600;
const LONGEST: u64 = ASK_AGAIN << 6;

#[derive(Default)]
struct Behind {
    waiting: VecDeque<SquareSlot>,
    /// By the frame they are asked about again and what they waited for it.
    held: BTreeMap<(u64, u64), Vec<Left>>,
    frame: u64,
}

thread_local! {
    static BEHIND: RefCell<Behind> = RefCell::default();
}

/// Their chunk has left the map and has been saved. Nothing ends here: the
/// world may be in use.
pub(crate) fn add(mut squares: Vec<SquareSlot>) {
    // A chunk may give the same one twice, and each is one more who holds it.
    squares.sort_unstable_by_key(|s| std::rc::Rc::as_ptr(&s.ref_handle()) as usize);
    squares.dedup_by(|a, b| a.ptr_eq(b));
    BEHIND.with_borrow_mut(|b| b.waiting.extend(squares));
}

/// Ends some of them. Called with nothing of the world borrowed.
pub(crate) fn step() {
    let start = Instant::now();
    let time = BEHIND.with_borrow_mut(|b| {
        b.frame += 1;
        time_for(b.waiting.len())
    });
    while one_group() && start.elapsed() < time {}
    ask_again();
    // And the bags and their things that somebody left, wherever it was.
    let (containers, items) = pz_inventory::made::loose();
    if !containers.is_empty() {
        pz_lua_api::component_gc::let_go(&containers);
    }
    if !items.is_empty() {
        pz_lua_api::component_gc::let_go(&items);
    }
}

/// Ends all of them: nobody is playing any more.
pub(crate) fn finish() {
    while one_group() {}
    BEHIND.with_borrow_mut(|b| b.held.clear());
}

/// Ends a group, if there are any. What they own may end here with them, and
/// anything can happen in that, so nothing is borrowed meanwhile.
fn one_group() -> bool {
    let group: Vec<_> = BEHIND.with_borrow_mut(|b| {
        let n = b.waiting.len().min(GROUP);
        b.waiting.drain(..n).collect()
    });
    if group.is_empty() {
        return false;
    }
    let mut carried = Vec::new();
    for square in &group {
        let square = square.ref_handle();
        let corpses = square.try_borrow().map_or_else(|_| Vec::new(), |s| s.static_moving.to_vec());
        carried.extend(corpses.iter().filter_map(pz_lua_api::bind_dead_body::leaves));
    }
    let tangled: Vec<Left> = group.into_iter().filter_map(SquareSlot::let_go).collect();
    look_closer(tangled, ASK_AGAIN);
    carried.retain(|things| things.strong_count() != 0);
    if !carried.is_empty() {
        pz_lua_api::component_gc::let_go(&carried);
    }
    true
}

/// Those that are not alone: their things may hold each other, or somebody
/// may hold them.
fn look_closer(mut squares: Vec<Left>, wait: u64) {
    if squares.is_empty() {
        return;
    }
    pz_lua_api::component_gc::let_go(&squares);
    squares.retain(|s| s.strong_count() != 0);
    if !squares.is_empty() {
        BEHIND.with_borrow_mut(|b| b.held.entry((b.frame + wait, wait)).or_default().append(&mut squares));
    }
}

fn ask_again() {
    let due = BEHIND.with_borrow_mut(|b| {
        let mut first = b.held.first_entry().filter(|first| first.key().0 <= b.frame)?;
        let (wait, all) = (first.key().1, first.get_mut());
        let due = all.split_off(all.len().saturating_sub(GROUP));
        if all.is_empty() {
            first.remove();
        }
        Some((due, wait))
    });
    if let Some((due, wait)) = due {
        look_closer(due, (wait * 2).min(LONGEST));
    }
}

#[cfg(test)]
mod tests;
