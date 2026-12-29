//! Being run over, with invented characters.

use std::cell::RefCell;

use crate::character::rules::SandboxRules;
use crate::character::state::{NullWorld, StateCx};
use crate::character::thermoregulator::body_tests::body_fixture;
use crate::character::vehicles::VehicleHit;
use crate::character::{CharacterKind, GameCharacter, SimContext, SimEvent};

/// A draw below 100 is always `luck`; the others are the least.
struct Luck {
    luck: i32,
    rules: SandboxRules,
    events: RefCell<Vec<String>>,
}

impl SimContext for Luck {
    fn rand_next(&self, max: i32) -> i32 {
        if max == 100 { self.luck } else { 0 }
    }
    fn rand_next_range(&self, min: i32, _max: i32) -> i32 {
        min
    }
    fn rand_next_float(&self, min: f32, _max: f32) -> f32 {
        min
    }
    fn rules(&self) -> &SandboxRules {
        &self.rules
    }
    fn blood_level(&self) -> i32 {
        3
    }
    fn event(&self, e: SimEvent) {
        self.events.borrow_mut().push(format!("{e:?}"));
    }
}

fn luck(luck: i32) -> Luck {
    Luck { luck, rules: SandboxRules::DEFAULT, events: RefCell::default() }
}

fn hit(speed: f32) -> VehicleHit {
    VehicleHit { speed, dir: (3.0, 0.0), at: (0.0, 0.0), first: true, driver: None }
}

fn run(chr: &mut GameCharacter<()>, hit: &VehicleHit, ctx: &Luck) {
    let (sm, chars) = body_fixture();
    let mut world = NullWorld;
    chr.on_hit_by_vehicle(hit, &mut StateCx::new(&sm, &chars, ctx, &mut world));
}

fn someone(kind: CharacterKind) -> GameCharacter<()> {
    let mut c = GameCharacter::new(&body_fixture().0, kind);
    (c.vars.forward_x, c.vars.forward_y) = (1.0, 0.0);
    c
}

#[test]
fn a_slow_car_makes_a_zombie_stagger_and_a_fast_one_throws_it_down() {
    let mut z = someone(CharacterKind::Zombie);
    let health = z.health;
    run(&mut z, &hit(2.5), &luck(99));
    assert!(z.vars.stagger_back && !z.vars.knocked_down && z.vars.vehicle_collision);
    assert!(z.vars.hit_from_behind, "it looks where the car goes");
    assert!(z.zombie.unbalanced_level >= 0.35);
    assert!((health - z.health - 10.0 * (0.5f32 / 18.0).powi(2)).abs() < 1e-4);

    let mut z = someone(CharacterKind::Zombie);
    let ctx = luck(99);
    run(&mut z, &hit(14.0), &ctx);
    assert!(z.vars.knocked_down && z.is_dead());
    assert!(ctx.events.borrow().iter().any(|e| e.starts_with("CharacterSplatBloodFloorBig")));
}

#[test]
fn one_that_is_pushed_along_or_lies_under_a_wheel_is_hurt_little() {
    let mut z = someone(CharacterKind::Zombie);
    let health = z.health;
    run(&mut z, &VehicleHit { first: false, ..hit(12.0) }, &luck(99));
    assert_eq!(z.health, health);

    let mut z = someone(CharacterKind::Zombie);
    z.vars.on_floor = true;
    z.zombie.fake_dead = true;
    run(&mut z, &hit(5.1), &luck(99));
    assert!((health - z.health - 0.125).abs() < 1e-4, "{}", health - z.health);
    assert_eq!(z.vars.hit_reaction, "Floor");
    assert!(!z.zombie.fake_dead && !z.vars.knocked_down);
}

#[test]
fn the_sandbox_says_what_a_car_does_to_a_player() {
    let hurt = |level: i32| {
        let mut p = someone(CharacterKind::Player);
        let ctx = Luck { rules: SandboxRules { damage_to_player_from_hit_by_a_car: level, ..SandboxRules::DEFAULT }, ..luck(99) };
        run(&mut p, &hit(15.0), &ctx);
        assert!(p.vars.knocked_down && p.vars.hit_reaction == "HitReaction");
        let parts = p.body_damage.parts.iter().filter(|b| b.health < 100.0).count();
        let told = ctx.events.borrow().iter().any(|e| e.contains("CARHITDAMAGE"));
        (parts, told)
    };
    assert_eq!(hurt(1), (0, false));
    assert_eq!(hurt(3), (1, true));
}

/// A reticle to the east of whoever sits at (5, 5).
struct Street;

impl crate::character::state::StateWorld<()> for Street {
    fn aim_reticle_iso(&self, _chr: i32) -> (f32, f32) {
        (9.0, 5.0)
    }
}

#[test]
fn who_drives_looks_where_the_car_goes_or_where_they_aim() {
    use crate::character::player::{NoInput, PlayerUpdate};
    use crate::character::states::ids;
    let (sm, mut chars) = body_fixture();
    let mut p = crate::character::tests::player(&sm, &mut chars);
    let ctx = luck(99);
    (p.vars.x, p.vars.y) = (5.0, 5.0);
    p.path.vehicle = Some(1);
    p.set_forward_direction(1.0, 0.0);
    p.environment.in_vehicle = true;
    p.environment.vehicle_driver = true;
    p.environment.vehicle_forward = (0.0, 1.0);
    p.environment.vehicle_speed_kmh = -5.0;
    let mut registry = crate::character::state::StateRegistry::with_ported();
    let idle = registry.get_or_opaque(ids::IDLE.0);
    p.change_state(Some(idle), &mut StateCx::new(&sm, &chars, &ctx, &mut Street));
    let sit = |p: &mut GameCharacter<()>| {
        p.update_while_in_vehicle(&NoInput, &mut PlayerUpdate::default(), &mut StateCx::new(&sm, &chars, &ctx, &mut Street)).unwrap();
        (p.vars.forward_x.round(), p.vars.forward_y.round())
    };
    assert_eq!(sit(&mut p), (0.0, 1.0), "with the car");
    assert!(p.looks_behind(), "it goes back");
    p.player.input.force_aim = true;
    assert_eq!(sit(&mut p), (1.0, 0.0), "at the reticle");
    assert!(p.environment.looking_while_in_vehicle && p.vars.is_aiming, "through a closed window");
    assert!(!p.looks_behind());
    p.environment.vehicle_window_clear = true;
    assert_eq!(sit(&mut p), (1.0, 0.0));
    assert!(!p.environment.looking_while_in_vehicle && p.player.is_charging, "ready to shoot");
}
