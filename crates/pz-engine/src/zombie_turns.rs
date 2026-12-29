//! `MovingObjectUpdateScheduler`: a zombie nobody can see, or a distant one,
//! does not update every frame; when its turn comes it advances all the time
//! it waited (`GameTime.PerObjectMultiplier`). The game's option "tiered
//! zombie updates" turns it off.
//!
//! The game counts frames (every 2, 4, 8 or 16); here each zombie waits a
//! time, so the steps are equally short at 60 and at 240 FPS and the horde
//! costs the same.
//!
//! A horde of thousands does not fit in a frame even so. The world gives
//! the zombies a time ([`HordeTime`]) and, when they need more, they wait
//! longer: first the ones out of sight, the most those that only stand
//! there, then the ones around that the player has behind, and if that is not enough the ones in sight. The ones at
//! arm's length never do.
//!
//! Nor does a horde fit in every card. The game draws the 510 zombies that
//! matter most (`IsoWorld.sceneCullZombies`). Here all of them are drawn
//! while the computer keeps the pace; when it does not, the farthest are left
//! out, down to those 510 ([`Reach`]).

use std::time::Duration;

use pz_characters::character::SimContext;
use pz_characters::character::zombie::ZombieTurn;
use pz_lua_api::bind_character_sim::LuaGameCharacter;

use crate::eyes::{self, Eyes};
use crate::iso_world::IsoWorld;
use crate::sim::FrameSim;

/// Within this distance of a player a zombie updates every frame, unless
/// the horde does not fit in its time.
const CLOSE: f32 = 12.0;
/// Within this one it does whatever happens.
const TOUCHING: f32 = 6.0;
/// A zombie a player can see updates every frame up to here. Beyond it, a
/// step of [`SEEN_FAR`] is about a pixel on the screen.
const SEEN: f32 = 30.0;

/// Seconds between the turns of a distant zombie on a visible square, and
/// of an unseen one by distance.
const SEEN_FAR: f32 = 1.0 / 30.0;
const UNSEEN: [(f32, f32); 3] = [(30.0, 1.0 / 30.0), (60.0, 1.0 / 15.0), (f32::INFINITY, 1.0 / 8.0)];

/// How often the zombies of a kind update.
struct Pace {
    /// Seconds between turns; 0 is every frame.
    wait: f32,
    /// The most they are made to wait when the horde does not fit in its
    /// time: seconds or frames, whichever is longer. On a slow computer the
    /// seconds alone would be every frame, which makes it slower.
    longest: (f32, f32),
    /// They wait longer only once those of the groups before already wait
    /// their longest: [`UNSHOWN`], [`BEHIND`] and [`IN_SIGHT`].
    group: usize,
}

const UNSHOWN: usize = 0;
const BEHIND: usize = 1;
const IN_SIGHT: usize = 2;
const GROUPS: usize = 3;

const fn pace(wait: f32, longest: (f32, f32), group: usize) -> Pace {
    Pace { wait, longest, group }
}

/// The kinds, by [`kind`].
const PACES: [Pace; 14] = [
    pace(0.0, (0.0, 0.0), IN_SIGHT),
    // In sight, or close.
    pace(0.0, (1.0 / 20.0, 3.0), IN_SIGHT),
    pace(SEEN_FAR, (1.0 / 12.0, 4.0), IN_SIGHT),
    // Around the player, where they are not looking.
    pace(0.0, (1.0 / 12.0, 4.0), BEHIND),
    pace(SEEN_FAR, (1.0 / 10.0, 5.0), BEHIND),
    // Out of sight, on their way somewhere, by distance. A step has to be
    // short of a square: the game takes none longer.
    pace(UNSEEN[0].1, (0.4, 8.0), UNSHOWN),
    pace(UNSEEN[1].1, (0.8, 14.0), UNSHOWN),
    pace(UNSEEN[2].1, (1.0, 20.0), UNSHOWN),
    // The same, running.
    pace(UNSEEN[0].1, (1.0 / 10.0, 4.0), UNSHOWN),
    pace(UNSEEN[1].1, (1.0 / 8.0, 6.0), UNSHOWN),
    pace(UNSEEN[2].1, (1.0 / 8.0, 8.0), UNSHOWN),
    // Out of sight and standing still, after nobody.
    pace(UNSEEN[0].1, (2.0 / 3.0, 12.0), UNSHOWN),
    pace(UNSEEN[1].1, (1.5, 24.0), UNSHOWN),
    pace(UNSEEN[2].1, (2.0, 32.0), UNSHOWN),
];
const ALWAYS: usize = 0;
/// From this one on they stand there.
const RESTING: usize = 11;
/// One that rests goes through a whole turn at least one time in this many.
/// The others it only thinks: see and hear, and whether to move.
const WHOLE: u8 = 4;

/// Those that walk out of sight.
const WALKING: std::ops::Range<usize> = 5..8;
/// The first of those out of sight.
const HIDDEN: usize = 5;
/// How long one of them walks on without going through its animation, near
/// (its steps are heard) and far.
const STRIDES: [f32; 2] = [0.9, 1.8];

