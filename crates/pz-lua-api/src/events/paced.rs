//! The functions that mods leave to be called on every frame
//! (`Events.OnTick`, `OnPlayerUpdate`). Their authors try them at 60 pictures
//! a second; at 240 they would cost four times as much and do nothing more.
//! With frames shorter than that each one is called 60 times a second, on
//! frames of its own, and finds the clock (`getMultiplier`, `getTimeDelta`)
//! moved on by all the time since its last call.
//!
//! Those left for every minute of the clock (one goes by every two seconds
//! and a half), every ten or every hour, the game's own and the mods', all
//! came on the same frame: they are called one after the other on the next
//! ones.
//!
//! What has to be done frame by frame is found out by what a function calls:
//! see [`frame_by_frame`].

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use pz_kahlua::vm::LuaClosure;
use pz_kahlua::Thread;
use pz_ui::turns::{Turn, Turns, Waiting, NEARLY};

use super::{call, Event, EventManager};

/// The events that fire on every frame.
const EVENTS: [&str; 2] = ["OnTick", "OnPlayerUpdate"];
/// Those of the clock.
const CLOCK: [&str; 4] = ["EveryOneMinute", "EveryTenMinutes", "EveryHours", "EveryDays"];
/// Milliseconds between two calls.
const EVERY: f64 = 1000.0 / 60.0;

/// One function of one of [`EVENTS`].
pub(super) struct Paced {
    callback: Rc<LuaClosure>,
    turn: Turn,
    /// Of a mod, and nothing it calls has to go frame by frame.
    can_wait: bool,
    /// Whether it is called on this frame, and how many frames' time goes by
    /// for it.
    now: bool,
    time: f64,
    /// How long it has waited, in ms, and the number it is told as the tick.
    waited: f64,
    ticks: f64,
}

thread_local! {
    static CALLED: Cell<bool> = const { Cell::new(false) };
    static SPREAD: Cell<bool> = const { Cell::new(false) };
    static ROUND: Cell<(Turns, f64)> = Cell::new((Turns::default(), 0.0));
}

/// The function that is running has to run on every frame: it asks for a key
/// that has just gone down, moves somebody or marks something until the next
/// frame.
pub fn frame_by_frame() {
    CALLED.set(true);
}

impl Paced {
    pub(super) fn is(&self, callback: &Rc<LuaClosure>) -> bool {
        Rc::ptr_eq(&self.callback, callback)
    }
}

/// Whether the functions of this event are left for the next frames.
pub(super) fn is_spread(name: &str) -> bool {
    SPREAD.get() && CLOCK.contains(&name)
}

/// The next one that was left.
pub(super) fn next_of(event: &Rc<RefCell<Event>>) -> Option<Rc<LuaClosure>> {
    if event.borrow().later.is_empty() {
        return None;
    }
    event.borrow_mut().later.pop_front()
}

/// By its whole path, whichever the system's bars are.
pub(crate) fn is_file_of_a_mod(filename: &str) -> bool {
    filename.contains("/mods/") || filename.contains("\\mods\\")
}

pub(super) fn is_of_a_mod(callback: &LuaClosure) -> bool {
    // `file` is only its name; the whole path is the other.
    callback.prototype.filename.as_deref().is_some_and(is_file_of_a_mod)
}

