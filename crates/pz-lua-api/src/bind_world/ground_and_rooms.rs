//! The last questions about squares, rooms and buildings: the light on a
//! square, its region, the stairs a player builds, a square of a room at
//! random, emptying or darkening a whole building.

use super::*;
use crate::bind_java_util::list_value;
use crate::item_tooltip::chr::call_or;

type Pos = (i32, i32, i32);

fn method(c: &mut NativeCall<'_>, of: &Value, name: &str, args: &[Value]) -> LuaResult<Value> {
    call_or(c.thread, of, name, args, Value::Nil)
}

fn is(c: &mut NativeCall<'_>, of: &Value, name: &str) -> LuaResult<bool> {
    Ok(!of.is_nil() && method(c, of, name, &[])?.truthy())
}

fn has(c: &mut NativeCall<'_>, square: &Value, flag: &str) -> LuaResult<bool> {
    Ok(!square.is_nil() && method(c, square, "has", &[Value::str(flag)])?.truthy())
}

fn region((x, y, _): Pos) -> String {
    crate::keys::zone_name_at(x, y, "Region").unwrap_or_else(|| "General".into())
}

/// What stands on a square, by the names of its sprites.
fn sprites_on((x, y, z): Pos) -> Vec<String> {
    crate::bind_climb::with_query_world(|w| {
        let square = w.cell.get_grid_square(x, y, z);
        Ok(square.map_or_else(Vec::new, |s| {
            let s = s.borrow();
            s.objects.iter().filter_map(|o| w.env().sprite_name(&o.borrow()).map(|n| n.to_string())).collect()
        }))
    })
    .unwrap_or_default()
}

/// Whether there is bare earth to dig (`IsoGridSquare.hasDirt`). The second
/// tileset is asked for by a name no tile has, as in the original.
fn is_dirt(floor: &str) -> bool {
    floor.strip_prefix("blends_natural_01_").is_some_and(|n| matches!(n, "64" | "69" | "70" | "71" | "80" | "85" | "86" | "87"))
}