/// Farther than this from what a screen shows, in squares, nobody sees it
/// wherever it is: the screen does not move that much in a frame.
const OUT_OF_SCREEN: f32 = 6.0;

/// Which of [`PACES`] is a zombie's, at `distance` of the closest player.
/// `shown` is [`UNSHOWN`] if it is on no screen, and otherwise whether the
/// player sees it.
fn kind(distance: f32, touching: f32, shown: usize, runs: bool, still: bool) -> usize {
    if distance < touching {
        ALWAYS
    } else if distance < CLOSE || shown == IN_SIGHT && distance < SEEN {
        1
    } else if shown == IN_SIGHT {
        2
    } else if shown == BEHIND {
        3 + usize::from(distance >= SEEN)
    } else {
        let far = UNSEEN.iter().position(|(d, _)| distance < *d).unwrap_or(UNSEEN.len() - 1);
        far + if still {
            RESTING
        } else if runs {
            WALKING.end
        } else {
            HIDDEN
        }
    }
}

/// How many times longer one notch makes a wait.
const NOTCH: f32 = 1.25;
/// Enough for every wait to reach its longest.
const NOTCHES: u8 = 24;

/// Seconds between the turns of a [`PACES`] kind in frames of `step`
/// seconds, made longer by `notch`.
fn wait(kind: usize, step: f32, notch: u8) -> f32 {
    let p = &PACES[kind];
    if kind == ALWAYS || notch == 0 {
        return p.wait;
    }
    let wait = p.wait.max(step);
    let longest = p.longest.0.max(p.longest.1 * step).max(wait);
    (wait * NOTCH.powi(i32::from(notch))).min(longest)
}

/// How much longer than usual the zombies wait, by group, in notches.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Stretch([u8; GROUPS]);

impl Stretch {
    fn of(self, kind: usize) -> u8 {
        self.0[PACES[kind].group]
    }

    /// The least that leaves `counts` zombies of each kind in `most` turns a
    /// frame, or the longest waits there are.
    fn to_fit(counts: &[u32; PACES.len()], step: f32, most: f32) -> Stretch {
        let turns = |s: Stretch| -> f32 {
            counts
                .iter()
                .enumerate()
                .map(|(k, n)| {
                    let wait = wait(k, step, s.of(k));
                    // As [`advance`] does.
                    *n as f32 * if wait <= step * 1.5 { 1.0 } else { step / wait }
                })
                .sum()
        };
        let mut s = Stretch::default();
        for group in 0..GROUPS {
            for notch in 0..=NOTCHES {
                s.0[group] = notch;
                if turns(s) <= most {
                    return s;
                }
            }
        }
        s
    }

    /// Longer at once, shorter a notch at a time and only when there is room
    /// to spare: shortening every wait brings many turns to the same frame.
    fn towards(self, to: Stretch) -> Stretch {
        let one = |from: u8, to: u8| {
            if to >= from {
                to
            } else if from - to > 1 || to == 0 {
                from - 1
            } else {
                from
            }
        };
        Stretch(std::array::from_fn(|g| one(self.0[g], to.0[g])))
    }
}

/// The part of a frame the zombies get, and what a turn has been costing.
#[derive(Debug)]
pub struct HordeTime {
    /// Milliseconds a frame; `None` is all they ask for.
    pub allowed: Option<f32>,
    /// What a turn costs lately, in milliseconds.
    turn: f32,
    /// This frame's: what the turns have taken and how many there are.
    spent: f32,
    turns: u32,
    stretch: Stretch,
    /// What each zombie was told this frame, in list order, and where in
    /// memory it is.
    told: Vec<Told>,
    places: Vec<usize>,
    /// That was in this frame.
    fresh: bool,
    /// Those that update this frame and how many frames each advances: at
    /// first all whose turn it is, then the ones that did more than think.
    pub(crate) turns_now: Vec<(i32, f32)>,
    /// How many of each kind.
    counts: [u32; PACES.len()],
    reach: Reach,
}

/// One of the horde, when the turns were given out.
#[derive(Clone, Copy, Debug)]
struct Told {
    id: i32,
    share: f32,
    kind: u8,
    /// Near enough to a player to see it touch others.
    near: bool,
    /// A player sees or could see where it is, or it is next to one.
    seen: bool,
    /// If it is on a screen, how far for [`Reach`]; if not, infinity.
    far: f32,
    /// A player begins to see it.
    appearing: bool,
    /// Where it was then.
    x: f32,
    y: f32,
    z: f32,
}

/// A quarter of a frame at 60 a second.
const ALLOWED: f32 = 4.0;
/// However dear they are, this many turns a frame.
const AT_LEAST: f32 = 60.0;

