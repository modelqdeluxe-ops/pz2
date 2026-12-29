//! Characters and vehicles: being run over, being in a crash, sitting in a
//! car, and the zombie states that go with them (`AttackVehicleState`,
//! `VehicleCollisionState`, `VehicleCollisionMinorStaggerState`,
//! `VehicleCollisionOnGroundState`).

use pz_anim::{AnimEventRecord, AnimationVariableSource};
use pz_scripts::{ScriptManager, ScriptResult};

use super::context::{SimContext, SimEvent};
use super::player::{PlayerEvent, PlayerInput, PlayerUpdate};
use super::state::{State, StateCx, StateId, StateRef};
use super::states::ids;
use super::GameCharacter;

/// A body a vehicle ran into, or is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleHit {
    /// How hard, in squares a second.
    pub speed: f32,
    /// The way the body is thrown.
    pub dir: (f32, f32),
    /// Where the vehicle leaves it: off its side, or under a wheel.
    pub at: (f32, f32),
    /// It was not touching it before.
    pub first: bool,
    /// Who drives.
    pub driver: Option<i32>,
}

/// `calculateDamageFromVehicleImpact(speed)`: ten at 20 squares a second.
fn impact_damage(speed: f32) -> f32 {
    let a = (speed - 2.0) / 18.0;
    if a < 0.0 { 0.0 } else { 10.0 * a * a }
}

/// `calculateDamageFromVehicleRunOver(speed)`.
fn run_over_damage(speed: f32) -> f32 {
    let a = (speed - 0.2) / 9.8;
    if a < 0.0 { 0.0 } else { 0.5 * a * a }
}

