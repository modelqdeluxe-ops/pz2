//! What a player who aims has in front (`CombatManager.updateReticle` and
//! `highlightTargets`): the numbers behind the cross on the screen and who
//! would be hit. The engine draws it.

use super::super::firearm::FirearmStats;
use super::super::outline::UiTimes;
use super::super::state::cx::StateCx;
use pz_scripts::ScriptResult;
use super::super::GameCharacter;

/// `IsoReticle`, one per player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reticle {
    /// `IsoReticleMode.RETICLE`: the cross of a firearm aimed with care;
    /// otherwise the plain cursor.
    pub cross: bool,
    /// Of hitting, 0 to 100.
    pub chance: f32,
    pub aim_penalty: f32,
    pub has_target: bool,
    /// The chance to hit whoever is nearest of the targets.
    pub target: Option<i32>,
    /// `currentCrosshairOffset`: how open the cross is, in pixels.
    pub open: f32,
}

impl Default for Reticle {
    fn default() -> Self {
        Reticle { cross: false, chance: 0.0, aim_penalty: 100.0, has_target: false, target: None, open: 60.0 }
    }
}

impl Reticle {
    /// The cross closes on what it aims at, a tenth of the way each frame:
    /// by the chance to hit or, with `by_penalty`, by what spoils the aim.
    pub fn close_in(&mut self, widest: f32, by_penalty: bool) -> f32 {
        const NARROWEST: f32 = 5.0;
        let loose = if by_penalty { self.aim_penalty / 20.0 } else { 1.0 - self.chance / 100.0 };
        let to = NARROWEST + (widest - NARROWEST) * loose;
        self.open += (to - self.open) * 0.1;
        (self.chance, self.aim_penalty) = (0.0, 100.0);
        self.open
    }

    /// How good the shot is, from the bad colour (0) to the good one (1).
    pub fn promise(&self) -> Option<f32> {
        let chance = self.target? as f32;
        Some(if chance < 70.0 { chance / 140.0 } else { (chance - 70.0) / 30.0 * 0.5 + 0.5 })
    }
}

impl<I: 'static> GameCharacter<I> {
    /// `calculateHitInfoList(owner)`, and whether there is anybody in it.
    pub fn calculate_hit_info_list(&mut self, cx: &mut StateCx<'_, I>) -> ScriptResult {
        let weapon = self.attack_vars.weapon.filter(|_| !self.attack_vars.do_shove).and_then(|id| self.items.item(id));
        let firearm = weapon.and_then(|i| FirearmStats::of(cx.sm, &i.borrow())).filter(|f| f.ranged);
        match firearm {
            Some(f) => self.calculate_ranged_hit_info_list(cx, &f)?,
            None => self.hit_info_list = self.melee_hit_list(cx),
        }
        self.vars.has_target = !self.hit_info_list.is_empty();
        Ok(())
    }

    /// `CombatManager.update()`. `melee`: the colour to outline who a blow
    /// would reach with, if the player wants that.
    pub fn update_reticle(&mut self, cx: &mut StateCx<'_, I>, melee: Option<[f32; 3]>) -> ScriptResult {
        self.player.reticle.target = None;
        if !self.is_aiming() || self.is_dead() || !self.is_weapon_ready(cx) {
            return Ok(());
        }
        let held = self.items.primary_hand_item().filter(|i| super::super::items::is_hand_weapon(&i.borrow()));
        let firearm = held.and_then(|i| {
            let i = i.borrow();
            FirearmStats::of(cx.sm, &i).filter(|f| f.ranged).map(|f| (f, i.condition > 0))
        });
        match (firearm, melee) {
            (Some((firearm, whole)), _) => {
                if whole && self.player.reticle.cross {
                    self.aim_cross(cx, &firearm)?;
                }
            }
            (None, Some(colour)) => {
                self.calculate_attack_vars(cx);
                self.calculate_hit_info_list(cx)?;
                let player = self.player.player_index.max(0) as usize;
                for hit in &self.hit_info_list {
                    if let Some(target) = cx.world.character_mut(hit.target) {
                        target.outline.set(player, true, UiTimes::default());
                        target.outline.set_col_all(colour[0], colour[1], colour[2], 1.0);
                    }
                }
            }
            (None, None) => {}
        }
        Ok(())
    }

    fn aim_cross(&mut self, cx: &mut StateCx<'_, I>, firearm: &FirearmStats) -> ScriptResult {
        let was = (self.vars.do_shove, self.is_do_grapple(), self.vars.use_hand_weapon);
        self.vars.do_shove = false;
        self.set_do_grapple(false);
        self.vars.use_hand_weapon = Some(firearm.id);
        self.calculate_attack_vars(cx);
        self.calculate_hit_info_list(cx)?;
        let vehicle = cx.world.vehicle_aim(self.id);
        let nobody = self.calculate_hit_chance_data(cx, firearm, None, vehicle.as_ref());
        let percent = |v: f32| (v as i32 as f32).clamp(0.0, 100.0);
        let nearest = self.hit_info_list.iter().min_by(|a, b| a.dist_sq.total_cmp(&b.dist_sq)).map(|h| (h.target, h.chance));
        let target = nearest.filter(|(id, _)| cx.world.character_mut(*id).is_some_and(|t| !t.is_animal())).map(|(_, chance)| chance);
        let reticle = &mut self.player.reticle;
        reticle.chance = percent(target.map_or(nobody.hit_chance, |chance| chance as f32));
        reticle.aim_penalty = percent(nobody.aim_penalty);
        reticle.has_target = self.vars.has_target;
        reticle.target = target;
        self.vars.do_shove = was.0;
        self.set_do_grapple(was.1);
        self.vars.use_hand_weapon = was.2;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cross_closes_on_a_sure_shot() {
        let mut r = Reticle::default();
        for _ in 0..200 {
            r.chance = 100.0;
            r.close_in(96.0, false);
        }
        assert!((r.open - 5.0).abs() < 0.1, "{}", r.open);
        // Nobody says anything about the shot: it opens again.
        for _ in 0..200 {
            r.close_in(96.0, false);
        }
        assert!((r.open - 96.0).abs() < 0.1, "{}", r.open);
        r.target = Some(70);
        assert_eq!(r.promise(), Some(0.5));
        r.target = Some(100);
        assert_eq!(r.promise(), Some(1.0));
    }
}
