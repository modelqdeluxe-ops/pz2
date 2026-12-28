//! Whom a player has before them. `IsoPlayer.updateLOS` and
//! `IsoGameCharacter.updateSeenVisibility` say who is seen, and
//! `IsoObject.updateAlpha` takes each there little by little: one that comes
//! into sight appears in a third of a second, and one that is left behind
//! takes a whole one to go.
//!
//! What a player sees is in front of them, and what is so close that it is
//! heard (`getDetectionRange`: some two squares).

use pz_lua_api::bind_character_sim::LuaGameCharacter;

use crate::iso_world::IsoWorld;
use crate::world_update::local_players;

/// `IsoObject.updateAlpha`: 0.28 of `GameTime.getMultiplier()`, this part of
/// it to appear and one in so many to go.
const PACE: f32 = 0.28;
const APPEARS: f32 = 0.25;
const GOES: f32 = 14.0;
/// One seen from closer than this is there at once.
const AT_ONCE: f32 = 2.0;
/// A car this near is shown wherever the player looks (`BaseVehicle.update`).
const CAR_NEAR: f32 = 15.0;

/// The eyes of a player in a frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Eyes {
    pub player: usize,
    x: f32,
    y: f32,
    /// `getDetectionRange()`.
    hears: f32,
    asleep: bool,
    /// How much of somebody appears in this frame, and how much goes.
    appears: f32,
    goes: f32,
}

impl Eyes {
    fn new(player: usize, (x, y): (f32, f32), multiplier: f32) -> Eyes {
        let pace = PACE * multiplier;
        Eyes { player, x, y, hears: 2.0, asleep: false, appears: pace * APPEARS, goes: pace / GOES }
    }

    /// Those of the local players, in a frame of `GameTime.getMultiplier()`.
    pub fn of_the_players(multiplier: f32) -> Vec<Eyes> {
        let sm = pz_lua_api::bind_registry::shared_script_manager();
        let chars = pz_lua_api::bind_characters::shared_characters();
        let chars = chars.borrow();
        let players = local_players().into_iter().enumerate();
        let of = |(n, p): (usize, Option<_>)| -> Option<Eyes> {
            let p: pz_lua_api::bind_character_sim::LuaGameCharacterRef = p?;
            let p = p.borrow();
            let mut eyes = Eyes::new(n, (p.vars.x, p.vars.y), multiplier);
            eyes.hears = p.detection_range(&sm, &chars).unwrap_or(eyes.hears);
            eyes.asleep = p.is_asleep();
            // `IsoGameCharacter.getAlphaUpdateRateMul`.
            if p.has_trait(&sm, "SHORT_SIGHTED").unwrap_or(false) {
                eyes.appears /= 2.0;
            }
            if p.has_trait(&sm, "EAGLE_EYED").unwrap_or(false) {
                eyes.appears *= 1.5;
            }
            Some(eyes)
        };
        players.filter_map(of).collect()
    }

    /// Whether somebody at `(x, y)` is seen, on a square the player sees or
    /// could see if they turned round.
    fn sees(&self, (x, y): (f32, f32), (can, could): (bool, bool)) -> bool {
        !self.asleep && (can || could && self.distance(x, y) < self.hears)
    }

    fn distance(&self, x: f32, y: f32) -> f32 {
        (x - self.x).hypot(y - self.y)
    }

    /// How much is shown of somebody of whom `alpha` was.
    fn towards(&self, alpha: f32, seen: bool, distance: f32) -> f32 {
        if !seen {
            (alpha - self.goes).max(0.0)
        } else if distance < AT_ONCE {
            1.0
        } else {
            (alpha + self.appears).min(1.0)
        }
    }

    /// The same of one that is in a room: they appear in half the time.
    pub fn indoors(&self, alpha: f32) -> f32 {
        (alpha + self.appears).min(1.0)
    }
}

/// How much of a character each player sees in this frame. `sights` is what
/// each sees and could see of its square. Whether it is appearing to somebody.
///
/// # Safety
///
/// Nobody else changes `chr` meanwhile.
pub(crate) unsafe fn look(chr: *mut LuaGameCharacter, eyes: &[Eyes], everything: bool, sights: impl Fn(usize) -> (bool, bool)) -> bool {
    let turn = &mut (*chr).turn;
    turn.seen = false;
    let mut appearing = false;
    for (i, e) in eyes.iter().enumerate() {
        let sight = sights(i);
        turn.seen |= sight.0 || sight.1;
        let Some(alpha) = turn.alpha.get_mut(e.player) else { continue };
        if everything {
            *alpha = 1.0;
            continue;
        }
        if *alpha == 0.0 && sight == (false, false) {
            continue;
        }
        let at = ((*chr).vars.x, (*chr).vars.y);
        // `IsoZombie.updateAlpha`: one that plays dead is a body like others.
        let seen = (*chr).zombie.fake_dead
            || (*chr).zombie.is_reanimated_for_grapple_only()
            || e.sees(at, sight) && (*chr).is_visible_to_player.get(e.player).copied().unwrap_or(false);
        let before = *alpha;
        *alpha = e.towards(before, seen, e.distance(at.0, at.1));
        appearing |= *alpha > before && *alpha < 1.0;
    }
    appearing
}