pub(super) fn squares(b: &ClassBuilder) {
    get(b, "getLightInfo", |c| {
        let (x, y, z) = self_square(c)?;
        let [r, g, b] = square_queries::square_lighting(int_arg(c, 1).clamp(0, 3), x, y, z).rgb;
        Ok(Value::Object(crate::bind_core::LuaColorInfo::new(pz_core::core::ColorInfo::new(r, g, b, 1.0))))
    });
    get(b, "getSquareRegion", |c| Ok(Value::from(region(self_square(c)?))));
    get(b, "isRural", |c| Ok((region(self_square(c)?) == "General").into()));
    get(b, "canSpawnVermin", |c| {
        let at = self_square(c)?;
        Ok((crate::new_chunk::vermin::index() > 0 && crate::new_chunk::vermin::can_live(c.thread, at)?).into())
    });
    get(b, "hasDirt", |c| {
        let this = c.arg(0);
        let floor = method(c, &this, "getFloor", &[])?;
        let sprite = method(c, &floor, "getSprite", &[])?;
        let name = method(c, &sprite, "getName", &[])?;
        Ok(name.as_str().is_some_and(is_dirt).into())
    });
    get(b, "hasFireplace", |c| {
        let this = c.arg(0);
        let objects = method(c, &this, "getObjects", &[])?;
        for object in crate::bind_leftovers::elements(&objects) {
            let holds = method(c, &object, "getContainer", &[])?;
            if method(c, &holds, "getType", &[])?.as_str() == Some("fireplace") {
                return Ok(true.into());
            }
        }
        Ok(false.into())
    });
    get(b, "isFreeWallSquare", |c| {
        let (x, y, z) = self_square(c)?;
        let this = c.arg(0);
        let things = with_cell_square(x, y, z, |s| s.objects.len()).unwrap_or(0);
        let own = has(c, &this, "WallN")? || has(c, &this, "WallW")? || has(c, &this, "WallNW")?;
        if own && things < 3 {
            return Ok(true.into());
        }
        let (south, east) = (square_value(x, y + 1, z), square_value(x + 1, y, z));
        Ok((things < 2 && (has(c, &south, "WallN")? || has(c, &east, "WallW")?)).into())
    });
    get(b, "hasAdjacentCanStandSquare", |c| {
        let (x, y, z) = self_square(c)?;
        for (dx, dy) in [(-1, -1), (-1, 0), (-1, 1), (0, 1), (1, 1), (1, 0), (1, -1), (0, -1)] {
            if is(c, &square_value(x + dx, y + dy, z), "canStand")? {
                return Ok(true.into());
            }
        }
        Ok(false.into())
    });
    // `isDoor(facing)`, `isWindow(facing)`, `isHoppable(facing)`.
    for (name, north, west) in [("isDoor", "doorN", "doorW"), ("isWindow", "windowN", "windowW"), ("isHoppable", "HoppableN", "HoppableW")] {
        get(b, name, move |c| {
            let this = c.arg(0);
            let flag = match crate::bind_edge_facing::name_of(&c.arg(1)) {
                Some("NORTH_SOUTH") => north,
                _ => west,
            };
            let mut found = has(c, &this, flag)?;
            if name == "isHoppable" && !found {
                let side = c.arg(1);
                found = !method(c, &this, "getHoppable", &[side.clone()])?.is_nil()
                    || !method(c, &this, "getWindowFrame", &[side])?.is_nil();
            }
            Ok(found.into())
        });
    }
    // Packets of a multiplayer game, and a save that comes sooner: what is
    // on a square is saved with it.
    for name in ["transmitModdata", "flagForHotSave"] {
        void(b, name, |_| Ok(()));
    }
    // `splatBlood(reach, alpha)`: on the walls near it.
    void(b, "splatBlood", |c| {
        let (from, reach) = (self_square(c)?, int_arg(c, 1));
        let age = crate::bind_climate::shared_game_time().borrow().world_age_hours() as f32;
        let sprites = crate::bind_sprites::manager()?;
        let sprites = sprites.try_borrow().map_err(|_| LuaError::runtime("IsoSpriteManager is in use"))?;
        look_at_world(|w| {
            let (Some(cell), Some(meta)) = (w.cell.as_ref(), w.meta_grid.as_ref()) else { return };
            for at in pz_world::wall_blood::splat(cell, meta, &sprites, from, reach, age, &mut pz_core::random::next) {
                w.geometry.repaint(at);
            }
        });
        Ok(())
    });
    // `createCorpse(skeleton)`: somebody dead on it.
    get(b, "createCorpse", |c| {
        let this = c.arg(0);
        let body = crate::bind_everyday_globals::call_global(c.thread, "createRandomDeadBody", &[this, Value::from(0)])?;
        if bool_arg(c, 1) {
            call_or(c.thread, &body, "setSkeleton", &[Value::Bool(true)], Value::Nil)?;
        }
        Ok(body)
    });
    get(b, "AddStairs", add_stairs);
}

const LANDING: &str = "carpentry_02_57";

/// `AddStairs(north, level, sprite, pillarSprite, table)`: one of the three
/// steps of a flight. The top one brings the floor it leads to and, over
/// nothing, the pillars that hold it.
fn add_stairs(c: &mut NativeCall<'_>) -> LuaResult<Value> {
    let (x, y, z) = self_square(c)?;
    let (this, north, step) = (c.arg(0), bool_arg(c, 1), int_arg(c, 2));
    let (sprite, pillar, table) = (c.arg(3), c.arg(4), c.arg(5));
    let floats = !is(c, &this, "TreatAsSolidFloor")? && !is(c, &this, "HasStairsBelow")?;
    let made = thumpable(c, &this, &sprite, north, &table)?;
    let kind = match (step, north) {
        (0, true) => "stairsBN",
        (0, false) => "stairsBW",
        (1, true) => "stairsMN",
        (1, false) => "stairsMW",
        (_, true) => "stairsTN",
        (_, false) => "stairsTW",
    };
    if (0..=2).contains(&step) {
        let kind = crate::expose::enum_value(crate::bind_iso_enums::ISO_OBJECT_TYPE, kind);
        method(c, &made, "setType", &[kind])?;
    }
    if step == 2 {
        let shown = method(c, &made, "getSprite", &[])?;
        let props = method(c, &shown, "getProperties", &[])?;
        method(c, &props, "set", &[Value::str(if north { "cutN" } else { "cutW" })])?;
    }
    method(c, &this, "AddSpecialObject", &[made.clone()])?;
    if step == 2 {
        for level in (0..z).rev().take_while(|_| floats) {
            let under = square_at(c, (x, y, level))?;
            if under.is_nil() {
                break;
            }
            let post = thumpable(c, &under, &pillar, north, &table)?;
            method(c, &under, "AddSpecialObject", &[post])?;
            if is(c, &under, "TreatAsSolidFloor")? {
                break;
            }
        }
        let (dx, dy) = if north { (0, -1) } else { (-1, 0) };
        let above = square_at(c, (x + dx, y + dy, z + 1))?;
        if !above.is_nil() {
            if !has(c, &above, "solidfloor")? {
                method(c, &above, "addFloor", &[Value::str(LANDING)])?;
            }
            if let Value::Table(data) = method(c, &above, "getModData", &[])? {
                data.set_str(&format!("ConnectedToStairs{north}"), Value::Bool(true));
            }
        }
        square_at(c, (x, y, z + 1))?;
    }
    method(c, &this, "RecalcAllWithNeighbours", &[Value::Bool(true)])?;
    Ok(made)
}

