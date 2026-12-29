//! `IsoMovingObject.separate()`: nobody stands where another one is. Those
//! who overlap push each other out of the way, a player who runs into
//! somebody staggers or falls, and one who charges with a spear runs it
//! through whoever is ahead.
//!
//! The original goes through the squares around each character. Here the
//! world answers from a [`Crowd`], so that a horde does not visit the
//! memory of every neighbour.

use std::cell::RefCell;
use std::mem::offset_of;

use super::items::has_tag;
use super::state::StateCx;
use super::states::ids;
use super::{CharacterKind, GameCharacter};
use super::combat::WeaponType;
use pz_world::square::IsoDirections;

/// `IsoMovingObject.width` of a person and of a zombie.
const PERSON: f32 = 0.24;
const ZOMBIE: f32 = 0.3;
/// Farther than this from every player nobody pushes (`distToNearestCamCharacter`).
pub const WATCHED: f32 = 60.0;
/// An overlap nobody can see: left as it is, so that who stands still does.
const TOUCHING: f32 = 0.01;
/// The widest of all, an animal.
const WIDEST: f32 = 1.5;

/// Those of [`InCrowd::square`] for one that is on none.
const NOWHERE: (i32, i32, i32) = (i32::MIN, i32::MIN, i32::MIN);

/// A character as those around it see it. Only the ones that take up room
/// (`isSolidForSeparate`) are one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InCrowd {
    pub id: i32,
    /// Where it is going to be (`getNextX`, `getNextY`).
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub width: f32,
    pub square: (i32, i32, i32),
    pub zombie: bool,
    pub player: bool,
    /// A zombie that is attacking.
    pub attacking: bool,
    /// Nobody makes room for it: it was hit and falls through the others,
    /// or it is an animal that is not to be pushed around.
    pub yields: bool,
    /// A corpse somebody carries.
    pub carried: bool,
}

/// `isSolidForSeparate()` but for what depends on who asks, and the rest.
///
/// # Safety
///
/// `c` is a character nobody is changing. Only plain values are read.
unsafe fn read<I: 'static>(c: *const GameCharacter<I>) -> Option<InCrowd> {
    // SAFETY: as asked.
    unsafe {
        let square = (*c).path.current_square?;
        if (*c).vars.on_floor {
            return None;
        }
        let zombie = matches!((*c).kind, CharacterKind::Zombie);
        let player = matches!((*c).kind, CharacterKind::Player);
        let state = (*c).state.machine.current_id();
        let hit = zombie && state == Some(ids::ZOMBIE_HIT_REACTION);
        if zombie {
            let down = [ids::FAKE_DEAD_ZOMBIE, ids::ZOMBIE_FALL_DOWN, ids::ZOMBIE_ON_GROUND, ids::ZOMBIE_GET_UP];
            if down.iter().any(|s| state == Some(*s))
                || hit && (*c).zombie.speed_type != 1
                || (*c).vars.sit_against_wall
                || (*c).vars.ragdoll_fall
            {
                return None;
            }
        }
        let (mut width, mut yields) = (if zombie { ZOMBIE } else { PERSON }, hit && !(*c).zombie.collide_while_hit);
        if let Some(f) = &(*c).animal {
            width = f.width;
            yields = !f.def.as_ref().is_some_and(|d| d.collidable) || f.animal.behavior.block_movement;
        }
        Some(InCrowd {
            id: (*c).id,
            x: (*c).vars.next_x,
            y: (*c).vars.next_y,
            z: (*c).vars.z,
            width,
            square,
            zombie,
            player,
            attacking: zombie && (state == Some(ids::ATTACK) || state == Some(ids::ATTACK_NETWORK)),
            yields,
            carried: zombie && (*c).zombie.is_reanimated_for_grapple_only(),
        })
    }
}

/// Everybody that takes up room near a player, by where they are.
#[derive(Debug, Default)]
pub struct Crowd {
    all: Vec<InCrowd>,
    read: Vec<Option<InCrowd>>,
    /// The first of each heap of squares, and who comes after each.
    first: Vec<u32>,
    after: Vec<u32>,
    widest: f32,
}

const NOBODY: u32 = u32::MAX;

