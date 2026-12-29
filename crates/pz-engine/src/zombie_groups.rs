//! `ZombieGroupManager`: the zombies that have been after nothing for a
//! while gather in groups. The first one leads: from time to time it moves
//! away from the other leaders around, and the rest go where it is.
//!
//! And one of them beside a car with an alarm may set it off.
//!
//! The game goes through every zombie once a second, all in the same frame.
//! Here each frame looks at a part of them, and only so many set off a
//! second: with thousands idle nobody waits for a path because of it.

use pz_characters::character::zombie::Rally;
use pz_characters::character::SimContext;
use pz_lua_api::bind_character_sim::LuaGameCharacter;
use pz_sandbox::ZombieConfig;
use pz_world::meta_grid::IsoMetaGrid;

/// `timeSinceSeenFlesh` and `timeSinceRespondToSound` from which it looks
/// for company.
const CALM: f32 = 2000.0;
/// Hours between two times that a leader looks for room.
const SPREAD: f64 = 1.0 / 12.0;
/// Until a survivor has lived this long nobody sets off.
const GRACE: f64 = 2.0;
/// How many set off in a second, and how many at once.
const ORDERS: f32 = 30.0;
const AT_ONCE: f32 = 3.0;
/// How near a car one has to be to set its alarm off, and in how many of
/// 10,000 looks at it, one a second, it does: one in 10,000 at each of the
/// game's sixty frames.
const BESIDE: f32 = 4.0;
const CLUMSY: i32 = 60;

#[derive(Clone, Debug)]
struct Group {
    /// Another one in the same place is not the same group.
    serial: u32,
    leader: i32,
    /// Where the leader was the last time.
    at: (f32, f32, i32),
    size: i32,
    /// `lastSpreadOutTime`, in hours of the world.
    last_spread: f64,
    /// `idealSizeFactor` and what it can change by when used again.
    factor: f32,
    variance: i32,
    /// This round: how many, whether the leader is one, and who comes next.
    seen: i32,
    led: bool,
    heir: Option<(i32, (f32, f32, i32))>,
}

/// The groups of a world.
#[derive(Debug, Default)]
pub(crate) struct ZombieGroups {
    groups: Vec<Group>,
    free: Vec<u32>,
    serial: u32,
    /// Who is next in the list, and what is owed of a whole one.
    next: usize,
    owed: f32,
    orders: f32,
    /// Which of [`Rules::alarmed`] a zombie has set off.
    pub(crate) set_off: Vec<usize>,
}

/// What the groups go by.
pub(crate) struct Rules<'a> {
    pub config: ZombieConfig,
    pub meta: Option<&'a IsoMetaGrid>,
    /// `getWorldAgeHours()`.
    pub age: f64,
    /// `IsoPlayer.getInstance().getHoursSurvived()`.
    pub survived: f64,
    /// Where the cars are whose alarm nobody has set off yet.
    pub alarmed: &'a [(f32, f32, i32)],
}

fn apart(a: (f32, f32, i32), b: (f32, f32, i32)) -> f32 {
    let (dx, dy) = (a.0 - b.0, a.1 - b.1);
    dx * dx + dy * dy
}

/// `shouldBeInGroup`, but for the forest.
fn belongs(z: &LuaGameCharacter) -> bool {
    !z.zombie.useless
        && !z.zombie.fake_dead
        && !z.vars.sit_against_wall
        && z.vars.target.is_none()
        && z.environment.square_building.is_none()
        && !z.zombie.is_reanimated_for_grapple_only()
        && !z.is_dead()
}

impl ZombieGroups {
    /// `preupdate` and the `update` of a frame's share of `zombies`.
    pub(crate) fn update(&mut self, zombies: &mut [Box<LuaGameCharacter>], sim: &dyn SimContext, rules: &Rules) {
        if zombies.is_empty() {
            return;
        }
        let step = sim.thirty_fps_multiplier() / 30.0;
        self.orders = (self.orders + ORDERS * step).min(AT_ONCE);
        self.owed += zombies.len() as f32 * step;
        let many = (self.owed as usize).min(zombies.len());
        self.owed = (self.owed - many as f32).min(1.0);
        for _ in 0..many {
            if self.next >= zombies.len() {
                self.close_round();
            }
            self.look_at(&mut zombies[self.next], sim, rules);
            self.next += 1;
        }
    }

    /// Everybody has been seen: those who are gone leave, and the next one
    /// of a group without a leader leads it.
    fn close_round(&mut self) {
        self.next = 0;
        for (i, g) in self.groups.iter_mut().enumerate().filter(|(_, g)| g.size > 0) {
            g.size = g.seen;
            if let (false, Some((id, at))) = (g.led, g.heir) {
                (g.leader, g.at) = (id, at);
            }
            if g.size == 0 {
                self.free.push(i as u32);
            }
            (g.seen, g.led, g.heir) = (0, false, None);
        }
    }

