//! Pictures that Lua draws over the world by itself: the smoke, the dust and
//! the tyre marks of a mod (`IsoSprite.renderTextureWithDepth`,
//! `Texture.render`, `SpriteRenderer.renderPoly`).
//!
//! Lua asks for them when the world is already drawn (`OnPostRender`), so
//! they wait here for the next frame. Each one is kept by its place in the
//! world: it is where it should be though the view has moved meanwhile.

use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;

use pz_kahlua::value::LuaObject;
use pz_kahlua::{NativeCall, Thread, Value};
use pz_render::Texture;

use crate::bind_render::{LuaTexture, TEXTURE};
use crate::expose::{expose_class, global, num_arg};

const RENDERER: &str = "zombie.core.SpriteRenderer";
/// What Lua may ask for in a frame: past this nobody sees the difference.
const MOST: usize = 8192;

#[derive(Clone, Debug)]
pub enum LooseDraw {
    /// Standing up over a place of the world, behind what is in front of it.
    Upright { texture: Texture, size: [f32; 2], rgba: [f32; 4], at: [f32; 3] },
    /// Four corners, in pixels of the whole world.
    Flat { texture: Option<Texture>, x: [f32; 4], y: [f32; 4], rgba: [f32; 4], uv: Option<([f32; 4], [f32; 4])> },
}

thread_local! {
    static DRAWS: RefCell<Vec<LooseDraw>> = const { RefCell::new(Vec::new()) };
}

/// What was asked for since the last time.
pub fn take() -> Vec<LooseDraw> {
    DRAWS.with_borrow_mut(std::mem::take)
}

fn ask(d: LooseDraw) {
    DRAWS.with_borrow_mut(|all| {
        if all.len() < MOST {
            all.push(d);
        }
    });
}

fn texture_of(v: &Value) -> Option<Texture> {
    let Value::Object(o) = v else { return None };
    let t = o.as_any().downcast_ref::<LuaTexture>()?;
    let t = t.0.try_borrow().ok()?.clone();
    Some(t)
}

fn nums<const N: usize>(c: &NativeCall<'_>, from: usize) -> [f32; N] {
    std::array::from_fn(|i| num_arg(c, from + i) as f32)
}

/// Where the view was when Lua worked out its pixels.
fn view() -> (f32, f32) {
    let player = usize::try_from(crate::bind_players::player_index()).unwrap_or(0);
    crate::hud::host::with_host(|h| h.camera.camera_offset(player))
}

struct Renderer;

impl LuaObject for Renderer {
    fn class_name(&self) -> &str {
        RENDERER
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(crate) fn register(t: &mut Thread) {
    // `renderTextureWithDepth(texture, w, h, r, g, b, a, x, y, z)`.
    expose_class(t, "zombie.iso.sprite.IsoSprite", Some("java.lang.Object")).static_fn("renderTextureWithDepth", |c| {
        let Some(texture) = texture_of(&c.arg(0)) else { return Ok(0) };
        ask(LooseDraw::Upright { texture, size: nums(c, 1), rgba: nums(c, 3), at: nums(c, 7) });
        Ok(0)
    });
    // `render(x, y, w, h, r, g, b, a, [texdModifier])`.
    expose_class(t, TEXTURE, Some("java.lang.Object")).method("render", |c| {
        let texture = texture_of(&c.arg(0));
        let [x, y, w, h] = nums(c, 1);
        let rgba = if c.nargs() > 5 { nums(c, 5) } else { [1.0; 4] };
        let (ox, oy) = view();
        // A picture kept without its empty edges is drawn where it was in it.
        let (x, y) = (x + ox, y + oy);
        ask(LooseDraw::Flat { texture, x: [x, x + w, x + w, x], y: [y, y, y + h, y + h], rgba, uv: None });
        Ok(0)
    });
    let b = expose_class(t, RENDERER, Some("java.lang.Object"));
    // `renderPoly(texture, x1, y1 … x4, y4, r, g, b, a[, u1, v1 … u4, v4])`.
    b.method("renderPoly", |c| {
        let corners: [f32; 8] = nums(c, 2);
        let (ox, oy) = view();
        let uv = (c.nargs() > 14).then(|| {
            let uv: [f32; 8] = nums(c, 14);
            ([uv[0], uv[2], uv[4], uv[6]], [uv[1], uv[3], uv[5], uv[7]])
        });
        ask(LooseDraw::Flat {
            texture: texture_of(&c.arg(1)),
            x: [corners[0], corners[2], corners[4], corners[6]].map(|x| x + ox),
            y: [corners[1], corners[3], corners[5], corners[7]].map(|y| y + oy),
            rgba: nums(c, 10),
            uv,
        });
        Ok(0)
    });
    // How each one mixes with what is behind is always the usual way here.
    const STATE: [&str; 11] = [
        "StartShader", "EndShader", "glDepthMask", "glDepthFunc", "glBlendFunc", "glEnable", "glDisable",
        "enableDepthTest", "disableDepthTest", "glDefaultBlendFunc", "enableBlend",
    ];
    for name in STATE {
        b.method(name, |_| Ok(0));
    }
    let gl = expose_class(t, "zombie.IndieGL", Some("java.lang.Object"));
    for name in STATE {
        gl.static_fn(name, |_| Ok(0));
    }
    global(t, "getRenderer", |c| Ok(c.push(Value::Object(Rc::new(Renderer)))));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_polygon_waits_for_the_next_frame() {
        let mut t = Thread::new(pz_kahlua::TableRef::new());
        pz_kahlua::stdlib::install(&mut t, None).unwrap();
        register(&mut t);
        let f = pz_kahlua::stdlib::load_string("getRenderer():renderPoly(nil, 1,2, 3,4, 5,6, 7,8, 0.1,0.2,0.3,0.4) IndieGL.glDepthMask(false)", Some("t"), t.globals().clone()).unwrap();
        t.call(&f, &[]).unwrap();
        let all = take();
        let [LooseDraw::Flat { texture: None, x, y, rgba, uv: None }] = &all[..] else { panic!("{all:?}") };
        assert_eq!((x[3] - x[0], y[3] - y[0]), (6.0, 6.0));
        assert_eq!(*rgba, [0.1, 0.2, 0.3, 0.4]);
        assert!(take().is_empty());
    }
}