fn cell(x: f32, y: f32) -> (i32, i32) {
    (x.floor() as i32, y.floor() as i32)
}

impl Crowd {
    /// Those of `list` that are near one of `watchers`.
    pub fn gather<I: 'static>(&mut self, list: &[Box<GameCharacter<I>>], watchers: &[(f32, f32)]) {
        let near = |c: &InCrowd| {
            watchers.iter().any(|(x, y)| (c.x - x).abs() + (c.y - y).abs() < WATCHED + 2.0)
        };
        // SAFETY: `read` reads plain values, and the list is borrowed.
        unsafe {
            pz_jobs::gather(list, GameCharacter::<I>::IN_CROWD, &mut self.read, |_, c| read(c).filter(|c| near(c)));
        }
        self.all.clear();
        self.all.extend(self.read.iter().flatten());
        self.widest = self.all.iter().fold(0.0, |w, c| f32::max(w, c.width));
        let heaps = (self.all.len() * 2).next_power_of_two().max(64);
        self.first.clear();
        self.first.resize(heaps, NOBODY);
        self.after.clear();
        self.after.resize(self.all.len(), NOBODY);
        for i in 0..self.all.len() {
            self.link(i);
        }
    }

    fn heap(&self, (x, y): (i32, i32)) -> usize {
        let n = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
        (n ^ n >> 15) as usize & (self.first.len() - 1)
    }

    fn link(&mut self, i: usize) {
        let h = self.heap(cell(self.all[i].x, self.all[i].y));
        self.after[i] = self.first[h];
        self.first[h] = i as u32;
    }

    fn unlink(&mut self, i: usize) {
        let h = self.heap(cell(self.all[i].x, self.all[i].y));
        let mut at = self.first[h];
        if at == i as u32 {
            self.first[h] = self.after[i];
            return;
        }
        while at != NOBODY {
            let next = self.after[at as usize];
            if next == i as u32 {
                self.after[at as usize] = self.after[i];
                return;
            }
            at = next;
        }
    }

    /// `me`, as it was the last time it asked [`Self::around`], is at `at`.
    pub fn moved(&mut self, me: &InCrowd, at: (f32, f32)) {
        if self.first.is_empty() {
            return;
        }
        let mut next = self.first[self.heap(cell(me.x, me.y))];
        while next != NOBODY {
            let i = next as usize;
            next = self.after[i];
            if self.all[i].id == me.id {
                self.unlink(i);
                (self.all[i].x, self.all[i].y) = at;
                return self.link(i);
            }
        }
    }

    /// Those that `me` overlaps, or would `reach` farther. `me` is where it
    /// is now from here on.
    pub fn around(&mut self, me: &InCrowd, reach: f32, out: &mut Vec<InCrowd>) {
        if self.first.is_empty() {
            return;
        }
        let far = me.width + self.widest + reach;
        let ((x0, y0), (x1, y1)) = (cell(me.x - far, me.y - far), cell(me.x + far, me.y + far));
        let mut mine = None;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let mut at = self.first[self.heap((x, y))];
                while at != NOBODY {
                    let i = at as usize;
                    at = self.after[i];
                    let c = &self.all[i];
                    if c.id == me.id {
                        mine = Some(i);
                    } else if cell(c.x, c.y) == (x, y) {
                        let (dx, dy, wide) = (me.x - c.x, me.y - c.y, me.width + c.width + reach);
                        if dx * dx + dy * dy < wide * wide {
                            out.push(*c);
                        }
                    }
                }
            }
        }
        if let Some(i) = mine {
            self.unlink(i);
            self.all[i] = *me;
            self.link(i);
        }
    }
}

