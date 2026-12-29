//! What a thing shows while it has power: its lit picture
//! (`IsoObject.onOverlay`: signs, lamps, stoves, machines) and the hands of
//! a clock (`IsoObject.renderClockHands`, `ClockHands.render`). Drawn every
//! frame over the chunk texture, and never darkened by the night.

use std::rc::Rc;

use pz_render::{gl, DrawCmd, Texture};

use crate::color::{to_abgr, ColorInfo};
use crate::models::{ModelBasis, ModelCamera};
use crate::sprite::{self, Dir, Modifier, SpriteCtx, SpriteDraw};
use crate::world::{RenderObject, RenderSquare};

/// `ClockScript.HandScript`, measured for its picture.
#[derive(Clone, Debug)]
pub struct Hand {
    pub texture: Texture,
    /// How far it reaches from the axle to its point and behind it.
    pub forward: f32,
    pub backward: f32,
    pub thickness: f32,
    pub rgba: [f32; 4],
}

/// `ClockScript`: the hands of a kind of clock.
#[derive(Clone, Debug)]
pub struct ClockLook {
    pub offset: [f32; 3],
    /// On a north wall, else on a west one.
    pub north: bool,
    pub hour: Option<Hand>,
    pub minute: Option<Hand>,
}

/// A clock and the hour it shows (0 to 24).
#[derive(Clone, Debug)]
pub struct Clock {
    pub look: Rc<ClockLook>,
    pub time: f32,
}

/// `hasAnimatedAttachments()` of a thing that is no fire: its lit picture is
/// showing, or it is a clock.
pub fn shows(sq: &RenderSquare, obj: &RenderObject) -> bool {
    obj.clock.is_some() || obj.lit && sq.cut.seen && obj.sprite.as_ref().is_some_and(|s| s.lit.is_some())
}

/// `IsoObject.renderAnimatedAttachments`: the hands, the lit picture over the
/// plain one, and over it what the thing has attached.
pub fn render(ctx: &mut SpriteCtx<'_>, sq: &RenderSquare, obj: &RenderObject) {
    let light = sq.light_info;
    let (x, y, z) = (sq.x as f32, sq.y as f32, sq.z as f32);
    if let Some(clock) = obj.clock.as_deref() {
        let c = [light.r, light.g, light.b, obj.alpha];
        render_hands(&ModelCamera::new(ctx.cam, ctx.size[0], ctx.size[1]), clock, [x, y, z], c, ctx.out);
    }
    let lit = obj.sprite.as_ref().and_then(|s| s.lit.as_ref()).filter(|_| obj.lit && sq.cut.seen);
    if let Some(lit) = lit {
        ctx.out.push(DrawCmd::BlendFunc(gl::ONE, gl::ONE_MINUS_SRC_ALPHA));
        // `isBlackedOutBuildingSquare`: far away behind the cut walls.
        let dark = light.r + light.g + light.b <= 0.0;
        let glow = if dark { 0.0 } else { 1.0 };
        let offset_y = obj.offset_y + obj.render_y_offset * pz_render::iso::TILE_SCALE as f32;
        let d = SpriteDraw {
            sprite: lit,
            obj: Some(obj),
            main: false,
            x,
            y,
            z,
            dir: Dir::Other,
            offset_x: obj.offset_x,
            offset_y,
            col: ColorInfo { r: glow, g: glow, b: glow, a: light.a },
            alpha: obj.alpha,
            flip: obj.flip,
            modifier: Modifier::None,
            seam: None,
        };
        sprite::render(ctx, &d);
        crate::cell::render_attached_and_overlay(ctx, sq, obj, light);
        ctx.out.push(DrawCmd::DepthMask(false));
    }
}

