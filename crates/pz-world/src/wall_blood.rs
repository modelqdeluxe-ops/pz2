//! Blood thrown on the walls near a wound (`IsoGridSquare.splatBlood`).
//!
//! From the square of whoever bleeds it looks north and west, one square at
//! a time, for the first wall in the way, and puts one splat on it, or one
//! that spans two walls when the wall goes on.

use crate::objects::{ObjectKind, WallBloodSplat};
use crate::sprite::{IsoFlagType, IsoSpriteManager};
use crate::{IsoCell, IsoMetaGrid};

/// The most splats a wall keeps in a saved game; more than these are never
/// looked at again.
const MOST_ON_A_WALL: usize = 32;

type Pos = (i32, i32, i32);

/// One way blood flies: the wall it hits and the columns of the sheets.
struct Way {
    /// A step towards the wall.
    step: (i32, i32),
    /// Along the wall.
    along: (i32, i32),
    wall: IsoFlagType,
    fence: IsoFlagType,
    /// The first of the four columns of the sheet for this kind of wall.
    column: i32,
    /// The first splat that spans two walls, and which half goes first.
    pair: i32,
    first_half: i32,
}

/// Throws blood from `from` up to `reach` squares away, `age` hours into the
/// world. `rand(n)` is `Rand.Next(n)`. Returns the squares whose walls
/// changed.
pub fn splat(cell: &IsoCell, meta: &IsoMetaGrid, sprites: &IsoSpriteManager, from: Pos, reach: i32, age: f32, rand: &mut dyn FnMut(i32) -> i32) -> Vec<Pos> {
    let f = &sprites.tables.flag;
    let west = Way { step: (-1, 0), along: (0, 1), wall: f.cutW, fence: f.HoppableW, column: 0, pair: 24, first_half: 1 };
    let north = Way { step: (0, -1), along: (1, 0), wall: f.cutN, fence: f.HoppableN, column: 4, pair: 28, first_half: 0 };
    let mut changed = Vec::new();
    for way in [west, north] {
        for d in 0..reach {
            let at = (from.0 + way.step.0 * d, from.1 + way.step.1 * d, from.2);
            if cell.get_grid_square(at.0, at.1, at.2).is_none() {
                break;
            }
            if blocked(cell, meta, at, way.step) {
                hit(cell, meta, sprites, at, &way, age, rand, &mut changed);
                break;
            }
        }
    }
    changed
}

/// Whether the way out of `at` by `step` is closed.
fn blocked(cell: &IsoCell, meta: &IsoMetaGrid, at: Pos, step: (i32, i32)) -> bool {
    cell.get_grid_square(at.0, at.1, at.2).is_some_and(|sq| sq.borrow().test_collide_adjacent(meta, step.0, step.1, 0))
}

#[allow(clippy::too_many_arguments)]
fn hit(cell: &IsoCell, meta: &IsoMetaGrid, sprites: &IsoSpriteManager, at: Pos, way: &Way, age: f32, rand: &mut dyn FnMut(i32) -> i32, changed: &mut Vec<Pos>) {
    let beside = |n: i32| (at.0 + way.along.0 * n, at.1 + way.along.1 * n, at.2);
    // Which of the walls beside it the wall goes on to. For west walls the
    // original looks south for the lower one and north for the upper one,
    // and then takes them the other way round.
    let (low, high) = if way.along.0 == 1 { (-1, 1) } else { (1, -1) };
    let min = if blocked(cell, meta, beside(low), way.step) { -1 } else { 0 };
    let max = if blocked(cell, meta, beside(high), way.step) { 1 } else { 0 };
    let mut pair = None;
    if max > min && rand(2) == 0 {
        pair = Some(if max - min > 1 { if rand(2) == 0 { (-1, 0) } else { (0, 1) } } else { (min, max) });
    }
    rand(100);
    let whole_wall = |p: Pos| {
        let f = &sprites.tables.flag;
        cell.get_grid_square(p.0, p.1, p.2).is_some_and(|sq| {
            let sq = sq.borrow();
            sq.has(way.wall) && !sq.has(f.WallSE) && !sq.has(way.fence)
        })
    };
    if let Some((a, b)) = pair.filter(|p| whole_wall(beside(p.0)) && whole_wall(beside(p.1))) {
        let mut id = way.pair + rand(2) * 2;
        if rand(2) == 0 {
            id += 8;
        }
        put(cell, sprites, beside(a), way.wall, &format!("overlay_blood_wall_01_{}", id + way.first_half), age, changed);
        put(cell, sprites, beside(b), way.wall, &format!("overlay_blood_wall_01_{}", id + 1 - way.first_half), age, changed);
        return;
    }
    let id = rand(3) * 8 + way.column + rand(4);
    let fence = cell.get_grid_square(at.0, at.1, at.2).is_some_and(|sq| sq.borrow().has(way.fence));
    if fence {
        put(cell, sprites, at, way.fence, &format!("overlay_blood_fence_01_{id}"), age, changed);
    } else {
        put(cell, sprites, at, way.wall, &format!("overlay_blood_wall_01_{id}"), age, changed);
    }
}

/// `IsoGridSquare.DoSplat`: on the first object there that is such a wall
/// and not a broken window.
fn put(cell: &IsoCell, sprites: &IsoSpriteManager, at: Pos, wall: IsoFlagType, name: &str, age: f32, changed: &mut Vec<Pos>) {
    let Some(sq) = cell.get_grid_square(at.0, at.1, at.2) else { return };
    let object = sq.borrow().objects.iter().map(|o| o.ref_handle()).find(|o| {
        let o = o.borrow();
        let is_wall = o.sprite.tile_projection().and_then(|s| sprites.sprites.get(s)).is_some_and(|s| s.properties.has(wall));
        is_wall && !matches!(&o.kind, ObjectKind::Window(w) if w.destroyed)
    });
    let (Some(object), Some(&sprite)) = (object, sprites.named_map.get(name)) else { return };
    let mut object = object.borrow_mut();
    let splats = object.wall_blood_splats.get_or_insert_with(Vec::new);
    if splats.len() >= MOST_ON_A_WALL {
        splats.remove(0);
    }
    splats.push(WallBloodSplat { world_age: age, sprite: Some(sprite) });
    if !changed.contains(&at) {
        changed.push(at);
    }
}

#[cfg(test)]
mod tests;
