//! Combat with invented weapons and characters (the field names are the
//! original's code symbols; every number and id is made up).

use std::rc::Rc;

use pz_anim::AnimationVariableSource;
use pz_inventory::ItemClass;
use pz_scripts::objects::items::WeaponCategory;

use super::combat::{WeaponStats, WeaponType};
use super::state::{NullWorld, StateCx, StateWorld};
use super::states::swipe;
use super::tests::{give_item, item_constant, player, Recorder};
use super::thermoregulator::body_tests::body_fixture;
use super::*;

/// Fixed draws: `Next(n)` is `n - 1` (never a hit-chance miss or a
/// one-in-n), ranges their lower bound, floats the middle.
#[derive(Default)]
struct Fixed {
    rec: Recorder,
}

impl SimContext for Fixed {
    fn rand_next(&self, max: i32) -> i32 {
        (max - 1).max(0)
    }
    fn rand_next_range(&self, min: i32, _max: i32) -> i32 {
        min
    }
    fn rand_next_float(&self, min: f32, max: f32) -> f32 {
        (min + max) / 2.0
    }
    fn event(&self, e: SimEvent) {
        self.rec.event(e)
    }
}

fn bat(sm: &pz_scripts::ScriptManager, c: &mut GameCharacter<()>, id: i32) {
    let blunt = item_constant(sm, WeaponCategory::REGISTRY, "BLUNT");
    give_item(
        sm,
        c,
        ItemClass::Weapon,
        "Bat",
        id,
        |t| {
            t.weapon_categories = vec![blunt.location.to_string()];
            t.min_damage = 0.8;
            t.max_damage = 1.2;
        },
        |s| {
            s.two_hand_weapon = true;
            s.critical_chance = 30.0;
            s.crit_dmg_multiplier = 4.0;
            s.actual_weight = 2.0;
            s.max_range = 1.4;
            s.push_back_mod = 0.5;
        },
    );
    if let Some(w) = c.items.item(id).as_ref().map(|i| i.borrow_mut()).as_mut().and_then(|i| i.weapon_data_mut()) {
        w.min_damage = 0.8;
        w.max_damage = 1.2;
        w.min_angle = 0.7;
        w.max_angle = 1.0;
    }
    c.items.primary_hand_item = Some(id);
    c.items.secondary_hand_item = Some(id);
}

#[test]
fn weapon_stats_type_and_mods() {
    let (sm, mut chars) = body_fixture();
    let mut c = player(&sm, &mut chars);
    bat(&sm, &mut c, 5);
    let w = WeaponStats::of(&sm, &c.items.item(5).unwrap().borrow()).unwrap();
    assert!(w.is_melee() && w.two_hand && w.is_of_category(&sm, "BLUNT"));
    assert_eq!(c.weapon_type(&sm), WeaponType::TwoHanded);
    assert!(!c.get_variable_boolean("rangedWeapon"));
    c.items.secondary_hand_item = None;
    assert_eq!(c.weapon_type_of(&sm), WeaponType::OneHanded);
    assert_eq!(c.hitting_mod(&chars), 0.75);
    assert_eq!(c.weapon_damage_mod(&sm, &chars, &w), 1.0);
    // Strength 5: 1.0 shoving, stagger mod = pushBackMod.
    c.set_perk_level_debug(&chars.perks.constant("Strength").unwrap(), 5, &Fixed::default());
    assert_eq!(c.shoving_mod(&chars), 1.0);
    assert_eq!(c.weapon_stagger_back_time_mod(&sm, &chars, &w, true), 0.5);
}

