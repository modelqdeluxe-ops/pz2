//! `SwipeStatePlayer` and the melee part of
//! `CombatManager.attackCollisionCheck`. Who is hit is chosen in
//! [`crate::character::player::targets`]; shots are in
//! [`crate::character::firearm`].

use pz_anim::{AnimEventKind, AnimEventRecord, AnimationVariableSource};
use pz_inventory::InventoryItem;
use pz_scripts::ScriptResult;

use super::ids;
use super::stagger_back::parse_boolean;
use crate::character::combat::{WeaponStats, WeaponType};
use crate::character::firearm::FirearmStats;
use crate::character::state::cx::{ObjectBlow, VehicleInReach, VehicleStrike, WindowInReach};
use crate::character::state::{Param, State, StateCx, StateId, StateRef, SyncFlags};
use crate::character::{GameCharacter, SimEvent};

pub const ID: StateId = ids::SWIPE_STATE_PLAYER;

/// `LOWER_CONDITION`, `ATTACKED`.
pub const LOWER_CONDITION: Param<bool> = Param::new(ID, "lower_condition", || false);
pub const ATTACKED: Param<bool> = Param::new(ID, "attacked", || true);

pub struct SwipeStatePlayer;

static INSTANCE: SwipeStatePlayer = SwipeStatePlayer;

/// `SwipeStatePlayer.instance()`.
pub fn instance<I: 'static>() -> StateRef<I> {
    &INSTANCE
}

/// `HitInfo` for a character target.
#[derive(Clone, Debug, PartialEq)]
pub struct HitInfo {
    /// The character struck, or [`NOBODY`].
    pub target: i32,
    /// The vehicle struck instead of a character.
    pub vehicle: Option<i16>,
    pub dot: f32,
    pub dist_sq: f32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// `chance` (melee: 100).
    pub chance: i32,
    /// The shut window the blow breaks on its way, or the one it is for when
    /// it is for nothing else.
    pub window: Option<pz_pathfind::mover::ObjectRef>,
}

/// The target of a blow that is not for a character.
pub const NOBODY: i32 = i32::MIN;

impl HitInfo {
    /// A vehicle as the target.
    pub(crate) fn on_vehicle(v: &VehicleInReach, dot: f32, dist_sq: f32, window: Option<pz_pathfind::mover::ObjectRef>) -> HitInfo {
        HitInfo { target: NOBODY, vehicle: Some(v.id), dot, dist_sq, x: v.at[0], y: v.at[1], z: v.at[2], chance: 100, window }
    }

    /// A window as the target.
    pub(crate) fn on_window(w: &WindowInReach) -> HitInfo {
        HitInfo { target: NOBODY, vehicle: None, dot: 1.0, dist_sq: w.dist_sq, x: w.at[0], y: w.at[1], z: w.at[2], chance: 0, window: Some(w.window) }
    }
}

/// `AttackVars` (melee part).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AttackVars {
    /// The weapon's item id; `None` is the bare hands.
    pub weapon: Option<i32>,
    pub aim_at_floor: bool,
    pub close_kill: bool,
    pub do_shove: bool,
    pub use_charge_delta: f32,
    pub recoil_delay: i32,
    pub target_on_ground: Option<i32>,
    pub target_standing: Option<i32>,
    pub target_distance: f32,
    pub targets_standing: Vec<HitInfo>,
    pub targets_prone: Vec<HitInfo>,
}

/// The bare hands of a character that was not given any
/// (`IsoLivingCharacter.bareHands` is `Base.BareHands`, whose reach and
/// angle are data): [`GameCharacter::bare_hands_weapon`] reads its own.
pub(crate) fn bare_hands_stats() -> WeaponStats {
    WeaponStats {
        id: -1,
        item_type: "BareHands".into(),
        bare_hands: true,
        min_damage: 0.0,
        max_damage: 0.0,
        max_range: 0.8,
        min_angle: 0.65,
        max_angle: 1.0,
        max_hit_count: 1,
        splat_number: 1,
        weapon_length: 0.4,
        use_endurance: true,
        categories: vec![],
        ..WeaponStats::default()
    }
}

/// `ParameterMeleeHitSurface.Material`: what a blow lands on.
const SURFACE_BODY: f32 = 1.0;
const SURFACE_HEAD: f32 = 4.0;

/// `getZombieHitSound()`, or `getHitFloorSound()` for a blow at somebody
/// lying there.
fn blow_sound(sm: &pz_scripts::ScriptManager, weapon: &InventoryItem, at_floor: bool) -> Option<String> {
    let script = crate::character::items::script_item(sm, weapon)?;
    let script = script.borrow();
    let floor = if at_floor { script.hit_floor_sound.clone() } else { None };
    floor.or_else(|| script.hit_sound.clone())
}

/// What a blow at somebody on the floor lands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FloorBlow {
    Head,
    Body,
    Legs,
}