/// `PZMath.lerpFunc_EaseInQuad(x)`, in hundredths.
fn chance_in(x: f32) -> i32 {
    ((1.0 - (1.0 - x) * (1.0 - x)) * 100.0) as i32
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// How well who has the wounds heals.
fn healing(env: &super::InjuryEnv<'_>) -> f32 {
    if env.fast_healer {
        0.8
    } else if env.slow_healer {
        1.2
    } else {
        1.0
    }
}

/// `VehicleHitDamageConstants.generateFractureTime(damage)`.
fn fracture_time(ctx: &dyn SimContext, hurt: f32) -> f32 {
    let min = ctx.rand_next_float(10.0, hurt + 10.0);
    let max = ctx.rand_next_float(hurt + 20.0, hurt + 30.0);
    ctx.rand_next_float(min, max)
}

impl<I: 'static> GameCharacter<I> {
    /// Whether a vehicle that touches this character hits it: a corpse to be
    /// is left alone.
    pub fn can_be_hit_by_vehicle(&self) -> bool {
        self.path.vehicle.is_none() && !self.vars.no_clip && !(self.is_dead() && self.is_prone())
    }

    /// `onHitByVehicle(vehicle, speed, hitDir, impactPos)`.
    pub fn on_hit_by_vehicle(&mut self, hit: &VehicleHit, cx: &mut StateCx<'_, I>) {
        let down = self.is_prone() || self.is_getting_up();
        if self.is_zombie() && down {
            self.zombie.fake_dead = false;
        }
        self.vars.attacked_by = hit.driver;
        if let Some(driver) = hit.driver {
            if self.is_zombie() {
                self.set_zombie_target(Some(driver));
            }
            if let Some(d) = cx.world.character_mut(driver) {
                d.vars.use_hand_weapon = None;
            }
        }
        if !down && !self.vars.ragdoll_simulation_active {
            if hit.at != (0.0, 0.0) {
                self.slide_away_to_collision_pos(hit.at.0, hit.at.1, false);
            }
            self.slide_away_from_walls(0.25, false, true, cx);
        }
        let len = (hit.dir.0 * hit.dir.0 + hit.dir.1 * hit.dir.1).sqrt();
        let along = hit.dir.0 * self.vars.forward_x + hit.dir.1 * self.vars.forward_y;
        self.vars.hit_from_behind = len > 3.0e-4 && along / len >= 0.5;
        self.vars.hit_dir_x = hit.dir.0;
        self.vars.hit_dir_y = hit.dir.1;
        self.vars.hit_force = hit.speed * 0.15;
        self.vars.vehicle_collision = true;
        self.harm_of_vehicle(hit, cx);
        if self.is_prone() || self.is_getting_up() {
            self.vars.hit_reaction = "Floor".into();
        } else if self.is_zombie() {
            self.zombie_stance_after_vehicle(hit.speed, cx);
        } else if !self.is_dead() {
            self.stance_after_vehicle(hit.speed, cx);
        }
    }

    /// `onHitByVehicleApplyDamage(vehicle, speed)`: a blow when it comes,
    /// and the weight of the wheels for as long as they are on it.
    fn harm_of_vehicle(&mut self, hit: &VehicleHit, cx: &mut StateCx<'_, I>) {
        if self.is_dead() || self.is_invulnerable(cx.ctx) {
            return;
        }
        let prone = self.is_prone();
        let harm = if prone { run_over_damage(hit.speed) } else { impact_damage(hit.speed) };
        let harm = match (hit.first, prone) {
            (true, _) => harm,
            (false, true) => harm * 0.2 * cx.ctx.multiplier(),
            (false, false) => 0.0,
        };
        if harm <= 1.0e-5 {
            return;
        }
        if self.is_player() {
            self.wounds_of_vehicle(hit.speed, harm, cx);
            return;
        }
        if harm > 0.05 {
            self.blood_from_vehicle(hit.speed, cx.ctx);
        }
        self.apply_damage_checked(cx.ctx, harm);
        if self.is_dead() {
            self.vars.damaged_by_vehicle = true;
            self.kill_by(hit.driver, cx);
            self.vars.damaged_by_vehicle = false;
        }
    }

    /// `addBloodFromVehicleImpact(speed)`.
    pub(crate) fn blood_from_vehicle(&self, speed: f32, ctx: &dyn SimContext) {
        if ctx.rand_next(10) as f32 > speed || ctx.blood_level() <= 1 {
            return;
        }
        let splats = ctx.rand_next_range(4, 10);
        let splats = match ctx.blood_level() {
            2 => splats / 2,
            4 => splats * 2,
            5 => splats * 5,
            _ => splats,
        };
        for _ in 0..splats {
            ctx.event(SimEvent::CharacterSplatBlood { chr: self.id, dist: 2, alpha: 0.3 });
        }
        ctx.event(SimEvent::CharacterSplatBloodFloorBig { chr: self.id });
        ctx.event(SimEvent::BloodSplatterSound { chr: self.id });
        if self.is_zombie() {
            self.gib_from_vehicle(ctx);
        }
    }

    /// `IsoPlayer.applyDamageFromVehicleHit`: two parts of the body or more
    /// are hurt, as much as the sandbox lets a car hurt a player.
    fn wounds_of_vehicle(&mut self, speed: f32, harm: f32, cx: &mut StateCx<'_, I>) {
        let (sm, chars, ctx) = (cx.sm, cx.chars, cx.ctx);
        let harm = harm * ctx.rules().hit_by_a_car_multiplier();
        if harm <= 0.0 {
            return;
        }
        let Ok(env) = self.injury_env(sm, ctx) else { return };
        let types = &chars.sim.body_part_types;
        let index = |name: &str| types.index(name).map(|i| i as i32);
        let (Ok(first), Ok(last), Ok(head), Ok(groin)) = (index("Hand_L"), index("Foot_R"), index("Head"), index("Groin")) else { return };
        for _ in 0..(2.0 + harm * 0.07) as i32 {
            let part = ctx.rand_next_range(first, last + 1);
            let Ok(slot) = self.part_slot(chars, part) else { continue };
            let hurt = ctx.rand_next_float(harm - 15.0, harm).max(5.0) * healing(&env) * ctx.rules().injury_severity_multiplier() * 0.9;
            let body = &mut self.body_damage.parts[slot];
            body.add_damage(hurt);
            if hurt > 40.0 && ctx.rand_next(12) == 0 {
                body.generate_deep_wound(&env);
            }
            if !ctx.bone_fracture() {
                continue;
            }
            if hurt > 10.0 && ctx.rand_next(100) <= 10 {
                body.generate_fracture(ctx, fracture_time(ctx, hurt));
            }
            if hurt > 30.0 && ctx.rand_next(100) <= 80 && part == head {
                body.generate_fracture(ctx, fracture_time(ctx, hurt));
            }
            if hurt > 10.0 && ctx.rand_next(100) <= 60 && part > groin {
                body.generate_fracture(ctx, fracture_time(ctx, hurt + 10.0));
            }
        }
        self.blood_from_vehicle(speed, ctx);
        ctx.event(SimEvent::PlayerGetDamage { kind: "CARHITDAMAGE", amount: harm });
    }

    /// `postHitByVehicleUpdateStance(speed, true)` of a player.
    fn stance_after_vehicle(&mut self, speed: f32, cx: &mut StateCx<'_, I>) {
        let ctx = cx.ctx;
        if !self.vars.knocked_down && speed > 3.5 {
            let a = (speed - 3.5) / 11.0;
            if a > 1.0 || ctx.rand_next(100) <= chance_in(a) {
                self.vars.knocked_down = true;
                if self.is_player() {
                    self.vars.reanimate_timer = 20.0;
                }
            }
        }
        if self.is_player() {
            if self.vars.hit_reaction.is_empty() {
                self.vars.hit_reaction = "HitReaction".into();
            }
            self.state.action_context.report_event(None, "washit");
        }
    }

    /// `postHitByVehicleUpdateStance(speed, true)` of a zombie: one that
    /// is off its balance goes down sooner, and may never get up again.
    fn zombie_stance_after_vehicle(&mut self, speed: f32, cx: &mut StateCx<'_, I>) {
        let ctx = cx.ctx;
        let mut unbalanced = self.zombie.unbalanced_level;
        let a = unbalanced.clamp(0.0, 1.0);
        let staggers_from = lerp(2.0, 0.1, a);
        let (falls_from, falls_at) = (lerp(5.0, 0.1, a), lerp(25.0, 15.0, a));
        if !self.vars.stagger_back {
            let s = speed / staggers_from;
            self.vars.stagger_back = s > 1.0 || ctx.rand_next(100) <= (s * s * 100.0) as i32;
        }
        if self.vars.stagger_back {
            unbalanced = lerp(unbalanced, 1.0, 0.35 * ctx.multiplier()).clamp(0.35, 1.0);
        }
        if !self.vars.knocked_down && speed > falls_from {
            let f = lerp(1.0, 10.0, unbalanced) * (speed - falls_from) / (falls_at - falls_from);
            self.vars.knocked_down = f > 1.0 || ctx.rand_next(100) <= chance_in(f);
        }
        if !self.vars.become_crawler && self.vars.knocked_down && speed > 2.0 {
            let c = (speed - 2.0) / 18.5;
            self.vars.become_crawler = c > 1.0 || ctx.rand_next(100) <= (c * c * 100.0) as i32;
        }
        self.zombie.unbalanced_level = unbalanced;
    }

    /// `addRandomDamageFromCrash(chr, damage)`: one to three parts of the
    /// body are hurt, as much as the vehicle's script lets it, with glass
    /// where windows are broken.
    pub fn crash_injury(&mut self, damage: f32, protection: f32, broken_windows: usize, cx: &mut StateCx<'_, I>) {
        let (sm, chars, ctx) = (cx.sm, cx.chars, cx.ctx);
        if self.is_dead() || self.is_invulnerable(ctx) {
            return;
        }
        let Ok(env) = self.injury_env(sm, ctx) else { return };
        let count = if damage > 70.0 {
            ctx.rand_next_range(2, 4)
        } else if damage > 40.0 {
            ctx.rand_next_range(1, 3)
        } else {
            1
        };
        let types = &chars.sim.body_part_types;
        let index = |name: &str| types.index(name).map(|i| i as i32);
        let (Ok(first), Ok(last), Ok(neck), Ok(groin)) = (index("Hand_L"), index("Foot_R"), index("Neck"), index("Groin")) else { return };
        for _ in 0..count {
            let part = ctx.rand_next_range(first, last + 1);
            let Ok(slot) = self.part_slot(chars, part) else { continue };
            let hurt = ctx.rand_next_float(damage - 15.0, damage).max(5.0)
                * healing(&env)
                * ctx.rules().injury_severity_multiplier()
                * protection
                * 0.9;
            let body = &mut self.body_damage.parts[slot];
            body.add_damage(hurt);
            if hurt > 40.0 && ctx.rand_next(12) == 0 {
                body.generate_deep_wound(&env);
            } else if hurt > 50.0 && ctx.rand_next(10) == 0 && ctx.bone_fracture() {
                if part == neck || part == groin {
                    body.generate_deep_wound(&env);
                } else {
                    body.generate_fracture(ctx, fracture_time(ctx, hurt));
                }
            }
            if hurt > 30.0 && ctx.rand_next((12 - broken_windows.min(11)) as i32) == 0 {
                if let Ok(Some(slot)) = self.set_scratched_window(sm, chars, ctx) {
                    if ctx.rand_next(5) == 0 {
                        let body = &mut self.body_damage.parts[slot];
                        body.generate_deep_wound(&env);
                        body.have_glass = true;
                    }
                }
            }
        }
        ctx.event(SimEvent::PlayerGetDamage { kind: "CARCRASHDAMAGE", amount: damage });
    }

    /// `updateWhileInVehicle()`: sitting still rests, nothing of what feet
    /// do goes on, and who sits looks where the vehicle goes, or where they
    /// aim. Wheel and pedals are the vehicle's
    /// ([`Self::hands_off_the_wheel`]).
    pub(crate) fn update_while_in_vehicle(&mut self, input: &dyn PlayerInput, out: &mut PlayerUpdate, cx: &mut StateCx<'_, I>) -> ScriptResult {
        let (sm, chars, ctx) = (cx.sm, cx.chars, cx.ctx);
        self.environment.looking_while_in_vehicle = false;
        self.vars.fall_time = 0.0;
        self.player.seen_this_frame = false;
        self.player.could_be_seen_this_frame = false;
        self.player.closest_zombie = 1_000_000.0;
        self.player_moving = false;
        self.vars.is_player_moving = false;
        self.running = false;
        self.environment.sprinting = false;
        self.environment.sneaking = false;
        self.player.collidable = false;
        self.path.collidable = false;
        self.update_aiming_delay(sm, chars, ctx);
        self.vars.been_moving_for = (self.vars.been_moving_for - 0.625 * ctx.multiplier()).max(0.0);
        if !self.asleep {
            self.update_endurance_while_sitting(sm, chars, ctx)?;
        }
        // `isAimControlActive()` of somebody in a vehicle.
        let aims = self.player.input.is_aim_key_down(input, self.input_owner());
        self.vars.is_aiming = aims;
        let (fx, fy) = self.environment.vehicle_forward;
        if !aims && (fx, fy) != (0.0, 0.0) && self.is_current_state_id(ids::IDLE) {
            self.set_forward_direction(fx, fy);
        }
        if self.environment.vehicle_window_clear {
            self.attack_while_in_vehicle(aims, input, out, cx)?;
        } else if aims {
            self.environment.looking_while_in_vehicle = true;
            self.set_angle_from_aim_player(cx);
        }
        if self.player.player_index == 0 && self.is_player_aiming() && !self.is_dead() {
            out.events.push(PlayerEvent::HideCursor);
        }
        Ok(())
    }

    /// `attackWhileInVehicle()`: through the window of the seat.
    fn attack_while_in_vehicle(&mut self, aims: bool, input: &dyn PlayerInput, out: &mut PlayerUpdate, cx: &mut StateCx<'_, I>) -> ScriptResult {
        let owner = self.input_owner();
        let aims = aims || self.player.input.force_aim;
        self.vars.is_aiming = aims;
        self.player.is_charging = aims;
        let melee = self.player.input.is_melee_button_down(input, owner) && self.player.authorize_hand_to_hand_action;
        let attacks = !melee && aims && self.player.input.is_attack_button_down(input, owner);
        if !self.player.is_charging && !self.player.is_charging_lt {
            self.vars.charge_time = 0.0;
        }
        if !self.is_player_aiming() || self.vars.banned_attacking || !self.can_attack(cx) {
            return Ok(());
        }
        self.vars.charge_time += cx.ctx.multiplier();
        self.player.use_charge_time = self.vars.charge_time;
        self.vars.melee_pressed = melee;
        self.set_angle_from_aim_player(cx);
        if melee {
            self.vars.do_shove = true;
        }
        if melee || attacks {
            if melee || self.vars.recoil_delay <= 0.0 {
                let charge = self.player.use_charge_time;
                self.attempt_attack(charge, out, cx)?;
            }
            self.player.use_charge_time = 0.0;
            self.vars.charge_time = 0.0;
        }
        Ok(())
    }

    /// The driver of a vehicle that goes back looks behind, unless they aim
    /// or look somewhere else (`LightingJNI.updatePlayer`).
    pub fn looks_behind(&self) -> bool {
        let e = &self.environment;
        self.path.vehicle.is_some() && e.vehicle_driver && e.vehicle_speed_kmh < -1.0 && !self.is_player_aiming() && !e.looking_while_in_vehicle
    }

    /// Whoever aims a long gun does not steer (`haveControl` of
    /// `updateWhileInVehicle()`).
    pub fn hands_off_the_wheel(&self, sm: &ScriptManager) -> bool {
        self.is_player_aiming() && self.weapon_type_of(sm) == super::combat::WeaponType::Firearm
            || self.get_variable_boolean("isLoading")
    }
}