fn thumpable(c: &mut NativeCall<'_>, square: &Value, sprite: &Value, north: bool, table: &Value) -> LuaResult<Value> {
    let Value::Table(class) = c.thread.globals().get_str("IsoThumpable") else { return Ok(Value::Nil) };
    let cell = current_cell();
    c.thread.call1(&class.get_str("new"), &[cell, square.clone(), sprite.clone(), Value::Bool(north), table.clone()])
}

/// The square there, made if there was none (`ConnectNewSquare`).
fn square_at(c: &mut NativeCall<'_>, (x, y, z): Pos) -> LuaResult<Value> {
    let there = square_value(x, y, z);
    if !there.is_nil() {
        return Ok(there);
    }
    let cell = current_cell();
    method(c, &cell, "createNewGridSquare", &[Value::from(x), Value::from(y), Value::from(z), Value::Bool(true)])
}

// ---- rooms ----

/// The squares of a room of the map that are loaded.
fn loaded(room: usize) -> LuaResult<Vec<Pos>> {
    let (level, rects) = grid(|g| Ok((g.room_defs[room].level, g.room_defs[room].rects.clone())))?;
    let all = rects.iter().flat_map(|r| (r.x..r.x + r.w).flat_map(move |x| (r.y..r.y + r.h).map(move |y| (x, y, level))));
    Ok(all.filter(|&(x, y, z)| with_cell_square(x, y, z, |_| ()).is_some()).collect())
}

fn one_of(places: &[Pos]) -> Value {
    if places.is_empty() {
        return Value::Nil;
    }
    let (x, y, z) = places[pz_core::random::next(places.len() as i32) as usize];
    square_value(x, y, z)
}

/// Those where there is nobody and nothing in the way.
fn free(c: &mut NativeCall<'_>, places: Vec<Pos>) -> LuaResult<Vec<Pos>> {
    let mut out = Vec::new();
    for (x, y, z) in places {
        if method(c, &square_value(x, y, z), "isFree", &[Value::Bool(false)])?.truthy() {
            out.push((x, y, z));
        }
    }
    Ok(out)
}

fn for_kids(room: usize) -> LuaResult<bool> {
    let (name, rooms) = grid(|g| {
        let def = &g.room_defs[room];
        Ok((def.name.clone(), def.building.map_or(0, |b| g.building_defs[b.0 as usize].rooms.len())))
    })?;
    if name == "kidsbedroom" {
        return Ok(true);
    }
    Ok(rooms <= crate::stories::MANY_ROOMS && loaded(room)?.into_iter().any(|at| sprites_on(at).iter().any(|s| crate::stories::is_for_kids(s))))
}

/// The nearest square of some rectangles to a point, by its middle, and how
/// far it is, squared.
fn nearest(rects: &[RoomRect], (x, y): (f32, f32)) -> Option<(f32, (f32, f32))> {
    let mut best: Option<(f32, (f32, f32))> = None;
    for r in rects {
        let along = |v: f32, from: i32, size: i32| v.clamp(from as f32 + 0.5, (from + size.max(1)) as f32 - 0.5);
        let at = (along(x, r.x, r.w), along(y, r.y, r.h));
        let far = (x - at.0).powi(2) + (y - at.1).powi(2);
        if best.is_none_or(|b| far < b.0) {
            best = Some((far, (at.0.floor() + 0.5, at.1.floor() + 0.5)));
        }
        if far <= 0.5 {
            break;
        }
    }
    best
}