#[test]
fn process_hit_damage_by_hand() {
    let (sm, mut chars) = body_fixture();
    let mut wielder = player(&sm, &mut chars);
    bat(&sm, &mut wielder, 5);
    let w = WeaponStats::of(&sm, &wielder.items.item(5).unwrap().borrow()).unwrap();
    let mut z: GameCharacter<()> = GameCharacter::new(&sm, CharacterKind::Zombie);
    z.vars.x = 1.0;
    z.set_forward_direction(1.0, 0.0);
    z.vars.dir = pz_world::square::IsoDirections::E;
    // Facing away from the wielder at the origin: dot 1 > -0.3, x1.5.
    let d = z.process_hit_damage(&sm, &chars, &w, &wielder, 1.0, false, 1.0);
    // 1.0 * 1.5 * 1.5 (non-player) * 0.3 (weapon level 0).
    assert_eq!(d, 1.0 * 1.5 * 1.5 * 0.3);
    // hitForce: min(1, 1 * 0.75) * 2 for a player wielder.
    assert_eq!(z.vars.hit_force, 0.75 * 2.0);
    // A critical hit: x max(2, 4).
    wielder.vars.critical_hit = true;
    let d2 = z.process_hit_damage(&sm, &chars, &w, &wielder, 1.0, false, 1.0);
    assert_eq!(d2, d * 4.0);
    // Ignored damage: no multipliers but the received/level ones.
    wielder.vars.critical_hit = false;
    let d3 = z.process_hit_damage(&sm, &chars, &w, &wielder, 1.0, true, 1.0);
    assert_eq!(d3, 1.0 * 1.5 * 0.3);
    assert_eq!(z.vars.hit_force, 0.75 / 2.7);
    // One-handed use of the two-handed bat halves it.
    wielder.items.secondary_hand_item = None;
    let d4 = z.process_hit_damage(&sm, &chars, &w, &wielder, 1.0, true, 1.0);
    assert_eq!(d4, d3 * 0.5);
}

#[test]
fn crit_chance_melee_and_shove() {
    let (sm, mut chars) = body_fixture();
    let mut p = player(&sm, &mut chars);
    bat(&sm, &mut p, 5);
    let z: GameCharacter<()> = GameCharacter::new(&sm, CharacterKind::Zombie);
    let ctx = Fixed::default();
    // 30 - 30/5 (no charge) = 24, blunt 0.
    assert_eq!(p.calculate_crit_chance(&sm, &chars, &ctx, &z), 24);
    p.vars.charge_time = 2.0;
    assert_eq!(p.calculate_crit_chance(&sm, &chars, &ctx, &z), 30);
    p.vars.do_shove = true;
    assert_eq!(p.calculate_crit_chance(&sm, &chars, &ctx, &z), 35);
    let target = player(&sm, &mut chars);
    assert_eq!(p.calculate_crit_chance(&sm, &chars, &ctx, &target), 20);
}

/// A world of characters by id.
struct World(Vec<GameCharacter<()>>);

impl StateWorld<()> for World {
    fn primary_hand_model_ready(&self, _chr: i32) -> bool {
        true
    }
    fn character_mut(&mut self, id: i32) -> Option<&mut GameCharacter<()>> {
        self.0.iter_mut().find(|c| c.id == id)
    }
    fn take_character(&mut self, id: i32) -> Option<Box<GameCharacter<()>>> {
        let i = self.0.iter().position(|c| c.id == id)?;
        Some(Box::new(self.0.remove(i)))
    }
    fn put_character(&mut self, chr: Box<GameCharacter<()>>) {
        self.0.push(*chr);
    }
    fn characters_near(&self, _x: f32, _y: f32, _z: f32, _r: f32) -> Vec<i32> {
        self.0.iter().map(|c| c.id).collect()
    }
}

