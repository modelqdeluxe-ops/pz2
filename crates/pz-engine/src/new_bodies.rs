//! The zombies that have just come into the map get their clothes and their
//! body a few in each frame, those near a player first: a street full of them
//! that comes with the map would stop the game otherwise. The others wait
//! where they are, too far to be seen.
use crate::effort::{share, spent, Work};
use std::time::Duration;

/// How much of a frame goes to that.
const TIME: Duration = Duration::from_millis(2);
/// Those nearer than this, in squares, do not wait.
const NEAR: f32 = 32.0;

#[derive(Default)]
pub(crate) struct NewBodies {
    /// How many lately, and the seconds they took: it depends on the game's
    /// clothes, on the mods' and on the machine.
    lately: (f32, f32),
}

#[cfg(test)]
thread_local! {
    /// Nobody waits: what a test counts cannot depend on how fast this
    /// machine is.
    pub(crate) static AT_ONCE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl NewBodies {
    /// Puts in order those who wait, each with how far it is from a player,
    /// and says how many of the first ones get theirs now.
    pub fn now(&self, waiting: &mut [(f32, usize)]) -> usize {
        #[cfg(test)]
        if AT_ONCE.get() {
            return waiting.len();
        }
        // The more there are, the more time they get.
        let time = TIME.mul_f32((1.0 + waiting.len() as f32 / 40.0).min(3.0));
        self.fit(waiting, share(Work::Bodies, time))
    }

    fn fit(&self, waiting: &mut [(f32, usize)], room: Duration) -> usize {
        waiting.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let near = waiting.partition_point(|w| w.0 < NEAR);
        let each = if self.lately.0 > 0.0 { self.lately.1 / self.lately.0 } else { 0.001 };
        near.max((room.as_secs_f32() / each.max(1e-6)) as usize).max(1).min(waiting.len())
    }

    /// `count` of them took `time`, and whether others still wait.
    pub fn took(&mut self, count: usize, time: Duration, more: bool) {
        spent(Work::Bodies, time, more);
        self.lately.0 += count as f32;
        self.lately.1 += time.as_secs_f32();
        while self.lately.0 > 100.0 {
            self.lately = (self.lately.0 / 2.0, self.lately.1 / 2.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_near_ones_first_and_the_rest_as_time_allows() {
        let ms = Duration::from_millis;
        let mut bodies = NewBodies::default();
        bodies.took(10, ms(10), false);
        let mut far = vec![(90.0, 0), (60.0, 1), (70.0, 2), (80.0, 3)];
        assert_eq!(bodies.fit(&mut far, ms(2)), 2);
        assert_eq!(far.iter().map(|w| w.1).collect::<Vec<_>>(), [1, 2, 3, 0]);
        // At least one, and all of those near.
        assert_eq!(bodies.fit(&mut far, Duration::ZERO), 1);
        let mut near = vec![(90.0, 0), (6.0, 1), (7.0, 2), (8.0, 3)];
        assert_eq!(bodies.fit(&mut near, Duration::ZERO), 3);
        assert_eq!(bodies.fit(&mut [], ms(2)), 0);
        let mut crowd: Vec<_> = (0..500).map(|i| (75.0, i)).collect();
        assert_eq!(bodies.fit(&mut crowd, ms(6)), 6);
    }
}