    /// `update(zombie)`.
    fn look_at(&mut self, z: &mut LuaGameCharacter, sim: &dyn SimContext, rules: &Rules) {
        if z.is_puppet() {
            return;
        }
        let at = (z.vars.x, z.vars.y, z.vars.z.floor() as i32);
        let beside = |car: &(f32, f32, i32)| car.2 == at.2 && apart(at, *car) < BESIDE * BESIDE;
        if let Some(car) = rules.alarmed.iter().position(beside) {
            if !z.is_dead() && sim.rand_next(10_000) < CLUMSY && !self.set_off.contains(&car) {
                self.set_off.push(car);
            }
        }
        if rules.config.rally_group_size <= 1 || !belongs(z) {
            z.zombie.group = None;
            return;
        }
        let travel = rules.config.rally_travel_distance as f32;
        let mine = z.zombie.group.take().filter(|(i, serial)| {
            let g = &self.groups[*i as usize];
            g.serial == *serial && g.size > 0 && (g.leader == z.id || apart(at, g.at) <= travel * travel)
        });
        let calm = z.vars.time_since_seen_flesh > CALM && z.zombie.time_since_respond_to_sound > CALM;
        // `shouldBeInGroup`: not in the forest.
        let wild = |m: &IsoMetaGrid| {
            let zone = m.get_zone_at(at.0.floor() as i32, at.1.floor() as i32, at.2);
            zone.is_some_and(|z| matches!(m.zone(z).zone_type.as_str(), "Forest" | "DeepForest"))
        };
        if calm && rules.meta.is_some_and(wild) {
            return;
        }
        let index = match mine {
            Some((i, _)) => i,
            None if !calm => return,
            None => match self.nearest(at, rules) {
                Some(i) => {
                    self.groups[i as usize].size += 1;
                    i
                }
                None => {
                    let i = self.found(z.id, at, sim, rules);
                    z.zombie.group = Some((i, self.groups[i as usize].serial));
                    return;
                }
            },
        };
        let g = &mut self.groups[index as usize];
        z.zombie.group = Some((index, g.serial));
        g.seen += 1;
        let leads = g.leader == z.id;
        if leads {
            (g.led, g.at) = (true, at);
        } else if g.heir.is_none() {
            g.heir = Some((z.id, at));
        }
        if !calm || z.zombie.rally.is_some() || !z.turn.still {
            return;
        }
        if leads {
            self.spread(index as usize, z, rules);
        } else {
            self.follow(index as usize, z, at, sim, rules);
        }
    }

    /// The leader goes away from the others that are too near.
    fn spread(&mut self, index: usize, z: &mut LuaGameCharacter, rules: &Rules) {
        let me = {
            let g = &mut self.groups[index];
            g.last_spread = g.last_spread.min(rules.age);
            if g.last_spread + SPREAD > rules.age || self.orders < 1.0 {
                return;
            }
            g.last_spread = rules.age;
            g.at
        };
        let room = rules.config.rally_group_separation as f32;
        let mut away = (0.0, 0.0);
        for (i, other) in self.groups.iter().enumerate() {
            if i != index && other.size > 0 && other.at.2 == me.2 && apart(me, other.at) <= room * room {
                away = (away.0 + me.0 - other.at.0, away.1 + me.1 - other.at.1);
            }
        }
        if away != (0.0, 0.0) && rules.survived >= GRACE {
            z.zombie.rally = Some(Rally::Away(away.0, away.1));
            self.orders -= 1.0;
        }
    }

    /// The others go near it.
    fn follow(&mut self, index: usize, z: &mut LuaGameCharacter, at: (f32, f32, i32), sim: &dyn SimContext, rules: &Rules) {
        let (leader, near) = (self.groups[index].at, rules.config.rally_group_radius);
        if apart(at, leader) < (near * near) as f32 || rules.survived < GRACE || self.orders < 1.0 {
            return;
        }
        let mut beside = |v: f32| (v + if near > 0 { sim.rand_next_range(-near, near) } else { 0 } as f32).floor() as i32;
        let (x, y) = (beside(leader.0), beside(leader.1));
        if x >= 0 && y >= 0 && rules.meta.is_none_or(|m| m.is_valid_chunk(x / 8, y / 8)) {
            z.zombie.rally = Some(Rally::To(x, y, leader.2));
            self.orders -= 1.0;
        }
    }

    /// `findNearestGroup`: the closest one on the floor that has room.
    fn nearest(&self, at: (f32, f32, i32), rules: &Rules) -> Option<u32> {
        let travel = rules.config.rally_travel_distance as f32;
        let mut best = (travel * travel, None);
        for (i, g) in self.groups.iter().enumerate() {
            if g.size <= 0 || g.at.2 != at.2 {
                continue;
            }
            let d = apart(at, g.at);
            if d < best.0 && g.size < ((rules.config.rally_group_size as f32 * g.factor) as i32).max(1) {
                best = (d, Some(i as u32));
            }
        }
        best.1
    }

    /// A group of one.
    fn found(&mut self, leader: i32, at: (f32, f32, i32), sim: &dyn SimContext, rules: &Rules) -> u32 {
        self.serial = self.serial.wrapping_add(1);
        let fresh = |variance| Group {
            serial: self.serial, leader, at, size: 1, last_spread: 0.0, factor: 1.0, variance, seen: 1, led: true, heir: None,
        };
        let below = |n: i32| if n > 0 { sim.rand_next(n) } else { 0 };
        match self.free.pop() {
            Some(i) => {
                // `reset()`: the ones used again are not all as big.
                let variance = self.groups[i as usize].variance;
                let by = below(variance) * if sim.rand_next(2) == 0 { -1 } else { 1 };
                let factor = (1.0 + by as f32 / 100.0).max(0.01);
                self.groups[i as usize] = Group { factor, last_spread: -1.0, ..fresh(variance) };
                i
            }
            None => {
                self.groups.push(fresh(below(rules.config.rally_group_size_variance)));
                self.groups.len() as u32 - 1
            }
        }
    }
}

#[cfg(test)]
mod tests;