#[test]
fn swipe_hits_the_zombie_in_front() {
    let (sm, mut chars) = body_fixture();
    let mut p = player(&sm, &mut chars);
    p.id = 1;
    bat(&sm, &mut p, 5);
    p.set_forward_direction(1.0, 0.0);
    let mut z: GameCharacter<()> = GameCharacter::new(&sm, CharacterKind::Zombie);
    z.id = 2;
    z.vars.x = 1.0;
    z.health = 10.0;
    let mut behind: GameCharacter<()> = GameCharacter::new(&sm, CharacterKind::Zombie);
    behind.id = 3;
    behind.vars.x = -1.0;
    let mut world = World(vec![z, behind]);
    let ctx = Fixed::default();
    let mut cx = StateCx::new(&sm, &chars, &ctx, &mut world);
    p.change_state(Some(swipe::instance()), &mut cx);
    assert_eq!(p.attack_vars.target_standing, Some(2));
    assert!(!p.attack_vars.do_shove);
    let e = pz_anim::AnimEventRecord {
        state_name: None,
        layer_depth: 0,
        track: None,
        event: Rc::new(pz_anim::AnimEvent::named("AttackCollisionCheck", pz_anim::AnimEventTime::Percentage, 0.5)),
    };
    p.in_players = true;
    p.on_anim_event(&e, &mut cx);
    assert!(swipe::ATTACKED.get(&mut p.state.params), "{:?}", ctx.rec.events.borrow());
    assert_eq!(p.vars.last_hit_count, 1);
    let z = world.0.iter().find(|c| c.id == 2).unwrap();
    // Damage 1.0 (mid draw) * 1 * 0.75 hitting mod / (1 * 0.5) = 1.5,
    // processHitDamage: x1.5 (from behind? no: facing E, dot 1) x1.5 x0.3,
    // reduced by 0.15 on the zombie's health.
    let split = 1.0f32 * 1.0 * 0.75 / 0.5;
    // modDelta is rangeDel: distance / maxRange * 2.
    let range_del = 1.0f32 / 1.4 * 2.0;
    let dmg = split * range_del * 1.5 * 1.5 * 0.3;
    assert_eq!(z.health, 10.0 - dmg * 0.15);
    assert_eq!(z.vars.attacked_by, Some(1));
    assert!(z.state.action_context.has_event_occurred("wasHit", None));
    assert!(world.0.iter().find(|c| c.id == 3).unwrap().vars.attacked_by.is_none());
    let mut nw = NullWorld;
    let mut cx = StateCx::new(&sm, &chars, &ctx, &mut nw);
    p.change_state(None, &mut cx);
    assert!(!p.vars.do_shove);
}

/// `IsoPlayer.postupdate` clears the attack vars between `enter` and the
/// swing's `AttackCollisionCheck`; the check takes the weapon again from
/// `getAttackingWeapon()` (the bat, not the bare hands).
#[test]
fn swipe_collision_after_postupdate_uses_the_held_weapon() {
    let (sm, mut chars) = body_fixture();
    let mut p = player(&sm, &mut chars);
    p.id = 1;
    bat(&sm, &mut p, 5);
    p.set_forward_direction(1.0, 0.0);
    let mut z: GameCharacter<()> = GameCharacter::new(&sm, CharacterKind::Zombie);
    z.id = 2;
    z.vars.x = 1.0;
    z.health = 10.0;
    let mut world = World(vec![z]);
    let ctx = Fixed::default();
    let mut cx = StateCx::new(&sm, &chars, &ctx, &mut world);
    p.change_state(Some(swipe::instance()), &mut cx);
    // clearAttackVars() of postUpdateInternal.
    p.attack_vars = Default::default();
    let e = pz_anim::AnimEventRecord {
        state_name: None,
        layer_depth: 0,
        track: None,
        event: Rc::new(pz_anim::AnimEvent::named("AttackCollisionCheck", pz_anim::AnimEventTime::Percentage, 0.5)),
    };
    p.in_players = true;
    p.on_anim_event(&e, &mut cx);
    assert_eq!(p.attack_vars.weapon, Some(5));
    assert_eq!(p.vars.last_hit_count, 1);
    let z = world.0.iter().find(|c| c.id == 2).unwrap();
    assert!(z.health < 10.0);
    assert_eq!(z.vars.attacked_by, Some(1));
}

fn collision_check() -> pz_anim::AnimEventRecord {
    pz_anim::AnimEventRecord {
        state_name: None,
        layer_depth: 0,
        track: None,
        event: Rc::new(pz_anim::AnimEvent::named("AttackCollisionCheck", pz_anim::AnimEventTime::Percentage, 0.5)),
    }
}

fn zombie_ahead(sm: &pz_scripts::ScriptManager) -> GameCharacter<()> {
    let mut z: GameCharacter<()> = GameCharacter::new(sm, CharacterKind::Zombie);
    z.id = 2;
    z.vars.x = 0.7;
    z.health = 10.0;
    z
}