/// The zombies the game draws at most (`sceneCullZombies`), and where to
/// begin leaving some out.
const FEWEST: f32 = 510.0;
const MANY: f32 = 2000.0;
/// One the player has behind counts as if it were this much farther.
const BEHIND_BY: f32 = 8.0;
/// Over how many squares they fade away.
const FADE: f32 = 2.0;

/// How far the zombies on the screen are drawn, in squares.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Reach(f32);

impl Reach {
    const ALL: Reach = Reach(f32::INFINITY);

    /// How many of them, `short` of time or not ([`crate::effort`]).
    fn most(short: f32) -> usize {
        if short <= 0.0 { usize::MAX } else { (FEWEST + (MANY - FEWEST) * (1.0 - short)) as usize }
    }

    /// Of one at `distance`, how much is drawn.
    fn drawn(self, distance: f32) -> f32 {
        ((self.0 - distance) / FADE).clamp(0.0, 1.0)
    }

    /// A little closer to where only `most` of those at `distances` are
    /// drawn: the edge moves, nobody disappears at once.
    fn towards(self, distances: &mut [f32], most: usize) -> Reach {
        let farthest = distances.iter().copied().fold(0.0, f32::max) + FADE;
        let to = if distances.len() <= most {
            f32::INFINITY
        } else {
            distances.select_nth_unstable_by(most, f32::total_cmp).1.max(TOUCHING + FADE)
        };
        if to < self.0 {
            Reach((self.0.min(farthest) - 0.5).max(to))
        } else if self.0 > farthest {
            Reach::ALL
        } else {
            Reach((self.0 + 0.1).min(to))
        }
    }
}

impl Default for HordeTime {
    fn default() -> Self {
        HordeTime { allowed: None, turn: 0.01, spent: 0.0, turns: 0, stretch: Stretch::default(), told: Vec::new(), places: Vec::new(), fresh: false, turns_now: Vec::new(), counts: [0; PACES.len()], reach: Reach::ALL }
    }
}

impl HordeTime {
    /// What a game gives them. `PZ_HORDE_MS` says another, to measure; 0 is
    /// all they ask for.
    pub fn of_a_game() -> Self {
        let asked = std::env::var("PZ_HORDE_MS").ok().and_then(|v| v.parse::<f32>().ok());
        let allowed = Some(asked.unwrap_or(ALLOWED)).filter(|ms| *ms > 0.0);
        HordeTime { allowed, ..Default::default() }
    }

    /// Part of this frame's turns took `time`.
    pub(crate) fn took(&mut self, time: Duration) {
        self.spent += time.as_secs_f32() * 1000.0;
    }

    /// The last frame is over: what its turns cost.
    fn learn(&mut self) {
        if self.turns > 0 {
            // One slow frame (the computer busy with something else) says
            // little.
            let now = (self.spent / self.turns as f32).min(self.turn * 3.0);
            self.turn = (self.turn + (now - self.turn) * 0.1).max(0.0001);
        }
        (self.spent, self.turns) = (0.0, 0);
    }

    /// Whether `zombies` are the ones that were told, one by one: reading
    /// anything of all of them costs a visit to the memory of each.
    fn told_to(&self, zombies: &[Box<LuaGameCharacter>]) -> bool {
        self.places.len() == zombies.len() && self.places.iter().zip(zombies).all(|(p, z)| *p == place(z))
    }

    /// The zombies that update this frame, in list order, and how many
    /// frames each one advances.
    pub(crate) fn turns_of(&self, zombies: &[Box<LuaGameCharacter>]) -> Vec<(i32, f32)> {
        if self.told_to(zombies) {
            return self.turns_now.clone();
        }
        let mut turns = Vec::new();
        // SAFETY: plain values of each are read.
        unsafe { pz_jobs::gather(zombies, LuaGameCharacter::TURN, &mut turns, |_, z: *const LuaGameCharacter| ((*z).id, (*z).turn.share)) };
        turns.retain(|t| t.1 > 0.0);
        turns
    }

    /// Where in the list those that can be in a picture are, and some more,
    /// if it is known: once in each frame.
    pub(crate) fn may_show(&mut self, zombies: &[Box<LuaGameCharacter>], picture: &pz_iso_render::models::Frustum, reach: f32) -> Option<Vec<u32>> {
        // None goes farther in a frame.
        const FARTHER: f32 = 4.0;
        if !std::mem::take(&mut self.fresh) || !self.told_to(zombies) {
            return None;
        }
        let near = |t: &&Told| picture.sees(t.x, t.y, t.z, reach + FARTHER);
        let shown = self.told.iter().enumerate().filter(|(_, t)| near(t));
        Some(shown.map(|(i, _)| i as u32).collect())
    }

    /// The id of each.
    pub(crate) fn ids_of(&self, zombies: &[Box<LuaGameCharacter>]) -> Vec<i32> {
        if self.told_to(zombies) {
            return self.told.iter().map(|t| t.id).collect();
        }
        let mut ids = Vec::new();
        // SAFETY: a plain value of each is read.
        unsafe { pz_jobs::gather(zombies, LuaGameCharacter::TURN, &mut ids, |_, z: *const LuaGameCharacter| (*z).id) };
        ids
    }

