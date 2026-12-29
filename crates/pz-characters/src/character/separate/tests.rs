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