/// With empty hands the weapon is the character's own `Base.BareHands`: the
/// zombie takes the shove, and is pushed back unhurt.
#[test]
fn a_shove_with_bare_hands_reaches_the_zombie() {
    let (sm, mut chars) = body_fixture();
    let mut p = player(&sm, &mut chars);
    p.id = 1;
    give_item(&sm, &mut p, ItemClass::Weapon, "BareHands", 9, |t| {
        t.min_damage = 0.1;
        t.max_damage = 0.2;
    }, |s| {
        s.max_range = 1.1;
        s.hit_sound = Some("Slap".into());
    });
    p.bare_hands = p.items.item(9).map(|i| i.borrow().clone());
    let (stats, item) = p.bare_hands_weapon(&sm);
    assert!(stats.bare_hands && stats.id == -1 && item.is_some());
    assert_eq!(stats.max_range, 1.1, "its reach is the script's");
    p.set_forward_direction(1.0, 0.0);
    p.vars.do_shove = true;
    p.in_players = true;
    let mut world = World(vec![zombie_ahead(&sm)]);
    let ctx = Fixed::default();
    let mut cx = StateCx::new(&sm, &chars, &ctx, &mut world);
    p.change_state(Some(swipe::instance()), &mut cx);
    assert!(p.attack_vars.do_shove);
    p.on_anim_event(&collision_check(), &mut cx);
    assert_eq!(p.vars.last_hit_count, 1);
    let z = &world.0[0];
    assert_eq!((z.vars.attacked_by, z.health), (Some(1), 10.0));
    assert!(z.vars.stagger_back || z.vars.knocked_down, "it goes back, or down");
    assert!(ctx.rec.events.borrow().iter().any(|e| e.starts_with("ObstacleSound { name: \"Slap\"")));
}

/// `PlaySwingSound` names no sound: it is the weapon's; and a blow that
/// lands sounds too.
#[test]
fn a_swing_and_its_blow_are_heard() {
    let (sm, mut chars) = body_fixture();
    let mut p = player(&sm, &mut chars);
    p.id = 1;
    bat(&sm, &mut p, 5);
    {
        let script = super::items::script_item(&sm, &p.items.item(5).unwrap().borrow()).unwrap();
        let mut script = script.borrow_mut();
        script.swing_sound = Some("BatSwing".into());
        script.hit_sound = Some("BatHit".into());
        script.hit_floor_sound = Some("BatFloor".into());
    }
    p.set_forward_direction(1.0, 0.0);
    p.in_players = true;
    let mut world = World(vec![zombie_ahead(&sm)]);
    let ctx = Fixed::default();
    let mut cx = StateCx::new(&sm, &chars, &ctx, &mut world);
    p.change_state(Some(swipe::instance()), &mut cx);
    let mut swing = collision_check();
    swing.event = Rc::new(pz_anim::AnimEvent::named("PlaySwingSound", pz_anim::AnimEventTime::Percentage, 0.2));
    p.on_anim_event(&swing, &mut cx);
    p.on_anim_event(&collision_check(), &mut cx);
    let events = ctx.rec.events.borrow();
    assert_eq!(events.iter().filter(|e| *e == "SwingSound(\"BatSwing\")").count(), 1, "{events:?}");
    assert_eq!(events.iter().filter(|e| e.starts_with("ObstacleSound { name: \"BatHit\", parameter: \"MeleeHitSurface\"")).count(), 1);
}

