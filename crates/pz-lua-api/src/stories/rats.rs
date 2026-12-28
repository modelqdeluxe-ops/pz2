//! Houses that rats have made their own.

use pz_kahlua::{LuaResult, Value};

use super::stage::*;
use crate::bind_items::as_loot::{self, Neglect};
use crate::new_chunk::{is, ranch, vermin};

/// How much of the place is theirs, of a hundred.
fn share() -> i32 {
    vermin::index().min(90)
}

/// Whether there are any in this game.
pub(super) fn allowed() -> bool {
    crate::bind_sandbox::current_int("MaximumRatIndex").unwrap_or(25) > 0
}

/// Those of a laboratory are white.
fn breed(house: &House) -> &'static str {
    if house.has("laboratory") && !one_in(3) {
        "white"
    } else {
        "grey"
    }
}

/// A live one.
pub(super) fn one(s: &mut Stage<'_>, house: &House, at: At) -> LuaResult<Value> {
    ranch::animal(s.t, at, if one_in(2) { "rat" } else { "ratfemale" }, Some(breed(house)))
}

/// `from` to `to` of them on different squares of a room, about to run.
fn pack(s: &mut Stage<'_>, house: &House, room: &Room, n: i32) -> LuaResult<()> {
    let mut taken = Vec::new();
    for _ in 0..n {
        let Some(at) = s.empty_in(room)?.filter(|at| !taken.contains(at)) else { continue };
        let rat = one(s, house, at)?;
        if one_in(3) {
            s.call(&rat, "setStateEventDelayTimer", &[Value::from(0.0)])?;
        } else {
            taken.push(at);
        }
    }
    Ok(())
}

fn droppings(s: &mut Stage<'_>, room: &Room, n: i32) -> LuaResult<()> {
    for _ in 0..n {
        if let Some(at) = s.free_in(room)? {
            if !is(s.t, at, "isOutside")? {
                s.drop(at, "Base.Dung_Rat")?;
            }
        }
    }
    Ok(())
}

/// One that has died there.
fn dead_one(s: &mut Stage<'_>, house: &House, room: &Room) -> LuaResult<()> {
    let Some(at) = s.empty_in(room)? else { return Ok(()) };
    let rat = one(s, house, at)?;
    if !rat.is_nil() {
        s.new_of("IsoDeadBody", &[rat, Value::Bool(false)])?;
    }
    Ok(())
}

/// A room they live in: what was in the drawers gnawed, half of it on the
/// floor.
pub(super) fn room(s: &mut Stage<'_>, house: &House, room: &Room) -> LuaResult<()> {
    let share = share();
    if share < 1 {
        return Ok(());
    }
    for at in room.squares().filter(|&at| there(at)) {
        for thing in things(at)? {
            if thing.holds("fridge") || thing.holds("freezer") {
                continue;
            }
            let Some(inside) = thing.inside()? else { continue };
            let items: Vec<_> = inside.borrow().items.iter().cloned().collect();
            for item in items {
                let kind = item.borrow().get_full_type().to_string();
                let theirs = kind.ends_with(".DeadRat") || kind.ends_with(".Dung_Rat");
                let eats = as_loot::is_food(&item) || as_loot::is_clothing(&item.borrow());
                if !percent(share) || theirs || !eats {
                    continue;
                }
                let Some(to) = s.free_in(room)? else { continue };
                as_loot::neglect(s.t, &item, Neglect::Rats)?;
                if one_in(2) {
                    crate::bind_item_container::remove(s.t, &inside, &item)?;
                    s.drop_item(to, &item, false)?;
                }
                if one_in(2) {
                    put_in(s, &inside, "Base.Dung_Rat")?;
                }
            }
            if percent(share) {
                put_in(s, &inside, "Base.Dung_Rat")?;
            }
            if roll(200) < share {
                put_in(s, &inside, "Base.DeadRat")?;
            }
            inside.borrow_mut().explored = true;
            s.shows_contents(&thing)?;
        }
    }
    let most = (room.area / 3).min(share).clamp(1, 10);
    let least = (most / 2).max(1);
    if percent(share) {
        pack(s, house, room, between(least, most))?;
        droppings(s, room, between(least, most))?;
    }
    if roll(200) < share {
        dead_one(s, house, room)?;
    }
    Ok(())
}

fn put_in(s: &mut Stage<'_>, inside: &pz_inventory::shared::ContainerRef, kind: &str) -> LuaResult<()> {
    if let Some(item) = s.make(kind)? {
        as_loot::auto_age(s.t, &item)?;
        s.into(inside, &item)?;
    }
    Ok(())
}

pub(super) fn infested(s: &mut Stage<'_>, house: &House) -> LuaResult<()> {
    for r in &house.rooms {
        room(s, house, r)?;
    }
    Ok(())
}

/// Somebody whom they have eaten to the bone.
pub(super) fn devoured(s: &mut Stage<'_>, house: &House) -> LuaResult<()> {
    let Some(room) = quiet_room(s, house) else { return Ok(()) };
    for _ in 0..between(1, 4) {
        if let Some(body) = s.remains_in(room, true)? {
            let at = body.borrow();
            let at = (at.base.x.floor() as i32, at.base.y.floor() as i32, at.base.z.floor() as i32);
            s.blood(at, between(7, 12))?;
        }
    }
    let most = room.area.min(21);
    let least = (most / 2).clamp(1, 9);
    pack(s, house, room, between(least, most.max(least + 1)))?;
    droppings(s, room, between(least, most.max(least + 1)))
}

/// A bedroom, a kitchen or a living room, with no children in it.
fn quiet_room<'h>(s: &Stage<'_>, house: &'h House) -> Option<&'h Room> {
    let mut names = ["bedroom", "kitchen", "livingroom"];
    names.rotate_left(roll(3) as usize);
    names.iter().find_map(|name| s.room_no_kids(house, name))
}

/// Many of them, their tails in a knot.
pub(super) fn king(s: &mut Stage<'_>, house: &House) -> LuaResult<()> {
    let names = if one_in(2) { ["kitchen", "bedroom"] } else { ["bedroom", "kitchen"] };
    let Some(room) = names.iter().find_map(|name| house.room(name)) else { return Ok(()) };
    if let Some(at) = s.free_in(room)? {
        s.drop(at, "Base.RatKing")?;
    }
    let most = room.area.min(21);
    let least = (most / 2).clamp(1, 9);
    for _ in 0..between(least, most.max(least + 1)) {
        dead_one(s, house, room)?;
    }
    droppings(s, room, between(least, most.max(least + 1)))?;
    infested(s, house)
}