fn nearest_point(c: &mut NativeCall<'_>, rects: &[RoomRect]) -> LuaResult<Value> {
    let from = (num_arg(c, 1) as f32, num_arg(c, 2) as f32);
    let Some((far, at)) = nearest(rects, from) else { return Ok(Value::Num(f64::from(f32::MAX))) };
    let out = c.arg(3);
    method(c, &out, "set", &[Value::Num(f64::from(at.0)), Value::Num(f64::from(at.1))])?;
    Ok(Value::Num(f64::from(far)))
}

pub(super) fn room_defs(t: &mut Thread) {
    let b = &expose_class(t, "zombie.iso.RoomDef", Some("java.lang.Object"));
    get(b, "isKidsRoom", |c| Ok(for_kids(self_room(c)?)?.into()));
    get(b, "getFreeSquare", |c| {
        let places = loaded(self_room(c)?)?;
        Ok(one_of(&free(c, places)?))
    });
    get(b, "getClosestPoint", |c| {
        let room = self_room(c)?;
        let rects = grid(|g| Ok(g.room_defs[room].rects.clone()))?;
        nearest_point(c, &rects)
    });
    // How many of each list of things there are in the room; the debug menu
    // forgets them.
    get(b, "getProceduralSpawnedContainer", |c| {
        let id = { let r = self_room(c)?; grid(|g| Ok(g.room_defs[r].id))? };
        Ok(crate::bind_item_picker::spawned_in_room(id))
    });

    let b = &expose_class(t, "zombie.iso.BuildingDef", Some("java.lang.Object"));
    get(b, "getRandomRoom", |c| {
        let building = self_building(c)?;
        let (area, no_kids) = (int_arg(c, 1), bool_arg(c, 2));
        let rooms = grid(|g| Ok(g.building_defs[building].rooms.clone()))?;
        let mut room = None;
        for _ in 0..22 {
            if rooms.is_empty() {
                break;
            }
            let r = rooms[pz_core::random::next(rooms.len() as i32) as usize].0;
            room = Some(r);
            if grid(|g| Ok(g.room_defs[r as usize].area))? >= area && !(no_kids && for_kids(r as usize)?) {
                break;
            }
        }
        Ok(opt(room.map(Key::Room)))
    });
    get(b, "getFreeSquareInRoom", |c| {
        let building = self_building(c)?;
        let rooms = grid(|g| Ok(g.building_defs[building].rooms.clone()))?;
        let mut places = Vec::new();
        for r in rooms {
            places.extend(loaded(r.0 as usize)?);
        }
        Ok(one_of(&free(c, places)?))
    });
    get(b, "getClosestPoint", |c| {
        let building = self_building(c)?;
        let rects = grid(|g| {
            let rooms = &g.building_defs[building].rooms;
            Ok(rooms.iter().flat_map(|r| g.room_defs[r.0 as usize].rects.clone()).collect::<Vec<_>>())
        })?;
        nearest_point(c, &rects)
    });
}