impl<I: 'static> GameCharacter<I> {
    /// The attack weapon (`attackVars.getWeapon`): the primary hand
    /// weapon, else the bare hands.
    pub fn attack_weapon(&self, sm: &pz_scripts::ScriptManager) -> (WeaponStats, Option<InventoryItem>) {
        if let Some(id) = self.attack_vars.weapon {
            if let Some(item) = self.items.item(id) {
                let item = &*item.borrow();
                if let Some(w) = WeaponStats::of(sm, item) {
                    return (w, Some(item.clone()));
                }
            }
        }
        self.bare_hands_weapon(sm)
    }

    /// `bareHands`: what a shove, a stomp and a punch hit with.
    pub fn bare_hands_weapon(&self, sm: &pz_scripts::ScriptManager) -> (WeaponStats, Option<InventoryItem>) {
        let stats = self.bare_hands.as_ref().and_then(|item| WeaponStats::of(sm, item));
        // By id it is nobody's hand item.
        let stats = stats.map(|w| WeaponStats { id: -1, bare_hands: true, ..w });
        (stats.unwrap_or_else(bare_hands_stats), self.bare_hands.clone())
    }

    /// `getDotWithForwardDirection(x, y)`.
    pub fn dot_with_forward_direction(&self, x: f32, y: f32) -> f32 {
        let dx = x - self.vars.x;
        let dy = y - self.vars.y;
        let len = ((dx * dx + dy * dy) as f64).sqrt() as f32;
        let (vx, vy) = if len == 0.0 { (dx, dy) } else { (dx / len, dy / len) };
        let (fx, fy) = self.look_vector();
        vx * fx + vy * fy
    }

    /// `CombatManager.attackCollisionCheck(owner, weapon, swipeState,
    /// NONE)` for melee weapons and shoves.
    pub fn attack_collision_check(&mut self, cx: &mut StateCx<'_, I>) -> ScriptResult {
        let (sm, chars) = (cx.sm, cx.chars);
        // `getWeapon(owner)`: the weapon in use; a ranged one takes the
        // firearm path.
        if let Some(item) = self.vars.use_hand_weapon.and_then(|id| self.items.item(id)).map(|i| i.borrow().clone()) {
            if item.is_ranged() {
                return self.ranged_attack_collision_check(cx, &item);
            }
        }
        if self.vars.performing_shove_animation {
            self.vars.do_shove = true;
        }
        // `getWeapon(owner)` is `getAttackingWeapon()`, and
        // `getAttackVars().setWeapon(weapon)`: `postupdate` cleared the
        // attack vars after `enter` filled them.
        let (w, weapon_item) = self.attacking_weapon(sm);
        self.attack_vars.weapon = if w.bare_hands { None } else { Some(w.id) };
        cx.ctx.event(SimEvent::WeaponSwingHitPoint);
        let ignore_damage = self.vars.do_shove && !self.vars.shove_stomp_anim;
        self.attack_vars.aim_at_floor = self.vars.aim_at_floor;
        self.attack_vars.do_shove = self.vars.do_shove || self.vars.performing_shove_animation;
        let hits = self.melee_hit_list(cx);
        let hit_count = hits.len() as i32;
        if !cx.ctx.is_client() {
            self.process_weapon_endurance(sm, chars, &w)?;
            self.add_combat_muscle_strain(sm, chars, cx.ctx, weapon_item.as_ref(), hit_count, 1.0);
        }
        self.vars.last_hit_count = hit_count;
        let mut split = 1;
        let mut process_condition_loss = false;
        // `ignoreTreeWindowHit`: somebody took the blow.
        let mut somebody = false;
        let types = &chars.sim.body_part_types;
        for h in &hits {
            if h.target == NOBODY && h.vehicle.is_none() {
                self.strike_window_alone(cx, &w, weapon_item.as_ref(), h);
                continue;
            }
            if let Some(window) = h.window {
                cx.world.smash_window_ahead(window);
            }
            let hit = cx.ctx.rand_next(100) <= h.chance;
            if !hit {
                continue;
            }
            if let Some(vehicle) = h.vehicle {
                let distance = ((h.x - self.vars.x).powi(2) + (h.y - self.vars.y).powi(2)).sqrt();
                let (damage, _) = self.melee_damage_split(sm, chars, cx.ctx, &w, split, distance)?;
                self.blow_noises(cx.ctx);
                if self.strike_vehicle(cx, &w, weapon_item.as_ref(), vehicle, damage, None)? {
                    process_condition_loss = true;
                }
                break;
            }
            let Some(t) = cx.world.character_mut(h.target) else { continue };
            let (tx, ty) = (t.vars.x, t.vars.y);
            let at = [tx, ty, t.vars.z];
            let target_is_zombie = t.is_zombie();
            let distance = {
                let dx = tx - self.vars.x;
                let dy = ty - self.vars.y;
                ((dx * dx + dy * dy) as f64).sqrt() as f32
            };
            let (mut hit_head, mut hit_legs) = (0, false);
            if self.vars.aim_at_floor && !w.ranged {
                match self.floor_blow(cx, h.target, at, w.weapon_length) {
                    Some(FloorBlow::Head) => {
                        if let Some(t) = cx.world.take_character(h.target) {
                            self.splash(cx.ctx, &t, w.splat_number);
                            self.splash(cx.ctx, &t, w.splat_number);
                            cx.world.put_character(t);
                        }
                        hit_head = cx.ctx.rand_next_range(0, 3) + 1;
                    }
                    Some(FloorBlow::Body) => {}
                    Some(FloorBlow::Legs) => hit_legs = true,
                    None => continue,
                }
            }
            if target_is_zombie {
                let t = cx.world.character_mut(h.target).expect("present above");
                if t.is_current_state_id(ids::ZOMBIE_ON_GROUND) {
                    t.vars.reanimate_timer += cx.ctx.rand_next(10) as f32;
                } else if t.is_current_state_id(ids::ZOMBIE_GET_UP) {
                    super::zombie::start_reanimate_timer(t, cx.ctx);
                }
            }
            let (mut damage_split, mut range_del) = self.melee_damage_split(sm, chars, cx.ctx, &w, split, distance)?;
            split += 1;
            self.vars.knockback_attack_mod = 1.0;
            if self.get_variable_string("ZombieHitReaction") == "KnifeDeath" {
                range_del *= 1000.0;
                self.vars.knockback_attack_mod = 0.0;
                self.add_world_sound_unless_invisible(cx.ctx, 4, 4, false);
                self.attack_vars.close_kill = true;
            } else {
                self.attack_vars.close_kill = false;
                self.blow_noises(cx.ctx);
            }
            let close_kill = self.attack_vars.close_kill;
            let behind = {
                let t = cx.world.character_mut(h.target).expect("present above");
                t.vars.close_killed = close_kill;
                t.vars.hit_from_angle = h.dot;
                (t.vars.x, t.vars.y, (t.vars.forward_x, t.vars.forward_y))
            };
            if target_is_zombie {
                let is_behind = self.is_behind(behind.0, behind.1, behind.2);
                let t = cx.world.character_mut(h.target).expect("present above");
                t.vars.hit_from_behind = is_behind;
                t.vars.player_attack_position = Some(t.test_dot_side(self.vars.x, self.vars.y).name().to_string());
                t.vars.hit_head_while_on_floor = hit_head;
                t.vars.hit_legs_while_on_floor = hit_legs;
                process_condition_loss = true;
            }
            if w.is_melee() {
                let head = types.index("Head")? as i32;
                let neck = types.index("Neck")? as i32;
                let part = if hit_head > 0 {
                    cx.ctx.rand_next_range(head, neck + 1)
                } else if hit_legs {
                    cx.ctx.rand_next_range(types.index("Groin")? as i32, types.index("Foot_R")? as i32 + 1)
                } else {
                    cx.ctx.rand_next_range(types.index("Hand_L")? as i32, neck + 1)
                };
                let t = cx.world.character_mut(h.target).expect("present above");
                damage_split = t.melee_hit_location_damage(sm, cx.ctx, &w, part, hit_head, hit_legs, damage_split);
                if !cx.ctx.is_client() {
                    if hit_head > 0 {
                        use crate::character::items::blood_part::{HEAD, TORSO_UPPER, UPPER_ARM_L, UPPER_ARM_R};
                        for part in [HEAD, TORSO_UPPER, UPPER_ARM_L, UPPER_ARM_R] {
                            let head = part == HEAD;
                            cx.ctx.event(SimEvent::CharacterAddBlood { chr: h.target, part: part as i32, scratched: true, bitten: head, all_layers: head });
                        }
                    }
                    if let Some(mut t) = cx.world.take_character(h.target) {
                        self.spiked_armour(sm, chars, cx.ctx, &t, part)?;
                        t.helmet_fall(hit_head > 0, cx);
                        if target_is_zombie {
                            self.knife_death(sm, chars, cx.ctx, &mut t)?;
                        }
                        cx.world.put_character(t);
                    }
                }
            }
            let Some(item) = weapon_item.as_ref() else { continue };
            let Some(mut target) = cx.world.take_character(h.target) else { continue };
            let damage = target.hit(item, self, damage_split, ignore_damage, range_del, cx);
            if let Some(sound) = blow_sound(sm, item, self.attack_vars.aim_at_floor) {
                // `setMeleeHitSurface`: the head or the body.
                let head = hit_head > 0 || target.vars.last_hit_part == types.index("Head")? as i32;
                cx.ctx.event(SimEvent::ObstacleSound {
                    name: sound,
                    parameter: "MeleeHitSurface",
                    value: if head { SURFACE_HEAD } else { SURFACE_BODY },
                    movement_speed: false,
                });
            }
            let (health, close_killed, dead) = (target.health, target.vars.close_killed, target.is_dead());
            let blow = !self.vars.do_shove || self.vars.aim_at_floor;
            if blow && distance * distance < 2.0 && (self.vars.z - target.vars.z).abs() < 0.5 {
                cx.ctx.event(SimEvent::AddBlood { part: -1, scratched: false, bitten: false, all_layers: false });
            }
            if blow && !dead && !target.is_player() {
                self.splash(cx.ctx, &target, w.splat_number);
            }
            cx.world.put_character(target);
            let damage = damage?;
            self.apply_melee_endurance_loss(sm, chars, &w, health, close_killed, damage)?;
            cx.ctx.event(SimEvent::WeaponHitXp { target: h.target, damage: damage_split });
            process_condition_loss = true;
            somebody = true;
            self.process_maintenance_check(cx, &w, false)?;
            if dead {
                self.stats.remove(&chars.sim.character_stats.field("STRESS")?, 0.02);
            }
        }
        if !somebody && self.swing_at_what_is_ahead(cx, &w, weapon_item.as_ref())? {
            process_condition_loss = true;
        }
        let process = self.check_for_condition_loss(&w, process_condition_loss);
        LOWER_CONDITION.set(&mut self.state.params, process);
        ATTACKED.set(&mut self.state.params, true);
        Ok(())
    }

    /// How far a blow is heard.
    pub(crate) fn blow_noises(&self, ctx: &dyn crate::SimContext) {
        self.add_world_sound_unless_invisible(ctx, 8, 8, false);
        if ctx.rand_next(3) == 0 || (self.vars.aim_at_floor && self.vars.do_shove) {
            self.add_world_sound_unless_invisible(ctx, 10, 10, false);
        } else if ctx.rand_next(7) == 0 {
            self.add_world_sound_unless_invisible(ctx, 16, 16, false);
        }
    }

    /// What the weapon does to what is not a character, in these hands.
    fn object_blow(&self, sm: &pz_scripts::ScriptManager, chars: &crate::Characters, w: &WeaponStats, item: &InventoryItem) -> ObjectBlow {
        let mut blow = ObjectBlow::of(sm, item);
        blow.bare_hands = w.bare_hands;
        blow.pierces = self.goes_between_boards(sm, w, Some(item));
        blow.on_doors = ObjectBlow::strength_on_doors(self.perk_level(chars.perks.constant("Strength").as_ref()));
        if w.is_of_category(sm, "AXE") && self.has_trait(sm, "AXEMAN").unwrap_or(false) {
            blow.tree_damage = (blow.tree_damage as f32 * 1.5) as i32;
        }
        blow
    }

    /// `processIsoBarricade`, `processIsoWindow` and
    /// `processIsoBarricadeOpposite`: a blow for a window and nobody else.
    pub(crate) fn strike_window_alone(&mut self, cx: &mut StateCx<'_, I>, w: &WeaponStats, item: Option<&InventoryItem>, h: &HitInfo) {
        let (Some(window), Some(item)) = (h.window, item) else { return };
        let blow = self.object_blow(cx.sm, cx.chars, w, item);
        cx.world.strike_window(self, window, &blow);
    }

    /// `hitVehicle.processHit(owner, weapon, damage)` and what it costs the
    /// weapon. `false` when no part of the vehicle took it.
    pub(crate) fn strike_vehicle(
        &mut self,
        cx: &mut StateCx<'_, I>,
        w: &WeaponStats,
        item: Option<&InventoryItem>,
        vehicle: i16,
        damage: f32,
        shot: Option<([f32; 3], [f32; 3])>,
    ) -> ScriptResult<bool> {
        let door_damage = item.map_or(0, |item| ObjectBlow::of(cx.sm, item).door_damage);
        let from = [self.vars.x, self.vars.y, self.vars.z];
        let Some(struck) = cx.world.strike_vehicle(vehicle, &VehicleStrike { from, damage, door_damage, shot }) else { return Ok(false) };
        cx.ctx.event(SimEvent::ObstacleSound {
            name: struck.sound().into(),
            parameter: "VehicleHitLocation",
            value: struck.side as f32,
            movement_speed: false,
        });
        self.process_maintenance_check(cx, w, false)?;
        Ok(true)
    }

    /// `processTreeHit` and `CheckObjectHit(owner, weapon)`: nobody was in
    /// the way of the blow. Whether it landed on anything.
    pub(crate) fn swing_at_what_is_ahead(&mut self, cx: &mut StateCx<'_, I>, w: &WeaponStats, item: Option<&InventoryItem>) -> ScriptResult<bool> {
        let Some(item) = item.filter(|_| !self.vars.aim_at_floor) else { return Ok(false) };
        let blow = self.object_blow(cx.sm, cx.chars, w, item);
        let landed = cx.world.swing_at_objects(self, &blow);
        for (name, value) in &landed.sounds {
            cx.ctx.event(SimEvent::ObstacleSound { name: name.clone(), parameter: "MeleeHitSurface", value: *value, movement_speed: false });
        }
        if !landed.on_something() {
            return Ok(false);
        }
        if landed.doors > 0 {
            let fitness = self.perk_level(cx.chars.perks.constant("Fitness").as_ref());
            let effort = ObjectBlow::effort_on_doors(fitness) * landed.doors as f32 * cx.ctx.thirty_fps_multiplier();
            let effort = if self.has_trait(cx.sm, "JOGGER").unwrap_or(false) { effort * 0.9 } else { effort };
            self.stats.remove(&cx.chars.sim.character_stats.field("ENDURANCE")?, effort);
        }
        if landed.tree {
            if !landed.object {
                self.process_maintenance_check(cx, w, true)?;
                cx.ctx.event(SimEvent::WeaponHitTree);
            }
            if let Some(weapon) = self.items.item(w.id) {
                let skill = self.weapon_level(cx.sm, cx.chars);
                let multiplier = if crate::character::items::has_tag(cx.sm, item, "CHOP_TREE") { 2.0 } else { 1.0 };
                cx.ctx.event(SimEvent::WeaponWear { weapon, skill, multiplier, care: true });
            }
        }
        if landed.object {
            self.process_maintenance_check(cx, w, false)?;
        }
        Ok(true)
    }

    /// `getHitData`'s bone checks for a blow at somebody on the floor: what
    /// it lands on, `None` when it misses. Without a model the body is hit.
    fn floor_blow(&self, cx: &StateCx<'_, I>, target: i32, at: [f32; 3], weapon_length: f32) -> Option<FloorBlow> {
        let length = if self.vars.aim_at_floor && self.vars.do_shove { 0.3 } else { weapon_length + 0.5 };
        if cx.world.bone_position(target, at, "Bip01_Head").is_none() {
            return Some(FloorBlow::Body);
        }
        let reaches = |bone: &str, near: f32| {
            cx.world.bone_position(target, at, bone).is_some_and(|at| {
                (1..=10).any(|step| {
                    let along = length * step as f32 / 10.0;
                    let dx = at[0] - (self.vars.x + self.vars.forward_x * along);
                    let dy = at[1] - (self.vars.y + self.vars.forward_y * along);
                    (dx * dx + dy * dy).sqrt() < near
                })
            })
        };
        if reaches("Bip01_Head", 0.28) {
            Some(FloorBlow::Head)
        } else if reaches("Bip01_Spine", 0.28) {
            Some(FloorBlow::Body)
        } else {
            [("Bip01_L_Calf", 0.13), ("Bip01_R_Calf", 0.13), ("Bip01_L_Foot", 0.23), ("Bip01_R_Foot", 0.23)]
                .iter()
                .any(|(bone, near)| reaches(bone, *near))
                .then_some(FloorBlow::Legs)
        }
    }

    /// `CombatManager.resolveSpikedArmorDamage(owner, weapon, target,
    /// part)`: a shove, a stomp or a knife against spikes hurts who gives
    /// it.
    fn spiked_armour(&self, sm: &pz_scripts::ScriptManager, chars: &crate::Characters, ctx: &dyn crate::SimContext, target: &GameCharacter<I>, part: i32) -> ScriptResult {
        let shove = self.vars.do_shove;
        if !shove && self.weapon_type_of(sm) != WeaponType::Knife {
            return Ok(());
        }
        let floor = self.vars.aim_at_floor;
        let behind = if floor {
            target.environment.fall_on_front
        } else {
            self.is_behind(target.vars.x, target.vars.y, (target.vars.forward_x, target.vars.forward_y))
        };
        let spiked = if behind { target.items.body_part_is_spiked_behind(sm, part) } else { target.items.body_part_is_spiked(sm, part) };
        if !spiked {
            return Ok(());
        }
        let bare = |item: Option<pz_inventory::shared::ItemRef>| item.map_or(true, |i| crate::character::items::is_hand_weapon(&i.borrow()));
        let hurt: &[&str] = if floor && shove {
            &["Foot_R"]
        } else {
            match (bare(self.items.primary_hand_item()), shove && bare(self.items.secondary_hand_item())) {
                (true, true) => &["Hand_R", "Hand_L"],
                (true, false) => &["Hand_R"],
                (false, true) => &["Hand_L"],
                (false, false) => &[],
            }
        };
        for name in hurt {
            ctx.event(SimEvent::CharacterAddBlood { chr: target.id, part, scratched: true, bitten: false, all_layers: false });
            ctx.event(SimEvent::SpikePart { chr: self.id, part: chars.sim.body_part_types.index(name)? as i32 });
        }
        Ok(())
    }

    /// `CombatManager.applyKnifeDeathEffect(owner, zombie)`: the knife may
    /// stay stuck in the jaw.
    fn knife_death(&mut self, sm: &pz_scripts::ScriptManager, chars: &crate::Characters, ctx: &dyn crate::SimContext, zombie: &mut GameCharacter<I>) -> ScriptResult {
        if self.get_variable_string("ZombieHitReaction") != "KnifeDeath" || ctx.is_tutorial() || zombie.is_puppet() {
            return Ok(());
        }
        let base = if zombie.is_current_state_id(ids::ATTACK) { 3 } else { 8 };
        let skill = self.perk_level(chars.perks.constant("SmallBlade").as_ref()) + 1;
        if crate::character::body_part::next_bool(ctx, base + skill * 2) {
            if let Some(knife) = self.items.primary_hand_item() {
                let id = knife.borrow().id;
                self.remove_from_hands(sm, id);
                pz_inventory::shared::remove_item(&self.items.inventory, &knife);
                let knife = knife.borrow().clone();
                zombie.set_attached_item(Some("JawStab"), knife, chars)?;
                zombie.zombie.jaw_stab_attach = true;
            }
        }
        zombie.zombie.knife_death = true;
        Ok(())
    }

    /// `CombatManager.processMaintenanceCheck(owner, weapon, target)`.
    fn process_maintenance_check(&mut self, cx: &mut StateCx<'_, I>, w: &WeaponStats, tree: bool) -> ScriptResult {
        if !self.is_actually_attacking_with_melee_weapon(cx.sm) || cx.ctx.is_client() {
            return Ok(());
        }
        // Wood is kinder to an axe.
        let wears = !tree || {
            let axe = if w.is_of_category(cx.sm, "AXE") { 2 } else { 1 };
            let care = self.perk_level(cx.chars.perks.constant("Maintenance").as_ref()) + self.weapon_level(cx.sm, cx.chars) / 2;
            cx.ctx.rand_next(w.condition_lower_chance * axe + care) == 0
        };
        if let Some(weapon) = self.items.item(w.id).filter(|_| wears) {
            let multiplier = if self.vars.attack_type.eq_ignore_ascii_case("charge") { 1.0 / 1.5 } else { 1.0 };
            cx.ctx.event(SimEvent::WeaponWear { weapon, skill: 0, multiplier, care: true });
        }
        let next_bool = |n| crate::character::body_part::next_bool(cx.ctx, n);
        if next_bool(2) && !(self.vars.aim_at_floor && self.vars.do_shove) {
            if w.two_hand && !self.is_item_in_both_hands(w.id) && next_bool(3) {
                return Ok(());
            }
            if !self.vars.do_shove {
                let mut amount = 2.0f32;
                if w.condition_lower_chance > 10 {
                    amount = amount * 10.0 / w.condition_lower_chance as f32;
                }
                self.add_xp(cx.sm, cx.chars, cx.chars.perks.constant("Maintenance").as_ref(), amount, cx.ctx)?;
            }
        }
        Ok(())
    }

    /// `isActuallyAttackingWithMeleeWeapon()`.
    pub fn is_actually_attacking_with_melee_weapon(&self, sm: &pz_scripts::ScriptManager) -> bool {
        let Some(w) = self.items.primary_hand_item().and_then(|i| WeaponStats::of(sm, &i.borrow())) else { return false };
        if self.attack_vars.weapon.is_none() || w.bare_hands || w.ranged {
            return false;
        }
        !self.vars.do_shove
    }
}