    /// Where in the list those that may touch somebody are: near a player
    /// ([`NEAR`]), and one of the two moves. `others` are where the players
    /// are about to be. Of a horde most stand there, far from all that.
    pub(crate) fn may_touch(&self, zombies: &[Box<LuaGameCharacter>], others: impl Iterator<Item = (f32, f32)>) -> Vec<u32> {
        if !self.told_to(zombies) {
            return (0..zombies.len() as u32).collect();
        }
        // The squares around the ones that move, and the same ones a
        // [`WIDE`] farther each time: some more, never one less.
        const WIDE: i32 = 128;
        let mut around = vec![0u128; WIDE as usize];
        let row = |y: i32| (y & (WIDE - 1)) as usize;
        let mut mark = |x: f32, y: f32| {
            let (x, y) = (x.floor() as i32, y.floor() as i32);
            let three = (-1..=1).fold(0, |m, dx| m | 1u128 << ((x + dx) & (WIDE - 1)));
            for dy in -1..=1 {
                around[row(y + dy)] |= three;
            }
        };
        let near = || self.told.iter().enumerate().filter(|(_, t)| t.near);
        for (i, _) in near().filter(|(_, t)| t.share > 0.0) {
            let z = &zombies[i];
            if z.turn.share > 0.0 {
                mark(z.vars.next_x, z.vars.next_y);
            }
        }
        others.for_each(|(x, y)| mark(x, y));
        // One that moves is in the squares around itself.
        let touched = |x: f32, y: f32| around[row(y.floor() as i32)] >> (x.floor() as i32 & (WIDE - 1)) & 1 != 0;
        near().filter(|(_, t)| t.share > 0.0 || touched(t.x, t.y)).map(|(i, _)| i as u32).collect()
    }

    /// The turns that fit in a frame.
    fn room(&self) -> Option<f32> {
        let less = 1.0 - 0.5 * crate::effort::short_of_time();
        self.allowed.map(|ms| (ms * less / self.turn).max(AT_LEAST))
    }
}

/// Farther than this from every player, each way, nobody can tell whether
/// two zombies are in the same place.
pub(crate) const NEAR: f32 = 32.0;

fn place(z: &LuaGameCharacter) -> usize {
    std::ptr::from_ref(z) as usize
}

/// Advances the wait of a zombie by a frame of `step` seconds.
fn advance(turn: &mut ZombieTurn, id: i32, step: f32, wait: f32) {
    turn.owed += step;
    // A frame as long as the wait (a slow computer, fast forward) leaves
    // nothing to share out.
    if wait <= step * 1.5 {
        turn.left = 0.0;
    } else {
        // The first wait depends on the zombie: a horde that goes out of
        // sight at once does not take its turns in the same frame.
        let first = wait * (id as f32 * 0.618_034).rem_euclid(1.0) + step * 0.5;
        // When the waits get shorter the ones with more left start again
        // like that too, or they would all come out together from then on.
        turn.left = if turn.left <= 0.0 || turn.left > wait + step { first } else { turn.left.min(wait) } - step;
    }
    // The nearest frame to the moment, not the first one after it.
    if turn.left <= step * 0.5 {
        turn.share = if step > 0.0 { turn.owed / step } else { 1.0 };
        turn.owed = 0.0;
        turn.left = if wait > 0.0 { (turn.left + wait).max(f32::EPSILON) } else { 0.0 };
    } else {
        turn.share = 0.0;
    }
}

/// Whether that is all of the turn of `z`, which has updated: nothing else
/// would change. It has no part in the rest of the frame then.
pub(crate) fn only_thought(z: &mut LuaGameCharacter) -> bool {
    let rests = z.turn.resting && z.turn.thought + 1 < WHOLE && z.stays_as_it_is();
    if rests {
        z.turn.thought += 1;
        z.turn.share = 0.0;
    } else {
        z.turn.thought = 0;
    }
    rests
}