/// While a walk turns into a run both animations tell the same step.
#[test]
fn a_step_told_twice_is_heard_once() {
    let (sm, mut chars) = body_fixture();
    let mut p = player(&sm, &mut chars);
    p.id = 1;
    let ctx = Fixed::default();
    let mut step = |p: &mut GameCharacter<()>, gait: &str| {
        let mut world = NullWorld;
        let mut cx = StateCx::new(&sm, &chars, &ctx, &mut world);
        let mut told = collision_check();
        let mut event = pz_anim::AnimEvent::named("Footstep", pz_anim::AnimEventTime::Percentage, 0.5);
        event.parameter_value = Some(gait.into());
        told.event = Rc::new(event);
        p.on_anim_event(&told, &mut cx);
        p.player.sound_movement_speed
    };
    assert_eq!(step(&mut p, "run"), 4);
    assert_eq!(step(&mut p, "walk"), 4, "the same step, told by the walk that goes");
    p.player.step_rest = 0.0;
    assert_eq!(step(&mut p, "walk"), 3);
}

/// `CheckAttack` of a zombie coming through a window: who it goes for
/// staggers once, and not again until some time has passed.
#[test]
fn a_zombie_coming_through_a_window_grabs_its_target() {
    let (sm, mut chars) = body_fixture();
    let mut p = player(&sm, &mut chars);
    p.id = 1;
    (p.vars.x, p.vars.y) = (0.8, 0.5);
    (p.vars.forward_x, p.vars.forward_y) = (0.0, 1.0);
    p.path.current_square = Some((0, 0, 0));
    let mut z = zombie_ahead(&sm);
    (z.vars.x, z.vars.y) = (0.5, 0.2);
    z.path.current_square = Some((0, 0, 0));
    z.vars.target = Some(1);
    let mut world = World(vec![p]);
    let ctx = Fixed::default();
    let mut cx = StateCx::new(&sm, &chars, &ctx, &mut world);
    z.lunge_at_target(&mut cx);
    let p = cx.world.character_mut(1).unwrap();
    assert_eq!(p.vars.bump_type, "stagger");
    assert_eq!(p.vars.bump_fall_type, "pushedBehind");
    assert!(!p.vars.bump_done && p.vars.lunge_fall_timer > 0.0);
    p.set_bump_type("");
    z.lunge_at_target(&mut cx);
    let p = cx.world.character_mut(1).unwrap();
    assert_eq!(p.vars.bump_type, "", "not so soon again");
    // Out of its hand's reach.
    p.vars.lunge_fall_timer = 0.0;
    p.vars.x = 3.0;
    z.lunge_at_target(&mut cx);
    assert_eq!(cx.world.character_mut(1).unwrap().vars.bump_type, "");
}

/// Branches scratch when the draw says so.
#[test]
fn branches_scratch_who_walks_among_trees() {
    struct Unlucky(Recorder);
    impl SimContext for Unlucky {
        fn rand_next(&self, _max: i32) -> i32 {
            0
        }
        fn event(&self, e: SimEvent) {
            self.0.event(e)
        }
    }
    let (sm, mut chars) = body_fixture();
    let mut p = player(&sm, &mut chars);
    let ctx = Unlucky(Recorder::default());
    p.damage_while_in_trees(&sm, &chars, &ctx).unwrap();
    assert_eq!(p.body_damage.parts.iter().filter(|b| b.scratched).count(), 1);
    let told = ctx.0.events.borrow();
    assert!(told.iter().any(|e| e.contains("AddHole")) && told.iter().any(|e| e.contains("PainFromScratch")));
}

/// Two or three characters and what stands between them.
#[derive(Default)]
struct Street {
    people: Vec<GameCharacter<()>>,
    /// Nobody walks past this `x`.
    wall: Option<f32>,
    window: Option<crate::character::state::WindowAhead>,
    smashed: Vec<pz_pathfind::mover::ObjectRef>,
}