// ---- the zombie's states --------------------------------------------------

macro_rules! state {
    ($name:ident, $get:ident, $id:expr) => {
        pub struct $name;
        impl $name {
            const ID: StateId = $id;
        }
        pub fn $get<I: 'static>() -> StateRef<I> {
            static INSTANCE: $name = $name;
            &INSTANCE
        }
    };
}

state!(AttackVehicleState, attack_vehicle, ids::ATTACK_VEHICLE);
state!(VehicleCollisionState, vehicle_collision, ids::VEHICLE_COLLISION);
state!(VehicleCollisionMinorStaggerState, vehicle_minor_stagger, ids::VEHICLE_COLLISION_MINOR_STAGGER);
state!(VehicleCollisionOnGroundState, vehicle_on_ground, ids::VEHICLE_COLLISION_ON_GROUND);

pub fn all<I: 'static>() -> Vec<StateRef<I>> {
    vec![attack_vehicle(), vehicle_collision(), vehicle_minor_stagger(), vehicle_on_ground()]
}

fn is(e: &AnimEventRecord, name: &str) -> bool {
    e.event.event_name.eq_ignore_ascii_case(name)
}

/// The occupant a zombie wants: its vehicle and seat.
fn prey<I: 'static>(owner: &GameCharacter<I>, cx: &mut StateCx<'_, I>) -> Option<(i32, i16, i32, bool, (f32, f32))> {
    let t = owner.vars.target?;
    let c = cx.world.character_mut(t)?;
    let vehicle = c.path.vehicle?;
    Some((t, vehicle, c.path.vehicle_seat, c.is_dead(), (c.vars.x, c.vars.y)))
}

