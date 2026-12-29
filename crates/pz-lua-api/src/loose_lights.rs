//! `IsoLightSource` for Lua: the lights that scripts put in the world and take
//! out again (`IsoCell.addLamppost`, `removeLamppost`). The game's own scripts
//! leave them to the engine; those of mods do not.
//!
//! They live here. The renderer asks each frame which are new, changed or gone
//! ([`take`]).

use crate::expose::{expose_class, int_arg, num_arg};
use pz_kahlua::value::LuaObject;
use pz_kahlua::{LuaError, LuaResult, NativeCall, Thread, Value};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const LIGHT: &str = "zombie.iso.IsoLightSource";

/// What a light is like.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    pub at: (i32, i32, i32),
    pub rgb: [f32; 3],
    pub radius: i32,
    pub active: bool,
    /// Thirtieths of a second it lasts, or -1.
    pub life: i32,
}

/// A light the renderer does not know yet as it is; `None` when it is gone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct News {
    pub id: u64,
    pub light: Option<Light>,
}

struct Body {
    id: u64,
    now: Cell<Light>,
    hydro: Cell<bool>,
    was_active: Cell<bool>,
}

/// The light as Lua holds it.
struct LuaLight(Rc<Body>);

impl LuaObject for LuaLight {
    fn class_name(&self) -> &str {
        LIGHT
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Default)]
struct Lights {
    last_id: u64,
    /// `lamppostPositions`, those of Lua.
    there: Vec<(Rc<Body>, Value)>,
    news: Vec<News>,
}

thread_local! {
    static LIGHTS: RefCell<Lights> = RefCell::default();
}

/// What has changed since the last time.
pub fn take() -> Vec<News> {
    LIGHTS.with_borrow_mut(|l| std::mem::take(&mut l.news))
}

/// Another world: there are none.
pub fn reset() {
    LIGHTS.with_borrow_mut(|l| (l.there, l.news) = Default::default());
}

fn tell(light: &Body, gone: bool) {
    LIGHTS.with_borrow_mut(|l| {
        if !gone && !l.there.iter().any(|x| x.0.id == light.id) {
            return;
        }
        l.news.retain(|n| n.id != light.id);
        l.news.push(News { id: light.id, light: (!gone).then(|| light.now.get()) });
    });
}

fn light_at(c: &NativeCall<'_>, i: usize) -> LuaResult<Rc<Body>> {
    let Value::Object(o) = c.arg(i) else {
        return Err(LuaError::Runtime { message: String::new(), class: "java.lang.NullPointerException" });
    };
    let light = o.as_any().downcast_ref::<LuaLight>().map(|l| l.0.clone());
    light.ok_or_else(|| LuaError::runtime("Expected argument of type IsoLightSource"))
}

fn place(c: &NativeCall<'_>, from: usize) -> (i32, i32, i32) {
    (int_arg(c, from), int_arg(c, from + 1), int_arg(c, from + 2))
}

/// `new IsoLightSource(x, y, z, r, g, b, radius [, life or building])`, its
/// arguments from `from` on.
fn make(c: &NativeCall<'_>, from: usize) -> (Rc<Body>, Value) {
    let rgb = [num_arg(c, from + 3) as f32, num_arg(c, from + 4) as f32, num_arg(c, from + 5) as f32];
    let life = match c.arg(from + 7) {
        Value::Num(n) => n as i32,
        _ => -1,
    };
    let now = Light { at: place(c, from), rgb, radius: int_arg(c, from + 6), active: true, life };
    let id = LIGHTS.with_borrow_mut(|l| {
        l.last_id += 1;
        l.last_id
    });
    let body = Rc::new(Body { id, now: Cell::new(now), hydro: Cell::new(false), was_active: Cell::new(false) });
    (body.clone(), Value::Object(Rc::new(LuaLight(body))))
}

/// A light as [`make`] makes it, that lights nothing: what an object that
/// gives light says of its own.
pub(crate) fn told(at: (i32, i32, i32), rgb: [f32; 3], radius: i32) -> Value {
    let now = Light { at, rgb, radius, active: true, life: -1 };
    let id = LIGHTS.with_borrow_mut(|l| {
        l.last_id += 1;
        l.last_id
    });
    Value::Object(Rc::new(LuaLight(Rc::new(Body { id, now: Cell::new(now), hydro: Cell::new(true), was_active: Cell::new(false) }))))
}

fn add(light: &Rc<Body>, value: Value) {
    let new = LIGHTS.with_borrow_mut(|l| {
        let new = !l.there.iter().any(|x| x.0.id == light.id);
        if new {
            l.there.push((light.clone(), value));
        }
        new
    });
    if new {
        tell(light, false);
    }
}

fn take_out(light: &Body) {
    let was = LIGHTS.with_borrow_mut(|l| {
        let before = l.there.len();
        l.there.retain(|x| x.0.id != light.id);
        l.there.len() != before
    });
    if was {
        tell(light, true);
    }
}

fn found(at: (i32, i32, i32)) -> Option<(Rc<Body>, Value)> {
    LIGHTS.with_borrow(|l| l.there.iter().find(|l| l.0.now.get().at == at).cloned())
}