impl<I: 'static> State<I> for SwipeStatePlayer {
    fn id(&self) -> StateId {
        ID
    }
    fn sync_flags(&self) -> SyncFlags {
        SyncFlags::new(true, false, false, true)
    }

    fn enter(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        if owner.vars.hit_reaction == "HitReaction" {
            owner.clear_variable("HitReaction");
        }
        owner.vars.initiate_attack = false;
        LOWER_CONDITION.set(&mut owner.state.params, false);
        ATTACKED.set(&mut owner.state.params, false);
        owner.calculate_attack_vars(cx);
        // doAttack.
        owner.vars.use_charge_delta = 2.0f32.min(90.0) / 25.0;
        let primary = owner.items.primary_hand_item().filter(|i| crate::character::items::is_hand_weapon(&i.borrow())).map(|i| i.borrow().id);
        let attack_item = if owner.attack_vars.do_shove { None } else { primary };
        // `bareHands` is a HandWeapon too: the weapon in use is cleared to
        // it (by id: `None`).
        owner.set_use_hand_weapon(attack_item);
        owner.vars.recoil_delay = owner.attack_vars.recoil_delay as f32;
        if let Some(f) = attack_item.and_then(|id| owner.items.item(id)).and_then(|i| FirearmStats::of(cx.sm, &i.borrow())) {
            owner.set_aiming_delay_after_shot(cx.chars, &f);
        } else if owner.bare_hands.is_some() {
            // `setAimingDelay(player, bareHands)`: no recoil, no aiming time.
            let max = owner.items.primary_hand_item().filter(|i| crate::character::items::is_hand_weapon(&i.borrow())).map_or(0.0, |i| {
                FirearmStats::of(cx.sm, &i.borrow()).map_or(0.0, |f| f.aiming_time as f32)
            });
            owner.vars.aiming_delay = crate::character::firearm::hit_chance::clamp(owner.vars.aiming_delay, 0.0, max);
        }
        if let Some(f) = attack_item.and_then(|id| owner.items.item(id)).and_then(|i| FirearmStats::of(cx.sm, &i.borrow())) {
            if !owner.vars.remote {
                owner.vars.recoil_var_y = 0.0;
                let recoil = f.recoil_delay as f32;
                let current = owner.firearm_recoil_delay(cx.chars, &f) as f32;
                owner.vars.recoil_var_x = if current < recoil && recoil != 0.0 { 1.0 - current / recoil } else { 0.0 };
            }
            if f.fire_mode.as_deref() == Some("Auto") {
                let rate = owner.items.item(f.id).and_then(|i| i.borrow().weapon_data().map(|d| d.cyclic_rate_multiplier)).unwrap_or(0.0);
                owner.set_variable_float("autoShootSpeed", if rate > 0.0 { rate } else { 1.0 });
                owner.set_variable_float("autoShootVarY", 0.0);
                owner.set_variable_float("autoShootVarX", 1.0);
            } else {
                let v = 0.8 + (1.0 - owner.firearm_recoil_delay(cx.chars, &f) as f32 / f.recoil_delay as f32);
                owner.set_variable_float("singleShootSpeed", 0.5f32.max(v));
            }
        }
        owner.set_variable_bool("ShotDone", false);
        owner.vars.performing_shove_animation = false;
        owner.vars.performing_grapple_grab_animation = false;
        let aim_at_floor_anim = owner.attack_vars.aim_at_floor;
        let mut stomp = false;
        cx.ctx.event(SimEvent::WeaponSwing);
        if cx.ctx.trigger_hook("WeaponSwing") {
            cx.ctx.event(SimEvent::LuaHook { name: "WeaponSwing", target: None, damage: 0.0 });
            owner.revert_to_previous_state(instance(), cx);
        }
        cx.ctx.event(SimEvent::StopAllActionQueue);
        let was_shove = owner.vars.do_shove;
        owner.vars.aim_at_floor = owner.attack_vars.aim_at_floor;
        owner.vars.do_shove = owner.attack_vars.do_shove;
        owner.vars.use_charge_delta = owner.attack_vars.use_charge_delta;
        owner.vars.target_on_ground = owner.attack_vars.target_on_ground;
        let (w, _) = owner.attack_weapon(cx.sm);
        if !owner.vars.do_shove && !was_shove && !w.ranged {
            owner.clear_variable("PlayedSwingSound");
        } else if owner.vars.do_shove || was_shove {
            stomp = owner.vars.target_on_ground.is_some() && owner.attack_vars.target_distance < 0.6;
            stomp = stomp && !owner.is_stomping_disabled(true, cx);
            cx.ctx.event(SimEvent::PlaySound(if stomp { "AttackStomp" } else { "AttackShove" }.into()));
        }
        owner.clear_variable("PistolWhipAnim");
        owner.vars.shove_stomp_anim = stomp;
        owner.set_variable_bool("AimFloorAnim", aim_at_floor_anim);
    }

    fn execute(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        if !owner.is_dragging_corpse() {
            cx.ctx.event(SimEvent::StopAllActionQueue);
        }
    }

    fn anim_event(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>, e: &AnimEventRecord) {
        let name = e.event.event_name.as_str();
        let is = |n: &str| name.eq_ignore_ascii_case(n);
        let b = parse_boolean(e.event.parameter_value.as_deref());
        if is("ActiveAnimFinishing") || is("NonLoopedAnimFadeOut") {
            if LOWER_CONDITION.get(&mut owner.state.params) {
                LOWER_CONDITION.set(&mut owner.state.params, false);
                // WeaponLowerConditionEvent: the music intensity event.
            }
        } else if is("AttackAnim") {
            owner.vars.performing_attack_animation = b;
        } else if is("BlockTurn") {
            owner.vars.ignore_movement = b;
        } else if is("ShoveAnim") {
            owner.vars.performing_shove_animation = b;
        } else if is("StompAnim") {
            owner.vars.performing_stomp_animation = b;
        } else if is("GrappleGrabAnim") {
            owner.vars.performing_grapple_grab_animation = b;
        } else if is("AttackCollisionCheck") {
            if !ATTACKED.get(&mut owner.state.params) && owner.is_local_player(cx.ctx) {
                if let Err(err) = owner.attack_collision_check(cx) {
                    cx.ctx.event(SimEvent::Error(err.to_string()));
                }
            }
        } else if is("BlockMovement") {
            if cx.ctx.attack_block_movements() {
                owner.set_variable_bool("SlowingMovement", b);
            }
        } else if is("WeaponEmptyCheck") {
            if let Some(s) = owner.vars.click_sound.clone() {
                if owner.is_local_player(cx.ctx) {
                    cx.ctx.event(SimEvent::PlaySound(s));
                    owner.vars.recoil_delay = 10.0;
                }
            }
        } else if is("SetVariable") {
            if let AnimEventKind::SetVariable { reference, .. } = &e.event.kind {
                if reference.name().eq_ignore_ascii_case("ShotDone") {
                    let rack = owner.use_hand_weapon_rack_after_shoot(cx.sm);
                    let v = owner.get_variable_boolean("ShotDone") && rack;
                    owner.set_variable_bool("ShotDone", v);
                }
            }
        } else if is("ShotDone") {
            if owner.use_hand_weapon_rack_after_shoot(cx.sm) {
                owner.set_variable_bool("ShotDone", true);
            }
        } else if is("SetMeleeDelay") {
            owner.vars.melee_delay = pz_anim::vars::try_parse_float(e.event.parameter_value.as_deref().unwrap_or(""), 0.0);
        } else if is("PlaySwingSound") {
            if owner.is_local_player(cx.ctx) && !owner.get_variable_boolean("PlayedSwingSound") {
                owner.set_variable_bool("PlayedSwingSound", true);
                // Nearly every swing leaves it to the weapon.
                let named = e.event.parameter_value.clone().filter(|s| !s.trim().is_empty());
                let own = || {
                    let (_, weapon) = owner.attacking_weapon(cx.sm);
                    let script = crate::character::items::script_item(cx.sm, &weapon?)?;
                    let sound = script.borrow().swing_sound.clone();
                    sound
                };
                if let Some(sound) = named.or_else(own) {
                    cx.ctx.event(SimEvent::SwingSound(sound));
                }
            }
        } else if is("PlayerVoiceSound") {
            if !owner.get_variable_boolean("PlayerVoiceSound") {
                owner.set_variable_bool("PlayerVoiceSound", true);
                if owner.is_player() {
                    cx.ctx.event(SimEvent::PlayerVoiceSoundNamed(e.event.parameter_value.clone().unwrap_or_default()));
                }
            }
        } else if is("playRackSound") || is("playClickSound") {
            let script = owner.attacking_weapon(cx.sm).1.and_then(|w| crate::character::items::script_item(cx.sm, &w));
            let sound = script.and_then(|s| {
                let s = s.borrow();
                if is("playRackSound") { s.rack_sound.clone() } else { s.click_sound.clone() }
            });
            if let Some(sound) = sound.filter(|_| owner.is_player()) {
                cx.ctx.event(SimEvent::SwingSound(sound));
            }
        } else if is("PistolWhipAnim") {
            let v = pz_anim::vars::try_parse_boolean(e.event.parameter_value.as_deref().unwrap_or(""));
            owner.set_variable_bool("PistolWhipAnim", v);
        } else if is("SitGroundStarted") {
            owner.set_variable_string("SitGroundAnim", "Idle");
        }
    }

    fn exit(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        owner.environment.sprinting = false;
        owner.player.input.force_sprint = false;
        owner.vars.ignore_movement = false;
        owner.vars.performing_shove_animation = false;
        owner.vars.performing_stomp_animation = false;
        owner.vars.performing_grapple_grab_animation = false;
        owner.vars.performing_attack_animation = false;
        owner.vars.shove_stomp_anim = false;
        owner.set_variable_bool("AimFloorAnim", false);
        owner.vars.block_movement = false;
        if let Err(err) = owner.stomp_foot_damage(cx.sm, cx.chars, cx.ctx) {
            cx.ctx.event(SimEvent::Error(err.to_string()));
        }
        let (w, _) = owner.attack_weapon(cx.sm);
        owner.clear_variable("ZombieHitReaction");
        owner.vars.attack_started = false;
        owner.vars.attack_type = String::new();
        owner.vars.do_shove = false;
        owner.set_do_grapple(false);
        for v in ["RackWeapon", "PlayedSwingSound", "PlayerVoiceSound", "PistolWhipAnim", "SlowingMovement"] {
            owner.clear_variable(v);
        }
        let attacked = ATTACKED.get(&mut owner.state.params);
        // What was used up is nobody's any more.
        let gone = |id: Option<i32>, items: &crate::character::items::CharacterItems| id.is_some_and(|id| items.item(id).is_none());
        if gone(owner.items.primary_hand_item, &owner.items) {
            owner.items.primary_hand_item = None;
        }
        if gone(owner.items.secondary_hand_item, &owner.items) {
            owner.items.secondary_hand_item = None;
        }
        if !w.bare_hands {
            let cond = owner.items.item(w.id).map_or(0, |i| i.borrow().condition);
            if cond <= 0 || (attacked && w.use_self) {
                if owner.items.primary_hand_item == Some(w.id) {
                    owner.items.primary_hand_item = None;
                }
                if owner.items.secondary_hand_item == Some(w.id) {
                    owner.items.secondary_hand_item = None;
                }
            }
        }
        if owner.vars.ranged_weapon_empty {
            owner.vars.recoil_delay = 10.0;
        }
        owner.vars.ranged_weapon_empty = false;
        owner.vars.click_sound = None;
        if attacked {
            cx.ctx.event(SimEvent::PlayerAttackFinished);
        }
    }

    fn is_attacking(&self, _owner: &GameCharacter<I>) -> bool {
        false
    }
}


impl<I: 'static> GameCharacter<I> {
    /// `(fastfloor(x), fastfloor(y), fastfloor(z))`.
    pub fn square_xyz(&self) -> (i32, i32, i32) {
        let f = |v: f32| {
            let i = v as i32;
            if v < i as f32 { i - 1 } else { i }
        };
        (f(self.vars.x), f(self.vars.y), f(self.vars.z))
    }

    /// The character's `PathMover::mover_id()` (kind and id), for the world's
    /// path calls.
    pub fn mover_id_of(&self) -> pz_pathfind::mover::MoverId {
        pz_pathfind::mover::PathMover::mover_id(self)
    }
}