impl StateWorld<()> for Street {
    fn character_mut(&mut self, id: i32) -> Option<&mut GameCharacter<()>> {
        self.people.iter_mut().find(|c| c.id == id)
    }
    fn take_character(&mut self, id: i32) -> Option<Box<GameCharacter<()>>> {
        let i = self.people.iter().position(|c| c.id == id)?;
        Some(Box::new(self.people.remove(i)))
    }
    fn put_character(&mut self, chr: Box<GameCharacter<()>>) {
        self.people.push(*chr);
    }
    fn characters_near(&self, _x: f32, _y: f32, _z: f32, _r: f32) -> Vec<i32> {
        self.people.iter().map(|c| c.id).collect()
    }
    fn line_clear_collide(&self, x0: f32, _y0: f32, x1: f32, _y1: f32, _z: i32, _ignore: Option<i32>, _flags: i32) -> bool {
        self.wall.is_some_and(|w| (x0 < w) != (x1 < w))
    }
    fn los_line_clear(&self, _from: (i32, i32, i32), _to: (i32, i32, i32), _doors: bool) -> crate::character::state::TestResults {
        use crate::character::state::TestResults::*;
        if self.window.is_some() { ClearThroughWindow } else { Clear }
    }
    fn window_ahead(&self, _from: (i32, i32, i32), _to: (i32, i32, i32), _pierces: bool) -> crate::character::state::WindowAhead {
        self.window.unwrap_or(crate::character::state::WindowAhead::Nothing)
    }
    fn smash_window_ahead(&mut self, window: pz_pathfind::mover::ObjectRef) {
        self.smashed.push(window);
        self.window = None;
    }
}

fn someone_at(sm: &pz_scripts::ScriptManager, id: i32, x: f32, lying: bool) -> GameCharacter<()> {
    let mut z = zombie_ahead(sm);
    z.id = id;
    z.vars.x = x;
    z.vars.on_floor = lying;
    z.vars.target = Some(1);
    z
}

/// Who comes for one goes before who lies on the floor, unless a wall is
/// between them.
#[test]
fn who_stands_goes_before_who_lies_down() {
    let (sm, mut chars) = body_fixture();
    let mut p = player(&sm, &mut chars);
    p.id = 1;
    bat(&sm, &mut p, 5);
    p.set_forward_direction(1.0, 0.0);
    let mut street = Street { people: vec![someone_at(&sm, 2, 0.6, true), someone_at(&sm, 3, 1.2, false)], ..Default::default() };
    let ctx = Fixed::default();
    let mut cx = StateCx::new(&sm, &chars, &ctx, &mut street);
    p.calculate_attack_vars(&mut cx);
    assert_eq!((p.attack_vars.target_standing, p.attack_vars.target_on_ground), (Some(3), None));
    assert!(p.attack_vars.targets_prone.is_empty(), "nobody looks at the floor with one coming");
    street.wall = Some(0.9);
    let mut cx = StateCx::new(&sm, &chars, &ctx, &mut street);
    p.calculate_attack_vars(&mut cx);
    assert_eq!((p.attack_vars.target_standing, p.attack_vars.target_on_ground), (None, Some(2)));
    assert!(p.attack_vars.aim_at_floor && p.vars.aim_at_floor);
}

/// A zombie that gets up is hit before those that lie there, and who crawls
/// before who does not move.
#[test]
fn on_the_floor_the_dangerous_ones_go_first() {
    let (sm, mut chars) = body_fixture();
    let mut p = player(&sm, &mut chars);
    p.id = 1;
    bat(&sm, &mut p, 5);
    p.set_forward_direction(1.0, 0.0);
    let mut crawler = someone_at(&sm, 3, 1.0, true);
    crawler.vars.crawling = true;
    let mut street = Street { people: vec![someone_at(&sm, 2, 0.6, true), crawler], ..Default::default() };
    let ctx = Fixed::default();
    let mut cx = StateCx::new(&sm, &chars, &ctx, &mut street);
    p.calculate_attack_vars(&mut cx);
    let order: Vec<i32> = p.attack_vars.targets_prone.iter().map(|h| h.target).collect();
    assert_eq!(order, [3, 2]);
}

