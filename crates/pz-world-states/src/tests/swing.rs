//! A weapon swung at doors, windows, barricades and trees.

use pz_characters::character::state::cx::{BlowLanded, ObjectBlow};

use super::*;

const WEST: (f32, f32) = (-1.0, 0.0);
const NORTH: (f32, f32) = (0.0, -1.0);

fn someone(x: f32, y: f32) -> Thumper {
    Thumper { zombie: false, ..Thumper::of(&zombie(x, y, 0)) }
}

fn axe() -> ObjectBlow {
    ObjectBlow { door_damage: 20, tree_damage: 35, door_sound: Some("AxeHitDoor".into()) }
}

fn swing(w: &mut World, at: (f32, f32), look: (f32, f32), blow: &ObjectBlow) -> BlowLanded {
    w.adapter().blow_ahead(&someone(at.0, at.1), look, true, blow)
}

#[test]
fn an_axe_opens_a_way_through_a_door() {
    let mut w = World::new();
    let d = w.add(12, 12, "door_w_mat", door(false, 50), true);
    let health = |w: &World| match &w.object(d)?.borrow().kind {
        ObjectKind::Door(d) => Some(d.health),
        _ => None,
    };
    // Looking at another side, or from too far: nothing.
    assert_eq!(swing(&mut w, (12.5, 12.5), NORTH, &axe()), BlowLanded::Nothing);
    assert_eq!(swing(&mut w, (14.5, 12.5), WEST, &axe()), BlowLanded::Nothing);
    assert_eq!(health(&w), Some(50));
    // From inside, then from the other side of the edge.
    assert_eq!(swing(&mut w, (12.5, 12.5), WEST, &axe()), BlowLanded::Thumpable);
    assert_eq!(health(&w), Some(30));
    assert_eq!(w.engine.played, ["AxeHitDoor"]);
    assert_eq!(swing(&mut w, (11.5, 12.5), (1.0, 0.0), &axe()), BlowLanded::Thumpable);
    assert_eq!(health(&w), Some(10));
    assert_eq!(swing(&mut w, (12.5, 12.5), WEST, &axe()), BlowLanded::Thumpable);
    assert_eq!(health(&w), None);
    assert!(w.engine.items.iter().any(|i| i == "Base.UnusableWood"));
}

#[test]
fn a_window_breaks_and_a_barricade_goes_first() {
    let mut w = World::new();
    let kind = window(&w, 50);
    let win = w.add(12, 12, "window_w", kind, true);
    w.barricade(12, 12, IsoDirections::W, &[150]);
    let smashed = |w: &World| matches!(&w.object(win).unwrap().borrow().kind, ObjectKind::Window(w) if w.destroyed);
    // Two blows for the plank, one for the glass.
    for _ in 0..2 {
        assert_eq!(swing(&mut w, (12.5, 12.5), WEST, &axe()), BlowLanded::Thumpable);
        assert!(!smashed(&w));
    }
    assert_eq!(swing(&mut w, (12.5, 12.5), WEST, &axe()), BlowLanded::Thumpable);
    assert!(smashed(&w));
    // Broken already, a swing passes through it.
    assert_eq!(swing(&mut w, (12.5, 12.5), WEST, &axe()), BlowLanded::Nothing);
}

#[test]
fn a_felled_tree_leaves_its_logs() {
    let mut w = World::new();
    let tree = pz_world::objects::IsoTree { size: 3, log_yield: 2, damage: 80 };
    let r = w.add(12, 11, "tree_a", ObjectKind::Tree(tree), false);
    // A knife does nothing to it.
    let knife = ObjectBlow { door_damage: 1, ..Default::default() };
    assert_eq!(swing(&mut w, (12.5, 12.5), NORTH, &knife), BlowLanded::Nothing);
    for _ in 0..2 {
        assert_eq!(swing(&mut w, (12.5, 12.5), NORTH, &axe()), BlowLanded::Tree);
        assert!(w.object(r).is_some());
    }
    assert_eq!(swing(&mut w, (12.5, 12.5), NORTH, &axe()), BlowLanded::Tree);
    assert!(w.object(r).is_none());
    // One of the two logs is thinner.
    for item in ["Base.Log", "Base.Sapling", "Base.Splinters"] {
        assert_eq!(w.engine.items.iter().filter(|i| *i == item).count(), 1, "{:?}", w.engine.items);
    }
    assert!(w.engine.played.iter().any(|s| s == "ChopTree"));
}