impl<I: 'static> State<I> for AttackVehicleState {
    fn id(&self) -> StateId {
        Self::ID
    }
    fn is_attacking(&self, _owner: &GameCharacter<I>) -> bool {
        true
    }
    fn execute(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        let Some((t, vehicle, seat, dead, target)) = prey(owner, cx) else { return };
        if dead {
            owner.set_zombie_target(None);
            return;
        }
        let here = (owner.vars.x, owner.vars.y, owner.vars.z);
        if !cx.world.vehicle_attack_view(vehicle, seat, here).adjacent {
            return;
        }
        let settled = match cx.world.vehicle_attack_position(vehicle, seat, target, owner) {
            None => false,
            Some((x, y)) if (x - here.0).abs() > 0.1 || (y - here.1).abs() > 0.1 => {
                // It keeps up with one that moves and is not far.
                let (kmh, far) = cx.world.vehicle_speed_and_distance(vehicle, (here.0, here.1));
                if kmh.abs() > 0.8 && far < 16.0 {
                    return;
                }
                false
            }
            Some(_) => true,
        };
        if settled {
            let (dx, dy) = (target.0 - here.0, target.1 - here.1);
            if dx != 0.0 || dy != 0.0 {
                owner.set_forward_direction(dx, dy);
            }
        } else if owner.zombie.allow_repath_delay <= 0.0 {
            owner.zombie_path_to_character(t, cx);
            owner.zombie.allow_repath_delay = 6.25;
        }
    }
    fn anim_event(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>, e: &AnimEventRecord) {
        let bite = is(e, "AttackCollisionCheck");
        if !bite && !is(e, "ThumpFrame") {
            return;
        }
        let Some((t, vehicle, seat, dead, _)) = prey(owner, cx) else { return };
        if dead {
            return;
        }
        if let Some(c) = cx.world.character_mut(t) {
            if c.asleep {
                c.force_awake();
            }
        }
        if bite {
            if let Err(e) = super::states::zombie::damage_target(owner, t, "", cx) {
                cx.record_state_error(e.into());
            }
            return;
        }
        let (window, place) = cx.world.vehicle_attack(vehicle, seat, (owner.vars.x, owner.vars.y), owner.zombie.strength);
        let (sound, flag) = if window { ("ZombieThumpVehicleWindow", 3) } else { ("ZombieThumpVehicle", 1) };
        owner.zombie.thump_flag = flag;
        cx.ctx.event(SimEvent::ObstacleSound {
            name: sound.into(),
            parameter: "VehicleHitLocation",
            value: place as f32,
            movement_speed: false,
        });
    }
}

