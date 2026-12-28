//! What the edge of a blade does to its blows. The edge is an attribute of
//! the item, which only the running game's registries can name: whoever has
//! them says how to read it.

use crate::InventoryItem;
use std::cell::Cell;

/// `getSharpness()` and `getSharpnessMultiplier()` of an item that has an
/// edge.
pub type Edge = (f32, f32);

thread_local! {
    static READ: Cell<Option<fn(&InventoryItem) -> Option<Edge>>> = const { Cell::new(None) };
}

pub fn install_edge_reader(read: fn(&InventoryItem) -> Option<Edge>) {
    READ.set(Some(read));
}

impl InventoryItem {
    /// `getSharpness()`, or none for what has no edge.
    pub fn edge(&self) -> Option<Edge> {
        READ.get().and_then(|read| read(self))
    }

    /// `getSharpnessMultiplier()`: 1 without an edge, a half when blunt.
    pub fn edge_multiplier(&self) -> f32 {
        self.edge().map_or(1.0, |(_, m)| m)
    }
}
