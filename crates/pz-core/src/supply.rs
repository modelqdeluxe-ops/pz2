//! What a mod that runs the power stations and the waterworks says of them,
//! over what the sandbox options say: «Exhaustive Power Rework» asks for it
//! when it finds who to ask.
//!
//! The original has none of this. That mod changes the classes of the game
//! with an add-on in Java; here the engine answers it itself.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::Mutex;

/// The mod is there. Without it nothing below is ever asked for.
static IN_USE: AtomicBool = AtomicBool::new(false);
static GRID: AtomicBool = AtomicBool::new(false);
static WATER: AtomicBool = AtomicBool::new(false);
static ROOM_LIGHTING: AtomicBool = AtomicBool::new(false);
/// How much of the light around is left, as the bits of an `f32`.
static AMBIENT: AtomicU32 = AtomicU32::new(0x3f80_0000);
static FUME_FREE: Mutex<Option<HashSet<(i32, i32)>>> = Mutex::new(None);

/// A day that never comes.
pub const NEVER: i32 = 1_000_000;

pub fn set_in_use(on: bool) {
    reset();
    IN_USE.store(on, Relaxed);
}

pub fn in_use() -> bool {
    IN_USE.load(Relaxed)
}

pub fn reset() {
    GRID.store(false, Relaxed);
    WATER.store(false, Relaxed);
    ROOM_LIGHTING.store(false, Relaxed);
    AMBIENT.store(1.0f32.to_bits(), Relaxed);
    *FUME_FREE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// The power stations work, whatever day it is.
pub fn set_grid(on: bool) {
    GRID.store(on, Relaxed);
}

pub fn grid() -> bool {
    GRID.load(Relaxed)
}

/// The waterworks work, whatever day it is.
pub fn set_water(on: bool) {
    WATER.store(on, Relaxed);
}

pub fn water() -> bool {
    WATER.load(Relaxed)
}

/// Each room is lit by whether its own square has power.
pub fn set_room_lighting(on: bool) {
    ROOM_LIGHTING.store(on, Relaxed);
}

pub fn room_lighting() -> bool {
    ROOM_LIGHTING.load(Relaxed)
}

pub fn set_ambient_scale(scale: f32) {
    AMBIENT.store(scale.to_bits(), Relaxed);
}

/// What is left of `ambient`: it never gives more light than there is.
pub fn dimmed(ambient: f32) -> f32 {
    let scale = f32::from_bits(AMBIENT.load(Relaxed));
    if scale < 1.0 { ambient * scale } else { ambient }
}

/// No generator fills the building whose corner is `(x, y)` with fumes.
pub fn set_fume_free(x: i32, y: i32, on: bool) {
    let mut all = FUME_FREE.lock().unwrap_or_else(|e| e.into_inner());
    let all = all.get_or_insert_with(HashSet::new);
    if on {
        all.insert((x, y));
    } else {
        all.remove(&(x, y));
    }
}

pub fn is_fume_free(x: i32, y: i32) -> bool {
    in_use() && FUME_FREE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|a| a.contains(&(x, y)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_changes_until_asked() {
        set_in_use(true);
        assert!(!grid() && !water() && !room_lighting() && !is_fume_free(3, 4));
        assert_eq!(dimmed(0.8), 0.8);
        set_ambient_scale(1.5);
        assert_eq!(dimmed(0.8), 0.8);
        set_ambient_scale(0.5);
        assert_eq!(dimmed(0.8), 0.4);
        set_fume_free(3, 4, true);
        assert!(is_fume_free(3, 4) && !is_fume_free(4, 3));
        set_grid(true);
        set_in_use(false);
        assert!(!grid() && !is_fume_free(3, 4));
        assert_eq!(dimmed(0.8), 0.8);
    }
}
