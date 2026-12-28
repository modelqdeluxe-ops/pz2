//! What an animal suffers from a vehicle and what a player suffers from an
//! animal (`IsoAnimal.Hit(vehicle, ...)`, `BodyDamage.DamageFromAnimal`).

use crate::character::state::StateCx;
use crate::character::{GameCharacter, SimContext, SimEvent};
use crate::Characters;
use pz_animals::AnimalCtx;
use pz_scripts::{ScriptManager, ScriptResult};

use super::CtxClock;
use crate::character::combat::Side;

/// An animal's attack that reached a player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimalAttack {
    /// `calcDamage()`.
    pub damage: f32,
    /// Where it comes from.
    pub from: (f32, f32),
    pub attacker: i32,
    /// `knockdownAttack` and `canDoLaceration` of its definition.
    pub knocks_down: bool,
    pub lacerates: bool,
}

impl<I: 'static> GameCharacter<I> {
    /// A zombie that an animal at height `z` may see.
    pub fn counts_for_animals(&self, z: f32) -> bool {
        self.is_zombie()
            && !self.zombie.reanimated_for_grapple_only.get()
            && (self.vars.z - z).abs() <= 1.0
            && self.path.current_square.is_some()
    }

    /// `Hit(vehicle, speed, fromBehind, hitDir)`: no animal lives through
    /// it. The state machine does the fall (the ground when it dies).
    pub fn on_animal_hit_by_vehicle(&mut self, speed: f32, dir: (f32, f32), driver: Option<i32>, ctx: &dyn SimContext) {
        if self.is_dead() {
            return;
        }
        self.vars.attacked_by = driver;
        (self.vars.hit_dir_x, self.vars.hit_dir_y) = dir;
        self.vars.hit_force = speed * 0.15;
        if self.vars.on_floor {
            self.vars.hit_reaction = "Floor".into();
        }
        self.animal_set_health(0.0);
        self.blood_from_vehicle(speed, ctx);
    }

    /// `carCrash(delta, front)` of one in a trailer.
    pub fn on_animal_car_crash(&mut self, delta: f32, front: bool, cx: &mut StateCx<'_, I>) {
        if self.health < 0.0 || delta < 2.0 {
            return;
        }
        let part = if front { 15.0 } else { 30.0 };
        let (clock, sandbox) = (CtxClock(cx.ctx), cx.ctx.animal_sandbox());
        let Some(host) = cx.world.animal_host(self.id) else { return };
        let actx = AnimalCtx { defs: host.defs, clock: &clock, sandbox: &sandbox };
        let loss = self.animal.as_ref().map_or(0.0, |f| f.animal.data_health_loss(Some(part), actx));
        self.animal_set_health(self.health - delta * loss);
    }

    /// `hitConsequences(null, animal, false, damage, false)` of a player:
    /// `DamageFromAnimal`, and down it goes if that animal knocks over.
    pub fn on_animal_attack(&mut self, attack: &AnimalAttack, cx: &mut StateCx<'_, I>) {
        let (sm, chars, ctx) = (cx.sm, cx.chars, cx.ctx);
        if self.is_dead() || self.is_invulnerable(ctx) {
            return;
        }
        self.vars.attacked_by = Some(attack.attacker);
        self.vars.hit_from_behind = self.test_dot_side(attack.from.0, attack.from.1) == Side::Behind;
        if let Err(e) = self.wounds_of_animal(attack, sm, chars, ctx) {
            cx.record_state_error(e.into());
            return;
        }
        self.vars.knocked_down = attack.knocks_down;
        self.vars.hit_reaction = "HitReaction".into();
    }

    fn wounds_of_animal(&mut self, attack: &AnimalAttack, sm: &ScriptManager, chars: &Characters, ctx: &dyn SimContext) -> ScriptResult {
        let types = &chars.sim.body_part_types;
        let (first, max) = (types.index("Hand_L")? as i32, types.max_index() as i32);
        let part = ctx.rand_next_range(first, max);
        if (ctx.rand_next(100) as f32) < self.items.body_part_clothing_defense(sm, part, true, false) {
            self.items.add_hole_from_zombie_attacks(sm, ctx, part as usize, false);
            ctx.event(SimEvent::AddHoleFromZombieAttacks { part, scratch_or_bite: false });
            return Ok(());
        }
        self.items.add_hole(sm, ctx, part as usize, false);
        ctx.event(SimEvent::AddHole { part, all_layers: false });
        for _ in 0..3 {
            self.splat_blood_floor_big(ctx);
        }
        let env = self.injury_env(sm, ctx)?;
        let slot = self.part_slot(chars, part)?;
        let body = &mut self.body_damage.parts[slot];
        if attack.lacerates && ctx.rand_next(6) == 0 {
            body.generate_deep_wound(&env);
        } else if attack.lacerates && ctx.rand_next(3) == 0 {
            body.set_cut(&env, true, false);
        } else if ctx.rand_next(2) == 0 {
            body.set_scratched(&env, true, true);
        }
        let harder = match types.field_of(part) {
            "Head" | "Neck" => 4.0,
            "Torso_Upper" => 2.0,
            _ => 1.0,
        };
        self.body_damage_add_damage(slot, attack.damage * harder)?;
        let pain = self.body_damage.initial_scratch_pain * types.pain_modifier(part);
        self.stats.add(&chars.sim.character_stats.field("PAIN")?, pain);
        // An animal that rams spikes hurts itself.
        let (dx, dy) = (self.vars.x - attack.from.0, self.vars.y - attack.from.1);
        let far = (dx * dx + dy * dy).sqrt().max(1.0e-5);
        let behind = (dx * self.vars.forward_x + dy * self.vars.forward_y) / far > 0.6;
        let spiked = if behind {
            self.items.body_part_is_spiked_behind(sm, part)
        } else {
            self.items.body_part_is_spiked(sm, part)
        };
        if spiked {
            ctx.event(SimEvent::AddBlood { part, scratched: true, bitten: false, all_layers: false });
            ctx.event(SimEvent::SpikePart { chr: attack.attacker, part: types.index("Head")? as i32 });
        }
        Ok(())
    }
}