/// The glass on the straight way is found from either side; boards stop
/// what does not fit between them, and a sheet of metal stops all.
#[test]
fn the_window_in_the_way_of_a_blow() {
    use pz_characters::character::state::cx::WindowAhead;
    let mut w = World::new();
    let kind = window(&w, 50);
    let win = w.add(12, 12, "window_w", kind, true);
    let (inside, outside) = ((12, 12, 0), (11, 12, 0));
    let ahead = |w: &mut World, a, b, pierces| w.adapter().window_in_the_way(a, b, pierces);
    assert_eq!(ahead(&mut w, inside, outside, false), WindowAhead::Shut(win));
    assert_eq!(ahead(&mut w, (10, 12, 0), (13, 12, 0), false), WindowAhead::Shut(win));
    assert_eq!(ahead(&mut w, inside, (13, 12, 0), false), WindowAhead::Nothing);
    w.barricade(12, 12, IsoDirections::W, &[150]);
    assert_eq!(ahead(&mut w, inside, outside, false), WindowAhead::Boarded);
    assert_eq!(ahead(&mut w, outside, inside, true), WindowAhead::Shut(win));
    w.barricade(11, 12, IsoDirections::E, &[150, 150, 150]);
    assert_eq!(ahead(&mut w, inside, outside, true), WindowAhead::Boarded);
}

/// What a vehicle runs over breaks as it did in the original: first it
/// looks broken, then it is gone; a tree loses a part of what it has left.
#[test]
fn a_vehicle_breaks_what_its_tile_says() {
    use crate::{Plant, VehicleBlow};
    let mut w = World::new();
    let post = w.add(12, 12, "post_by_car", ObjectKind::Object, false);
    let tree = pz_world::objects::IsoTree::of_size(5);
    let whole = tree.damage;
    let tree = w.add(13, 12, "tree_a", ObjectKind::Tree(tree), false);
    let mut near = Vec::new();
    w.adapter().vehicle_obstacles_on((12, 12, 0), &mut near);
    assert_eq!((near.len(), near[0].breaks_from_kmh, near[0].stops), (1, Some(20.0), true));
    near.clear();
    w.adapter().vehicle_obstacles_on((13, 12, 0), &mut near);
    assert_eq!((near.len(), near[0].plant, near[0].slow_factor()), (1, Some(Plant::Tree), 0.0));
    let mut hit = |w: &mut World, r, amount| w.adapter().hit_by_vehicle(r, amount, (10.0, 12.0), VehicleBlow::Contact);
    assert_eq!(hit(&mut w, tree, 500.0), Some("VehicleHitTree"));
    let left = |w: &World| w.object(tree).map(|o| match &o.borrow().kind {
        ObjectKind::Tree(t) => t.damage,
        _ => 0,
    });
    assert_eq!(left(&w), Some(whole - whole / 20));
    // A light touch, then enough to show.
    assert_eq!(hit(&mut w, post, 50.0), Some("VehicleHitObject"));
    assert!(w.object(post).is_some());
    hit(&mut w, post, 100.0);
    assert!(w.object(post).is_some(), "broken, but there");
    // What is left of it is no longer for vehicles to break.
    hit(&mut w, post, 1000.0);
    assert!(w.object(post).is_some());
    let bin = w.add(11, 12, "bin_by_car", ObjectKind::Object, false);
    hit(&mut w, bin, 500.0);
    assert!(w.object(bin).is_some());
    hit(&mut w, bin, 150.0);
    assert!(w.object(bin).is_none());
    assert_eq!(hit(&mut w, bin, 150.0), None);
}
