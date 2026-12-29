//! The sheet hung as a curtain on a door with a window in it
//! (`IsoDoor.prerender` and `postrender`): seen from the side it hangs on
//! over the door, from the other through its window.

use std::rc::Rc;

use crate::color::ColorInfo;
use crate::sprite::{self, Dir, Modifier, SpriteCtx, SpriteDraw};
use crate::world::{RenderObject, RenderSquare, SpriteInfo};

/// How large the curtains of the windows are on a door
/// (`curtainN.setScale(0.8, 0.8)`).
const SCALE: f32 = 0.8;

/// Where a sheet goes: its picture, whether the door goes over it, the
/// square it is drawn on from the door's, and how far it is moved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// The number of its picture in `fixtures_windows_curtains_01`.
    pub picture: i32,
    pub behind: bool,
    pub at: [i32; 2],
    pub offset: [f32; 2],
}

/// A sheet and its place.
#[derive(Clone, Debug)]
pub struct DoorSheet {
    pub sprite: Rc<SpriteInfo>,
    pub place: Place,
    /// The square it has the light of, from the door's.
    pub lit_from: [i32; 2],
}

/// A side of a square.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    N,
    S,
    W,
    E,
}

/// The square a sheet on `edge` hangs in, from the door's
/// (`IsoDoor.getSheetSquare`): an open door takes it to the other side.
pub fn hangs_in(edge: Edge, open: bool, inside: bool) -> [i32; 2] {
    if open != inside {
        return [0, 0];
    }
    match edge {
        Edge::N => [0, -1],
        Edge::S => [0, 1],
        Edge::W => [-1, 0],
        Edge::E => [1, 0],
    }
}

/// `IsoDoor.prerender2x*` and `postrender2x*`: where the sheet of a door goes
/// that shows itself on `edge` of its square (`getSpriteEdge`). `drawn` is
/// the sheet pulled aside (`curtainOpen`).
pub fn place(edge: Edge, north: bool, inside: bool, drawn: bool) -> Place {
    // The pictures of a sheet on each side of a square: closed ones first.
    let (w, e, n, s) = if drawn { (20, 21, 22, 23) } else { (16, 17, 18, 19) };
    let pick = |open: f32, closed: f32| if drawn { open } else { closed };
    let (picture, behind, at, offset) = match (edge, inside, north) {
        (Edge::N, true, false) => (s, true, [0, -1], [7.0, -28.0]),
        (Edge::N, false, true) => (s, true, [0, -1], [-3.0, -30.0]),
        (Edge::N, true, true) => (n, false, [0, 0], [-20.0, -20.0]),
        (Edge::N, false, false) => (n, false, [0, 0], [-8.0, -20.0]),
        (Edge::S, false, _) => (s, true, [0, 0], [-14.0, -16.0]),
        (Edge::S, true, _) => (n, false, [0, 1], [-28.0, -8.0]),
        (Edge::W, true, true) => (e, true, [-1, 0], [pick(-32.0, -37.0), pick(-28.0, -31.0)]),
        (Edge::W, false, false) => (e, true, [-1, 0], [pick(-22.0, -26.0), pick(-28.0, -31.0)]),
        (Edge::W, true, false) => (w, false, [0, 0], [-5.0, -20.0]),
        (Edge::W, false, true) => (w, false, [0, 0], [-19.0, -20.0]),
        (Edge::E, false, _) => (e, true, [0, 0], [pick(-13.0, -18.0), pick(-15.0, -18.0)]),
        (Edge::E, true, _) => (w, false, [1, 0], [0.0, 0.0]),
    };
    Place { picture, behind, at, offset }
}

/// Draws the sheet of `obj` when its turn is `behind` the door or over it.
pub(crate) fn render(ctx: &mut SpriteCtx<'_>, sq: &RenderSquare, obj: &RenderObject, behind: bool, light: ColorInfo) {
    let Some(sheet) = obj.sheet.as_deref().filter(|s| s.place.behind == behind) else { return };
    let p = sheet.place;
    let d = SpriteDraw {
        sprite: &sheet.sprite,
        obj: Some(obj),
        main: false,
        x: (sq.x + p.at[0]) as f32,
        y: (sq.y + p.at[1]) as f32,
        z: sq.z as f32,
        dir: Dir::Other,
        offset_x: obj.offset_x + p.offset[0],
        offset_y: obj.offset_y + p.offset[1],
        col: light,
        alpha: obj.alpha,
        flip: false,
        modifier: Modifier::None,
        seam: None,
    };
    sprite::render_scaled(ctx, &d, SCALE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sheet_is_on_its_side_of_the_door() {
        // A closed door on the north edge, seen from the south: a sheet
        // inside is over it, one outside behind it.
        let inside = place(Edge::N, true, true, false);
        assert_eq!((inside.picture, inside.behind, inside.at), (18, false, [0, 0]));
        let outside = place(Edge::N, true, false, false);
        assert_eq!((outside.picture, outside.behind, outside.at), (19, true, [0, -1]));
        // Open, it goes with the leaf to the west edge.
        let open = place(Edge::W, true, true, false);
        assert_eq!((open.picture, open.behind, open.at), (17, true, [-1, 0]));
        assert_eq!(place(Edge::W, true, true, true).picture, 21, "pulled aside");
        assert_eq!(hangs_in(Edge::N, false, true), [0, 0]);
        assert_eq!(hangs_in(Edge::N, false, false), [0, -1]);
        assert_eq!(hangs_in(Edge::W, true, true), [-1, 0]);
    }
}
