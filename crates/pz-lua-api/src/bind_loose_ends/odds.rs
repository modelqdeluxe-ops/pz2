//! Single functions of the game's classes that its Lua calls: what is
//! inside what, which side of a door one is on, a free spot in a room, why
//! a liquid cannot be poured.

use super::*;
use crate::bind_java_util::list_value;
use crate::expose::{enum_value, num_arg};
use pz_scripts::objects::definitions::FluidType;
use std::cell::Cell;

const FLUID_TYPE: &str = "zombie.entity.components.fluids.FluidType";

pub(super) fn register(t: &mut Thread) {
    items(t);
    places(t);
    fluids(t);
    points(t);
    // `IsoChunkMap.isGridSquareOutOfRangeZ(z)`: the floors a map can have.
    expose_class(t, "zombie.iso.IsoChunkMap", None)
        .static_fn("isGridSquareOutOfRangeZ", |c| Ok(c.push(!(-32..=31).contains(&int_arg(c, 0)))));
    // Without a server's speed limit there is nothing to disguise.
    expose_class(t, "zombie.vehicles.BaseVehicle", None).static_fn("getFakeSpeedModifier", |c| Ok(c.push(1.0)));
    expose_class(t, "zombie.iso.IsoWorld", None).static_fn("getWorldVersion", |c| Ok(c.push(pz_world::save::WORLD_VERSION)));
    expose_class(t, "zombie.entity.GameEntity", None)
        .static_fn("getDefaultEntityDisplayName", |c| Ok(c.push("EC_Entity_DisplayName_Default")));
    expose_class(t, "zombie.radio.media.RecordedMedia", None).static_fn("toAscii", |c| {
        let text = str_arg(c, 0).unwrap_or_default();
        Ok(c.push(Value::str(&plain(&text))))
    });
}

const POSITION: &str = "zombie.characters.Position3D";

/// `Position3D`: a point that is not the corner of a square, such as where
/// one stands to go down a ladder.
struct Point(Cell<[f32; 3]>);

