//! The flames on those that burn (`IsoGameCharacter.SetOnFire` attaches
//! `Fire_01` to them, and `render` draws it where their back is).

use pz_render::iso::{self, TILE_SCALE};
use pz_render::{gl, DrawCmd, Sprite, Texture, WorldShader};

use crate::cell::ChunkRenderer;

/// `Fire_01`'s frames, shown at this many a second.
const RATE: f32 = 30.0;
/// `AttachAnim`'s alpha.
const ALPHA: f32 = 0.7;

/// Somebody who burns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Burning {
    pub id: i32,
    pub at: [f32; 3],
    pub alpha: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Flames {
    pub frames: Vec<Texture>,
    pub seconds: f32,
    pub who: Vec<Burning>,
}

impl Flames {
    fn frame(&self, id: i32) -> Option<&Texture> {
        let n = self.frames.len();
        // Not all of them at once.
        let at = (self.seconds * RATE) as usize + id.unsigned_abs() as usize * 7;
        self.frames.get(at.checked_rem(n)?)
    }

    pub fn render(&self, r: &ChunkRenderer<'_>, out: &mut Vec<DrawCmd>) {
        if self.who.is_empty() || self.frames.is_empty() {
            return;
        }
        out.extend([
            DrawCmd::GlEnable(gl::DEPTH_TEST),
            DrawCmd::DepthFunc(gl::LEQUAL),
            DrawCmd::DepthMask(false),
            DrawCmd::GlEnable(gl::BLEND),
            DrawCmd::BlendFunc(gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA),
        ]);
        for b in &self.who {
            let Some(tex) = self.frame(b.id).filter(|t| t.ready) else { continue };
            let [x, y, z] = b.at;
            let cam = &r.cam;
            let sx = iso::x_to_screen(x, y) - cam.off_x as f32 - tex.width_orig() as f32 / 2.0 + tex.offset_x;
            let sy = iso::y_to_screen(x, y, z, 0) - cam.off_y as f32 - tex.height_orig() as f32 + (16 * TILE_SCALE) as f32 + tex.offset_y;
            let (w, h) = (tex.width as f32, tex.height as f32);
            let out_of_sight = sx + w < 0.0 || sy + h < 0.0 || sx > r.view_size.0 as f32 * cam.zoom || sy > r.view_size.1 as f32 * cam.zoom;
            if out_of_sight || b.alpha <= 0.0 {
                continue;
            }
            let depth = iso::square_depth(cam.x.floor() as i32, cam.y.floor() as i32, x + 0.5, y + 0.5, z) * 2.0 - 1.0;
            let color = pz_render::color_to_abgr(1.0, 1.0, 1.0, ALPHA * b.alpha.min(1.0));
            out.push(DrawCmd::WorldSprite(
                Sprite {
                    texture: Some(tex.clone()),
                    x: [sx, sx + w, sx + w, sx],
                    y: [sy, sy, sy + h, sy + h],
                    u: [tex.x_start, tex.x_end, tex.x_end, tex.x_start],
                    v: [tex.y_start, tex.y_start, tex.y_end, tex.y_end],
                    color: [color; 4],
                    flipped: false,
                },
                WorldShader::Default { z: depth },
            ));
        }
        out.push(DrawCmd::DepthFunc(gl::ALWAYS));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_do_not_all_burn_alike() {
        let frame = |name: &str| Texture { ready: true, ..Texture::empty(name) };
        let f = Flames { frames: ["a", "b", "c"].map(frame).to_vec(), ..Default::default() };
        let name = |id: i32| f.frame(id).map(|t| t.name.to_string());
        assert_ne!(name(1), name(2));
        assert!(Flames::default().frame(1).is_none());
    }
}
