//! What happened to people before anybody came to look: a table still laid,
//! somebody who did not get out of the bathroom, a road with cars across it,
//! a camp in the woods. The first time a stretch of map is loaded each
//! building, road and clearing may have its story.

mod buildings;
mod cars;
mod choose;
mod dead;
mod ground;
mod maker;
mod rats;
mod roads;
mod rooms;
mod stage;
pub(crate) use buildings::is_shop;
pub(crate) use maker::register as register_maker;
pub(crate) use stage::{is_for_kids, MANY_ROOMS};
mod stash;
mod tables;
#[cfg(test)]
mod tests;
mod zones;

use std::cell::RefCell;
use std::time::{Duration, Instant};

use pz_kahlua::{LuaResult, Thread};

/// A bit of somebody on its way to the ground.
#[derive(Clone, Copy, Debug)]
pub struct Bit {
    pub at: [f32; 3],
    pub speed: (f32, f32),
    /// Only its blood is seen.
    pub unseen: bool,
}

/// `PZ_HEADLESS_STORY`: the only story there is, everywhere it fits, to look
/// at it.
fn asked() -> Option<&'static str> {
    static ASKED: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    ASKED.get_or_init(|| std::env::var("PZ_HEADLESS_STORY").ok()).as_deref()
}

/// Says which story is told and where, when one has been asked for.
fn note(name: &str, (x, y): (i32, i32)) {
    if asked().is_some() {
        println!("STORY {name} at {x},{y}");
    }
}

thread_local! {
    static BITS: RefCell<Vec<Bit>> = const { RefCell::new(Vec::new()) };
}

fn bit_flies(bit: Bit) {
    BITS.with(|b| b.borrow_mut().push(bit));
}

/// The ones since the last time, for the engine to throw them.
pub fn take_bits() -> Vec<Bit> {
    BITS.with(|b| std::mem::take(&mut *b.borrow_mut()))
}

/// A chunk is on the map with everything it has. `new`: nobody had been
/// there before.
pub(crate) fn chunk_arrives(chunk: (i32, i32), new: bool) {
    choose::chunk_arrives(chunk, new);
    roads::chunk_arrives(chunk, new);
    zones::chunk_arrives(chunk, new);
    stash::look_again();
}

/// An annotated map has been read.
pub(crate) fn map_read() {
    stash::look_again();
}

/// Tells those that wait, one after another, until `time` is over. Whether
/// there may be more.
pub fn tell(t: &mut Thread, time: Option<Duration>) -> bool {
    let until = time.map(|time| Instant::now() + time);
    while stash::next(t) || choose::next(t, until) || roads::next(t) || zones::next(t) {
        if until.is_some_and(|until| Instant::now() >= until) {
            return true;
        }
    }
    false
}

/// Another world.
pub fn reset() {
    choose::reset();
    roads::reset();
    zones::reset();
    stash::look_again();
    take_bits();
}

/// Leaves something new on a piece of furniture: `turned` any way, as if
/// somebody had `used` it, and only if one can be `reached`.
pub(crate) fn on_top_of(
    t: &mut Thread,
    at: stage::At,
    object: &pz_world::IsoObjectRef,
    kind: &str,
    (turned, used, reached): (bool, bool, bool),
) -> LuaResult<Option<pz_inventory::shared::ItemRef>> {
    let mut s = stage::Stage::new(t);
    if reached && !s.reachable(at)? {
        return Ok(None);
    }
    match stage::things(at)?.into_iter().find(|o| std::rc::Rc::ptr_eq(&o.object, object)) {
        Some(thing) => s.rests(kind, &thing, turned, used),
        None => Ok(None),
    }
}

/// The name of a direction by chance.
pub(crate) fn any_direction() -> &'static str {
    const NAMES: [&str; 8] = ["N", "NW", "W", "SW", "S", "SE", "E", "NE"];
    NAMES[stage::any_way() as usize]
}

/// The same hands, for what is not a story.
pub(crate) fn stage_for(t: &mut Thread) -> stage::Stage<'_> {
    stage::Stage::new(t)
}