impl IsoWorld {
    /// How much each player sees of the animals and of the cars, a frame
    /// more.
    pub(crate) fn look_around(&self, multiplier: f32) {
        use pz_lua_api::bind_world::square_queries::square_vis;
        let eyes = Eyes::of_the_players(multiplier);
        let everything = pz_world_render::lighting::full_view();
        let vis = |e: &Eyes, x: i32, y: i32, z: i32| square_vis(e.player as i32, x, y, z);
        if let Some(live) = pz_lua_api::live_animals::current().filter(|l| !l.is_empty()) {
            // The ones a player leads are always there for them.
            let led: Vec<(usize, i32)> = local_players()
                .into_iter()
                .enumerate()
                .filter_map(|(n, p)| Some((n, p?)))
                .flat_map(|(n, p)| p.borrow().player.attached_animals.iter().map(|a| (n, *a)).collect::<Vec<_>>())
                .collect();
            for a in live.list() {
                let Ok(mut a) = a.try_borrow_mut() else { continue };
                let (x, y) = (a.vars.x, a.vars.y);
                let at = (x.floor() as i32, y.floor() as i32, a.vars.z.floor() as i32);
                let indoors = is_indoors(at);
                for e in &eyes {
                    let v = vis(e, at.0, at.1, at.2);
                    let seen = e.sees((x, y), (v & 2 != 0, v & 4 != 0)) || led.contains(&(e.player, a.id));
                    let Some(alpha) = a.turn.alpha.get_mut(e.player) else { continue };
                    *alpha = if everything { 1.0 } else { e.towards(*alpha, seen, e.distance(x, y)) };
                    if seen && indoors {
                        *alpha = e.indoors(*alpha);
                    }
                }
            }
        }
        for v in pz_vehicles::manager::cell_vehicles() {
            let (x, y, z) = (v.x(), v.y(), v.zi());
            let mut parts = None;
            for e in &eyes {
                let near = e.distance(x, y) < CAR_NEAR;
                let seen = everything || near || {
                    let squares = parts.get_or_insert_with(|| under(&v));
                    squares.iter().any(|&(x, y)| vis(e, x, y, z) & 4 != 0)
                };
                let mut st = v.st_mut();
                let Some(alpha) = st.alpha.get_mut(e.player) else { continue };
                *alpha = if everything { 1.0 } else { e.towards(*alpha, seen, f32::INFINITY) };
                st.target_alpha[e.player] = f32::from(u8::from(seen));
            }
        }
    }

    /// Those of the horde that appear to somebody do it in half the time
    /// inside.
    pub(crate) fn appear_indoors(&mut self, who: impl Iterator<Item = usize>, eyes: &[Eyes]) {
        for i in who {
            let Some(z) = self.zombies.get(i) else { continue };
            if !is_indoors((z.vars.x.floor() as i32, z.vars.y.floor() as i32, z.vars.z.floor() as i32)) {
                continue;
            }
            let turn = &mut self.zombies[i].turn;
            for e in eyes {
                if let Some(alpha) = turn.alpha.get_mut(e.player).filter(|a| **a > 0.0) {
                    *alpha = e.indoors(*alpha);
                }
            }
        }
    }
}

fn is_indoors((x, y, z): (i32, i32, i32)) -> bool {
    pz_lua_api::bind_world::with_world(|w| {
        let square = w.cell.as_ref().and_then(|c| c.get_grid_square(x, y, z));
        square.is_some_and(|s| s.try_borrow().is_ok_and(|s| s.room_id != -1))
    })
}

/// The squares a car stands on (`couldSeeIntersectedSquare`).
fn under(v: &pz_vehicles::VehicleRef) -> Vec<(i32, i32)> {
    let p = v.poly();
    let (xs, ys) = ([p.x1, p.x2, p.x3, p.x4], [p.y1, p.y2, p.y3, p.y4]);
    let from = |v: [f32; 4]| v.into_iter().fold(f32::INFINITY, f32::min).floor() as i32;
    let to = |v: [f32; 4]| v.into_iter().fold(f32::NEG_INFINITY, f32::max).ceil() as i32;
    let all = (from(ys)..to(ys)).flat_map(|y| (from(xs)..to(xs)).map(move |x| (x, y)));
    let on: Vec<_> = all.filter(|&(x, y)| v.is_intersecting_square(x, y, v.zi())).collect();
    if on.is_empty() {
        return vec![(v.x().floor() as i32, v.y().floor() as i32)];
    }
    on
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eyes() -> Eyes {
        Eyes { hears: 3.5, ..Eyes::new(0, (10.0, 10.0), 0.8) }
    }

    /// In front of them; behind, only at arm's length; and asleep, nobody.
    #[test]
    fn a_player_sees_who_is_in_front() {
        let e = eyes();
        assert!(e.sees((30.0, 10.0), (true, true)));
        assert!(!e.sees((30.0, 10.0), (false, true)), "behind their back");
        assert!(e.sees((13.0, 10.0), (false, true)), "heard");
        assert!(!e.sees((11.0, 10.0), (false, false)), "on the other side of a wall");
        assert!(!Eyes { asleep: true, ..e }.sees((11.0, 10.0), (true, true)));
    }

    #[test]
    fn they_come_and_go_little_by_little() {
        let e = eyes();
        let frames = |seen: bool, mut alpha: f32, to: f32| (1..200).find(|_| { alpha = e.towards(alpha, seen, 9.0); alpha == to }).expect("it gets there");
        // At 60 a second.
        assert_eq!(frames(true, 0.0, 1.0), 18);
        assert_eq!(frames(false, 1.0, 0.0), 63);
        assert_eq!(e.towards(0.0, true, 1.5), 1.0, "one that is on them is there");
        // The same time whatever the pace.
        let slow = Eyes::new(0, (0.0, 0.0), 1.6);
        assert_eq!(slow.towards(0.0, true, 9.0), 2.0 * e.towards(0.0, true, 9.0));
        // Stopped, nobody comes or goes.
        let still = Eyes::new(0, (0.0, 0.0), 0.0);
        assert_eq!((still.towards(0.4, true, 9.0), still.towards(0.4, false, 9.0)), (0.4, 0.4));
    }
}
