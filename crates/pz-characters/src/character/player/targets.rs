//! Who a blow or a shot goes for (`CombatManager.calcValidTargets`,
//! `calculateAttackVars` and the melee part of `calculateHitInfoList`), and
//! the stance of who aims (`IsoPlayer.updateAimingStance`).
//!
//! A target can be reached at its head, its hips or where it stands, and
//! somebody lying down also at the feet. Who is standing goes before who
//! lies on the floor.

use super::super::combat::{config, WeaponStats, WeaponType};
use super::super::firearm::ranged::is_point_within_distance;
use super::super::firearm::FirearmStats;
use super::super::items::{has_tag, is_hand_weapon, script_item};
use super::super::state::cx::StateCx;
use super::super::state::{TestResults, WindowAhead};
use super::super::states::ids;
use super::super::states::swipe::{AttackVars, HitInfo};
use super::super::GameCharacter;
use pz_scripts::ScriptManager;
use std::cmp::Ordering;

/// A blow does not look further than this, whatever the weapon.
const MELEE_LOOK: f32 = 3.0;
/// A zombie that lunges at one is reached this much sooner.
const LUNGE_REACH: f32 = 0.2;
/// How straight ahead the middle of a vehicle must be.
const VEHICLE_AHEAD: f32 = 0.8;
/// `PolygonalMap2.lineClearCollide` that keeps away from the walls.
const CLOSE_TO_WALLS: i32 = 2;
/// How far the head and the feet are from where somebody stands, for not
/// looking at the bones of who is out of reach anyway.
const BODY: f32 = 1.2;

/// A character that can be a target, and what orders it among the others.
struct Candidate {
    hit: HitInfo,
    standing: bool,
    zombie: Option<Posture>,
}

#[derive(Clone, Copy)]
struct Posture {
    prone: bool,
    getting_up: bool,
    crawling: bool,
}

/// What is known of somebody before asking where their body is.
struct Seen {
    at: [f32; 3],
    square: (i32, i32, i32),
    standing: bool,
    zombie: Option<Posture>,
    /// It lunges at who strikes.
    lunges: bool,
}

/// `MeleeTargetComparator` and `RangeTargetComparator`: who gets up first,
/// then who crawls, then the nearest.
fn sooner(a: &Candidate, b: &Candidate) -> Ordering {
    if let (Some(a), Some(b)) = (a.zombie, b.zombie) {
        if a.getting_up && !b.getting_up && b.prone {
            return Ordering::Less;
        }
        if !a.getting_up && a.prone && b.getting_up {
            return Ordering::Greater;
        }
        if a.prone && b.prone && a.crawling != b.crawling {
            return if a.crawling { Ordering::Less } else { Ordering::Greater };
        }
    }
    a.hit.dist_sq.total_cmp(&b.hit.dist_sq)
}

/// Sorted by [`sooner`], which is no total order: between somebody standing
/// and somebody lying down only the distance counts.
fn in_order(list: Vec<Candidate>) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = Vec::with_capacity(list.len());
    for c in list {
        let at = out.iter().rposition(|o| sooner(o, &c) != Ordering::Greater).map_or(0, |i| i + 1);
        out.insert(at, c);
    }
    out
}

fn passes(line: TestResults) -> bool {
    line != TestResults::Blocked && line != TestResults::ClearThroughClosedDoor
}

fn distance_sq(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
    // `floor(z) * 3`: another floor is far.
    let dz = (a[2].floor() - b[2].floor()) * 3.0;
    dx * dx + dy * dy + dz * dz
}