pub fn register(t: &mut Thread) {
    let b = &expose_class(t, LIGHT, Some("java.lang.Object"));
    b.ctor(|c| {
        let (_, light) = make(c, 0);
        Ok(c.push(light))
    });
    macro_rules! field {
        ($get:literal, $set:literal, $kind:ty, $($at:tt)+) => {
            b.method($get, |c| {
                let v = light_at(c, 0)?.now.get().$($at)+;
                Ok(c.push(f64::from(v)))
            });
            b.method($set, |c| {
                let light = light_at(c, 0)?;
                let mut now = light.now.get();
                now.$($at)+ = num_arg(c, 1) as $kind;
                light.now.set(now);
                tell(&light, false);
                Ok(0)
            });
        };
    }
    field!("getX", "setX", i32, at.0);
    field!("getY", "setY", i32, at.1);
    field!("getZ", "setZ", i32, at.2);
    field!("getR", "setR", f32, rgb[0]);
    field!("getG", "setG", f32, rgb[1]);
    field!("getB", "setB", f32, rgb[2]);
    field!("getRadius", "setRadius", i32, radius);
    b.method("isActive", |c| {
        let on = light_at(c, 0)?.now.get().active;
        Ok(c.push(on))
    });
    b.method("setActive", |c| {
        let light = light_at(c, 0)?;
        let now = light.now.get();
        light.was_active.set(now.active);
        light.now.set(Light { active: c.arg(1).truthy(), ..now });
        tell(&light, false);
        Ok(0)
    });
    b.method("wasActive", |c| {
        let was = light_at(c, 0)?.was_active.get();
        Ok(c.push(was))
    });
    b.method("setWasActive", |c| {
        light_at(c, 0)?.was_active.set(c.arg(1).truthy());
        Ok(0)
    });
    b.method("isHydroPowered", |c| {
        let on = light_at(c, 0)?.hydro.get();
        Ok(c.push(on))
    });
    b.method("setHydroPowered", |c| {
        light_at(c, 0)?.hydro.set(c.arg(1).truthy());
        Ok(0)
    });
    b.method("clearInfluence", |_| Ok(0));
    b.method("update", |_| Ok(0));

    let cell = &expose_class(t, "zombie.iso.IsoCell", None);
    // One light, or what to make it of.
    cell.method("addLamppost", |c| {
        if c.nargs() > 2 {
            let (light, value) = make(c, 1);
            add(&light, value.clone());
            return Ok(c.push(value));
        }
        if !c.arg(1).is_nil() {
            add(&light_at(c, 1)?, c.arg(1));
        }
        Ok(0)
    });
    cell.method("removeLamppost", |c| {
        let light = if c.nargs() > 2 { found(place(c, 1)).map(|l| l.0) } else { Some(light_at(c, 1)?) };
        if let Some(light) = light {
            take_out(&light);
        }
        Ok(0)
    });
    cell.method("getLamppostPositions", |c| {
        let all = LIGHTS.with_borrow(|l| l.there.iter().map(|l| l.1.clone()).collect());
        Ok(c.push(crate::bind_java_util::list_value(all)))
    });
    cell.method("getLightSourceAt", |c| {
        let light = found(place(c, 1));
        Ok(c.push(light.map_or(Value::Nil, |l| l.1)))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Cell;

    impl LuaObject for Cell {
        fn class_name(&self) -> &str {
            "zombie.iso.IsoCell"
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    #[test]
    fn lua_puts_lights_in_the_world_and_takes_them_out() {
        let mut t = Thread::new(pz_kahlua::TableRef::new());
        pz_kahlua::stdlib::install(&mut t, None).unwrap();
        reset();
        register(&mut t);
        t.globals().set_str("cell", Value::Object(Rc::new(Cell)));
        let run = |t: &mut Thread, src: &str| {
            let f = pz_kahlua::stdlib::load_string(src, Some("light"), t.globals().clone()).unwrap();
            t.call(&f, &[]).unwrap();
        };
        run(&mut t, "light = IsoLightSource.new(10, 20, 0, 1, 0.5, 0.25, 8); light:setRadius(9)");
        assert!(take().is_empty(), "it is nowhere yet");
        run(&mut t, "cell:addLamppost(light); cell:addLamppost(light)");
        let there = Light { at: (10, 20, 0), rgb: [1.0, 0.5, 0.25], radius: 9, active: true, life: -1 };
        let news = take();
        assert_eq!((news.len(), news[0].light), (1, Some(there)));
        run(&mut t, "light:setActive(false); light:setX(11)");
        assert_eq!(take(), [News { id: news[0].id, light: Some(Light { at: (11, 20, 0), active: false, ..there }) }]);
        run(&mut t, "if cell:getLightSourceAt(11, 20, 0) ~= light then error('light') end; cell:removeLamppost(11, 20, 0)");
        assert_eq!(take(), [News { id: news[0].id, light: None }]);
        run(&mut t, "cell:removeLamppost(light)");
        assert!(take().is_empty());
    }
}