/// A bat breaks the glass on its way, a shove does not go through it and
/// nothing gets past the boards.
#[test]
fn a_window_between_breaks_or_stops_the_blow() {
    use crate::character::state::WindowAhead;
    let glass = pz_pathfind::mover::ObjectRef { x: 1, y: 0, z: 0, id: 9 };
    let ctx = Fixed::default();
    let hits = |window, shove: bool| {
        let (sm, mut chars) = body_fixture();
        let mut p = player(&sm, &mut chars);
        p.id = 1;
        p.in_players = true;
        bat(&sm, &mut p, 5);
        p.set_forward_direction(1.0, 0.0);
        p.vars.do_shove = shove;
        let mut street = Street { people: vec![someone_at(&sm, 2, 0.7, false)], window: Some(window), ..Default::default() };
        let mut cx = StateCx::new(&sm, &chars, &ctx, &mut street);
        p.change_state(Some(swipe::instance()), &mut cx);
        p.vars.do_shove = shove;
        p.on_anim_event(&collision_check(), &mut cx);
        (p.vars.last_hit_count, street.smashed.len())
    };
    assert_eq!(hits(WindowAhead::Shut(glass), false), (1, 1));
    assert_eq!(hits(WindowAhead::Shut(glass), true), (0, 0));
    assert_eq!(hits(WindowAhead::Boarded, false), (0, 0));
    assert_eq!(hits(WindowAhead::Nothing, false), (1, 0));
}

/// Aiming with only somebody on the floor points the weapon down.
#[test]
fn the_weapon_points_at_the_floor_when_nobody_stands() {
    let (sm, mut chars) = body_fixture();
    let mut p = player(&sm, &mut chars);
    p.id = 1;
    bat(&sm, &mut p, 5);
    p.set_forward_direction(1.0, 0.0);
    p.vars.is_aiming = true;
    let mut street = Street { people: vec![someone_at(&sm, 2, 0.9, true)], ..Default::default() };
    let ctx = Fixed::default();
    p.update_aiming_stance(&mut StateCx::new(&sm, &chars, &ctx, &mut street));
    assert!(p.vars.aim_at_floor);
    street.people.push(someone_at(&sm, 3, 1.1, false));
    p.update_aiming_stance(&mut StateCx::new(&sm, &chars, &ctx, &mut street));
    assert!(!p.vars.aim_at_floor);
}

/// A game with its Lua: hooks are taken, and dice are never lucky.
#[derive(Default)]
struct Hooked {
    rec: Recorder,
    auto_drink: bool,
    hooks: &'static [&'static str],
    luck: f32,
}

impl SimContext for Hooked {
    fn trigger_hook(&self, name: &str) -> bool {
        self.hooks.contains(&name)
    }
    fn option_auto_drink(&self) -> bool {
        self.auto_drink
    }
    fn zomboid_globals(&self) -> &crate::character::ZomboidGlobals {
        &self.rec.globals
    }
    fn lore_zombies_fall_damage(&self) -> f64 {
        1.0
    }
    fn rand_next(&self, max: i32) -> i32 {
        (max - 1).max(0)
    }
    fn rand_next_range(&self, min: i32, _max: i32) -> i32 {
        min
    }
    fn rand_next_float(&self, _min: f32, _max: f32) -> f32 {
        self.luck
    }
    fn event(&self, e: SimEvent) {
        self.rec.event(e)
    }
}

/// The game's Lua decides what a pressed attack does, and what it asks for
/// is done the next time the player updates.
#[test]
fn an_attack_goes_through_the_hook() {
    use crate::character::player::{PlayerEvent, PlayerUpdate};
    let (sm, mut chars) = body_fixture();
    let mut p = player(&sm, &mut chars);
    p.id = 1;
    bat(&sm, &mut p, 5);
    p.player.authorize_hand_to_hand_action = true;
    let mut world = World(vec![]);
    let ctx = Hooked { hooks: &["Attack"], ..Default::default() };
    let mut cx = StateCx::new(&sm, &chars, &ctx, &mut world);
    let mut out = PlayerUpdate::default();
    p.attempt_attack(0.5, &mut out, &mut cx).unwrap();
    assert_eq!(out.events, [PlayerEvent::AttackHook { charge_delta: 0.5 }]);
    assert!(!p.vars.initiate_attack && p.vars.click_sound.is_none(), "the hook does it");
    p.player.asked_to_attack = Some(Some("Click".into()));
    p.attack_as_asked(&mut out, &mut cx).unwrap();
    assert_eq!(p.vars.click_sound.as_deref(), Some("Click"));
    assert_eq!(p.player.asked_to_attack, None, "only once");
}

