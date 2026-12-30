//! Whether the processor keeps up with the frames. What nobody would miss
//! (how often the menus are drawn again, the steps of the zombies out of
//! sight, the farthest of a horde) takes less while it does not.
use std::cell::Cell;
use std::time::Duration;

/// Of the time a frame has, more than this is being late and less than that
/// is having some left. The rest of it is for the graphics card's commands
/// and for the frames that take longer.
const LATE: f32 = 0.8;
const EASY: f32 = 0.55;

#[derive(Clone, Copy, Default)]
struct Effort {
    /// What a frame takes lately, of the time it has.
    taken: f32,
    short: f32,
}

impl Effort {
    fn frame(mut self, taken: f32) -> Self {
        // One long frame says little.
        self.taken += (taken.min(2.0) - self.taken) * 0.05;
        if self.taken > LATE {
            self.short = (self.short + 1.0 / 60.0).min(1.0);
        } else if self.taken < EASY {
            self.short = (self.short - 1.0 / 240.0).max(0.0);
        }
        self
    }
}

thread_local! {
    static NOW: Cell<Effort> = const { Cell::new(Effort { taken: 0.0, short: 0.0 }) };
}

/// A frame of the game took `work` of the `budget` it had.
pub fn frame(work: Duration, budget: Duration) {
    NOW.set(NOW.get().frame(work.as_secs_f32() / budget.as_secs_f32().max(0.001)));
}

/// From 0, frames have time to spare, to 1: for a good while they have not.
pub fn short_of_time() -> f32 {
    NOW.get().short
}

thread_local! {
    /// How long the frames are, in ms (smoothed).
    static FRAME: Cell<f32> = const { Cell::new(1000.0 / 60.0) };
}

/// A frame took `seconds`.
pub fn frame_took(seconds: f32) {
    let ms = (seconds * 1000.0).clamp(1.0, 100.0);
    FRAME.set(FRAME.get() + (ms - FRAME.get()) * 0.05);
}

/// What a frame gives to work that can go on in the next one, out of `most`:
/// that is for 60 pictures a second or fewer. With shorter frames it is
/// less, or it would be most of the frame.
pub fn room(most: Duration) -> Duration {
    most.mul_f32((FRAME.get() * 60.0 / 1000.0).clamp(0.3, 1.0))
}

/// What can be left half done and go on in the next frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Work {
    /// Taking the map to memory and putting it in the world.
    Map,
    Loot,
    Stories,
    /// The clothes and the bodies of new zombies.
    Bodies,
    /// Those who come from the streets that are not on the map.
    Zombies,
    /// What the mods do every minute.
    Mods,
}

/// What all of [`Work`] takes of a frame together. Each would be little by
/// itself; at the gates of a city they all come at once.
const ALL: Duration = Duration::from_micros(5000);
/// Nobody gets less than this part of what it asks for, or it would never
/// end.
const LEAST: f32 = 0.2;

#[derive(Clone, Copy, Default)]
struct Pot {
    left: f32,
    /// Those that had more to do when their time was over, and those that
    /// have had it in this frame.
    unfinished: [bool; 6],
    served: [bool; 6],
}

impl Pot {
    fn fill(&mut self, seconds: f32) {
        self.left = seconds;
        self.served = [false; 6];
    }

    /// The part of who wants `most` seconds: what is left, less the parts of
    /// those who are known to want theirs too.
    fn share(&self, work: Work, most: f32) -> f32 {
        let me = work as usize;
        let others = (0..6).filter(|&i| i != me && self.unfinished[i] && !self.served[i]).count();
        (self.left.max(0.0) / (1 + others) as f32).max(most * LEAST).min(most)
    }

    fn spent(&mut self, work: Work, seconds: f32, unfinished: bool) {
        self.left -= seconds;
        self.unfinished[work as usize] = unfinished;
        self.served[work as usize] = true;
    }
}

thread_local! {
    static POT: Cell<Pot> = const { Cell::new(Pot { left: 0.0, unfinished: [false; 6], served: [false; 6] }) };
}

/// A frame begins. `behind`: rows of the map that should be there already.
pub fn new_frame(behind: f32) {
    let mut pot = POT.get();
    pot.fill(room(ALL).as_secs_f32() * (1.0 + behind).clamp(1.0, 2.0));
    POT.set(pot);
}

/// How long `work` can go on now, of the `most` that it would take in a frame
/// of 60 pictures a second.
pub fn share(work: Work, most: Duration) -> Duration {
    let pot = POT.get();
    Duration::from_secs_f32(pot.share(work, room(most).as_secs_f32()))
}

/// `work` went on for `time`, and whether there is more of it.
pub fn spent(work: Work, time: Duration, unfinished: bool) {
    let mut pot = POT.get();
    pot.spent(work, time.as_secs_f32(), unfinished);
    POT.set(pot);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_frames_have_less_room() {
        let ms = Duration::from_millis(3);
        let at = |fps: f32| {
            (0..400).for_each(|_| frame_took(1.0 / fps));
            (room(ms).as_secs_f32() * 100_000.0).round() as i32
        };
        assert_eq!([at(30.0), at(60.0), at(120.0), at(240.0)], [300, 300, 150, 90]);
    }

    #[test]
    fn what_can_wait_shares_the_same_time() {
        let mut pot = Pot::default();
        let ms = |s: f32| (s * 1e5).round() / 100.0;
        pot.fill(0.005);
        assert_eq!(ms(pot.share(Work::Map, 0.003)), 3.0);
        pot.spent(Work::Map, 0.003, true);
        assert_eq!(ms(pot.share(Work::Loot, 0.004)), 2.0);
        pot.spent(Work::Loot, 0.002, true);
        // Nothing left: a little, so that it goes on.
        assert_eq!(ms(pot.share(Work::Bodies, 0.002)), 0.4);
        pot.spent(Work::Bodies, 0.0004, true);
        // They all want more: each keeps to its part.
        pot.fill(0.005);
        assert_eq!(ms(pot.share(Work::Map, 0.003)), 1.67);
        pot.spent(Work::Map, 0.001, false);
        assert_eq!(ms(pot.share(Work::Loot, 0.004)), 2.0);
        // It took longer than it had: the others pay for it.
        pot.spent(Work::Loot, 0.006, false);
        assert_eq!(ms(pot.share(Work::Bodies, 0.002)), 0.4);
    }

    #[test]
    fn it_gives_way_soon_and_comes_back_slowly() {
        let run = |mut e: Effort, taken: f32, frames: usize| {
            (0..frames).for_each(|_| e = e.frame(taken));
            e
        };
        let calm = run(Effort::default(), 0.4, 600);
        assert_eq!(calm.short, 0.0);
        // A hitch is not being late.
        assert_eq!(run(calm, 9.0, 3).short, 0.0);
        let late = run(calm, 1.3, 120);
        assert_eq!(late.short, 1.0);
        // Neither one nor the other: it stays, or it would come and go.
        assert_eq!(run(late, 0.7, 600).short, 1.0);
        let after = run(late, 0.4, 120).short;
        assert!((0.5..1.0).contains(&after), "{after}");
        assert_eq!(run(late, 0.4, 600).short, 0.0);
    }
}
