use super::super::context::{SimContext, SimEvent};
use super::super::state::StateWorld;
use super::super::thermoregulator::body_tests::body_fixture;
use super::super::tests::player;
use super::*;
use pz_scripts::ScriptManager;

type Chr = GameCharacter<()>;

fn person(sm: &ScriptManager, id: i32, x: f32, y: f32) -> Box<Chr> {
    let mut c = Box::new(Chr::new(sm, CharacterKind::Zombie));
    c.id = id;
    (c.vars.x, c.vars.y, c.vars.next_x, c.vars.next_y) = (x, y, x, y);
    c.path.current_square = Some((x.floor() as i32, y.floor() as i32, 0));
    c
}

/// The heaps of squares find the same ones as asking everybody.
#[test]
fn those_around_are_the_ones_that_overlap() {
    let sm = ScriptManager::default();
    let mut n = 11u32;
    let mut some = || {
        n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (n >> 12) as f32 / 1_048_576.0 * 12.0 - 6.0
    };
    let list: Vec<Box<Chr>> = (0..400).map(|id| person(&sm, id, some(), some())).collect();
    let mut crowd = Crowd::default();
    crowd.gather(&list, &[(0.0, 0.0)]);
    let mut places: Vec<InCrowd> = list.iter().filter_map(|c| c.in_crowd()).collect();
    for i in 0..places.len() {
        let me = places[i];
        let mut found = Vec::new();
        crowd.around(&me, 0.0, &mut found);
        let mut found: Vec<i32> = found.iter().map(|c| c.id).collect();
        found.sort_unstable();
        let near = |c: &&InCrowd| c.id != me.id && (c.x - me.x).hypot(c.y - me.y) < 0.6;
        let wanted: Vec<i32> = places.iter().filter(near).map(|c| c.id).collect();
        assert_eq!(found, wanted, "{i}");
        // It is pushed somewhere else before the next one asks.
        let at = (me.x + some() / 6.0, me.y + some() / 6.0);
        crowd.moved(&me, at);
        (places[i].x, places[i].y) = at;
    }
}

/// Nobody far from every player is worth the trouble, nor one on the floor.
#[test]
fn only_the_standing_ones_that_are_seen_take_up_room() {
    let sm = ScriptManager::default();
    let mut list = vec![person(&sm, 1, 0.0, 0.0), person(&sm, 2, 0.2, 0.0), person(&sm, 3, 200.0, 0.0), person(&sm, 4, 0.1, 0.0)];
    list[3].vars.on_floor = true;
    let mut crowd = Crowd::default();
    crowd.gather(&list, &[(1.0, 1.0)]);
    let mut found = Vec::new();
    crowd.around(&list[0].in_crowd().unwrap(), 0.0, &mut found);
    assert_eq!(found.iter().map(|c| c.id).collect::<Vec<_>>(), [2]);
}

/// Always the last one of what can come out: nobody trips by chance.
#[derive(Default)]
struct Steady(RefCell<Vec<String>>);

impl SimContext for Steady {
    fn rand_next(&self, max: i32) -> i32 {
        (max - 1).max(0)
    }
    fn event(&self, e: SimEvent) {
        self.0.borrow_mut().push(format!("{e:?}"));
    }
}

/// Others standing around, perhaps behind a wall.
#[derive(Default)]
struct Yard {
    others: Vec<Box<Chr>>,
    wall: bool,
    unloaded: bool,
}

impl StateWorld<()> for Yard {
    fn character_mut(&mut self, id: i32) -> Option<&mut Chr> {
        self.others.iter_mut().map(|c| &mut **c).find(|c| c.id == id)
    }
    fn is_blocked_to(&self, a: (i32, i32, i32), b: (i32, i32, i32)) -> bool {
        self.wall && a != b
    }
    fn is_unloaded(&self, _x: i32, _y: i32) -> bool {
        self.unloaded
    }
    fn crowd_around(&mut self, me: &InCrowd, reach: f32, out: &mut Vec<InCrowd>) {
        let near = |c: &InCrowd| (c.x - me.x).hypot(c.y - me.y) < c.width + me.width + reach;
        out.extend(self.others.iter().filter_map(|c| c.in_crowd()).filter(near));
    }
}

