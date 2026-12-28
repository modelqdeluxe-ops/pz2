//! A building that others went through before.

use pz_inventory::shared::{ContainerRef, ItemRef};
use pz_kahlua::{LuaResult, Value};

use super::super::stage::*;
use crate::bind_items::as_loot::{self, Neglect};
use crate::bind_items::item_value;

pub(super) fn fits(s: &mut Stage<'_>, h: &House) -> bool {
    !s.is_somebodys(h)
        && !h.all_explored()
        && roll(100) <= super::looted_chance(Some((h.x, h.y)))
        && super::may_be_looted(h)
        && !s.is_taken(h)
}

pub(super) fn tell(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let all = (40 + super::looted_chance(None)).min(90);
    let painted = one_in(2);
    let mut grille = false;
    for at in h.squares() {
        // Fewer people go down there.
        let mess = if at.2 < 0 { all / (1 - at.2) } else { all };
        let room = h.room_at(at);
        if painted {
            s.scrawls(h, at, mess)?;
        }
        match room {
            None if at.2 == 0 => {
                for o in &things(at)? {
                    door(s, o, mess)?;
                    if o.what == What::Window && !s.of(o, "IsOpen", &[])?.truthy() {
                        let locked = s.of(o, "isLocked", &[])?.truthy();
                        if locked || roll(100) <= mess {
                            smash(s, o)?;
                        }
                    }
                }
            }
            Some(room) if !s.for_kids(h, room) => indoors(s, h, room, at, mess, &mut grille)?,
            _ => {}
        }
        rubbish(s, h, at, mess)?;
    }
    the_dead(s, h, all, painted)?;
    h.all_seen();
    h.no_alarm();
    Ok(())
}

/// Broken, or left open.
fn door(s: &mut Stage<'_>, o: &Thing, mess: i32) -> LuaResult<()> {
    if o.what != What::Door || s.of(o, "IsOpen", &[])?.truthy() {
        return Ok(());
    }
    let locked = s.of(o, "isLocked", &[])?.truthy();
    let garage = o.prop("GarageDoor").is_some();
    if garage && locked {
        return s.of(o, "destroy", &[]).map(|_| ());
    }
    if garage || o.prop("DoubleDoor").is_some() || s.of(o, "isBarricaded", &[])?.truthy() {
        return Ok(());
    }
    if o.at.2 == 0 && locked || roll(200) <= mess {
        return s.of(o, "destroy", &[]).map(|_| ());
    }
    s.of(o, "ToggleDoorSilent", &[])?;
    s.of(o, "setIsLocked", &[Value::Bool(false)]).map(|_| ())
}

fn smash(s: &mut Stage<'_>, window: &Thing) -> LuaResult<()> {
    s.of(window, "smashWindow", &[Value::Bool(true), Value::Bool(false)])?;
    s.of(window, "addBrokenGlass", &[Value::Bool(one_in(2))]).map(|_| ())
}

fn indoors(s: &mut Stage<'_>, h: &House, room: &Room, at: At, mess: i32, grille: &mut bool) -> LuaResult<()> {
    // Where what falls out of the drawers can lie, close by.
    let mut near = Vec::new();
    for dir in pz_world::IsoDirections::ALL {
        let to = beside(at, dir);
        if h.room_at(to).is_some_and(|r| r.id == room.id) && s.is_bare(to)? {
            near.push(to);
        }
    }
    for o in &things(at)? {
        door(s, o, mess)?;
        if o.what == What::Window && !s.of(o, "IsOpen", &[])?.truthy() {
            if roll(100) <= mess {
                smash(s, o)?;
            } else if at.2 == 0 {
                s.of(o, "setIsLocked", &[Value::Bool(false)])?;
            }
        }
        if o.holds.is_some() && o.prop("IsTrashCan").is_none() {
            let mut inside = o.all_inside()?.into_iter();
            if let Some(first) = inside.next() {
                emptied(s, h, room, &near, &first, mess)?;
            }
            for other in inside.take(1) {
                other.borrow_mut().items.retain(|_| !percent(80));
                other.borrow_mut().explored = true;
            }
            s.shows_contents(o)?;
        }
        if !*grille && at.2 == 0 && ["location_shop_mall_01_18", "location_shop_mall_01_19"].contains(&o.sprite.as_str()) {
            s.take_away(o)?;
            s.settled(at)?;
            if let Some(window) = things(at)?.iter().find(|o| o.what == What::Window) {
                s.of(window, "smashWindow", &[Value::Bool(true), Value::Bool(false)])?;
            }
            *grille = true;
        }
    }
    Ok(())
}