impl LuaObject for Point {
    fn class_name(&self) -> &str {
        POSITION
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A `Position3D`: the one given, moved there, or a new one.
pub(crate) fn point(out: &Value, at: [f32; 3]) -> Value {
    if let Value::Object(o) = out {
        if let Some(p) = o.as_any().downcast_ref::<Point>() {
            p.0.set(at);
            return out.clone();
        }
    }
    Value::Object(Rc::new(Point(Cell::new(at))))
}

fn points(t: &mut Thread) {
    let b = &expose_class(t, POSITION, None);
    let three = |c: &NativeCall<'_>, first: usize| [0, 1, 2].map(|i| num_arg(c, first + i) as f32);
    b.ctor(move |c| {
        let point = Point(Cell::new(three(c, 0)));
        Ok(c.push(Value::Object(Rc::new(point))))
    });
    b.method("set", move |c| {
        let point = this::<Point>(c)?;
        point.as_any().downcast_ref::<Point>().unwrap().0.set(three(c, 1));
        Ok(c.push(c.arg(0)))
    });
    for (i, name) in ["x", "y", "z"].into_iter().enumerate() {
        b.method(name, move |c| {
            let point = this::<Point>(c)?;
            let v = point.as_any().downcast_ref::<Point>().unwrap().0.get()[i];
            Ok(c.push(f64::from(v)))
        });
    }
}

/// The letters without their accents; what is not ASCII then is left out.
fn plain(text: &str) -> String {
    text.chars()
        .filter_map(|l| {
            let bare = match l {
                'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ą' => 'a',
                'é' | 'è' | 'ê' | 'ë' | 'ę' | 'ě' => 'e',
                'í' | 'ì' | 'î' | 'ï' => 'i',
                'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ő' => 'o',
                'ú' | 'ù' | 'û' | 'ü' | 'ů' | 'ű' => 'u',
                'ñ' | 'ń' | 'ň' => 'n',
                'ç' | 'ć' | 'č' => 'c',
                'ý' | 'ÿ' => 'y',
                'ś' | 'š' | 'ş' => 's',
                'ź' | 'ż' | 'ž' => 'z',
                'ř' => 'r',
                'ť' => 't',
                'ď' => 'd',
                'ğ' => 'g',
                'Á' | 'À' | 'Â' | 'Ä' | 'Ã' | 'Å' | 'Ą' => 'A',
                'É' | 'È' | 'Ê' | 'Ë' | 'Ę' | 'Ě' => 'E',
                'Í' | 'Ì' | 'Î' | 'Ï' | 'İ' => 'I',
                'Ó' | 'Ò' | 'Ô' | 'Ö' | 'Õ' | 'Ő' => 'O',
                'Ú' | 'Ù' | 'Û' | 'Ü' | 'Ů' | 'Ű' => 'U',
                'Ñ' | 'Ń' | 'Ň' => 'N',
                'Ç' | 'Ć' | 'Č' => 'C',
                'Ý' => 'Y',
                'Ś' | 'Š' | 'Ş' => 'S',
                'Ź' | 'Ż' | 'Ž' => 'Z',
                'Ř' => 'R',
                'Ť' => 'T',
                'Ď' => 'D',
                'Ğ' => 'G',
                l => l,
            };
            bare.is_ascii().then_some(bare)
        })
        .collect()
}

fn items(t: &mut Thread) {
    // `chainContainsContainingItem(container, itemId)`: whether the item is
    // the bag of the container, or the bag that bag is in, and so on.
    expose_class(t, "zombie.inventory.ItemContainer", None).static_fn("chainContainsContainingItem", |c| {
        let id = int_arg(c, 1);
        let mut container = c.arg(0);
        // Bags in bags; a loop of them would have no end.
        for _ in 0..64 {
            if id == -1 || container.is_nil() {
                break;
            }
            let bag = call_or(c.thread, &container, "getContainingItem", &[], Value::Nil)?;
            if bag.is_nil() {
                break;
            }
            if call_or(c.thread, &bag, "getID", &[], Value::Nil)?.as_num() == Some(f64::from(id)) {
                return Ok(c.push(true));
            }
            container = call_or(c.thread, &bag, "getContainer", &[], Value::Nil)?;
        }
        Ok(c.push(false))
    });
    // Its place among what lies on its square; -1, not one of those.
    expose_class(t, OBJECT, None).method("getWorldObjectIndex", |c| {
        let this = c.arg(0);
        let square = call_or(c.thread, &this, "getSquare", &[], Value::Nil)?;
        let all = call_or(c.thread, &square, "getWorldObjects", &[], Value::Nil)?;
        let at = call_or(c.thread, &all, "indexOf", &[this], Value::from(-1))?;
        Ok(c.push(at))
    });
}

/// `edge.getSquareFacingCharacter(chr)`: the square on `chr`'s side of a
/// door, a window or whatever stands on the edge of a square.
fn facing(t: &mut Thread, edge: &Value, here: &Value) -> LuaResult<Value> {
    let square = call_or(t, edge, "getSquare", &[], Value::Nil)?;
    if here.is_nil() || square.raw_equals(here) {
        return Ok(here.clone());
    }
    let opposite = call_or(t, edge, "getOppositeSquare", &[], Value::Nil)?;
    if opposite.raw_equals(here) {
        return Ok(opposite);
    }
    let north = call_or(t, edge, "getNorth", &[], Value::Bool(false))?.truthy();
    let axis = if north { "getY" } else { "getX" };
    let mut at = |square: &Value| Ok::<_, LuaError>(call_or(t, square, axis, &[], Value::Nil)?.as_num());
    let mine = at(here)?;
    Ok(if square.is_nil() {
        if mine > at(&opposite)? { opposite } else { Value::Nil }
    } else if mine < at(&square)? {
        opposite
    } else {
        square
    })
}

fn places(t: &mut Thread) {
    let utils = &expose_class(t, "zombie.iso.IsoUtils", None);
    utils.static_fn("DistanceTo2D", |c| {
        let (x, y) = (num_arg(c, 2) - num_arg(c, 0), num_arg(c, 3) - num_arg(c, 1));
        Ok(c.push(x.hypot(y)))
    });
    let square = &expose_class(t, SQUARE, None);
    // `isWithinReachOfCharacter(chr, edge)`, `isCharacterInSameRoom`.
    for (name, room) in [("isWithinReachOfCharacter", false), ("isCharacterInSameRoom", true)] {
        square.static_fn(name, move |c| {
            let (chr, edge) = (c.arg(0), c.arg(1));
            let here = call_or(c.thread, &chr, "getCurrentSquare", &[], Value::Nil)?;
            let near = if edge.is_nil() { Value::Nil } else { facing(c.thread, &edge, &here)? };
            if here.is_nil() || near.is_nil() {
                return Ok(c.push(false));
            }
            let yes = if room {
                let mut room = |square: &Value| call_or(c.thread, square, "getRoom", &[], Value::Nil);
                let mine = room(&here)?;
                !mine.is_nil() && mine.raw_equals(&room(&near)?)
            } else {
                here.raw_equals(&near) || call_or(c.thread, &near, "isAdjacentTo", &[here], Value::Bool(false))?.truthy()
            };
            Ok(c.push(yes))
        });
    }
    let cell = &expose_class(t, "zombie.iso.IsoCell", None);
    // The wall of a basement with nothing dug behind it.
    for (name, wall, side) in [("isBasementWallAdjacentToTheVoid_North", "WallN", "N"), ("isBasementWallAdjacentToTheVoid_West", "WallW", "W")] {
        cell.static_fn(name, move |c| {
            let object = c.arg(0);
            let props = call_or(c.thread, &object, "getProperties", &[], Value::Nil)?;
            let mut is_wall = false;
            for flag in [wall, "WallNW"] {
                let flag = enum_value(crate::bind_iso_enums::ISO_FLAG_TYPE, flag);
                is_wall |= call_or(c.thread, &props, "has", &[flag], Value::Bool(false))?.truthy();
            }
            let square = call_or(c.thread, &object, "getSquare", &[], Value::Nil)?;
            let z = call_or(c.thread, &square, "getZ", &[], Value::from(0))?.as_num().unwrap_or(0.0);
            if !is_wall || z >= 0.0 {
                return Ok(c.push(false));
            }
            let dir = enum_value(crate::bind_iso_enums::ISO_DIRECTIONS, side);
            let behind = call_or(c.thread, &square, "getAdjacentSquare", &[dir], Value::Nil)?;
            let mut floor = |square: &Value| Ok::<_, LuaError>(!call_or(c.thread, square, "getFloor", &[], Value::Nil)?.is_nil());
            let void = !floor(&square)? || !floor(&behind)?;
            Ok(c.push(void))
        });
    }
    // `getFreeTile(room)`: one of its squares with nothing on it.
    cell.method("getFreeTile", |c| {
        let (cell, room) = (c.arg(0), c.arg(1));
        let mut number = |of: &Value, name: &str| Ok::<_, LuaError>(call_or(c.thread, of, name, &[], Value::from(0))?.as_num().unwrap_or(0.0) as i32);
        let z = number(&room, "getZ")?;
        let (x, y) = (number(&room, "getX")?, number(&room, "getY")?);
        let (x2, y2) = (number(&room, "getX2")?, number(&room, "getY2")?);
        let mut free = Vec::new();
        for x in x..x2 {
            for y in y..y2 {
                // The room may not be all of the rectangle around it.
                if !call_or(c.thread, &room, "isInside", &[Value::from(x), Value::from(y), Value::from(z)], Value::Bool(true))?.truthy() {
                    continue;
                }
                let square = call_or(c.thread, &cell, "getGridSquare", &[Value::from(x), Value::from(y), Value::from(z)], Value::Nil)?;
                if call_or(c.thread, &square, "isFree", &[Value::Bool(false)], Value::Bool(false))?.truthy() {
                    free.push(square);
                }
            }
        }
        let one = if free.is_empty() { Value::Nil } else { free.swap_remove(pz_core::random::next(free.len() as i32) as usize) };
        Ok(c.push(one))
    });
}

fn fluids(t: &mut Thread) {
    let b = &expose_class(t, FLUID_TYPE, None);
    b.static_fn("FromNameLower", |c| {
        let kind = str_arg(c, 0).and_then(|name| FluidType::from_name_lower(&name));
        Ok(c.push(kind.map_or(Value::Nil, |k| enum_value(FLUID_TYPE, k.name()))))
    });
    b.static_fn("getAllFluidName", |c| {
        let mut names: Vec<String> = FluidType::ALL.iter().map(|k| k.name().to_lowercase()).collect();
        names.sort_unstable();
        Ok(c.push(list_value(names.iter().map(|n| Value::str(n)).collect())))
    });
    // `GetTransferReason(from, to, canItFirst)`: why it cannot be poured.
    expose_class(t, crate::bind_fluid_container::FLUID_CONTAINER_CLASS, None).static_fn("GetTransferReason", |c| {
        let (from, to, ask) = (c.arg(0), c.arg(1), c.arg(2).truthy());
        let mut is = |of: &Value, name: &str| Ok::<_, LuaError>(call_or(c.thread, of, name, &[], Value::Bool(false))?.truthy());
        let why = if from.is_nil() {
            "Source_Null"
        } else if to.is_nil() {
            "Target_Null"
        } else if ask && crate::bind_fluid_container::moves::can_transfer(&from, &to)? {
            "Allowed"
        } else if from.raw_equals(&to) {
            "Equal"
        } else if is(&from, "isEmpty")? {
            "Source_Empty"
        } else if is(&to, "isFull")? {
            "Target_Full"
        } else if is(&to, "isInputLocked")? {
            "Target_Locked"
        } else if crate::bind_fluid_container::moves::filtered(&from, &to)? {
            "Target_Filter"
        } else {
            "Mixing_Locked"
        };
        let key = format!("Fluid_Reason_{why}");
        let text = crate::bind_text::with_translator(|t| t.get_fluid_text(&key)).unwrap_or(key);
        Ok(c.push(Value::str(&text)))
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn letters_lose_their_accents() {
        assert_eq!(super::plain("Canción: Ñandú №1"), "Cancion: Nandu 1");
    }
}
