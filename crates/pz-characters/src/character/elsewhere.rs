//! Fighting between computers. A zombie lives in the copy of who hosts; in
//! the others it is a [`Puppet`] that is shown and can be struck. A player
//! lives in their own copy; in the others they are shown
//! ([`super::player::PlayerControl::elsewhere`]). What somebody does to one
//! that lives in another copy is told there, and there it happens.

use pz_anim::player::mirror::{Facing, TrackLook};
use pz_anim::AnimationVariableSource;
use pz_inventory::InventoryItem;
use pz_scripts::ScriptResult;

use super::combat::WeaponStats;
use super::state::{StateCx, StateId, StateRegistry};
use super::states::ids;
use super::{GameCharacter, SimEvent};

/// Further than this from where it should be, a puppet jumps there.
const JUMP: f32 = 5.0;

/// What a zombie may be doing, for the copies where it is a puppet: they
/// are told which of these.
pub const DOING: [StateId; 28] = [
    ids::ZOMBIE_IDLE,
    ids::WALK_TOWARD,
    ids::PATH_FIND,
    ids::LUNGE,
    ids::ATTACK,
    ids::THUMP,
    ids::STAGGER_BACK,
    ids::ZOMBIE_HIT_REACTION,
    ids::ZOMBIE_FALL_DOWN,
    ids::ZOMBIE_ON_GROUND,
    ids::ZOMBIE_GET_UP,
    ids::ZOMBIE_GET_DOWN,
    ids::ZOMBIE_GET_UP_FROM_CRAWL,
    ids::ZOMBIE_EAT_BODY,
    ids::ZOMBIE_FACE_TARGET,
    ids::ZOMBIE_TURN_ALERTED,
    ids::ZOMBIE_FALLING,
    ids::ZOMBIE_RAGDOLL_ON_GROUND,
    ids::ZOMBIE_REANIMATE,
    ids::ZOMBIE_SITTING,
    ids::FAKE_DEAD_ZOMBIE,
    ids::FAKE_DEAD_ATTACK,
    ids::CRAWLING_ZOMBIE_TURN,
    ids::CLIMB_OVER_FENCE,
    ids::CLIMB_THROUGH_WINDOW,
    ids::BURNT_TO_DEATH,
    ids::ATTACK_VEHICLE,
    ids::BUMPED,
];

/// `ParameterZombieState.State`, in the game's order.
pub const VOICES: [&str; 14] = [
    "Idle", "Eating", "SearchTarget", "LockTarget", "AttackScratch", "AttackLacerate", "AttackBite", "Hit", "Death",
    "Reanimate", "Pushed", "GettingUp", "Attack", "RunOver",
];

/// Where a zombie is and what it is at.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Whereabouts {
    pub at: [f32; 3],
    pub angle: f32,
    /// Which of [`DOING`].
    pub doing: u8,
    /// Which of [`VOICES`].
    pub voice: u8,
    pub on_floor: bool,
    pub crawls: bool,
    pub runs: bool,
    pub fake_dead: bool,
    pub dead: bool,
    pub burns: bool,
    /// Whom it goes after: a player's place in the game, or
    /// [`Self::ANOTHER`].
    pub after: Option<u8>,
}

impl Whereabouts {
    /// Something that is not a player.
    pub const ANOTHER: u8 = 6;
}

/// A zombie here of one that lives in another copy.
#[derive(Clone, Debug, PartialEq)]
pub struct Puppet {
    /// What the two copies call it.
    pub number: u16,
    /// Of the last news of it.
    pub turn: u32,
    from: [f32; 3],
    to: Whereabouts,
    since: f32,
    span: f32,
    /// The id here of whom it goes after.
    after: Option<i32>,
    pub tracks: Vec<TrackLook>,
    /// `tracks` have not been shown yet.
    pub new: bool,
    /// Its state here is not that of `to` yet.
    changed: bool,
    /// The player here it has noticed since that was last told.
    pub noticed: Option<i32>,
}

impl Puppet {
    pub fn new(number: u16, is: Whereabouts) -> Self {
        Puppet { number, turn: 0, from: is.at, to: is, since: 0.0, span: 0.1, after: None, tracks: Vec::new(), new: false, changed: true, noticed: None }
    }