impl<I: 'static> GameCharacter<I> {
    /// Where what [`InCrowd`] says is.
    const IN_CROWD: &'static [usize] = &[
        offset_of!(Self, id),
        offset_of!(Self, kind),
        offset_of!(Self, vars.next_x),
        offset_of!(Self, vars.z),
        offset_of!(Self, vars.on_floor),
        offset_of!(Self, vars.ragdoll_fall),
        offset_of!(Self, vars.sit_against_wall),
        offset_of!(Self, path.current_square),
        offset_of!(Self, state),
        offset_of!(Self, zombie),
        offset_of!(Self, animal),
    ];

    /// `isSolidForSeparate()`: how those around see it.
    pub fn in_crowd(&self) -> Option<InCrowd> {
        // SAFETY: borrowed.
        unsafe { read(self) }
    }

    /// `isPushableForSeparate()`.
    fn makes_room(&self) -> bool {
        let state = self.current_state_id();
        let busy: &[_] = if self.is_zombie() {
            &[ids::THUMP, ids::ATTACK, ids::ATTACK_NETWORK, ids::ATTACK_VEHICLE, ids::ZOMBIE_EAT_BODY, ids::ZOMBIE_FACE_TARGET]
        } else {
            &[ids::PLAYER_HIT_REACTION, ids::SWIPE_STATE_PLAYER]
        };
        !busy.iter().any(|s| state == Some(*s))
    }

    /// `isPushedByForSeparate(other)`, but for what [`InCrowd::yields`] says.
    fn is_pushed_by(&self, other: &InCrowd) -> bool {
        if self.is_player() && self.animal.is_none() && !self.player_moving && other.attacking {
            return false;
        }
        self.grappling_target_id() != Some(other.id) && self.grappled_by_id() != Some(other.id)
    }

    /// `separate()`.
    pub fn separate(&mut self, cx: &mut StateCx<'_, I>) {
        thread_local! {
            static AROUND: RefCell<Vec<InCrowd>> = const { RefCell::new(Vec::new()) };
        }
        let Some(me) = self.in_crowd() else { return };
        let runner = self.is_player() && self.animal.is_none();
        if runner && self.is_ghost_mode(cx.ctx) || !self.makes_room() {
            return;
        }
        let reach = if runner { self.charging_spear(cx) } else { None };
        let mut around = AROUND.with(|a| std::mem::take(&mut *a.borrow_mut()));
        around.clear();
        cx.world.crowd_around(&me, reach.unwrap_or(0.0), &mut around);
        let before = (self.vars.next_x, self.vars.next_y);
        for other in &around {
            if (self.vars.z - other.z).abs() > 0.3 || other.id == self.id {
                continue;
            }
            let wide = me.width + other.width;
            let (dx, dy) = (self.vars.next_x - other.x, self.vars.next_y - other.y);
            let len = dx.hypot(dy);
            let ahead = reach.is_some_and(|r| len < wide + r && self.is_looking_away_from(dx, dy));
            if len >= wide && !ahead || cx.world.is_blocked_to(me.square, other.square) {
                continue;
            }
            if ahead && self.vars.bumped_chr != Some(other.id) {
                self.report_event("ChargeSpearConnect");
                self.vars.attack_type = "charge".into();
                self.vars.attack_started = true;
                self.set_var_bool("StartedAttackWhileSprinting", true);
                self.vars.been_sprinting_for = 0.0;
                break;
            }
            if len >= wide {
                continue;
            }
            if runner {
                self.bump_into(other, cx);
            }
            if me.yields || other.yields || wide - len < TOUCHING || !self.is_pushed_by(other) {
                continue;
            }
            // An eighth of the way at each frame of the original's sixty.
            let frames = cx.ctx.multiplier() / 0.8;
            let part = (1.0 - 0.875f32.powf(frames)).min(0.5);
            if len > 0.0 {
                let by = (wide - len) * part / len;
                self.vars.next_x += dx * by;
                self.vars.next_y += dy * by;
            }
        }
        if (self.vars.next_x, self.vars.next_y) != before {
            cx.world.moved_in_crowd(&me, (self.vars.next_x, self.vars.next_y));
        }
        AROUND.with(|a| *a.borrow_mut() = around);
    }

    /// The other one is ahead: `getForwardDirection().angleBetween(diff)`
    /// over 150 degrees, `diff` being from it to here.
    fn is_looking_away_from(&self, dx: f32, dy: f32) -> bool {
        let (fx, fy) = (self.vars.forward_x, self.vars.forward_y);
        let both = dx.hypot(dy) * fx.hypot(fy);
        both > 0.0 && ((dx * fx + dy * fy) / both).clamp(-1.0, 1.0).acos() > 2.617_993_8
    }

    /// How far the spear of one that has sprinted long enough reaches.
    fn charging_spear(&self, cx: &StateCx<'_, I>) -> Option<f32> {
        if self.vars.been_sprinting_for < 70.0 || self.weapon_type_of(cx.sm) != WeaponType::Spear {
            return None;
        }
        let item = self.items.primary_hand_item()?;
        let item = item.borrow();
        (!has_tag(cx.sm, &item, "FAKE_SPEAR")).then(|| item.weapon_data().map_or(0.3, |d| d.max_range))
    }

    /// The part of `separate()` for a player who runs into somebody.
    fn bump_into(&mut self, other: &InCrowd, cx: &mut StateCx<'_, I>) {
        let runs = self.variable_float("WalkSpeed", 0.0) > 0.2
            && self.player.running_time > 0.5
            && self.vars.bumped_chr != Some(other.id)
            && !other.carried;
        if !runs || self.vars.attack_type == "charge" {
            return;
        }
        let (sm, now) = (cx.sm, self.player.now_ms);
        let sprinting = self.is_sprinting(sm, cx.ctx);
        let again = self.vars.bumped_chr.is_some() || (now - self.vars.last_bump) / 100 < 15 || sprinting;
        let staggers = !self.vars.on_floor && again;
        if staggers {
            self.vars.bump_nbr += 1;
            let balance = self.balance(cx);
            if cx.ctx.rand_next(balance) == 0 || sprinting {
                self.vars.bump_done = false;
                self.vars.bump_fall = true;
                self.set_var_str("TripObstacleType", "zombie");
            }
        } else {
            self.vars.bump_nbr = 0;
        }
        self.vars.last_bump = now;
        self.vars.bumped_chr = Some(other.id);
        let Some((x, y, facing)) =
            cx.world.character_mut(other.id).map(|c| (c.vars.x, c.vars.y, (c.vars.forward_x, c.vars.forward_y)))
        else {
            return;
        };
        let side = self.bumped_side(x, y);
        self.set_bump_type(side);
        let from_behind = self.is_behind(x, y, facing);
        let theirs = match (from_behind, side) {
            (false, side) => side,
            (true, "left") => "right",
            (true, _) => "left",
        };
        if let Some(c) = cx.world.character_mut(other.id) {
            c.set_bump_type(theirs);
            c.vars.hit_from_behind = from_behind;
        }
        if staggers {
            self.report_event("wasBumped");
        }
    }

    /// One chance in this of falling.
    fn balance(&self, cx: &StateCx<'_, I>) -> i32 {
        let (sm, chars) = (cx.sm, cx.chars);
        let has = |t: &str| self.has_trait(sm, t).unwrap_or(false);
        let mut chance = 10 - self.vars.bump_nbr * 3;
        chance += self.perk_lv(chars, "Fitness") + self.perk_lv(chars, "Strength");
        chance -= self.moodle_level(sm, "DRUNK") * 2;
        for (of, more) in [("CLUMSY", -5), ("GRACEFUL", 5), ("VERY_UNDERWEIGHT", -8), ("UNDERWEIGHT", -4), ("OBESE", -8), ("OVERWEIGHT", -4)] {
            if has(of) {
                chance += more;
            }
        }
        let pain = chars.sim.body_part_types.index("Torso_Lower").ok().and_then(|i| self.body_damage.parts.get(i)).map_or(0.0, |p| p.additional_pain + p.stiffness / 3.5);
        if pain > 20.0 {
            chance = (chance as f32 - (pain - 20.0) / 20.0) as i32;
        }
        chance.clamp(1, 80)
    }

    /// `getBumpedType(bumped)`.
    fn bumped_side(&self, x: f32, y: f32) -> &'static str {
        use IsoDirections as D;
        let (dx, dy) = (self.vars.x - x, self.vars.y - y);
        let left = match self.vars.dir {
            D::S | D::SE | D::SW => dx < 0.0,
            D::N | D::NE | D::NW => dx > 0.0,
            D::E => dy > 0.0,
            D::W => dy < 0.0,
            _ => true,
        };
        if left { "left" } else { "right" }
    }
}

/// How far from `me` to look for those it may overlap.
pub fn widest_reach(me: &InCrowd, reach: f32) -> f32 {
    me.width + WIDEST + reach
}

#[cfg(test)]
mod tests;
