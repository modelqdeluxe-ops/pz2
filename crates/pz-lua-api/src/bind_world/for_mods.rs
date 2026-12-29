//! What no script of the game asks the world and those of mods do: the
//! buildings and the zones of a rectangle, the room of a definition, how
//! high a slope is at each point.

use super::*;
use pz_world::IsoDirections;

/// Puts `found` in the list of argument `i`, or in a new one.
fn into_list(c: &NativeCall<'_>, i: usize, found: Vec<Value>) -> LuaResult<Value> {
    if let Value::Object(o) = c.arg(i) {
        if let Some(list) = o.as_any().downcast_ref::<crate::bind_java_util::JavaList>() {
            found.into_iter().try_for_each(|v| list.push(v))?;
            return Ok(c.arg(i));
        }
    }
    Ok(list(found))
}

pub(super) fn register_grid(b: &ClassBuilder) {
    // `getBuildingsIntersecting(x, y, w, h[, includeEmptyOutside], result)`.
    get(b, "getBuildingsIntersecting", |c| {
        self_meta_grid(c)?;
        let [x, y, w, h] = [1, 2, 3, 4].map(|i| int_arg(c, i));
        let found = grid(|g| {
            let mut found = Vec::new();
            g.get_buildings_intersecting(x, y, w, h, &mut found);
            Ok(found)
        })?;
        let place = if matches!(c.arg(5), Value::Bool(_)) { 6 } else { 5 };
        into_list(c, place, found.into_iter().map(|b| obj(Key::Building(b.0))).collect())
    });
    // `getZonesIntersecting(x, y, z, w, h[, result])`.
    get(b, "getZonesIntersecting", |c| {
        self_meta_grid(c)?;
        let [x, y, z, w, h] = [1, 2, 3, 4, 5].map(|i| int_arg(c, i));
        let zones = grid(|g| {
            let found = g.get_zones_intersecting(x, y, z, w, h);
            Ok(found.into_iter().map(|id| lua_world::zone_value(g, Some(id))).collect())
        })?;
        into_list(c, 6, zones)
    });
}

/// Between the lower and the upper edge of a slope that climbs towards
/// `dir`, at `(dx, dy)` of the square; in levels.
fn slope_at(dir: IsoDirections, low: f32, high: f32, dx: f32, dy: f32) -> f32 {
    let (dx, dy) = (dx.clamp(0.0, 1.0), dy.clamp(0.0, 1.0));
    let way = match dir {
        IsoDirections::N => 1.0 - dy,
        IsoDirections::S => dy,
        IsoDirections::W => 1.0 - dx,
        IsoDirections::E => dx,
        _ => return 0.0,
    };
    ((low + (high - low) * way) / 100.0).max(0.0)
}

pub(super) fn register_square(b: &ClassBuilder) {
    get(b, "getSlopedSurfaceDirection", |c| {
        let (x, y, z) = self_square(c)?;
        let dir = with_cell_square(x, y, z, |s| s.sloped_surface_direction).flatten();
        Ok(dir.map_or(Value::Nil, |d| crate::expose::enum_value(crate::bind_iso_enums::ISO_DIRECTIONS, &format!("{d:?}"))))
    });
    get(b, "isSafeToSpawn", |c| Ok((squares_near(self_square(c)?) > 7).into()));
    // `getSlopedSurfaceHeight(dx, dy)`, or `(edge)`.
    get(b, "getSlopedSurfaceHeight", |c| {
        let (x, y, z) = self_square(c)?;
        if let Some(edge) = more_squares::direction(&c.arg(1)) {
            let v = with_cell_square(x, y, z, |s| s.get_sloped_surface_height(edge)).unwrap_or(0.0);
            return Ok(Value::Num(f64::from(v)));
        }
        let (dx, dy) = (num_arg(c, 1) as f32, num_arg(c, 2) as f32);
        let v = with_cell_square(x, y, z, |s| {
            let (low, high) = (s.surface.sloped_surface_height_min, s.surface.sloped_surface_height_max);
            s.sloped_surface_direction.map_or(0.0, |d| slope_at(d, low as f32, high as f32, dx, dy))
        });
        Ok(Value::Num(f64::from(v.unwrap_or(0.0))))
    });
}

/// How many squares are within five steps of one, up to eight: a hole in the
/// ground is no place to come out of.
fn squares_near(at: (i32, i32, i32)) -> usize {
    let mut seen = vec![at];
    let mut edge = vec![at];
    for _ in 0..5 {
        for (x, y, z) in std::mem::take(&mut edge) {
            for (dx, dy) in [(0, -1), (0, 1), (1, 0), (-1, 0)] {
                let next = (x + dx, y + dy, z);
                if !seen.contains(&next) && with_cell_square(next.0, next.1, z, |_| ()).is_some() {
                    seen.push(next);
                    edge.push(next);
                }
                if seen.len() > 7 {
                    return seen.len();
                }
            }
        }
    }
    seen.len()
}

const AMBIENT: &str = "zombie.AmbientStreamManager";

/// `AmbientStreamManager.instance`.
struct Ambient;

impl LuaObject for Ambient {
    fn class_name(&self) -> &str {
        AMBIENT
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(super) fn register(t: &mut Thread) {
    crate::expose::global(t, "getAmbientStreamManager", |c| Ok(c.push(Value::Object(Rc::new(Ambient)))));
    // `doAlarm(roomDef[, forced])`: the alarm of its building, if it has one.
    expose_class(t, AMBIENT, Some("java.lang.Object")).method("doAlarm", |c| {
        let Ok(Key::Room(room)) = key_of(&c.arg(1)) else { return Ok(0) };
        let forced = c.arg(2).truthy();
        let id = grid(|g| {
            let def = &g.room_defs[room as usize];
            let (id, building) = (def.id, def.building);
            if let (true, Some(b)) = (forced, building) {
                g.building_defs[b.0 as usize].alarmed = true;
            }
            Ok(id)
        })?;
        power::trigger_room_alarm(id)?;
        Ok(0)
    });
}

pub(super) fn register_room_def(b: &ClassBuilder) {
    // `getIsoRoom()`: the room of the world, `nil` for one with none.
    get(b, "getIsoRoom", |c| match key_of(&c.arg(0))? {
        Key::Room(index) => runtime_rooms::room_value(index as usize),
        _ => Err(wrong(c, 0, "zombie.iso.RoomDef")),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slope_climbs_towards_its_direction() {
        let at = |dir, dx, dy| slope_at(dir, 0.0, 50.0, dx, dy);
        assert_eq!((at(IsoDirections::N, 0.5, 0.0), at(IsoDirections::N, 0.5, 1.0)), (0.5, 0.0));
        assert_eq!((at(IsoDirections::E, 1.0, 0.3), at(IsoDirections::W, 1.0, 0.3)), (0.5, 0.0));
        assert_eq!(at(IsoDirections::S, 0.0, 9.0), 0.5);
        assert_eq!(slope_at(IsoDirections::S, 20.0, 60.0, 0.0, 0.5), 0.4);
    }
}
