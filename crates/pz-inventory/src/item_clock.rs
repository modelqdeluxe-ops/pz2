//! What an item's own `update()` remembers from one turn to the next. The
//! original keeps these as fields of each class and saves none of them.

#[derive(Clone, Copy, Debug)]
pub struct ItemClock {
    /// `Food.temperatureTimeAccum`: how long since its heat was looked at.
    pub since: f32,
    /// How long until the next look: the first one comes sooner, and not at
    /// the same moment for everything that is loaded together.
    pub wait: f32,
    /// `ticks` of `useWhileUnequipped`.
    pub ticks: f32,
    /// `lastUpdateMinutes`: the ten minutes it last spent a use in (-1).
    pub last_use: i32,
    /// `lastEggTimeCheck`: the hour (-1).
    pub egg_hour: i32,
    /// `towelWetnessAccumulator`.
    pub wetness: f32,
}

impl Default for ItemClock {
    fn default() -> Self {
        Self { since: 0.0, wait: 0.0, ticks: 0.0, last_use: -1, egg_hour: -1, wetness: 0.0 }
    }
}

/// Two items that are the same in everything else are the same item: none
/// of this is saved.
impl PartialEq for ItemClock {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}