/// `getMaxStaggerTime(owner)` and `getMaxReactTime(owner)`: a tenth of a
/// second or two, `rate` per unit of force.
fn react_time<I: 'static>(owner: &GameCharacter<I>, rate: f32, ctx: &dyn SimContext) -> f32 {
    let seconds = (rate * owner.vars.hit_force * owner.vars.stagger_time_mod).clamp(0.1, 0.2);
    seconds * 0.8 * ctx.multiplier_bias() * 60.0
}

/// While the vehicle keeps pushing, a softer push may shorten the wait.
fn keeps_reacting<I: 'static>(owner: &mut GameCharacter<I>, rate: f32, ctx: &dyn SimContext) {
    if owner.vars.vehicle_collision {
        owner.vars.state_event_delay_timer = owner.vars.state_event_delay_timer.min(react_time(owner, rate, ctx));
    }
}

impl<I: 'static> State<I> for VehicleCollisionState {
    fn id(&self) -> StateId {
        Self::ID
    }
    fn enter(&self, owner: &mut GameCharacter<I>, _cx: &mut StateCx<'_, I>) {
        owner.vars.state_event_delay_timer = 0.0;
    }
}

impl<I: 'static> State<I> for VehicleCollisionMinorStaggerState {
    fn id(&self) -> StateId {
        Self::ID
    }
    fn enter(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        owner.vars.state_event_delay_timer = react_time(owner, 3.0, cx.ctx);
    }
    fn execute(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        keeps_reacting(owner, 3.0, cx.ctx);
    }
}

impl<I: 'static> State<I> for VehicleCollisionOnGroundState {
    fn id(&self) -> StateId {
        Self::ID
    }
    fn enter(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        owner.vars.state_event_delay_timer = react_time(owner, 2.0, cx.ctx);
    }
    fn execute(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        keeps_reacting(owner, 2.0, cx.ctx);
    }
}