    /// News of it. `after` is who [`Whereabouts::after`] is here.
    pub fn is_at(&mut self, is: Whereabouts, after: Option<i32>) {
        let now = self.now();
        let far = (0..2).any(|i| (now[i] - is.at[i]).abs() > JUMP) || (now[2] - is.at[2]).abs() > 1.5;
        self.from = if far { is.at } else { now };
        // Those that are far are told of now and then.
        self.span = self.since.clamp(0.05, 1.2);
        self.since = 0.0;
        self.changed |= self.to.doing != is.doing;
        self.to = is;
        self.after = after;
    }

    fn now(&self) -> [f32; 3] {
        let part = (self.since / self.span).clamp(0.0, 1.0);
        std::array::from_fn(|i| self.from[i] + (self.to.at[i] - self.from[i]) * part)
    }

    pub fn facing(&self) -> Facing {
        Facing { angle: self.to.angle, ..Facing::default() }
    }
}

/// A blow for a zombie of another copy: what `Hit` was called with, and
/// what the swing had said of the two.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Blow {
    /// The puppet's number.
    pub target: u16,
    /// The weapon's id; the bare hands have none.
    pub weapon: Option<i32>,
    pub damage: f32,
    pub ignore_damage: bool,
    pub mod_delta: f32,
    /// `ZombieHitReaction` of who gives it.
    pub reaction: String,
    pub critical: bool,
    pub shove: bool,
    pub aim_at_floor: bool,
    pub close_kill: bool,
    pub knockback: f32,
    pub from_behind: bool,
    /// `playerAttackPosition`.
    pub side: Option<String>,
    /// `hitHeadWhileOnFloor` and `hitLegsWhileOnFloor`.
    pub head: i32,
    pub legs: bool,
    pub angle: f32,
}

/// What a zombie of another copy was made to do other than by a blow: a
/// player pushed it away or ran into it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Push {
    pub target: u16,
    pub stagger: bool,
    pub force: f32,
    pub reaction: String,
    pub bump: String,
}

/// A zombie's hands on a player of another copy.
#[derive(Clone, Debug, PartialEq)]
pub enum Grab {
    /// It has them: they may still push it away (`testDefense`).
    Hold,
    /// It bites or scratches (`AddRandomDamageFromZombie`).
    Bite(String),
}

