//! Runtime IsoRoom and IsoBuilding queries used by procedural loot.
use super::*;

pub(super) fn square_room(x: i32, y: i32, z: i32) -> LuaResult<Option<RoomIdx>> {
    let id = square_room_id(x, y, z)?;
    if id == -1 {
        return Ok(None);
    }
    grid(|g| Ok(g.runtime_room_index(id, pz_core::random::next)))
}

pub(super) fn building(room: RoomIdx) -> LuaResult<Value> {
    grid(|g| Ok(opt(g.room_defs[room.0 as usize].building.map(Key::IsoBuilding))))
}

/// The Lua object of a building.
pub(super) fn building_value(index: BuildingIdx) -> LuaResult<Value> {
    Ok(opt(Some(Key::IsoBuilding(index))))
}

/// The Lua object of a room.
pub(crate) fn room_value(index: usize) -> LuaResult<Value> {
    grid(|g| Ok(opt(g.runtime_room_index(g.room_defs[index].id, pz_core::random::next).map(Key::IsoRoom))))
}

/// The building of a Lua `IsoBuilding`.
pub(crate) fn building_index(v: &Value) -> Option<u64> {
    match key_of(v) {
        Ok(Key::IsoBuilding(b)) => Some(u64::from(b.0)),
        _ => None,
    }
}

/// Lights or darkens the room of a square, for as long as it is on the map.
pub(crate) fn set_room_light((x, y, z): (i32, i32, i32), on: bool) {
    if let Ok(Some(room)) = square_room(x, y, z) {
        let _ = grid(|g| {
            g.room_defs[room.0 as usize].lights_active.set(on);
            Ok(())
        });
    }
}

pub(super) fn room_arg(c: &NativeCall<'_>) -> LuaResult<RoomIdx> {
    match key_of(&c.arg(0))? {
        Key::IsoRoom(room) => Ok(room),
        _ => Err(wrong(c, 0, "zombie.iso.areas.IsoRoom")),
    }
}

/// Where every square of the room `this` is.
pub(crate) fn room_squares(c: &NativeCall<'_>) -> LuaResult<Vec<(i32, i32, i32)>> {
    let room = room_arg(c)?;
    grid(|g| {
        let def = &g.room_defs[room.0 as usize];
        let of = |r: &pz_world::defs::RoomRect| (r.x, r.y, r.w, r.h);
        let rects = def.rects.iter().map(of);
        Ok(rects.flat_map(|(x, y, w, h)| (y..y + h).flat_map(move |y| (x..x + w).map(move |x| (x, y, def.level)))).collect())
    })
}

pub(super) fn building_arg(c: &NativeCall<'_>) -> LuaResult<BuildingIdx> {
    match key_of(&c.arg(0))? {
        Key::IsoBuilding(building) => Ok(building),
        _ => Err(wrong(c, 0, "zombie.iso.areas.IsoBuilding")),
    }
}

pub(super) fn register(thread: &mut Thread) {
    let room = expose_class(thread, "zombie.iso.areas.IsoRoom", Some("java.lang.Object"));
    get(&room, "getBuilding", |c| building(room_arg(c)?));
    get(&room, "getRoomDef", |c| Ok(obj(Key::Room(room_arg(c)?.0))));
    get(&room, "getName", |c| {
        let room = room_arg(c)?;
        grid(|g| Ok(Value::str(&g.room_defs[room.0 as usize].name)))
    });

    // The loaded squares of the room.
    get(&room, "getSquares", |c| {
        let squares = room_squares(c)?.into_iter().map(|(x, y, z)| square_value(x, y, z)).filter(|v| !v.is_nil()).collect();
        Ok(crate::bind_java_util::list_value(squares))
    });

    let building = expose_class(thread, "zombie.iso.areas.IsoBuilding", Some("java.lang.Object"));
    get(&building, "getDef", |c| Ok(obj(Key::Building(building_arg(c)?.0))));
    for name in ["hasRoom", "containsRoom"] {
        get(&building, name, |c| {
            let building = building_arg(c)?;
            let name = str_arg(c, 1).unwrap_or_default();
            grid(|g| {
                let has = |rooms: &[RoomIdx]| rooms.iter().any(|r| g.room_defs[r.0 as usize].name == *name);
                Ok(g.with_runtime_building_rooms(building, has).unwrap_or(false).into())
            })
        });
    }
    get(&building, "getRandomRoom", |c| {
        let building = building_arg(c)?;
        let named = c.nargs() > 1;
        let name = str_arg(c, 1);
        grid(|g| {
            g.with_runtime_building_rooms(building, |rooms| {
                if named && name.is_none() && !rooms.is_empty() {
                    return Err(LuaError::runtime("java.lang.NullPointerException"));
                }
                let matching;
                let candidates = if let Some(name) = name.as_deref() {
                    matching = rooms.iter().copied()
                        .filter(|r| g.room_defs[r.0 as usize].name == name)
                        .collect::<Vec<_>>();
                    matching.as_slice()
                } else {
                    rooms
                };
                if candidates.is_empty() {
                    return Ok(Value::Nil);
                }
                let index = pz_core::random::next(candidates.len() as i32) as usize;
                Ok(obj(Key::IsoRoom(candidates[index])))
            }).ok_or_else(|| LuaError::runtime("IsoBuilding is no longer loaded"))?
        })
    });
}
