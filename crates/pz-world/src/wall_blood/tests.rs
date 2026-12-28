//! Blood on hand-built walls (made-up sprites).

use super::*;
use crate::objects::{IsoObject, IsoWindow};
use crate::sprite::{test_tables, PropertyValueMap};
use crate::square::set_matrix_bit;
use crate::{IsoChunk, IsoGridSquare, ObjectSlot};

struct World {
    cell: IsoCell,
    meta: IsoMetaGrid,
    sprites: IsoSpriteManager,
}

/// The properties `SetCustomPropertyValues` expects.
const CUSTOM_VALUES: [&str; 11] = [
    "WindowN", "WindowW", "DoorWallN", "DoorWallW", "WallSE", "tree", "lightR", "lightG", "lightB", "ItemHeight",
    "Surface",
];

fn sprite(sprites: &mut IsoSpriteManager, name: &str, id: i32, props: &[&str]) -> usize {
    let s = sprites.add_sprite(name, id);
    let (tables, alias) = (sprites.tables.clone(), sprites.alias.clone());
    sprites.sprites[s].name = Some(name.to_string());
    for p in props {
        sprites.sprites[s].properties.set(&tables, &alias, p, "", true);
    }
    s
}

/// Squares (1..=5, 1..=5) with a west wall on the row x = 3, between y = 2
/// and y = 4.
fn world() -> World {
    let mut sprites = IsoSpriteManager::new(test_tables());
    let mut map = PropertyValueMap::default();
    for k in CUSTOM_VALUES {
        map.entry(k);
    }
    sprites.generate_alias_map(map, &[]).unwrap();
    sprite(&mut sprites, "wall", 500, &["cutW"]);
    for i in 0..40 {
        sprite(&mut sprites, &format!("overlay_blood_wall_01_{i}"), 600 + i, &[]);
        sprite(&mut sprites, &format!("overlay_blood_fence_01_{i}"), 700 + i, &[]);
    }
    let wall = sprites.named_map["wall"];
    let mut cell = IsoCell::default();
    let mut chunk = IsoChunk::new(0, 0);
    for (x, y) in (1..=5).flat_map(|x| (1..=5).map(move |y| (x, y))) {
        let mut sq = IsoGridSquare::new(x, y, 0);
        sq.collide_matrix = 0;
        if x == 3 && (2..=4).contains(&y) {
            sq.collide_matrix = set_matrix_bit(0, 0, 1, 1, true);
            let o = IsoObject::new(1, ObjectKind::Object, Some(wall));
            sq.objects.push(ObjectSlot::new(o));
            sq.recalc_properties(&sprites);
        }
        chunk.set_square(x, y, 0, Some(sq.into()));
    }
    cell.chunks.insert((0, 0), chunk);
    World { cell, meta: IsoMetaGrid::empty(), sprites }
}

fn splats(w: &World, at: Pos) -> Vec<String> {
    let sq = w.cell.get_grid_square(at.0, at.1, at.2).unwrap();
    let sq = sq.borrow();
    let mut names = Vec::new();
    for o in sq.objects.iter() {
        for s in o.borrow().wall_blood_splats.iter().flatten() {
            names.push(w.sprites.sprites[s.sprite.unwrap()].name.clone().unwrap());
        }
    }
    names
}

fn throw(w: &World, from: Pos, reach: i32, draws: &[i32]) -> Vec<Pos> {
    let mut draws = draws.iter().copied();
    splat(&w.cell, &w.meta, &w.sprites, from, reach, 12.0, &mut |n| draws.next().unwrap_or(0).min(n - 1))
}

#[test]
fn it_lands_on_the_first_wall_within_reach() {
    let w = world();
    // From two squares away, with a reach of two, it does not get there.
    assert!(throw(&w, (5, 3, 0), 2, &[]).is_empty());
    // Not on two walls (1), some height, the second sheet row, column 2.
    assert_eq!(throw(&w, (5, 3, 0), 3, &[1, 50, 1, 2]), vec![(3, 3, 0)]);
    assert_eq!(splats(&w, (3, 3, 0)), ["overlay_blood_wall_01_10"]);
    assert!(splats(&w, (3, 2, 0)).is_empty() && splats(&w, (3, 4, 0)).is_empty());
}

#[test]
fn it_can_span_two_walls() {
    let w = world();
    let mut changed = throw(&w, (3, 3, 0), 1, &[0, 1, 50, 1, 1]);
    changed.sort();
    assert_eq!(changed, vec![(3, 3, 0), (3, 4, 0)]);
    assert_eq!(splats(&w, (3, 3, 0)), ["overlay_blood_wall_01_27"]);
    assert_eq!(splats(&w, (3, 4, 0)), ["overlay_blood_wall_01_26"]);
}

#[test]
fn a_broken_window_takes_none_and_a_wall_keeps_the_last_ones() {
    let w = world();
    for i in 0..40 {
        throw(&w, (3, 3, 0), 1, &[1, 50, 0, i % 4]);
    }
    assert_eq!(splats(&w, (3, 3, 0)).len(), MOST_ON_A_WALL);
    let sq = w.cell.get_grid_square(3, 2, 0).unwrap();
    sq.borrow().objects.iter().next().unwrap().ref_handle().borrow_mut().kind = ObjectKind::Window(IsoWindow { destroyed: true, ..Default::default() });
    assert!(throw(&w, (3, 2, 0), 1, &[1, 50, 0, 0]).is_empty());
}
