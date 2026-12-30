//! `NinePatchTexture`: a picture whose corners keep their size while the
//! rest stretches to what it frames. Its first row and column are not part
//! of it: where they are opaque says what stretches.

use crate::expose::{expose_class, num_arg, str_arg, this};
use pz_kahlua::{LuaError, LuaObject, LuaResult, NativeCall, Thread, Value};
use pz_render::{Rgba, Texture};
use pz_ui::draw::sub_uv;
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

const CLASS: &str = "zombie.core.textures.NinePatchTexture";

thread_local! {
    static KNOWN: RefCell<HashMap<String, Option<Rc<NinePatch>>>> = RefCell::default();
}

struct NinePatch {
    texture: Texture,
    /// The widths of the three columns, and the heights of the three rows.
    columns: [i32; 3],
    rows: [i32; 3],
}

impl LuaObject for NinePatch {
    fn class_name(&self) -> &str {
        CLASS
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The three lengths a line of marks says, of the `length` it has.
fn split(length: i32, opaque: impl Fn(i32) -> bool) -> [i32; 3] {
    let start = (0..length).find(|i| opaque(*i)).unwrap_or(0);
    let end = (start + 1..length).find(|i| start > 0 && !opaque(*i)).unwrap_or(length);
    let (start, end) = ((start - 1).max(0), (end - 1).max(0));
    [start, end - start, length - 1 - end]
}

fn load(path: &str) -> Option<Rc<NinePatch>> {
    let image = crate::bind_render::read_image(path)?;
    let texture = crate::bind_render::get_shared_texture(path)?;
    let alpha = |x: i32, y: i32| image.data.pixels.get(((x + y * image.data.width) * 4 + 3) as usize).is_some_and(|a| *a >= 128);
    Some(Rc::new(NinePatch {
        columns: split(image.width, |x| alpha(x, 0)),
        rows: split(image.height, |y| alpha(0, y)),
        texture,
    }))
}

impl NinePatch {
    /// `render(x, y, width, height, r, g, b, a)`, in screen coordinates.
    fn render(&self, at: [f64; 4], color: Rgba) {
        let [x, y, w, h] = at;
        let along = |start: f64, length: f64, parts: [i32; 3]| {
            let [first, middle, last] = parts.map(f64::from);
            // Where it is taken from, after the line of marks, and where it goes.
            [
                (1.0, first, start, first, false),
                (1.0 + first, middle, start + first, length - first - last, true),
                (1.0 + first + middle, last, start + length - last, last, false),
            ]
        };
        for (sy, sh, dy, dh, tall) in along(y, h, self.rows) {
            for (sx, sw, dx, dw, wide) in along(x, w, self.columns) {
                if dw <= 0.0 || dh <= 0.0 || sw <= 0.0 || sh <= 0.0 {
                    continue;
                }
                // Half a texel inside, not to take from the next piece.
                let (ix, iy) = (if wide { 0.5 } else { 0.0 }, if tall { 0.5 } else { 0.0 });
                let uv = sub_uv(&self.texture, sx + ix, sy + iy, sw - 2.0 * ix, sh - 2.0 * iy);
                pz_ui::with_ui(|m| m.sprite.render(Some(&self.texture), dx as f32, dy as f32, dw as f32, dh as f32, color, Some(uv)));
            }
        }
    }
}

fn this_one(c: &NativeCall<'_>) -> LuaResult<Rc<dyn LuaObject>> {
    this::<NinePatch>(c)
}

pub fn register(thread: &mut Thread) {
    KNOWN.with(|k| k.borrow_mut().clear());
    let b = expose_class(thread, CLASS, None);
    b.static_fn("getSharedTexture", |c| {
        let path = str_arg(c, 0).ok_or(LuaError::Runtime { message: String::new(), class: "java.lang.NullPointerException" })?;
        let known = KNOWN.with(|k| k.borrow().get(&*path).cloned());
        let found = known.unwrap_or_else(|| {
            let found = load(&path);
            KNOWN.with(|k| k.borrow_mut().insert(path.to_string(), found.clone()));
            found
        });
        Ok(c.push(found.map_or(Value::Nil, |f| Value::Object(f))))
    });
    b.method("render", |c| {
        let one = this_one(c)?;
        let patch = one.as_any().downcast_ref::<NinePatch>().expect("checked");
        let at = [1, 2, 3, 4].map(|i| num_arg(c, i));
        let color = if c.nargs() > 5 { [5, 6, 7, 8].map(|i| num_arg(c, i) as f32) } else { [1.0; 4] };
        patch.render(at, Rgba(color[0], color[1], color[2], color[3]));
        Ok(0)
    });
    for (name, of, sum) in [
        ("getMinWidth", (|p| p.columns) as fn(&NinePatch) -> [i32; 3], true),
        ("getMinHeight", |p| p.rows, true),
        ("getColumnWidth", |p| p.columns, false),
        ("getRowHeight", |p| p.rows, false),
    ] {
        b.method(name, move |c| {
            let one = this_one(c)?;
            let parts = of(one.as_any().downcast_ref::<NinePatch>().expect("checked"));
            let v = if sum { parts.iter().sum() } else { parts.get(num_arg(c, 1) as usize).copied().unwrap_or(0) };
            Ok(c.push(v))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marks_say_what_stretches() {
        // A picture of 10 and its line: 3 of a corner, 4 that stretch, 3.
        let marks = |i: i32| (4..8).contains(&i);
        assert_eq!(split(11, marks), [3, 4, 3]);
        // Without marks all of it stretches.
        assert_eq!(split(11, |_| false), [0, 10, 0]);
    }
}
