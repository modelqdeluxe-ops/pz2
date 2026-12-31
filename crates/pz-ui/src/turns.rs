//! Whose turn it is. The original draws every window of the interface on the
//! same frame, `uiRenderFPS` times a second, and updates them all together
//! ten times a second. With many mods that one frame carries what the rest
//! do not, and it shows as a jerk. Here each root element goes at the same
//! pace, but on its own frame.

use std::any::Any;
use std::rc::Rc;

use pz_render::DrawCmd;

/// Whether it is seen, and its size.
pub(crate) type Shape = (bool, f64, f64);

/// What is left of an element between its turns.
#[derive(Default)]
pub(crate) struct Kept {
    pub draw: Turn,
    pub update: Turn,
    /// What it drew the last time, as it was then; `None`: it has to be
    /// drawn again.
    pub shape: Option<Shape>,
    pub cmds: Vec<DrawCmd>,
    /// What it left in [`Beside`].
    pub beside: Option<Rc<dyn Any>>,
}

/// A list that the elements fill while they are drawn and that is not part
/// of the interface: the areas marked on the floor. It goes with the element
/// that asked for it.
pub trait Beside {
    /// Empties the list.
    fn clear(&self);
    /// Takes out what was added since it was last emptied.
    fn take(&self) -> Option<Rc<dyn Any>>;
    /// Adds what was taken out.
    fn put(&self, taken: &Rc<dyn Any>);
}

/// How the interface is drawn on this frame.
pub struct Pace {
    /// `uiRenderFPS`: how many times a second each element is drawn.
    pub fps: i32,
    /// A change of the window draws everything again.
    pub size: (i32, i32),
    /// A mouse button is down: what is under it follows on every frame.
    pub pressed: bool,
}

/// An element that costs more than this, in ms, and has no mouse over it is
/// drawn [`CALM_FPS`] times a second at most (the original draws them all
/// 20).
pub(crate) const DEAR: f64 = 0.4;
pub(crate) const CALM_FPS: f64 = 30.0;

/// The one under the mouse, or one that moves by itself, goes on every frame
/// if it costs less than this, in ms; if not, this many times a second.
pub(crate) const HANDY: f64 = 0.8;
pub(crate) const HELD_FPS: f64 = 60.0;

/// The state of [`crate::UIManager::render_in_turns`] between frames.
#[derive(Default)]
pub struct Rounds {
    pub(crate) drawing: Turns,
    pub(crate) updating: Turns,
    pub(crate) drawn_at: Option<f64>,
    pub(crate) updated_at: Option<f64>,
    pub(crate) size: (i32, i32),
    /// `OnPreUIDraw` and `OnPostUIDraw`.
    pub(crate) before: Rc<std::cell::RefCell<Kept>>,
    pub(crate) after: Rc<std::cell::RefCell<Kept>>,
}

/// What is known of one element's turns.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Turn {
    /// When it last went, in ms; `None`: never.
    pub at: Option<f64>,
    /// What it takes, in ms (smoothed).
    pub cost: f64,
}

/// An element takes this much of what it cost the last time.
const LATEST: f64 = 0.3;
/// Nobody waits longer than this many times its pace.
const PATIENCE: f64 = 1.5;
/// A turn is due a little before its time: frames do not fall on it.
pub const NEARLY: f64 = 0.9;

impl Turn {
    /// It went at `now` and took `ms`.
    pub fn went(&mut self, now: f64, ms: f64) {
        self.took(ms);
        self.at = Some(now);
    }

    /// Its turn took `ms`.
    pub fn took(&mut self, ms: f64) {
        self.cost = if self.cost == 0.0 { ms } else { self.cost + (ms - self.cost) * LATEST };
    }
}

/// One of those that may go on a frame.
#[derive(Clone, Copy, Debug)]
pub struct Waiting {
    pub turn: Turn,
    /// Milliseconds between its turns.
    pub every: f64,
    /// It cannot wait: it has just opened, or it is being dragged.
    pub now: bool,
}

/// The share of a frame, less what the last ones overspent.
#[derive(Clone, Copy, Debug, Default)]
pub struct Turns {
    owed: f64,
}