/// `renderClockHands`: both hands, the hour's a hair in front of the wall.
pub fn render_hands(cam: &ModelCamera, clock: &Clock, at: [f32; 3], color: [f32; 4], out: &mut Vec<DrawCmd>) {
    let look = &*clock.look;
    let time = if clock.time > 12.0 { clock.time - 12.0 } else { clock.time };
    let turns = [(look.hour.as_ref(), time / 12.0, 0.005), (look.minute.as_ref(), time - time.floor(), 0.0)];
    out.push(DrawCmd::BlendFunc(gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA));
    for (hand, turn, out_of_wall) in turns {
        let Some(hand) = hand else { continue };
        let [dx, dy] = if look.north { [0.0, out_of_wall] } else { [out_of_wall, 0.0] };
        let o = [at[0] + look.offset[0] + dx, at[1] + look.offset[1] + dy, at[2] + look.offset[2]];
        let base = cam.model_view(o[0], o[1], o[2], ModelBasis::Character { angle: 0.0 });
        let angle = turn * std::f32::consts::TAU;
        let turned = if look.north { base.rotate_z(angle) } else { base.rotate_x(-angle).rotate_y(std::f32::consts::FRAC_PI_2) };
        let mvp = cam.mvp(&turned.scale(2.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0));
        let target = cam.target_depth(&mvp, o[0], o[1], o[2], 0.0) - 0.5;
        let (left, right) = (-hand.thickness / 2.0, hand.thickness / 2.0);
        let (top, bottom) = (hand.forward, -hand.backward);
        let pos = [[left, top], [right, top], [right, bottom], [left, bottom]].map(|[x, y]| {
            let c = mvp.transform([x, y, 0.0]);
            [c[0], c[1], (c[2] + 1.0) / 2.0 + target]
        });
        let t = &hand.texture;
        let uv = [[t.x_start, t.y_start], [t.x_end, t.y_start], [t.x_end, t.y_end], [t.x_start, t.y_end]];
        let c: [f32; 4] = std::array::from_fn(|i| hand.rgba[i] * color[i]);
        out.push(DrawCmd::ProjectedQuad { texture: t.clone(), pos, uv, color: to_abgr(c[0], c[1], c[2], c[3]), nearest: true });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{ObjectKind, SpriteInfo};
    use crate::Camera;

    fn tex(name: &str) -> Texture {
        Texture::empty(name)
    }

    #[test]
    fn a_thing_shows_its_lit_picture_only_with_power_and_once_seen() {
        let lit = Rc::new(SpriteInfo { texture: Some(tex("sign_on_3")), ..Default::default() });
        let sprite = SpriteInfo { texture: Some(tex("sign_3")), lit: Some(lit), ..Default::default() };
        let mut obj = RenderObject::new(ObjectKind::Plain, Some(Rc::new(sprite)));
        let mut sq = RenderSquare::new(10, 10, 0);
        assert!(!shows(&sq, &obj), "no power");
        obj.lit = true;
        assert!(shows(&sq, &obj));
        sq.cut.seen = false;
        assert!(!shows(&sq, &obj), "never seen");
    }

    #[test]
    fn the_hands_turn_with_the_hours() {
        let hand = |forward| Some(Hand { texture: tex("hand"), forward, backward: 0.0, thickness: 0.001, rgba: [1.0; 4] });
        let look = Rc::new(ClockLook { offset: [0.5, 0.0, 0.7], north: true, hour: hand(0.1), minute: hand(0.2) });
        let cam = Camera::player(10.5, 10.5, 0.0, 1280, 720, 1.0);
        let mc = ModelCamera::new(&cam, 1280.0, 720.0);
        // From the axle to the point, on the screen (up is positive).
        let ways = |time: f32| -> Vec<[f32; 2]> {
            let mut out = Vec::new();
            render_hands(&mc, &Clock { look: look.clone(), time }, [10.0, 10.0, 0.0], [1.0; 4], &mut out);
            out.iter()
                .filter_map(|c| match c {
                    DrawCmd::ProjectedQuad { pos, .. } => Some([pos[0][0] - pos[3][0], (pos[0][1] - pos[3][1]) * 720.0 / 1280.0]),
                    _ => None,
                })
                .collect()
        };
        let noon = ways(12.0);
        assert_eq!(noon.len(), 2);
        assert!(noon.iter().all(|w| w[1] > 0.0 && w[0].abs() < 1e-4), "both up at noon: {noon:?}");
        let three = ways(15.0);
        assert!(three[0][0].abs() > 1e-3 && three[1][0].abs() < 1e-4, "a quarter for the hours only: {three:?}");
        // On a north wall the right hand side of the face is to the east,
        // which on the screen is to the right.
        assert!(three[0][0] > 0.0, "clockwise: {three:?}");
        let half = ways(6.5);
        assert!(half[0][1] < 0.0 && half[1][1] < 0.0, "down at half past six: {half:?}");
    }
}