impl<I: 'static> GameCharacter<I> {
    fn here(&self) -> [f32; 3] {
        [self.vars.x, self.vars.y, self.vars.z]
    }

    /// `canAttackPierceTransparentWall(owner, weapon)`.
    pub(crate) fn goes_between_boards(&self, sm: &ScriptManager, w: &WeaponStats, item: Option<&pz_inventory::InventoryItem>) -> bool {
        w.aimed_firearm
            || !w.bare_hands
                && match self.weapon_type_of(sm) {
                    WeaponType::Spear => item.is_some_and(|i| !has_tag(sm, i, "NO_FENCE_STAB")),
                    WeaponType::Knife => true,
                    _ => false,
                }
    }

    /// The rules every target passes, whatever it is hit with.
    fn sees_as_target(&self, id: i32, cx: &mut StateCx<'_, I>) -> Option<Seen> {
        let ctx = cx.ctx;
        let me = self.id;
        if id == me {
            return None;
        }
        let t = cx.world.character_mut(id)?;
        let zombie = t.is_zombie();
        if t.is_dead()
            || t.is_god_mod(ctx) && !zombie
            || t.is_player() && self.is_player() && !ctx.coop_pvp()
            || zombie && (t.is_current_state_id(ids::FAKE_DEAD_ZOMBIE) || t.zombie.is_reanimated_for_grapple_only())
        {
            return None;
        }
        let prone = t.is_prone();
        Some(Seen {
            at: [t.vars.x, t.vars.y, t.vars.z],
            square: t.square_xyz(),
            standing: !prone,
            zombie: zombie.then(|| Posture { prone, getting_up: t.is_getting_up(), crawling: t.vars.crawling }),
            lunges: zombie
                && t.vars.target == Some(me)
                && (t.is_current_state_id(ids::LUNGE) || t.is_current_state_id(ids::LUNGE_NETWORK)),
        })
    }

    /// `getNearestTargetPosAndDot(owner, target, out)`: the nearest point of
    /// the body; `dot` is that of the point most in front.
    fn nearest_point(&self, id: i32, seen: &Seen, cx: &StateCx<'_, I>) -> HitInfo {
        let here = self.here();
        let bone = |name: &str| cx.world.bone_position(id, seen.at, name);
        let head = bone("Bip01_Head").map(|h| match bone("Bip01_HeadNub") {
            Some(top) => [(h[0] + top[0]) / 2.0, (h[1] + top[1]) / 2.0, (h[2] + top[2]) / 2.0],
            None => h,
        });
        let mut points = vec![head, bone("Bip01_Pelvis")];
        if seen.standing || head.is_none() {
            points.push(Some(seen.at));
        } else {
            points.push(bone("Bip01_DressFrontNub").or_else(|| bone("Bip01_DressFront02")));
        }
        let mut best: Option<(f32, [f32; 3])> = None;
        let mut dot = f32::NEG_INFINITY;
        for at in points.into_iter().flatten() {
            dot = dot.max(self.dot_with_forward_direction(at[0], at[1]).clamp(-1.0, 1.0));
            // The floor it lies or stands on, not that of the bone.
            let d = distance_sq(here, [at[0], at[1], seen.at[2]]);
            if best.is_none_or(|(least, _)| d < least) {
                best = Some((d, at));
            }
        }
        let (dist_sq, at) = best.unwrap_or((distance_sq(here, seen.at), seen.at));
        HitInfo { target: id, vehicle: None, dot, dist_sq, x: at[0], y: at[1], z: at[2], chance: 100, window: None }
    }

    /// `isMeleeAttackRange(weapon, target, point)`.
    fn reaches(&self, w: &WeaponStats, range: f32, seen: &Seen, hit: &HitInfo) -> bool {
        if w.ranged || (seen.at[2] - self.vars.z).abs() >= 0.5 {
            return false;
        }
        let (dx, dy) = (hit.x - self.vars.x, hit.y - self.vars.y);
        let d = dx * dx + dy * dy;
        let range = if seen.lunges && d < 4.0 { range + LUNGE_REACH } else { range };
        d < range * range
    }

    /// The weapon in the hand; none without what the other hand needs for
    /// it (`getOtherHandRequire`).
    fn weapon_ready_in_hand(&self, sm: &ScriptManager) -> Option<i32> {
        let item = self.items.primary_hand_item()?;
        let item = item.borrow();
        if !is_hand_weapon(&item) {
            return None;
        }
        let needs = script_item(sm, &item).and_then(|s| s.borrow().other_hand_require.clone());
        if let Some(tag) = needs {
            let other = self.items.secondary_hand_item()?;
            let has = pz_inventory::item_texture::has_tag_ref(&other, Some(&tag)).unwrap_or(false);
            if !has || other.borrow().get_current_uses() == 0 {
                return None;
            }
        }
        Some(item.id)
    }

    /// `calcValidTargets(owner, weapon, prone, standing)` with the weapon of
    /// the attack vars: who could be hit, the best first.
    fn valid_targets(&mut self, w: &WeaponStats, cx: &mut StateCx<'_, I>) -> (Vec<HitInfo>, Vec<HitInfo>) {
        let sm = cx.sm;
        let ballistic = self.ballistics_controller.is_some() && w.aimed_firearm;
        let ignore_prone = cx.ctx.ignore_prone_zombie_range();
        let weapon_range = w.max_range * self.weapon_range_mod(sm, cx.chars, w);
        let range = ignore_prone.max(weapon_range + if ballistic { 0.0 } else { 1.0 });
        let threshold = config::BALLISTICS_CONTROLLER_DISTANCE_THRESHOLD;
        if ballistic {
            let muzzle = cx.world.muzzle_attachment(self.id);
            let mut st = cx.chars.combat.borrow_mut();
            self.calculate_ballistics(&mut st, muzzle.as_ref(), range);
        }
        let (start, end) = {
            let st = cx.chars.combat.borrow();
            (st.ballistics_start_position, st.ballistics_end_position)
        };
        let in_line = |at: [f32; 3], slack: f32| is_point_within_distance(start, end, at, threshold + slack);
        let bare = self.bare_hands_weapon(sm).0;
        let (here, from) = (self.here(), self.square_xyz());
        let look = if w.ranged { range } else { range.min(MELEE_LOOK) };
        let mut standing: Vec<Candidate> = Vec::new();
        let mut prone: Vec<Candidate> = Vec::new();
        let mut too_close: Option<Candidate> = None;
        for id in cx.world.characters_near(here[0], here[1], here[2], look + BODY) {
            let Some(seen) = self.sees_as_target(id, cx) else { continue };
            let Some(shootable) = cx.world.character_mut(id).map(|t| t.vars.shootable && !t.vars.hit_reaction.contains("Death")) else { continue };
            let dz = (seen.at[2] - here[2]).abs();
            let (dx, dy) = (seen.at[0] - here[0], seen.at[1] - here[1]);
            let flat = dx * dx + dy * dy;
            if !shootable || dz > 3.3 || !w.ranged && (dz >= 0.5 || flat > MELEE_LOOK * MELEE_LOOK) {
                continue;
            }
            // Far from the shot and out of the hands' reach.
            if ballistic && !in_line(seen.at, BODY) && flat > (bare.max_range + BODY).powi(2) {
                continue;
            }
            let hit = self.nearest_point(id, &seen, cx);
            if hit.dot < 0.0 || hit.dist_sq > range * range || !passes(cx.world.los_line_clear(from, seen.square, false)) {
                continue;
            }
            cx.chars.combat.borrow_mut().temp_vector4f = [hit.x, hit.y, hit.z, hit.dot];
            let c = Candidate { standing: seen.standing, zombie: seen.zombie, hit };
            let at = [c.hit.x, c.hit.y, c.hit.z];
            // `isMeleeTargetTooCloseToShoot`.
            if ballistic
                && c.standing
                && c.hit.dot >= w.min_angle
                && c.hit.dot <= w.max_angle
                && self.reaches(&bare, bare.max_range, &seen, &c.hit)
                && !in_line(at, 0.0)
                && too_close.as_ref().is_none_or(|t| sooner(&c, t) == Ordering::Less)
            {
                too_close = Some(Candidate { hit: c.hit.clone(), ..c });
            }
            // Those that count for ignoring who lies on the floor are the
            // ones seen, not only the ones within reach.
            if c.standing {
                standing.push(c);
            } else {
                prone.push(c);
            }
        }
        if !ballistic && !prone.is_empty() && self.stands_in_the_way(&standing, ignore_prone, cx) {
            prone.clear();
        }
        let hittable = |list: Vec<Candidate>, ballistic: bool, min_angle: f32, cx: &mut StateCx<'_, I>| -> Vec<HitInfo> {
            let mut list = list;
            list.retain(|c| {
                if ballistic {
                    return in_line([c.hit.x, c.hit.y, c.hit.z], 0.0);
                }
                c.hit.dot >= min_angle
                    && c.hit.dot <= w.max_angle
                    && self.sees_as_target(c.hit.target, cx).is_some_and(|seen| self.reaches(w, weapon_range, &seen, &c.hit))
            });
            in_order(list).into_iter().map(|c| c.hit).collect()
        };
        let mut standing = hittable(standing, ballistic, w.min_angle, cx);
        let shot = w.ranged && self.ballistics_controller.is_some();
        let prone = hittable(prone, shot, w.min_angle / 1.5, cx);
        if let Some(c) = too_close {
            standing = vec![c.hit];
        }
        (standing, prone)
    }

    /// `shouldIgnoreProneZombies(owner, standing, range)`: somebody who
    /// comes for one, within `range` and with nothing between.
    fn stands_in_the_way(&self, standing: &[Candidate], range: f32, cx: &mut StateCx<'_, I>) -> bool {
        if range <= 0.0 {
            return false;
        }
        let unseen = self.is_ghost_mode(cx.ctx);
        standing.iter().any(|c| {
            if c.hit.dist_sq > range * range {
                return false;
            }
            let Some(t) = cx.world.character_mut(c.hit.target) else { return false };
            let ((x, y), hunts) = ((t.vars.x, t.vars.y), !t.is_zombie() || t.vars.target.is_some());
            (hunts || unseen) && !self.collides_on_the_way_to(x, y, cx)
        })
    }

    /// `PolygonalMap2.lineClearCollide(me, them, floor(z), null, false, true)`.
    fn collides_on_the_way_to(&self, x: f32, y: f32, cx: &StateCx<'_, I>) -> bool {
        let z = self.vars.z.floor() as i32;
        cx.world.line_clear_collide(self.vars.x, self.vars.y, x, y, z, None, CLOSE_TO_WALLS)
    }

    /// `isProneTargetBetter(owner, standing, prone)`: the one on the floor is
    /// nearer, and something stands between one and who is on their feet.
    fn prone_is_better(&self, standing: Option<&HitInfo>, prone: Option<&HitInfo>, cx: &mut StateCx<'_, I>) -> bool {
        let (Some(s), Some(p)) = (standing, prone) else { return false };
        if s.dist_sq <= p.dist_sq {
            return false;
        }
        let mut way = |id: i32| {
            let at = cx.world.character_mut(id).map(|t| (t.vars.x, t.vars.y));
            at.is_some_and(|(x, y)| self.collides_on_the_way_to(x, y, cx))
        };
        way(s.target) && !way(p.target)
    }

    /// `updateAimingStance()`: the weapon points down at who lies there when
    /// nobody stands in front, and the free hand rises at who is too near.
    pub(crate) fn update_aiming_stance(&mut self, cx: &mut StateCx<'_, I>) {
        use pz_anim::AnimationVariableSource;
        if self.get_variable_string("LeftHandMask") == "RaiseHand" {
            self.clear_variable("LeftHandMask");
        }
        if !self.is_player_aiming() || self.is_current_state_id(ids::SWIPE_STATE_PLAYER) {
            return;
        }
        let sm = cx.sm;
        let item = self.items.primary_hand_item().filter(|i| is_hand_weapon(&i.borrow()));
        let holds_water = item.as_ref().is_some_and(|i| match i.borrow().get_fluid_ref() {
            Ok(Some(c)) => c.try_borrow().is_ok_and(|c| c.fluid().is_some_and(|f| f.rain_catcher > 0.0 && !f.fluids.is_empty())),
            _ => false,
        });
        if holds_water {
            cx.ctx.event(super::super::SimEvent::WeaponSpillsItsWater);
        }
        let of_hand = item.as_ref().and_then(|i| WeaponStats::of(sm, &i.borrow()));
        let w = of_hand.unwrap_or_else(|| self.bare_hands_weapon(sm).0);
        let (standing, prone) = self.valid_targets(&w, cx);
        let mut best = standing.first();
        if self.prone_is_better(best, prone.first(), cx) {
            best = None;
        }
        let attacking = self.is_performing_hostile_animation();
        if !attacking {
            self.vars.aim_at_floor = best.is_none() && !prone.is_empty();
        }
        let too_near = best.is_some_and(|b| b.dist_sq < w.min_range * w.min_range);
        if too_near && !self.vars.performing_attack_animation && !w.swing_anim.is_empty() {
            let kills_up_close = item.as_ref().and_then(|i| script_item(sm, &i.borrow())).is_some_and(|s| s.borrow().close_kill_move.is_some());
            let other = self.items.secondary_hand_item();
            let hand_is_free = other.and_then(|i| script_item(sm, &i.borrow())).is_none_or(|s| s.borrow().replace_in_second_hand.is_none());
            if kills_up_close && hand_is_free {
                self.set_var_str("LeftHandMask", "RaiseHand");
            }
        }
    }

    /// `CombatManager.calculateAttackVars(owner)`.
    pub fn calculate_attack_vars(&mut self, cx: &mut StateCx<'_, I>) {
        let sm = cx.sm;
        let attacking = self.is_performing_hostile_animation();
        let charge = self.vars.attack_type.eq_ignore_ascii_case("charge");
        let mut v = AttackVars {
            weapon: self.weapon_ready_in_hand(sm),
            do_shove: self.vars.do_shove,
            use_charge_delta: self.vars.use_charge_delta,
            ..AttackVars::default()
        };
        if (v.weapon.is_none() || v.do_shove) && !charge {
            v.do_shove = true;
            v.weapon = None;
        }
        self.attack_vars.weapon = v.weapon;
        let (w, item) = self.attack_weapon(sm);
        let firearm = item.as_ref().and_then(|i| FirearmStats::of(sm, i));
        (v.targets_standing, v.targets_prone) = self.valid_targets(&w, cx);
        let mut best = v.targets_standing.first();
        if self.prone_is_better(best, v.targets_prone.first(), cx) {
            best = None;
        }
        if !attacking {
            self.vars.aim_at_floor = false;
        }
        let mut lowest = f32::MAX;
        if let Some(best) = best {
            v.target_standing = Some(best.target);
            v.target_distance = best.dist_sq.sqrt();
            lowest = best.dist_sq;
        } else if let Some(best) = v.targets_prone.first().filter(|_| cx.ctx.option_auto_prone_attack() || self.vars.do_shove) {
            let distance = best.dist_sq.sqrt();
            if !attacking {
                self.vars.aim_at_floor = true;
            }
            v.aim_at_floor = !self.vars.do_shove || distance < 0.6;
            v.target_on_ground = Some(best.target);
            v.target_distance = distance;
        }
        let through_a_window = |id: i32, cx: &mut StateCx<'_, I>| {
            let to = cx.world.character_mut(id).map(|t| t.square_xyz());
            to.is_some_and(|to| cx.world.window_ahead(self.square_xyz(), to, false) != WindowAhead::Nothing)
        };
        if lowest < w.min_range * w.min_range && v.target_standing.is_none_or(|id| !through_a_window(id, cx)) {
            if self.stats.num_chasing_zombies() <= 1 && self.weapon_type_of(sm) == WeaponType::Knife {
                v.close_kill = true;
                self.attack_vars = v;
                return;
            }
            v.do_shove = self.player.authorize_hand_to_hand && !charge;
            v.aim_at_floor = false;
            v.use_charge_delta = 3.0;
        }
        // The key for the floor, unless it is also the one for sprinting
        // and one came sprinting.
        if self.vars.manual_floor_attack_button_down && !(self.player.floor_key_sprints && self.started_attack_while_sprinting()) {
            v.aim_at_floor = true;
            v.do_shove = self.vars.melee_button_down || w.bare_hands;
            self.vars.do_shove = v.do_shove;
        }
        if v.aim_at_floor && self.is_stomping_disabled(v.do_shove, cx) {
            v.aim_at_floor = false;
        }
        if let Some(f) = firearm.filter(|f| f.ranged) {
            if !f.fire_mode.as_deref().is_some_and(|m| m.eq_ignore_ascii_case("Auto")) {
                v.recoil_delay = self.firearm_recoil_delay(cx.chars, &f);
            }
        }
        self.attack_vars = v;
    }

    fn started_attack_while_sprinting(&self) -> bool {
        use pz_anim::AnimationVariableSource;
        self.get_variable_boolean("StartedAttackWhileSprinting")
    }

    /// `SwipeStatePlayer.isStompingDisabled(owner, doShove)`.
    pub(crate) fn is_stomping_disabled(&self, shove: bool, cx: &StateCx<'_, I>) -> bool {
        shove && !self.vars.manual_floor_attack_button_down && !self.vars.melee_button_down && !cx.ctx.option_auto_prone_attack()
    }

    /// `calculateHitInfoList` for a blow or a shove: the best first, no more
    /// than the weapon can hit at once.
    pub(crate) fn melee_hit_list(&mut self, cx: &mut StateCx<'_, I>) -> Vec<HitInfo> {
        let sm = cx.sm;
        let (w, item) = self.attack_weapon(sm);
        let shove = self.attack_vars.do_shove;
        let on_ground = self.attack_vars.target_on_ground;
        let mut most = w.max_hit_count;
        if shove {
            most = if self.weapon_type_of(sm) != WeaponType::Unarmed { 3 } else { 1 };
        }
        let armed = self.items.primary_hand_item().is_some_and(|i| is_hand_weapon(&i.borrow()));
        if !w.ranged && !cx.ctx.multi_hit_zombies() || w.bare_hands && (!armed || on_ground.is_some()) {
            most = 1;
        }
        if most <= 0 {
            return Vec::new();
        }
        let pierces = !shove && self.goes_between_boards(sm, &w, item.as_ref());
        let range = w.max_range * self.weapon_range_mod(sm, cx.chars, &w);
        let floor = self.attack_vars.aim_at_floor;
        let (here, from) = (self.here(), self.square_xyz());
        let mut list: Vec<Candidate> = Vec::new();
        for id in cx.world.characters_near(here[0], here[1], here[2], MELEE_LOOK) {
            let Some(seen) = self.sees_as_target(id, cx) else { continue };
            let aimed = on_ground == Some(id);
            let shootable = cx.world.character_mut(id).is_some_and(|t| t.vars.shootable);
            if !seen.standing && !floor || !aimed && !(shootable && seen.standing != floor) {
                continue;
            }
            let (dx, dy) = (seen.at[0] - here[0], seen.at[1] - here[1]);
            if dx * dx + dy * dy > MELEE_LOOK * MELEE_LOOK {
                continue;
            }
            let mut hit = self.nearest_point(id, &seen, cx);
            let min_angle = if seen.standing { w.min_angle } else { w.min_angle / 1.5 };
            if hit.dot < min_angle || hit.dot > w.max_angle || !self.reaches(&w, range, &seen, &hit) {
                continue;
            }
            let line = cx.world.los_line_clear(from, seen.square, false);
            if !passes(line) || !pierces && cx.world.has_spear_wall_to(seen.square, from) {
                continue;
            }
            if line != TestResults::Clear {
                match cx.world.window_ahead(from, seen.square, pierces) {
                    WindowAhead::Nothing => {}
                    // No hand goes through the glass.
                    WindowAhead::Shut(_) if shove => continue,
                    WindowAhead::Shut(window) => hit.window = Some(window),
                    WindowAhead::Boarded => continue,
                }
            }
            let c = Candidate { hit, standing: seen.standing, zombie: seen.zombie };
            if shove && aimed {
                return vec![c.hit];
            }
            list.push(c);
        }
        if !shove {
            let (lx, ly) = self.look_vector();
            for v in cx.world.vehicles_near(here, MELEE_LOOK) {
                let dot = self.dot_with_forward_direction(v.at[0], v.at[1]);
                let square = (v.at[0].floor() as i32, v.at[1].floor() as i32, v.at[2].floor() as i32);
                let line = cx.world.los_line_clear(from, square, false);
                if floor || dot < VEHICLE_AHEAD || !passes(line) || !pierces && cx.world.has_spear_wall_to(square, from) {
                    continue;
                }
                let window = match cx.world.window_ahead(from, square, pierces) {
                    WindowAhead::Nothing => None,
                    WindowAhead::Shut(window) => Some(window),
                    WindowAhead::Boarded => continue,
                };
                let hit = HitInfo::on_vehicle(&v, dot, distance_sq(here, v.at), window);
                list.push(Candidate { hit, standing: true, zombie: None });
            }
            // A window counts for itself when nobody is to be struck
            // through it.
            let window = cx.world.window_in_reach(self, (lx * range, ly * range), pierces);
            if let Some(w) = window.filter(|w| !list.iter().any(|c| c.hit.window == Some(w.window))) {
                list.push(Candidate { hit: HitInfo::on_window(&w), standing: true, zombie: None });
            }
        }
        let mut list: Vec<HitInfo> = in_order(list).into_iter().map(|c| c.hit).collect();
        list.truncate(most as usize);
        list
    }
}