/// A swing that starts at a zombie facing the player is not one from behind:
/// it said so every time (it looked at where the player faced), and a zombie
/// still reeling from the blow before jumped to the reeling from behind.
#[test]
fn a_swing_at_a_zombie_that_looks_back_is_not_from_behind() {
    use crate::character::player::PlayerUpdate;
    let (sm, mut chars) = body_fixture();
    let mut p = player(&sm, &mut chars);
    p.id = 1;
    bat(&sm, &mut p, 5);
    p.set_forward_direction(1.0, 0.0);
    let mut swing = |looks: f32| {
        p.vars.attack_started = false;
        let mut z = zombie_ahead(&sm);
        z.set_forward_direction(looks, 0.0);
        z.vars.hit_from_behind = looks < 0.0;
        let mut world = World(vec![z]);
        let ctx = Fixed::default();
        let mut cx = StateCx::new(&sm, &chars, &ctx, &mut world);
        p.pressed_attack(&mut PlayerUpdate::default(), &mut cx).unwrap();
        assert!(p.vars.attack_started, "it swings");
        assert_eq!(p.hit_info_list.len(), 1, "at the zombie");
        (p.vars.attack_from_behind, world.0[0].vars.hit_from_behind)
    };
    assert_eq!(swing(-1.0), (false, false), "face to face");
    assert_eq!(swing(1.0), (true, true), "its back");
}

/// Thirst is told of when there is nothing better to do, and the hook of
/// the game's Lua goes first.
#[test]
fn a_thirsty_player_drinks_by_itself() {
    let (sm, mut chars) = body_fixture();
    let mut p = player(&sm, &mut chars);
    let thirst = chars.sim.character_stats.field("THIRST").unwrap();
    let mut heard = |p: &mut GameCharacter<()>, ctx: Hooked| {
        p.stats.set(&thirst, 0.5);
        p.calculate_stats(&sm, &chars, &ctx).unwrap();
        let events = ctx.rec.events.borrow();
        events.iter().filter(|e| e.contains("AutoDrink")).cloned().collect::<Vec<_>>()
    };
    assert!(heard(&mut p, Hooked::default()).is_empty(), "the option is off");
    assert_eq!(heard(&mut p, Hooked { auto_drink: true, ..Default::default() }), ["AutoDrink"]);
    let hooked = heard(&mut p, Hooked { auto_drink: true, hooks: &["AutoDrink"], ..Default::default() });
    assert!(hooked.len() == 1 && hooked[0].starts_with("LuaHook"), "{hooked:?}");
    p.asleep = true;
    assert!(heard(&mut p, Hooked { auto_drink: true, ..Default::default() }).is_empty());
}

/// A zombie that falls from high up breaks its legs, or worse.
#[test]
fn a_zombie_that_falls_far_crawls() {
    let (sm, chars) = body_fixture();
    let fall = |levels: f32, luck: f32| {
        let ctx = Hooked { luck, ..Default::default() };
        let mut world = World(vec![]);
        let mut z = zombie_ahead(&sm);
        z.environment.square_has_chunk = true;
        let mut cx = StateCx::new(&sm, &chars, &ctx, &mut world);
        z.do_land(super::fall::iso_impact_speed_from_height(levels), &mut cx);
        let events = ctx.rec.events.borrow().join(" ");
        (z, events)
    };
    let (z, events) = fall(1.0, 0.1);
    assert!(events.contains("LandLight") && !events.contains("LandHeavy"), "{events}");
    assert!(z.health < 10.0 && !z.vars.become_crawler);
    // Half a chance of staying down, as if dead.
    let (z, events) = fall(2.0, 0.9);
    assert!(events.contains("LandHeavy") && z.zombie.fake_dead && z.environment.fall_on_front);
    let (z, events) = fall(12.0, 0.1);
    assert!(events.contains("FirstAidFracture"), "{events}");
    assert!(z.vars.become_crawler && !z.zombie.can_walk && z.zombie.crawler_type == 1 && !z.zombie.fake_dead);
}