impl<I: 'static> GameCharacter<I> {
    pub fn is_puppet(&self) -> bool {
        self.zombie.puppet.is_some()
    }

    /// Where this zombie is for the other copies. `place` is that of the
    /// player it goes after among those of the game.
    pub fn whereabouts(&self, angle: f32, place: impl Fn(i32) -> Option<u8>) -> Whereabouts {
        let state = self.current_state_id();
        Whereabouts {
            at: [self.vars.x, self.vars.y, self.vars.z],
            angle,
            doing: DOING.iter().position(|d| state == Some(*d)).unwrap_or(0) as u8,
            voice: VOICES.iter().position(|v| *v == self.zombie.sound_state).unwrap_or(0) as u8,
            on_floor: self.vars.on_floor,
            crawls: self.vars.crawling,
            runs: self.zombie.speed_type == 1,
            fake_dead: self.zombie.fake_dead,
            dead: self.is_dead(),
            burns: self.vars.on_fire,
            after: self.vars.target.map(|t| place(t).unwrap_or(Whereabouts::ANOTHER)),
        }
    }

    /// A turn of `seconds` of a puppet: it goes where it is told, and what
    /// was done to it here is told where it lives.
    pub fn update_puppet(&mut self, seconds: f32, registry: &mut StateRegistry<I>, cx: &mut StateCx<'_, I>) -> ScriptResult {
        self.tell_what_was_done(cx);
        let Some(p) = self.zombie.puppet.as_mut() else { return Ok(()) };
        p.since += seconds;
        let ([x, y, z], is, after) = (p.now(), p.to, p.after);
        let state = std::mem::take(&mut p.changed).then(|| registry.get_or_opaque(DOING[usize::from(is.doing).min(DOING.len() - 1)].0));
        let v = &mut self.vars;
        (v.last_x, v.last_y) = (v.x, v.y);
        (v.x, v.y, v.z) = (x, y, z);
        (v.next_x, v.next_y) = (x, y);
        (v.forward_x, v.forward_y) = (is.angle.cos(), is.angle.sin());
        (v.on_floor, v.crawling, v.shootable) = (is.on_floor, is.crawls, true);
        v.target = after.or(is.after.map(|_| i32::MIN));
        self.path.current_square = Some((x.floor() as i32, y.floor() as i32, z.floor() as i32));
        self.path.collidable = true;
        self.zombie.fake_dead = is.fake_dead;
        self.vars.time_since_seen_flesh += seconds * 48.0;
        self.zombie.speed_type = if is.runs { 1 } else { self.zombie.speed_type.max(2) };
        self.zombie.sound_state = VOICES[usize::from(is.voice).min(VOICES.len() - 1)];
        self.shows_fire(is.burns, cx);
        self.health = if is.dead { 0.0 } else { self.health.max(0.1) };
        self.turn.runs = is.runs;
        self.turn.still = is.after.is_none() && DOING.get(usize::from(is.doing)) == Some(&ids::ZOMBIE_IDLE);
        if state.is_some() {
            self.state.machine.show(state);
        }
        if !is.dead {
            self.update_seen_visibility(cx)?;
        }
        Ok(())
    }

    /// The same for an animal: what it wants and how it lives go on where it
    /// is. The rope that ties it is seen here too.
    pub fn update_animal_puppet(&mut self, seconds: f32, cx: &mut StateCx<'_, I>) {
        let Some(p) = self.zombie.puppet.as_mut() else { return };
        p.since += seconds;
        let ([x, y, z], is) = (p.now(), p.to);
        let v = &mut self.vars;
        (v.last_x, v.last_y) = (v.x, v.y);
        (v.x, v.y, v.z) = (x, y, z);
        (v.next_x, v.next_y) = (x, y);
        (v.forward_x, v.forward_y) = (is.angle.cos(), is.angle.sin());
        v.on_floor = is.on_floor;
        v.stagger_back = false;
        v.hit_reaction.clear();
        self.shows_fire(is.burns, cx);
        self.path.current_square = Some((x.floor() as i32, y.floor() as i32, z.floor() as i32));
        self.path.collidable = true;
        self.animal_reattach_back_to_hook(cx);
        self.animal_check_tree_exists(cx);
        self.animal_reattach_to_tree(cx);
        self.animal_reattach_back_to_mom(cx);
    }

    /// It burns, or no longer does, in the copy where it lives.
    pub fn shows_fire(&mut self, burns: bool, cx: &StateCx<'_, I>) {
        if self.vars.on_fire == burns {
            self.shows_it_burns();
            return;
        }
        self.vars.on_fire = burns;
        self.vars.fire_anim = burns.then(|| (8 - cx.ctx.rand_next(16), 10 + cx.ctx.rand_next(20)));
        cx.ctx.event(if burns { SimEvent::PlaySound("BurningFlesh".into()) } else { SimEvent::StopSound("BurningFlesh") });
    }

    fn tell_what_was_done(&mut self, cx: &mut StateCx<'_, I>) {
        let Some(number) = self.zombie.puppet.as_ref().map(|p| p.number) else { return };
        if !self.vars.stagger_back && self.vars.hit_reaction.is_empty() && self.vars.bump_type.is_empty() {
            return;
        }
        cx.ctx.event(SimEvent::PushElsewhere(Box::new(Push {
            target: number,
            stagger: std::mem::take(&mut self.vars.stagger_back),
            force: self.vars.hit_force,
            reaction: std::mem::take(&mut self.vars.hit_reaction),
            bump: std::mem::take(&mut self.vars.bump_type),
        })));
    }

    /// What was done to this zombie in the copy where it is a puppet.
    pub fn take_push(&mut self, push: &Push, by: i32) {
        if self.is_dead() {
            return;
        }
        if push.stagger || !push.reaction.is_empty() {
            self.vars.attacked_by = Some(by);
            self.vars.hit_force = push.force;
            self.vars.player_attack_position = None;
        }
        self.vars.stagger_back |= push.stagger;
        if !push.reaction.is_empty() {
            self.vars.hit_reaction = push.reaction.clone();
        }
        if !push.bump.is_empty() && !self.is_bumped() {
            self.set_bump_type(&push.bump);
        }
    }

    /// `Hit` on a puppet: it is for the copy where it lives. What it looks
    /// to take is what the one that strikes learns from.
    pub(super) fn hit_elsewhere(
        &mut self,
        w: &WeaponStats,
        wielder: &mut GameCharacter<I>,
        (damage, ignore_damage, mod_delta): (f32, bool, f32),
        cx: &mut StateCx<'_, I>,
    ) -> ScriptResult<f32> {
        let Some(target) = self.zombie.puppet.as_ref().map(|p| p.number) else { return Ok(0.0) };
        wielder.vars.last_hit_character = Some(self.id);
        cx.ctx.event(SimEvent::BlowElsewhere(Box::new(Blow {
            target,
            weapon: (!w.bare_hands).then_some(w.id),
            damage,
            ignore_damage,
            mod_delta,
            reaction: wielder.get_variable_string("ZombieHitReaction"),
            critical: wielder.vars.critical_hit,
            shove: wielder.vars.do_shove,
            aim_at_floor: wielder.vars.aim_at_floor,
            close_kill: self.vars.close_killed,
            knockback: wielder.vars.knockback_attack_mod,
            from_behind: self.vars.hit_from_behind,
            side: self.vars.player_attack_position.clone(),
            head: self.vars.hit_head_while_on_floor,
            legs: self.vars.hit_legs_while_on_floor,
            angle: self.vars.hit_from_angle,
        })));
        wielder.add_world_sound_unless_invisible(cx.ctx, 5, 1, false);
        if w.knock_back_on_no_death && !w.ranged {
            wielder.add_xp(cx.sm, cx.chars, cx.chars.perks.constant("Strength").as_ref(), 2.0, cx.ctx)?;
        }
        Ok(if ignore_damage { 0.0 } else { damage * mod_delta })
    }

    /// A blow that `wielder`, who plays on another computer, has given this
    /// zombie with `weapon`: what `attackCollisionCheck` does around `Hit`.
    pub fn take_blow(&mut self, blow: &Blow, weapon: &InventoryItem, wielder: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) -> ScriptResult<f32> {
        if self.is_dead() {
            return Ok(0.0);
        }
        if self.is_current_state_id(ids::ZOMBIE_ON_GROUND) {
            self.vars.reanimate_timer += cx.ctx.rand_next(10) as f32;
        } else if self.is_current_state_id(ids::ZOMBIE_GET_UP) {
            super::states::zombie::start_reanimate_timer(self, cx.ctx);
        }
        let ranged = WeaponStats::of(cx.sm, weapon).is_some_and(|w| w.ranged);
        wielder.set_var_str("ZombieHitReaction", &blow.reaction);
        wielder.vars.critical_hit = blow.critical;
        wielder.vars.do_shove = blow.shove;
        wielder.vars.aim_at_floor = blow.aim_at_floor;
        wielder.vars.knockback_attack_mod = blow.knockback;
        self.vars.close_killed = blow.close_kill;
        self.vars.hit_from_behind = blow.from_behind;
        self.vars.player_attack_position = blow.side.clone();
        self.vars.hit_head_while_on_floor = blow.head;
        self.vars.hit_legs_while_on_floor = blow.legs;
        self.vars.hit_from_angle = blow.angle;
        if blow.reaction == "KnifeDeath" {
            self.zombie.knife_death = true;
        }
        if !ranged {
            self.helmet_fall(blow.head > 0, cx);
        }
        let done = self.hit(weapon, wielder, blow.damage, blow.ignore_damage, blow.mod_delta, cx);
        (wielder.vars.do_shove, wielder.vars.aim_at_floor) = (false, false);
        wielder.clear_var("ZombieHitReaction");
        done
    }

    /// What this puppet does where it lives to `player`, who plays here.
    pub fn grabs(&mut self, player: i32, how: &Grab, cx: &mut StateCx<'_, I>) -> ScriptResult {
        let Some(p) = cx.world.character_mut(player) else { return Ok(()) };
        // They have pushed it away; where it lives that is not known yet.
        let late = matches!(how, Grab::Bite(_)) && p.vars.hit_reaction.ends_with("Defended");
        if p.is_dead() || late {
            return Ok(());
        }
        self.vars.target = Some(player);
        match how {
            Grab::Hold => super::states::zombie::test_defence(self, player, cx),
            Grab::Bite(reaction) => super::states::zombie::damage_target(self, player, reaction, cx),
        }
    }

    /// A player on another computer sees this zombie and it notices them.
    pub fn notices_from_elsewhere(&mut self, player: i32, seconds: f32, cx: &mut StateCx<'_, I>) -> ScriptResult {
        if self.is_dead() || self.zombie.fake_dead {
            return Ok(());
        }
        self.spotted(player, true, cx)?;
        self.vars.time_since_seen_flesh = 0.0;
        self.zombie.target_seen_time += seconds;
        Ok(())
    }
}