impl IsoWorld {
    /// `MovingObjectUpdateScheduler.startFrame`: who updates this frame, and
    /// how much time.
    pub(crate) fn share_out_turns(&mut self, sim: &FrameSim) {
        let tiered = pz_lua_api::bind_core::shared_core().borrow().moving_object_update_scheduler_enabled;
        // Someone driving meets them sooner.
        let players: Vec<(i32, f32, f32, f32)> = crate::world_update::local_players()
            .into_iter()
            .enumerate()
            .filter_map(|(n, p)| {
                p.map(|p| {
                    let p = p.borrow();
                    let touching = if p.path.vehicle.is_some() { CLOSE } else { TOUCHING };
                    (n as i32, p.vars.x, p.vars.y, touching)
                })
            })
            .collect();
        let touching = players.iter().map(|p| p.3).fold(TOUCHING, f32::max);
        // Those who play elsewhere: what is around them moves as if they
        // were here, and shows there.
        let others: Vec<(f32, f32)> = (0..pz_lua_api::bind_players::MAX_PLAYERS)
            .filter_map(pz_lua_api::bind_players::other)
            .map(|p| { let p = p.borrow(); (p.vars.x, p.vars.y) })
            .collect();
        const SHOWN_THERE: f32 = 40.0;
        let step = sim.time_delta();
        self.horde.learn();
        // Where a lighting frame has not been decoded yet, and in the tests,
        // the squares are asked for one by one: only here, by this thread.
        let sights: Option<Vec<_>> = players.iter().map(|p| pz_lua_api::bind_world::square_queries::sight(p.0)).collect();
        let sights: Option<Vec<&pz_world::sight::Sight>> = sights.as_ref().map(|s| s.iter().map(|s| &**s).collect());
        let eyes = Eyes::of_the_players(sim.multiplier);
        // Those the player has behind are on the screen too.
        let full = pz_world_render::lighting::full_view();
        if sights.is_none() {
            for z in self.zombies.iter_mut() {
                let at = (z.vars.x.floor() as i32, z.vars.y.floor() as i32, z.vars.z.floor() as i32);
                let sees = |i: usize| {
                    let vis = pz_lua_api::bind_world::square_queries::square_vis(eyes[i].player as i32, at.0, at.1, at.2);
                    (vis & 2 != 0, vis & 4 != 0)
                };
                // SAFETY: nobody else has it.
                unsafe { eyes::look(&mut **z, &eyes, full, sees) };
            }
        }
        // How long each waits depends on how many of each kind there are:
        // those of the last frame, so that once through the horde is enough.
        // Stopped, nobody takes more than an instant.
        let stretch = match self.horde.room() {
            Some(most) if step > 0.0 => self.horde.stretch.towards(Stretch::to_fit(&self.horde.counts, step, most)),
            _ => Stretch::default(),
        };
        self.horde.stretch = stretch;
        // What is on the screens; `None` where nothing is drawn.
        let shows: Option<Vec<_>> = self.render.try_borrow().ok().and_then(|r| {
            let r = r.as_ref()?;
            players.iter().map(|p| r.shows.get(p.0 as usize).copied().flatten()).collect()
        });
        let mut waits: [f32; PACES.len()] = std::array::from_fn(|k| wait(k, step, stretch.of(k)));
        if stretch.0[UNSHOWN] == NOTCHES {
            // Not even so: those that only walk go in longer steps.
            let more = 1.0 + 0.5 * crate::effort::short_of_time();
            waits[WALKING].iter_mut().for_each(|w| *w *= more);
        }
        if stretch.0[IN_SIGHT] == NOTCHES {
            // Nor so: four frames for those on the screen instead of three.
            waits[1..HIDDEN].iter_mut().for_each(|w| *w *= 1.0 + 0.34 * crate::effort::short_of_time());
        }
        let reach = self.horde.reach;
        let mut told = std::mem::take(&mut self.horde.told);
        // SAFETY: of each it reads plain values and changes only its turn.
        unsafe {
            pz_jobs::change(&mut self.zombies, LuaGameCharacter::WAITS, &mut told, |_, z: *mut LuaGameCharacter| {
                let appearing = sights.as_ref().is_some_and(|sights| {
                    let at = ((*z).vars.x.floor() as i32, (*z).vars.y.floor() as i32, (*z).vars.z.floor() as i32);
                    eyes::look(z, &eyes, full, |i| sights[i].sees(at))
                });
                let turn = &mut (*z).turn;
                // A square more: they move a little until it is used.
                let near = players
                    .iter()
                    .any(|(_, px, py, _)| ((*z).vars.x - px).abs() < NEAR + 1.0 && ((*z).vars.y - py).abs() < NEAR + 1.0)
                    || others.iter().any(|(px, py)| ((*z).vars.x - px).abs() < NEAR + 1.0 && ((*z).vars.y - py).abs() < NEAR + 1.0);
                let mut k = ALWAYS;
                let mut far = f32::INFINITY;
                (turn.resting, turn.strides, turn.drawn) = (false, 0.0, 1.0);
                // One that burns or falls as a ragdoll is never left waiting.
                if tiered && !players.is_empty() && !(*z).vars.on_fire && !(*z).vars.ragdoll_fall {
                    let (x, y) = ((*z).vars.x, (*z).vars.y);
                    let distance = players.iter().map(|(_, px, py, _)| (x - px).hypot(y - py)).fold(f32::INFINITY, f32::min);
                    let there = others.iter().map(|(px, py)| (x - px).hypot(y - py)).fold(f32::INFINITY, f32::min);
                    if distance.min(there) >= touching {
                        let visible = turn.alpha.iter().any(|a| *a > 0.0);
                        let mut shown = (turn.seen || visible) && shows.as_ref().is_none_or(|s| s.iter().any(|f| f.sees(x, y, (*z).vars.z, OUT_OF_SCREEN)));
                        if shown && visible {
                            far = distance + if turn.seen { 0.0 } else { BEHIND_BY };
                            turn.drawn = reach.drawn(far);
                            shown = distance >= CLOSE && turn.drawn > 0.0;
                        }
                        // With the full view the ones behind are drawn; without
                        // it nobody sees them until the player turns round.
                        let shown = match (shown, turn.seen && visible) {
                            (false, _) => UNSHOWN,
                            (true, false) => BEHIND,
                            (true, true) => IN_SIGHT,
                        };
                        let shown = if there < SHOWN_THERE { IN_SIGHT } else { shown };
                        k = kind(distance.min(there), touching, shown, turn.runs, turn.still);
                        turn.resting = k >= RESTING;
                        if k >= HIDDEN {
                            turn.strides = STRIDES[usize::from(distance >= UNSEEN[0].0)];
                            if there < SHOWN_THERE {
                                turn.strides = 0.0;
                            }
                        }
                    }
                }
                advance(turn, (*z).id, step, waits[k]);
                Told { id: (*z).id, share: turn.share, kind: k as u8, near, seen: k == ALWAYS || turn.seen, far, appearing, x: (*z).vars.x, y: (*z).vars.y, z: (*z).vars.z }
            });
        }
        let mut counts = [0u32; PACES.len()];
        for t in &told {
            counts[usize::from(t.kind)] += 1;
        }
        let mut distances: Vec<f32> = told.iter().map(|t| t.far).filter(|d| d.is_finite()).collect();
        self.horde.reach = reach.towards(&mut distances, Reach::most(crate::effort::short_of_time()));
        self.horde.turns_now.clear();
        self.horde.turns_now.extend(told.iter().filter(|t| t.share > 0.0).map(|t| (t.id, t.share)));
        self.horde.turns += self.horde.turns_now.len() as u32;
        self.horde.places.clear();
        self.horde.places.extend(self.zombies.iter().map(|z| place(z)));
        // For those that listen seldom a sound lasts longer.
        let longest = (0..PACES.len()).filter(|k| counts[*k] > 0 && step > 0.0).map(|k| waits[k] / step).fold(0.0, f32::max);
        if let Ok(mut sounds) = pz_lua_api::bind_zombie::shared_world_sounds().try_borrow_mut() {
            sounds.longest_wait = (longest.ceil() as i32 + 2).max(sounds.longest_wait - 1);
        }
        *sim.in_sight.borrow_mut() = Some(std::rc::Rc::new(told.iter().filter(|t| t.seen).map(|t| t.id).collect()));
        self.appear_indoors(told.iter().enumerate().filter(|(_, t)| t.appearing).map(|(i, _)| i), &eyes);
        self.horde.told = told;
        self.horde.fresh = true;
        self.horde.counts = counts;
        use crate::guard::times::count;
        count("zombis", self.zombies.len());
        count("turnos", self.horde.turns as usize);
        for (name, kinds) in [("al lado", 0..1), ("a la vista", 1..3), ("detras", 3..HIDDEN), ("fuera de vista", HIDDEN..RESTING), ("quietos", RESTING..PACES.len())] {
            count(name, counts[kinds].iter().sum::<u32>() as usize);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever the frame rate and however it wanders, a zombie lives the
    /// same time as the world and takes steps no longer than its wait.
    #[test]
    fn no_time_is_lost_or_made_up() {
        for fps in [30.0f32, 60.0, 144.0, 240.0] {
            for every in [0.0, SEEN_FAR, UNSEEN[1].1, UNSEEN[2].1] {
                let mut turn = ZombieTurn::default();
                let (mut world, mut lived, mut longest, mut turns) = (0.0f64, 0.0f64, 0.0f32, 0);
                for frame in 0..4000 {
                    // Frames of uneven length.
                    let step = (1.0 + 0.4 * (frame as f32 * 1.7).sin()) / fps;
                    world += f64::from(step);
                    advance(&mut turn, 7, step, every);
                    if turn.share > 0.0 {
                        lived += f64::from(turn.share * step);
                        longest = longest.max(turn.share * step);
                        turns += 1;
                    }
                }
                assert!((world - lived - f64::from(turn.owed)).abs() < 1e-3, "{fps} {every}: {lived} of {world}");
                assert!(longest <= every.max(1.4 / fps) + 1.5 / fps, "{fps} {every}: a step of {longest}");
                let expected = world as f32 / every.max(1.0 / fps);
                assert!((turns as f32) < expected * 1.25 + 2.0, "{fps} {every}: {turns} turns, not {expected}");
            }
        }
    }

    #[test]
    fn a_crowd_does_not_take_its_turn_at_once() {
        let mut crowd = vec![ZombieTurn::default(); 1000];
        let mut busiest = 0;
        for _ in 0..120 {
            for (id, turn) in crowd.iter_mut().enumerate() {
                advance(turn, id as i32, 1.0 / 60.0, 1.0 / 15.0);
            }
            busiest = busiest.max(crowd.iter().filter(|t| t.share > 0.0).count());
        }
        assert!((240..320).contains(&busiest), "{busiest} of 1000 in one frame");
    }

    #[test]
    fn back_in_sight_it_updates_in_that_very_frame() {
        let mut turn = ZombieTurn::default();
        let step = 1.0 / 60.0;
        for _ in 0..50 {
            advance(&mut turn, 3, step, 1.0 / 8.0);
        }
        while turn.share > 0.0 {
            advance(&mut turn, 3, step, 1.0 / 8.0);
        }
        advance(&mut turn, 3, step, 0.0);
        assert!(turn.share >= 2.0, "{turn:?}");
        advance(&mut turn, 3, step, 0.0);
        assert_eq!(turn.share, 1.0);
    }

    #[test]
    fn close_or_visible_zombies_always_update() {
        let usual = |distance, shown| wait(kind(distance, TOUCHING, shown, false, false), 1.0 / 60.0, 0);
        assert_eq!(usual(3.0, UNSHOWN), 0.0);
        assert_eq!(usual(11.0, UNSHOWN), 0.0);
        for shown in [BEHIND, IN_SIGHT] {
            assert_eq!(usual(29.0, shown), 0.0);
            assert!(usual(31.0, shown) > 0.0);
        }
        assert!(usual(20.0, UNSHOWN) < usual(50.0, UNSHOWN) && usual(50.0, UNSHOWN) < usual(500.0, UNSHOWN));
        // Standing still or running, no different while there is time.
        for d in [20.0, 50.0, 500.0] {
            for (runs, still) in [(true, false), (false, true)] {
                assert_eq!(wait(kind(d, TOUCHING, UNSHOWN, runs, still), 1.0 / 60.0, 0), usual(d, UNSHOWN));
            }
        }
    }

    /// A horde: how many of each kind, most of them where nobody looks.
    const CROWD: [u32; PACES.len()] = [120, 350, 200, 250, 100, 900, 2500, 1500, 0, 100, 100, 2000, 6000, 5880];

    #[test]
    fn a_horde_that_fits_waits_as_usual() {
        assert_eq!(Stretch::to_fit(&[10, 40, 10, 10, 10, 60, 100, 0, 0, 0, 0, 40, 0, 0], 1.0 / 60.0, 400.0), Stretch::default());
    }

    #[test]
    fn those_out_of_sight_wait_first() {
        let step = 1.0 / 60.0;
        let some = Stretch::to_fit(&CROWD, step, 2500.0);
        assert!(some.0[UNSHOWN] > 0 && some.0[BEHIND..] == [0, 0], "{some:?}");
        // Then those the player has behind, and last the ones in front.
        let more = Stretch::to_fit(&CROWD, step, 1100.0);
        assert!(more.0[UNSHOWN] == NOTCHES && more.0[BEHIND] > 0 && more.0[IN_SIGHT] == 0, "{more:?}");
        let all = Stretch::to_fit(&CROWD, step, 100.0);
        assert_eq!(all, Stretch([NOTCHES; GROUPS]));
        // However many there are, those at arm's length never do.
        assert_eq!(wait(ALWAYS, step, NOTCHES), 0.0);
        for (k, p) in PACES.iter().enumerate().skip(1) {
            let longest = wait(k, step, NOTCHES);
            assert!(longest <= p.longest.0.max(p.longest.1 * step) + 1e-6, "{k}: {longest}");
            assert!(longest > p.wait, "{k}: {longest}");
        }
    }

    /// Twenty thousand in a game that begins at 5 frames a second: they end
    /// up in the time they have, whatever it was at first, and none loses or
    /// gains any of its own.
    #[test]
    fn twenty_thousand_fit_in_their_time() {
        const EACH: f32 = 0.006;
        let kinds: Vec<usize> = CROWD.iter().enumerate().flat_map(|(k, n)| vec![k; *n as usize]).collect();
        let mut crowd = vec![ZombieTurn::default(); kinds.len()];
        let mut time = HordeTime { allowed: Some(6.0), ..Default::default() };
        let (mut step, mut world) = (0.2f32, 0.0f64);
        let mut lived = vec![0.0f64; crowd.len()];
        let mut last = Vec::new();
        for frame in 0..900 {
            time.learn();
            let most = time.room().unwrap();
            time.stretch = time.stretch.towards(Stretch::to_fit(&CROWD, step, most));
            for (i, turn) in crowd.iter_mut().enumerate() {
                advance(turn, i as i32, step, wait(kinds[i], step, time.stretch.of(kinds[i])));
                lived[i] += f64::from(turn.share * step);
                time.turns += u32::from(turn.share > 0.0);
            }
            world += f64::from(step);
            let spent = time.turns as f32 * EACH;
            time.took(Duration::from_secs_f32(spent / 1000.0));
            if frame >= 600 {
                last.push(spent);
            }
            // The rest of the frame takes 10 ms; never above 60 a second.
            step = ((spent + 10.0) / 1000.0).max(1.0 / 60.0);
        }
        let mean = last.iter().sum::<f32>() / last.len() as f32;
        let worst = last.iter().copied().fold(0.0, f32::max);
        assert!(mean < 9.0 && worst < mean * 1.6, "{mean} ms, {worst} at worst, {:?}", time.stretch);
        for (turn, lived) in crowd.iter().zip(&lived) {
            assert!((world - lived - f64::from(turn.owed)).abs() < 0.01, "{lived} of {world}");
        }
    }

    /// Nobody that touches another is left out, however far the crowd is
    /// spread.
    #[test]
    fn those_that_may_touch_are_there() {
        let sm = pz_scripts::ScriptManager::default();
        let mut rand = 3u32;
        let mut next = |n: u32| {
            rand = rand.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (rand >> 16) % n
        };
        let zombies: Vec<Box<LuaGameCharacter>> = (0..600)
            .map(|id| {
                let mut z = Box::new(LuaGameCharacter::new(&sm, pz_characters::character::CharacterKind::Zombie));
                z.id = id;
                (z.vars.x, z.vars.y) = (next(3000) as f32 / 100.0 - 15.0, next(3000) as f32 / 100.0 - 15.0);
                (z.vars.next_x, z.vars.next_y) = (z.vars.x + 0.1, z.vars.y - 0.1);
                z.turn.share = if next(4) == 0 { 1.0 } else { 0.0 };
                z
            })
            .collect();
        let told = |z: &LuaGameCharacter| Told {
            id: z.id, share: z.turn.share, kind: 0, near: true, seen: true, appearing: false, far: 0.0, x: z.vars.x, y: z.vars.y, z: 0.0,
        };
        let horde = HordeTime {
            told: zombies.iter().map(|z| told(z)).collect(),
            places: zombies.iter().map(|z| place(z)).collect(),
            ..Default::default()
        };
        let player = (0.3f32, -0.2f32);
        let some = horde.may_touch(&zombies, std::iter::once(player));
        assert!(some.is_sorted() && some.len() < zombies.len(), "{}", some.len());
        let close = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).hypot(a.1 - b.1) < 0.7;
        for (i, z) in zombies.iter().enumerate() {
            let next = (z.vars.next_x, z.vars.next_y);
            let moves = z.turn.share > 0.0;
            let here = if moves { next } else { (z.vars.x, z.vars.y) };
            let touches = close(here, player)
                || zombies.iter().any(|o| o.id != z.id && (moves || o.turn.share > 0.0) && close(here, if o.turn.share > 0.0 { (o.vars.next_x, o.vars.next_y) } else { (o.vars.x, o.vars.y) }));
            assert!(!(touches || moves) || some.contains(&(i as u32)), "{i}");
        }
        // Another list than the one that was told: all of them.
        assert_eq!(horde.may_touch(&zombies[1..], std::iter::empty()).len(), zombies.len() - 1);
    }

    /// A computer with time to spare draws the whole horde; one without it,
    /// no fewer than the game, and it gets there little by little.
    #[test]
    fn the_farthest_of_a_horde_are_left_out() {
        assert_eq!(Reach::most(0.0), usize::MAX);
        assert_eq!(Reach::most(1.0), 510);
        // One in each square's hundredth, up to 30 squares.
        let crowd: Vec<f32> = (0..3000).map(|i| i as f32 / 100.0).collect();
        let settled = |mut r: Reach, short: f32| {
            for _ in 0..600 {
                let before = r.0;
                r = r.towards(&mut crowd.clone(), Reach::most(short));
                assert!(before > 32.0 || (before - r.0).abs() <= 0.5 + 1e-3 || r == Reach::ALL, "{before} {r:?}");
            }
            r
        };
        let all = settled(Reach::ALL, 0.0);
        assert_eq!(all, Reach::ALL);
        assert_eq!(all.drawn(29.0), 1.0);
        let some = settled(all, 0.5);
        assert!((12.0..13.0).contains(&some.0), "{some:?}");
        // Never those at arm's length.
        let few = settled(some, 1.0);
        assert_eq!(few, Reach(TOUCHING + FADE));
        assert_eq!((few.drawn(TOUCHING), few.drawn(TOUCHING + FADE)), (1.0, 0.0));
        assert_eq!(settled(few, 0.0), Reach::ALL);
    }

    #[test]
    fn waits_grow_at_once_and_shrink_slowly() {
        let s = |unshown, seen| Stretch([unshown, 0, seen]);
        assert_eq!(s(2, 0).towards(s(9, 3)), s(9, 3));
        assert_eq!(s(9, 3).towards(s(4, 0)), s(8, 2));
        // One notch less is not worth it, except to go back to the usual.
        assert_eq!(s(9, 0).towards(s(8, 0)), s(9, 0));
        assert_eq!(s(1, 0).towards(s(0, 0)), s(0, 0));
    }
}