pub(super) fn areas(t: &mut Thread) {
    let b = &expose_class(t, "zombie.iso.areas.IsoRoom", Some("java.lang.Object"));
    let room = |c: &NativeCall<'_>| runtime_rooms::room_arg(c).map(|r| r.0 as usize);
    get(b, "getRandomSquare", move |c| Ok(one_of(&loaded(room(c)?)?)));
    get(b, "getRandomFreeSquare", move |c| {
        let places = loaded(room(c)?)?;
        Ok(one_of(&free(c, places)?))
    });
    get(b, "isShop", move |c| {
        let room = room(c)?;
        let name = grid(|g| Ok(g.room_defs[room].name.clone()))?;
        Ok(crate::item_picker::shared().rooms.get(&*name).is_some_and(|r| r.is_shop).into())
    });
    get(b, "isDerelict", move |c| {
        let room = room(c)?;
        grid(|g| Ok(g.room_defs[room].name.to_lowercase().contains("derelict").into()))
    });
    void(b, "forceAlarm", move |c| {
        let room = room(c)?;
        let id = grid(|g| {
            let (id, building) = (g.room_defs[room].id, g.room_defs[room].building);
            if let Some(b) = building {
                // It rings whether or not there was one.
                g.building_defs[b.0 as usize].alarmed = true;
            }
            Ok(id)
        })?;
        power::trigger_room_alarm(id)
    });
    void(b, "spawnZombies", move |c| {
        let places = loaded(room(c)?)?;
        let places = free(c, places)?;
        if let Value::Object(_) = one_of(&places) {
            let (x, y, z) = places[pz_core::random::next(places.len() as i32) as usize];
            let args = [x, y, z, 1].map(Value::from);
            crate::bind_everyday_globals::call_global(c.thread, "addZombiesInOutfit", &args)?;
        }
        Ok(())
    });
    get(b, "getWaterSources", move |c| {
        let places = loaded(room(c)?)?;
        Ok(list_value(taps(c, places)?))
    });
    void(b, "useWater", move |c| {
        let places = loaded(room(c)?)?;
        if let Some(tap) = taps(c, places)?.first() {
            method(c, tap, "useFluid", &[Value::Num(1.0)])?;
        }
        Ok(())
    });

    let b = &expose_class(t, "zombie.iso.areas.IsoBuilding", Some("java.lang.Object"));
    get(b, "isEntirelyEmptyOutside", |c| {
        let i = runtime_rooms::building_arg(c)?.0 as usize;
        grid(|g| Ok((g.building_defs[i].rooms.is_empty() && !g.building_defs[i].emptyoutside.is_empty()).into()))
    });
    void(b, "removeZombies", |c| {
        for (x, y, z) in inside(c, 0)? {
            for zombie in crate::zombies_at_hand::on_square(x, y, z) {
                method(c, &zombie, "removeFromWorld", &[])?;
                method(c, &zombie, "removeFromSquare", &[])?;
            }
        }
        Ok(())
    });
    void(b, "turnOffLightsAndUnplug", |c| {
        for (x, y, z) in inside(c, 1)? {
            let objects = method(c, &square_value(x, y, z), "getObjects", &[])?;
            for object in crate::bind_leftovers::elements(&objects) {
                if matches!(&object, Value::Object(o) if o.class_name() == crate::bind_world_object::appliances::ISO_LIGHT_SWITCH) {
                    method(c, &object, "setActive", &[Value::Bool(false)])?;
                }
                if is(c, &object, "canUnplug")? {
                    method(c, &object, "setIsUnplugged", &[Value::Bool(true)])?;
                }
            }
        }
        Ok(())
    });
}

/// What there is in those squares with water in it.
fn taps(c: &mut NativeCall<'_>, places: Vec<Pos>) -> LuaResult<Vec<Value>> {
    let mut out = Vec::new();
    for (x, y, z) in places {
        let objects = method(c, &square_value(x, y, z), "getObjects", &[])?;
        for object in crate::bind_leftovers::elements(&objects) {
            if is(c, &object, "hasWater")? {
                out.push(object);
            }
        }
    }
    Ok(out)
}

/// The loaded squares of a building at every height, and `around` more.
fn inside(c: &NativeCall<'_>, around: i32) -> LuaResult<Vec<Pos>> {
    let i = runtime_rooms::building_arg(c)?.0 as usize;
    let (x, y, x2, y2) = grid(|g| {
        let d = &g.building_defs[i];
        Ok((d.x, d.y, d.x2, d.y2))
    })?;
    let all = (x - around..=x2).flat_map(move |x| (y - around..=y2).flat_map(move |y| (-32..31).map(move |z| (x, y, z))));
    Ok(all.filter(|&(x, y, z)| with_cell_square(x, y, z, |_| ()).is_some()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_point_of_a_room_is_the_middle_of_a_square() {
        let rects = [RoomRect { x: 10, y: 10, w: 4, h: 2 }, RoomRect { x: 20, y: 10, w: 2, h: 2 }];
        assert_eq!(nearest(&rects, (12.2, 11.0)), Some((0.0, (12.5, 11.5))));
        assert_eq!(nearest(&rects, (18.5, 11.0)), Some((4.0, (20.5, 11.5))));
        assert_eq!(nearest(&rects, (12.0, 7.5)), Some((9.0, (12.5, 10.5))));
        assert_eq!(nearest(&[], (0.0, 0.0)), None);
    }

    #[test]
    fn only_bare_earth_is_dirt() {
        assert!(is_dirt("blends_natural_01_64") && is_dirt("blends_natural_01_87"));
        assert!(!is_dirt("blends_natural_01_65") && !is_dirt("floors_exterior_street_01_64"));
    }
}
