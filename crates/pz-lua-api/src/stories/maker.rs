//! `RandomizedWorldBase` for scripts: the camps, the tents and the dead that
//! the stories of the game leave, set where a mod says.

use super::ground::Fire;
use super::stage::{pick, At, Body, Stage};
use crate::bind_character_sim::control::direction_arg;
use crate::bind_dead_body::dead_body_value;
use crate::bind_world::square_coords;
use crate::expose::{expose_class, int_arg, str_arg};
use pz_kahlua::{LuaObject, LuaResult, NativeCall, Thread, Value};
use std::any::Any;
use std::rc::Rc;

const CLASS: &str = "zombie.randomizedWorld.RandomizedWorldBase";

struct Maker;

impl LuaObject for Maker {
    fn class_name(&self) -> &str {
        CLASS
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// `(square)` or `(x, y, z)` from the argument `i` on, and the next one.
fn place(c: &NativeCall<'_>, i: usize) -> Option<(At, usize)> {
    match c.arg(i) {
        Value::Num(_) => Some(((int_arg(c, i), int_arg(c, i + 1), int_arg(c, i + 2)), i + 3)),
        square => Some((square_coords(&square)?, i + 1)),
    }
}

pub(crate) fn register(t: &mut Thread) {
    let b = &expose_class(t, CLASS, None);
    b.ctor(|c| Ok(c.push(Value::Object(Rc::new(Maker)))));
    b.method("addCampfire", |c| {
        if let Some((at, _)) = place(c, 1) {
            Stage::new(c.thread).fire(at, Fire::Camp)?;
        }
        Ok(0)
    });
    b.method("addSimpleFire", |c| {
        if let Some((at, _)) = place(c, 1) {
            Stage::new(c.thread).simple_fire(at)?;
        }
        Ok(0)
    });
    type Lays = fn(&mut Stage<'_>, At, bool) -> LuaResult<()>;
    let all: [(&str, &str, Lays); 6] = [
        ("addRandomTentNorthSouth", "addRandomTentWestEast", |s, at, north| s.tent(at, north)),
        ("addTentNorthSouth", "addTentWestEast", |s, at, north| s.old_tent(at, north)),
        ("addTentNorthSouthNew", "addTentWestEastNew", |s, at, north| s.new_tent(at, north)),
        ("addSleepingBagNorthSouth", "addSleepingBagWestEast", |s, at, north| s.sleeping_bag(at, north)),
        ("addMattressNorthSouth", "addMattressWestEast", |s, at, north| s.mattress(at, north)),
        ("addShelterNorthSouth", "addShelterWestEast", |s, at, north| s.shelter(at, north)),
    ];
    for (north, name, lays) in all.into_iter().flat_map(|(n, w, lays)| [(true, n, lays), (false, w, lays)]) {
        b.method(name, move |c| {
            if let Some((at, _)) = place(c, 1) {
                lays(&mut Stage::new(c.thread), at, north)?;
            }
            Ok(0)
        });
    }
    // `addTileObject(where, picture[, on trodden earth])`.
    b.method("addTileObject", |c| {
        let Some((at, next)) = place(c, 1) else { return Ok(0) };
        let Some(picture) = str_arg(c, next) else { return Ok(0) };
        let earth = c.arg(next + 1).truthy();
        Stage::new(c.thread).tile(at, &picture, earth)?;
        Ok(0)
    });
    b.static_fn("is2x2AreaClear", |c| {
        let clear = match square_coords(&c.arg(0)) {
            Some(at) => Stage::new(c.thread).wide(at)?,
            None => false,
        };
        Ok(c.push(clear))
    });
    // `createRandomDeadBody(where, direction, blood[, crawler[, outfit]])`,
    // or with whether it is fitted between the walls after the direction and
    // how many of a hundred are women at the end.
    b.static_fn("createRandomDeadBody", |c| {
        let Some((at, i)) = place(c, 0) else { return Ok(c.push(Value::Nil)) };
        let dir = if c.arg(i).is_nil() { None } else { Some(direction_arg(c, i)?) };
        let (fitted, i) = match c.arg(i + 1) {
            Value::Bool(fitted) => (fitted, i + 2),
            _ => (dir.is_none(), i + 1),
        };
        let outfit = str_arg(c, i + 2).map(|s| s.to_string());
        let female = c.arg(i + 3).as_num().map(|n| n as i32);
        let body = Body { dir, blood: int_arg(c, i), crawler: int_arg(c, i + 1), outfit: outfit.as_deref(), female };
        let made = Stage::new(c.thread).body_as(at, fitted, &body)?;
        Ok(c.push(made.map_or(Value::Nil, |b| dead_body_value(&b))))
    });
}

impl Stage<'_> {
    /// A small tent of two squares.
    fn old_tent(&mut self, at: At, north: bool) -> LuaResult<()> {
        self.pair(at, north, "camping_01", if north { [1, 0] } else { [2, 3] }, false)
    }

    /// A big one of a colour or another.
    pub(super) fn new_tent(&mut self, (x, y, z): At, north: bool) -> LuaResult<()> {
        let colour = pick(&[0, 32, 64, 96]);
        for i in 0..8 {
            let (row, along) = (i / 4, i % 4);
            let (at, n) =
                if north { ((x - 1 + row, y - along, z), i) } else { ((x - 3 + along, y - 1 + row, z), 16 + i) };
            self.tile(at, &format!("camping_04_{}", n + colour), false)?;
        }
        Ok(())
    }
}
