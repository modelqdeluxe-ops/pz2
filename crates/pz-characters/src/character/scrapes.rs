//! Small harms of the world: branches while walking among trees
//! (`IsoGameCharacter.damageWhileInTrees`), the hand of a zombie coming
//! through a window or over a fence (`attackFromWindowsLunge`) and weighing
//! too little (`Nutrition.setWeight` below 35).

use super::body_part::next_bool;
use super::state::StateCx;
use super::zombie::math::{distance_to, fastfloor};
use super::{GameCharacter, SimContext, SimEvent};
use crate::Characters;
use pz_scripts::{ScriptManager, ScriptResult};

/// Thirtieths of a second before another zombie can grab the same person.
const NEXT_LUNGE: f32 = 200.0;
/// How near the zombie's hand has to be.
const HAND_REACH: f32 = 1.0;

impl<I: 'static> GameCharacter<I> {
    /// `damageWhileInTrees()`: now and then a branch tears the clothes, and
    /// sometimes the skin under them.
    pub fn damage_while_in_trees(&mut self, sm: &ScriptManager, chars: &Characters, ctx: &dyn SimContext) -> ScriptResult {
        if ctx.is_client() || self.is_zombie() || ctx.is_tutorial() {
            return Ok(());
        }
        let part = ctx.rand_next_range(0, chars.sim.body_part_types.max_index() as i32);
        let mut one_in = if self.is_running(sm) { 30 } else { 50 };
        if self.has_trait(sm, "OUTDOORSMAN").unwrap_or(false) {
            one_in += 50;
        }
        one_in += self.items.body_part_clothing_defense(sm, part, false, false) as i32;
        if !next_bool(ctx, one_in) {
            return Ok(());
        }
        self.items.add_hole(sm, ctx, part as usize, false);
        ctx.event(SimEvent::AddHole { part, all_layers: false });
        let mut one_in = 6;
        if self.has_trait(sm, "THICK_SKINNED").unwrap_or(false) {
            one_in += 7;
        }
        if self.has_trait(sm, "THIN_SKINNED").unwrap_or(false) {
            one_in -= 3;
        }
        // A new hole no longer covers.
        if next_bool(ctx, one_in) && (self.items.body_part_clothing_defense(sm, part, false, false) as i32) < 100 {
            let slot = self.part_slot(chars, part)?;
            let env = self.injury_env(sm, ctx)?;
            self.body_damage.parts[slot].set_scratched(&env, true, true);
            if self.is_player() {
                ctx.event(SimEvent::PlayerVoiceSound("PainFromScratch"));
            }
        }
        Ok(())
    }

    /// The part of `Nutrition.setWeight` that the owner feels: who weighs
    /// less than 35 loses health.
    pub(crate) fn hurt_by_low_weight(&mut self, chars: &Characters, ctx: &dyn SimContext) {
        let amount = self.body_damage.health_reduction_from_severe_bad_moodles * ctx.multiplier();
        self.reduce_general_health(chars, amount);
        ctx.event(SimEvent::PlayerGetDamage { kind: "LOWWEIGHT", amount });
    }

    /// `target.attackFromWindowsLunge(this)`, for the zombie's animation
    /// event `CheckAttack`: its hand grabs who it goes for, who staggers
    /// and may fall.
    pub(crate) fn lunge_at_target(&mut self, cx: &mut StateCx<'_, I>) {
        let Some(id) = self.vars.target else { return };
        if !self.is_zombie() || self.is_dead() {
            return;
        }
        let Some(target) = cx.world.character_mut(id) else { return };
        let at = (target.vars.x, target.vars.y);
        if target.vars.lunge_fall_timer > 0.0
            || target.path.vehicle.is_some()
            || fastfloor(target.vars.z) != fastfloor(self.vars.z)
        {
            return;
        }
        let (Some(theirs), Some(mine)) = (target.current_square_xyz(), self.current_square_xyz()) else { return };
        if cx.world.is_door_blocked_to(theirs, mine) || cx.world.is_wall_to(theirs, mine) || cx.world.is_window_to(theirs, mine) {
            return;
        }
        let here = [self.vars.x, self.vars.y, self.vars.z];
        let hand = cx.world.bone_position(self.id, here, "Bip01_R_Hand").unwrap_or(here);
        if distance_to(hand[0], hand[1], at.0, at.1) >= HAND_REACH {
            return;
        }
        cx.ctx.event(SimEvent::PlaySound("ZombieCrawlLungeHit".into()));
        let (sm, chars, ctx) = (cx.sm, cx.chars, cx.ctx);
        let Some(target) = cx.world.character_mut(id) else { return };
        let falls = ctx.rand_next(100) < target.chance_to_fall_by_a_lunge(sm, chars);
        let behind = self.is_behind(at.0, at.1, (target.vars.forward_x, target.vars.forward_y));
        target.vars.lunge_fall_timer = NEXT_LUNGE;
        target.vars.is_aiming = false;
        target.set_bump_type("stagger");
        target.vars.bump_done = false;
        target.vars.bump_fall = falls;
        target.vars.bump_fall_type = if behind { "pushedBehind" } else { "pushedFront" }.into();
        target.report_event("wasBumped");
    }

    /// Of 100, how often the grab brings this character down.
    fn chance_to_fall_by_a_lunge(&self, sm: &ScriptManager, chars: &Characters) -> i32 {
        let has = |name: &str| self.has_trait(sm, name).unwrap_or(false);
        let mut chance = 30
            + self.moodle_level(sm, "DRUNK") * 3
            + self.moodle_level(sm, "ENDURANCE") * 3
            + self.moodle_level(sm, "HEAVY_LOAD") * 5
            - self.perk_lv(chars, "Fitness") * 2
            - self.perk_lv(chars, "Nimble");
        let slot = chars.sim.body_part_types.index("Torso_Lower").ok();
        if let Some(part) = slot.and_then(|i| self.body_damage.parts.get(i)) {
            let pain = part.additional_pain_with(true);
            if pain > 20.0 {
                chance = (chance as f32 + (pain - 20.0) / 10.0) as i32;
            }
        }
        // The original asks twice for the same trait.
        for (name, more) in [("CLUMSY", 10), ("GRACEFUL", -10), ("VERY_UNDERWEIGHT", 30), ("OBESE", -10), ("OVERWEIGHT", -5)] {
            if has(name) {
                chance += more;
            }
        }
        chance.max(5)
    }
}
