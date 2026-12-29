use super::*;
use pz_characters::character::CharacterKind;
use pz_scripts::ScriptManager;

struct Clock(std::cell::Cell<u32>);

impl SimContext for Clock {
    fn rand_next(&self, bound: i32) -> i32 {
        self.0.set(self.0.get().wrapping_mul(1_664_525).wrapping_add(1_013_904_223));
        ((self.0.get() >> 8) % bound.max(1) as u32) as i32
    }
    fn thirty_fps_multiplier(&self) -> f32 {
        0.5
    }
}

fn idle(sm: &ScriptManager, id: i32, x: f32, y: f32) -> Box<LuaGameCharacter> {
    let mut z = Box::new(LuaGameCharacter::new(sm, CharacterKind::Zombie));
    z.id = id;
    (z.vars.x, z.vars.y) = (x, y);
    (z.vars.time_since_seen_flesh, z.zombie.time_since_respond_to_sound) = (5000.0, 5000.0);
    z.turn.still = true;
    z
}

fn rules(age: f64) -> Rules<'static> {
    let config = ZombieConfig {
        rally_group_size: 4,
        rally_travel_distance: 20,
        rally_group_separation: 15,
        rally_group_radius: 3,
        ..Default::default()
    };
    Rules { config, meta: None, age, survived: 24.0, alarmed: &[] }
}

/// A second of the game, going through everybody once; what it asked of them.
fn second(groups: &mut ZombieGroups, list: &mut [Box<LuaGameCharacter>], age: f64) -> Vec<(i32, Rally)> {
    let mut asked = Vec::new();
    for _ in 0..61 {
        groups.update(list, &Clock(7.into()), &rules(age));
        asked.extend(list.iter_mut().filter_map(|z| Some((z.id, z.zombie.rally.take()?))));
    }
    asked
}

/// Those that are near make groups no bigger than they can be, and go to
/// the first of theirs; one that is far has its own.
#[test]
fn idle_zombies_gather_around_the_first() {
    let sm = ScriptManager::default();
    let mut list: Vec<_> = (0..6).map(|i| idle(&sm, i, 100.0 + i as f32 * 2.0, 100.0)).collect();
    list.push(idle(&sm, 6, 300.0, 100.0));
    let mut groups = ZombieGroups::default();
    second(&mut groups, &mut list, 0.0);
    let of = |i: usize| list[i].zombie.group.map(|g| g.0);
    assert_eq!([of(0), of(1), of(2), of(3)], [Some(0); 4]);
    assert_eq!([of(4), of(5), of(6)], [Some(1), Some(1), Some(2)]);
    let asked = second(&mut groups, &mut list, 0.0);
    assert!(asked.iter().any(|(id, r)| *id == 3 && matches!(r, Rally::To(x, y, 0) if (97..=103).contains(x) && (97..=103).contains(y))), "{asked:?}");
    assert!(asked.iter().all(|(id, _)| [2, 3].contains(id)), "{asked:?}");
}

/// The one that leads goes away from the leader beside it, every five
/// minutes of the game.
#[test]
fn leaders_keep_apart() {
    let sm = ScriptManager::default();
    let mut list: Vec<_> = (0..8).map(|i| idle(&sm, i, 100.0 + (i / 4) as f32 * 5.0, 100.0)).collect();
    let mut groups = ZombieGroups::default();
    second(&mut groups, &mut list, 0.0);
    let asked = second(&mut groups, &mut list, 0.1);
    assert!(asked.contains(&(0, Rally::Away(-5.0, 0.0))), "{asked:?}");
    assert!(asked.contains(&(4, Rally::Away(5.0, 0.0))), "{asked:?}");
    assert_eq!(second(&mut groups, &mut list, 0.12), []);
}

/// One that sees somebody leaves; without its leader the group follows the
/// next one, and an empty one goes.
#[test]
fn a_group_goes_on_without_its_leader() {
    let sm = ScriptManager::default();
    let mut list: Vec<_> = (0..3).map(|i| idle(&sm, i, 100.0 + i as f32, 100.0)).collect();
    let mut groups = ZombieGroups::default();
    second(&mut groups, &mut list, 0.0);
    list[0].vars.target = Some(99);
    for _ in 0..3 {
        second(&mut groups, &mut list, 0.0);
    }
    assert_eq!(list[0].zombie.group, None);
    assert_eq!((groups.groups[0].leader, groups.groups[0].size), (1, 2));
    list.truncate(1);
    for _ in 0..3 {
        second(&mut groups, &mut list, 0.0);
    }
    assert_eq!((groups.groups[0].size, groups.free.len()), (0, 1));
}

/// Those beside a car with an alarm set it off sooner or later; one that is
/// farther does not.
#[test]
fn a_zombie_beside_a_car_sets_its_alarm_off() {
    let sm = ScriptManager::default();
    let mut list: Vec<_> = (0..4).map(|i| idle(&sm, i, 100.0 + i as f32, 100.0)).collect();
    let mut groups = ZombieGroups::default();
    let clock = Clock(3.into());
    let rules = Rules { alarmed: &[(110.0, 100.0, 0), (101.0, 103.0, 0)], ..rules(0.0) };
    for _ in 0..60 * 120 {
        groups.update(&mut list, &clock, &rules);
    }
    assert_eq!(groups.set_off, [1]);
}