impl Turns {
    /// Who goes on the frame at `now`, `frame` ms after the last one: `go`
    /// gets one answer for each of `all`, in their order.
    ///
    /// Each frame has room for its part of what everybody costs, those who
    /// have waited longest first, so one round takes just their pace.
    pub fn share(&mut self, now: f64, frame: f64, all: &[Waiting], go: &mut Vec<bool>) {
        go.clear();
        go.resize(all.len(), false);
        let whole: f64 = all.iter().map(|w| w.turn.cost).sum();
        let room: f64 = all.iter().map(|w| w.turn.cost * (frame / w.every).min(1.0)).sum();
        // What a frame overspends the next ones pay; what it saves is not
        // spent later all at once.
        self.owed = (self.owed - room).clamp(0.0, whole);
        let mut left = if self.owed > 0.0 { 0.0 } else { room };
        // How late each one is, in turns.
        let late = |w: &Waiting| match w.turn.at {
            _ if w.now => f64::INFINITY,
            // The clock was put back.
            Some(at) if at <= now => (now - at) / w.every,
            _ => f64::INFINITY,
        };
        let mut due: Vec<(f64, usize)> = all.iter().map(late).enumerate().map(|(i, l)| (l, i)).filter(|(l, _)| *l >= NEARLY).collect();
        due.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (late, i) in due {
            // One that nobody has measured goes and is measured.
            if late < PATIENCE && left <= 0.0 && all[i].turn.cost > 0.0 {
                break;
            }
            left -= all[i].turn.cost;
            go[i] = true;
        }
        self.owed += (-left).max(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `frames` frames of `frame` ms over elements that cost `costs`:
    /// what each frame cost and how many times each one went.
    fn play(costs: &[f64], every: f64, frame: f64, frames: usize) -> (Vec<f64>, Vec<usize>) {
        let mut turns = Turns::default();
        let mut all: Vec<Turn> = vec![Turn::default(); costs.len()];
        let (mut spent, mut times, mut go) = (Vec::new(), vec![0; costs.len()], Vec::new());
        for n in 0..frames {
            let now = n as f64 * frame;
            let waiting: Vec<Waiting> = all.iter().map(|&turn| Waiting { turn, every, now: false }).collect();
            turns.share(now, frame, &waiting, &mut go);
            let mut ms = 0.0;
            for (i, goes) in go.iter().enumerate() {
                if *goes {
                    all[i].went(now, costs[i]);
                    times[i] += 1;
                    ms += costs[i];
                }
            }
            spent.push(ms);
        }
        (spent, times)
    }

    #[test]
    fn each_goes_at_its_pace_and_no_frame_carries_them_all() {
        // 40 windows of 0.1 ms, 60 times a second, at 240 frames a second.
        let (spent, times) = play(&[0.1; 40], 1000.0 / 60.0, 1000.0 / 240.0, 2400);
        // Ten seconds: 600 turns each.
        assert!(times.iter().all(|t| (560..=640).contains(t)), "{times:?}");
        // The first frame draws everything; from then on a quarter each.
        let worst = spent[20..].iter().cloned().fold(0.0, f64::max);
        assert!(worst < 1.6, "{worst}");
    }

    #[test]
    fn a_dear_one_does_not_drag_the_others_with_it() {
        let mut costs = vec![0.05; 30];
        costs[7] = 2.0;
        let (spent, times) = play(&costs, 1000.0 / 60.0, 1000.0 / 240.0, 2400);
        assert!(times.iter().all(|t| (480..=640).contains(t)), "{times:?}");
        let worst = spent[20..].iter().cloned().fold(0.0, f64::max);
        assert!(worst < 2.6, "{worst}");
    }

    #[test]
    fn at_or_below_their_pace_everybody_goes_on_every_frame() {
        let (_, times) = play(&[0.1, 3.0, 0.4], 1000.0 / 60.0, 1000.0 / 60.0, 100);
        assert_eq!(times, [100, 100, 100]);
        let (_, times) = play(&[0.1, 3.0, 0.4], 1000.0 / 60.0, 40.0, 100);
        assert_eq!(times, [100, 100, 100]);
    }

    #[test]
    fn what_cannot_wait_goes_at_once() {
        let mut turns = Turns::default();
        let mut go = Vec::new();
        let fresh = Waiting { turn: Turn { at: Some(100.0), cost: 1.0 }, every: 16.0, now: false };
        let new = Waiting { turn: Turn::default(), ..fresh };
        let dragged = Waiting { now: true, ..fresh };
        turns.share(104.0, 4.0, &[fresh, new, dragged], &mut go);
        assert_eq!(go, [false, true, true]);
        // A clock that goes back leaves nobody waiting.
        turns.share(50.0, 4.0, &[fresh], &mut go);
        assert_eq!(go, [true]);
    }
}