/// Some of it taken or used up there and then, some thrown on the floor.
fn emptied(s: &mut Stage<'_>, h: &House, room: &Room, near: &[At], inside: &ContainerRef, mess: i32) -> LuaResult<()> {
    let held: Vec<ItemRef> = inside.borrow().items.clone();
    let mut gone: Vec<ItemRef> = Vec::new();
    for item in held {
        if roll(200) < mess && item.borrow().get_type() != "VHS_Home" {
            let left = s.call(&item_value(&item), "getReplaceOnUseFullType", &[])?;
            let left = match left {
                Value::Nil => s.call(&item_value(&item), "getReplaceOnDepleteFullType", &[])?,
                left => left,
            };
            if let Value::Str(left) = left {
                if let Some(to) = floor_near(s, h, room, near)? {
                    s.drop(to, &left.to_string())?;
                }
            }
            gone.push(item);
        } else if percent(mess) && !is_furniture(&item) {
            if let Some(to) = floor_near(s, h, room, near)? {
                as_loot::neglect(s.t, &item, Neglect::Looted)?;
                gone.push(item.clone());
                crate::bind_item_container::remove(s.t, inside, &item)?;
                s.drop_item(to, &item, false)?;
            }
        }
    }
    let mut inside = inside.borrow_mut();
    inside.items.retain(|i| !gone.iter().any(|g| std::rc::Rc::ptr_eq(g, i)));
    inside.explored = true;
    Ok(())
}

fn is_furniture(item: &ItemRef) -> bool {
    item.borrow().template.class == pz_inventory::ItemClass::Moveable
}

/// Mostly beside where it was, now and then in another room.
fn floor_near(s: &mut Stage<'_>, h: &House, room: &Room, near: &[At]) -> LuaResult<Option<At>> {
    if !one_in(3) {
        return Ok(if near.is_empty() { None } else { Some(pick(near)) });
    }
    let room = if one_in(5) { room } else { &h.rooms[roll(h.rooms.len() as i32) as usize] };
    s.bare_in(room)
}

fn rubbish(s: &mut Stage<'_>, h: &House, at: At, mess: i32) -> LuaResult<()> {
    let outside = s.square_is(at, "isOutside")?;
    let odds = match h.room_at(at) {
        Some(room) if !outside && !s.for_kids(h, room) => 500,
        _ if at.2 == 0 && outside => 2000,
        _ => return Ok(()),
    };
    if roll(odds) <= mess && s.clear_to(at, &[])? && s.square_is(at, "hasFloor")? {
        s.trash(at)?;
    }
    if at.2 == 0 && outside && roll(10_000) <= mess && s.wide(at)? {
        crate::new_chunk::somebody_dead(s.t, at)?;
    }
    Ok(())
}

/// Some of those who came did not leave.
fn the_dead(s: &mut Stage<'_>, h: &House, mess: i32, painted: bool) -> LuaResult<()> {
    if nobody() {
        return Ok(());
    }
    for room in &h.rooms {
        if roll(1000) <= mess {
            if let Some(at) = s.bare_in(room)? {
                if s.wide(at)? {
                    crate::new_chunk::somebody_dead(s.t, at)?;
                }
            }
        }
    }
    let area: i32 = h.rooms.iter().map(|r| r.area).sum();
    if h.rooms.len() <= 2 || area < 100 || !one_in(100) {
        return Ok(());
    }
    let who = match (painted, one_in(3), one_in(3)) {
        (false, true, _) => "PrivateMilitia",
        (false, _, true) => super::survivalist(),
        _ => "Bandit",
    };
    let Some(room) = s.any_room(h, 4, true) else { return Ok(()) };
    let key = s.make("Base.Key1")?;
    if let Some(key) = &key {
        crate::bind_items::set_key_id(key, h.key());
    }
    one_of_them(s, room, who, key)?;
    for room in &h.rooms {
        if one_in(1000) {
            one_of_them(s, room, who, None)?;
        }
    }
    Ok(())
}

fn one_of_them(s: &mut Stage<'_>, room: &Room, who: &str, key: Option<ItemRef>) -> LuaResult<()> {
    let Some(at) = s.lying_in(room)? else { return Ok(()) };
    if one_in(2) {
        let Some(body) = s.somebody(room, Some(who))? else { return Ok(()) };
        if let Some(key) = &key {
            carries(&body, key);
        }
        return s.falls(&body).map(|_| ());
    }
    let one = s.zombies_at(at, 1, Some(who), None)?;
    if let (Some(one), Some(key)) = (one.first(), &key) {
        carries(one, key);
    }
    Ok(())
}