/// Two in the same place end apart, unless there is a wall between them.
#[test]
fn they_push_each_other_apart() {
    let (sm, chars) = body_fixture();
    let ctx = Steady::default();
    for (wall, moved) in [(false, true), (true, false)] {
        let mut z = person(&sm, 1, 1.02, 0.5);
        let mut yard = Yard { others: vec![person(&sm, 2, 0.95, 0.5)], wall, ..Default::default() };
        for _ in 0..200 {
            z.separate(&mut StateCx::new(&sm, &chars, &ctx, &mut yard));
        }
        assert_eq!(z.vars.next_x > 1.5, moved, "{}", z.vars.next_x);
        assert!(z.vars.next_x < 1.56 && z.vars.next_y == 0.5, "{} {}", z.vars.next_x, z.vars.next_y);
    }
}

fn runner(sm: &ScriptManager, chars: &mut crate::Characters) -> Chr {
    let mut p = player(sm, chars);
    p.id = 1;
    (p.vars.next_x, p.vars.next_y) = (0.4, 0.5);
    (p.vars.x, p.vars.y) = (0.4, 0.5);
    p.path.current_square = Some((0, 0, 0));
    p.set_var_float("WalkSpeed", 0.8);
    p.player.running_time = 1.0;
    p.player.now_ms = 10_000;
    p.player_moving = true;
    p
}

/// Who runs into one goes on; into another right after, staggers.
#[test]
fn a_runner_staggers_at_the_second_one() {
    let (sm, mut chars) = body_fixture();
    let ctx = Steady::default();
    let mut p = runner(&sm, &mut chars);
    let mut yard = Yard { others: vec![person(&sm, 2, 0.8, 0.5)], ..Default::default() };
    p.separate(&mut StateCx::new(&sm, &chars, &ctx, &mut yard));
    assert_eq!((p.vars.bumped_chr, p.vars.bump_nbr, p.vars.bump_fall), (Some(2), 0, false));
    assert!(!yard.others[0].vars.bump_type.is_empty());
    yard.others = vec![person(&sm, 3, 0.8, 0.5)];
    p.player.now_ms += 500;
    p.separate(&mut StateCx::new(&sm, &chars, &ctx, &mut yard));
    assert_eq!((p.vars.bumped_chr, p.vars.bump_nbr, p.vars.bump_fall), (Some(3), 1, false));
}

/// Who sprints into one falls over it.
#[test]
fn a_sprinter_falls_over_the_first() {
    let (sm, mut chars) = body_fixture();
    let ctx = Steady::default();
    let mut p = runner(&sm, &mut chars);
    p.environment.sprinting = true;
    let mut yard = Yard { others: vec![person(&sm, 2, 0.8, 0.5)], ..Default::default() };
    p.separate(&mut StateCx::new(&sm, &chars, &ctx, &mut yard));
    assert!(p.vars.bump_fall && !p.vars.bump_done);
    assert_eq!(p.variable_string("TripObstacleType"), "zombie");
}

/// A zombie on its way where nothing is loaded leaves the world; one that
/// only stands there does not.
#[test]
fn a_zombie_walks_off_the_loaded_map() {
    let (sm, chars) = body_fixture();
    let ctx = Steady::default();
    let mut yard = Yard { unloaded: true, ..Default::default() };
    let mut z = person(&sm, 7, 1.0, 0.5);
    z.moving_postupdate(&mut StateCx::new(&sm, &chars, &ctx, &mut yard));
    assert_eq!(*ctx.0.borrow(), [""; 0]);
    z.change_state(Some(crate::character::states::zombie::walk_toward()), &mut StateCx::new(&sm, &chars, &ctx, &mut yard));
    ctx.0.borrow_mut().clear();
    z.moving_postupdate(&mut StateCx::new(&sm, &chars, &ctx, &mut yard));
    assert_eq!(*ctx.0.borrow(), ["ZombieWalkedOff(7)"]);
}