impl EventManager {
    /// A frame of `ms` begins: who is called on it. With `all` (nobody has
    /// to wait), everybody.
    pub fn new_frame(&self, ms: f64, all: bool) {
        SPREAD.set(!all);
        let (mut round, mut at) = ROUND.get();
        at += ms;
        let mut waiting = Vec::new();
        let events: Vec<_> = EVENTS.iter().filter_map(|name| self.inner.borrow().map.get(*name).cloned()).collect();
        for event in &events {
            let event = &mut *event.borrow_mut();
            // As they are now, with what is known of each.
            let mut known = std::mem::take(&mut event.paced);
            event.paced = event
                .callbacks
                .iter()
                .map(|callback| match known.iter().position(|p| Rc::ptr_eq(&p.callback, callback)) {
                    Some(i) => known.swap_remove(i),
                    None => Paced {
                        callback: callback.clone(),
                        turn: Turn::default(),
                        can_wait: is_of_a_mod(callback),
                        now: true,
                        time: 1.0,
                        waited: 0.0,
                        ticks: 0.0,
                    },
                })
                .collect();
            for p in &mut event.paced {
                p.waited += ms;
                waiting.push(Waiting { turn: p.turn, every: EVERY, now: all || !p.can_wait || ms >= EVERY * NEARLY });
            }
        }
        let mut go = Vec::new();
        // Those that go on every frame do not take from the others' share.
        for w in waiting.iter_mut().filter(|w| w.now) {
            w.turn.cost = 0.0;
        }
        round.share(at, ms, &waiting, &mut go);
        ROUND.set((round, at));
        let mut go = go.into_iter();
        for event in &events {
            for p in &mut event.borrow_mut().paced {
                p.now = go.next().unwrap_or(true);
                if p.now {
                    p.time = if ms > 0.0 { (p.waited / ms).max(1.0) } else { 1.0 };
                    p.waited = 0.0;
                    p.ticks += 1.0;
                    p.turn.at = Some(at);
                }
            }
        }
    }

    /// Those of the clock that were left: one, and more while there is time.
    /// Whether there may be others.
    pub fn call_later(&self, thread: &mut Thread, room: Duration) -> bool {
        let began = Instant::now();
        for name in CLOCK {
            let Some(event) = self.inner.borrow().map.get(name).cloned() else { continue };
            while let Some(callback) = next_of(&event) {
                let start = Instant::now();
                call(thread, &event, &callback, &[]);
                tell_if_slow(start, || format!("{name} de {}", callback.prototype.file.as_deref().unwrap_or("?")));
                if began.elapsed() >= room {
                    return true;
                }
            }
        }
        false
    }
}

/// In the log, what made a frame long by the clock.
pub(crate) fn tell_if_slow(start: Instant, what: impl FnOnce() -> String) {
    let took = start.elapsed();
    if took > Duration::from_millis(8) {
        println!("el reloj: {} {:.0} ms", what(), took.as_secs_f64() * 1000.0);
    }
}

/// How a function is called now.
pub(super) enum Call {
    /// Not on this frame.
    Wait,
    /// As ever.
    Plain,
    /// With this many frames' time gone by, and this for the tick's number.
    Longer { time: f64, tick: f64 },
}

pub(super) fn call_of(paced: &[Paced], callback: &Rc<LuaClosure>) -> Call {
    match paced.iter().find(|p| Rc::ptr_eq(&p.callback, callback)) {
        Some(p) if !p.now => Call::Wait,
        Some(p) if p.can_wait => Call::Longer { time: p.time, tick: p.ticks },
        _ => Call::Plain,
    }
}

/// Runs `call` with the clock `time` frames on; whether it did something that
/// has to be done frame by frame.
pub(super) fn with_time<R>(time: f64, call: impl FnOnce() -> R) -> (R, bool) {
    let clock = crate::bind_climate::shared_game_time();
    let usual = match clock.try_borrow_mut() {
        Ok(mut c) if time > 1.0 => {
            let usual = c.fps_multiplier;
            c.fps_multiplier = usual * time as f32;
            Some(usual)
        }
        _ => None,
    };
    let drawn = || pz_ui::with_ui(|m| m.sprite.cmds.len());
    let before = drawn();
    CALLED.set(false);
    let result = call();
    if let Some(usual) = usual {
        clock.borrow_mut().fps_multiplier = usual;
    }
    (result, CALLED.replace(false) || drawn() != before)
}

/// `callback` took `ms`; with `each_frame` it does not wait any more.
pub(super) fn called(paced: &mut [Paced], callback: &Rc<LuaClosure>, ms: f64, each_frame: bool) {
    if let Some(p) = paced.iter_mut().find(|p| Rc::ptr_eq(&p.callback, callback)) {
        p.turn.took(ms);
        p.can_wait &= !each_frame;
    }
}

/// `Rc`s of the functions, for the collector.
pub(super) fn callbacks(paced: &[Paced]) -> impl Iterator<Item = &Rc<LuaClosure>> {
    paced.iter().map(|p| &p.callback)
}

pub(super) type PacedList = Vec<Paced>;
