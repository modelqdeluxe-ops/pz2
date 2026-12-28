//! Going into a building for the first time: the dead that were left inside
//! its rooms, and in a shed or a garage perhaps a generator or something to
//! work with (`IsoRoom.onSee`, `IsoCell.ProcessSpottedRooms`,
//! `VirtualZombieManager.roomSpotted`).
//!
//! A shopping centre has hundreds of them, so they come in over a few frames,
//! those of the nearest rooms first.

use pz_core::random::{next, next_range};
use pz_kahlua::{LuaResult, Thread};
use pz_world::defs::{BuildingIdx, RoomDef};
use pz_world::sprite::IsoFlagType;
use pz_world::IsoDirections;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::bind_character_sim::fire_event;
use crate::bind_world::{look_at_world, square_queries::square_vis, with_world};
use crate::lua_zombies::{self, Order};
use crate::new_chunk::{can_stand, is, At};

/// Those of a room that have yet to come in.
#[derive(Clone, Copy, Debug)]
struct Group {
    room: usize,
    /// Only on this chunk, or anywhere in the room.
    chunk: Option<(i32, i32)>,
    left: i32,
}

#[derive(Default)]
struct Rooms {
    waiting: VecDeque<Group>,
    frame: u32,
}

thread_local! {
    static ROOMS: RefCell<Rooms> = RefCell::default();
}

/// Another world.
pub fn reset() {
    ROOMS.with(|r| *r.borrow_mut() = Rooms::default());
}

fn sandbox(name: &str, usual: i32) -> i32 {
    crate::bind_sandbox::current_int(name).unwrap_or(usual)
}

fn nobody() -> bool {
    sandbox("Zombies", 4) == 6 || crate::bind_core::shared_core().borrow().tutorial
}

/// Where a player of this computer is.
type Who = (i32, (f32, f32, f32));

fn players() -> Vec<Who> {
    (0..crate::bind_players::num_players())
        .filter_map(|n| {
            let player = crate::bind_players::player(n as usize)?;
            let v = &player.try_borrow().ok()?.vars;
            Some((n, (v.x, v.y, v.z)))
        })
        .collect()
}

/// Once a frame.
pub fn update(t: &mut Thread) {
    let players = &players();
    let turn = ROOMS.with(|r| {
        let mut r = r.borrow_mut();
        r.frame = r.frame.wrapping_add(1);
        r.frame % 6
    });
    if turn == 0 {
        for &(player, at) in players.iter() {
            for building in seen_by(player, at) {
                if let Err(e) = enter(t, building, players) {
                    eprintln!("Coming into the building {building}: {e}");
                }
            }
        }
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_micros(1500) {
        let Some(group) = ROOMS.with(|r| r.borrow().waiting.front().copied()) else { break };
        let came = one_more(t, group).unwrap_or_else(|e| {
            eprintln!("The dead of the room {}: {e}", group.room);
            false
        });
        ROOMS.with(|r| {
            let mut r = r.borrow_mut();
            if let Some(first) = r.waiting.front_mut() {
                first.left -= 1;
                if !came || first.left <= 0 {
                    r.waiting.pop_front();
                }
            }
        });
    }
}

/// The buildings of the rooms a player has just seen for the first time.
fn seen_by(player: i32, (x, y, z): (f32, f32, f32)) -> Vec<usize> {
    let (sx, sy, sz) = (x.floor() as i32, y.floor() as i32, z.floor() as i32);
    let own = crate::bind_world::building_at(sx, sy, sz);
    look_at_world(|w| {
        let Some(meta) = w.meta_grid.as_ref() else { return Vec::new() };
        let mut near = Vec::new();
        meta.get_buildings_intersecting(sx - 10, sy - 10, 21, 21, &mut near);
        near.extend(own.map(|b| BuildingIdx(b as _)));
        near.sort_unstable_by_key(|b| b.0);
        near.dedup();
        let sees = |room: &RoomDef, inside: bool| {
            // Inside it, all the floors next to the player's.
            if inside && (room.level - sz).abs() <= 1 {
                return true;
            }
            let far = if inside { 50.0 } else { 10.0 };
            room.level == sz && {
                let squares = room.rects.iter().flat_map(|r| {
                    let reach = far as i32;
                    let xs = r.x.max(sx - reach)..(r.x + r.w).min(sx + reach + 1);
                    let ys = r.y.max(sy - reach)..(r.y + r.h).min(sy + reach + 1);
                    xs.flat_map(move |x| ys.clone().map(move |y| (x, y)))
                });
                squares.into_iter().any(|(ax, ay)| {
                    let (dx, dy) = (ax as f32 + 0.5 - x, ay as f32 + 0.5 - y);
                    let d = dx * dx + dy * dy;
                    d < 3.0 || d < far * far && square_vis(player, ax, ay, sz) & 1 != 0
                })
            }
        };
        near.into_iter()
            .map(|b| b.0 as usize)
            .filter(|&b| {
                let rooms = &meta.building_defs[b].rooms;
                rooms.iter().map(|r| &meta.room_defs[r.0 as usize]).any(|r| !r.explored && sees(r, own == Some(b)))
            })
            .collect()
    })
}

/// `IsoRoom.onSee()`: all of the building, but for the floors far from
/// everybody.
fn enter(t: &mut Thread, building: usize, players: &[Who]) -> LuaResult<()> {
    let (bounds, mut rooms) = with_world(|w| {
        let Some(meta) = w.meta_grid.as_mut() else { return ((0, 0, 0, 0), Vec::new()) };
        let def = &meta.building_defs[building];
        let bounds = (def.x, def.y, def.x2, def.y2);
        let mut news = Vec::new();
        for room in def.rooms.clone().into_iter().map(|r| r.0 as usize) {
            let def = &mut meta.room_defs[room];
            if !players.iter().any(|p| (def.level - p.1 .2.floor() as i32).abs() <= 1) {
                continue;
            }
            def.explored = true;
            if !std::mem::replace(&mut def.done_spawn, true) {
                news.push((room, (def.x + def.x2) / 2, (def.y + def.y2) / 2));
            }
        }
        (bounds, news)
    });
    if crate::bind_stash::is_stash_building(bounds.0, bounds.1, bounds.2, bounds.3) {
        crate::bind_stash::visited_building(bounds.0, bounds.1, bounds.2, bounds.3);
    }
    rooms.sort_by_key(|&(_, x, y)| {
        players.iter().map(|p| (p.1 .0 as i32 - x).abs() + (p.1 .1 as i32 - y).abs()).min().unwrap_or(0)
    });
    for (room, ..) in rooms {
        let value = crate::bind_world::runtime_rooms::room_value(room)?;
        fire_event(t, "OnSeeNewRoom", &[value]);
        dead_of(room);
        tools(t, room)?;
    }
    Ok(())
}

// ---- the dead ----

/// `VirtualZombieManager.roomSpotted`.
fn dead_of(room: usize) {
    let count = count(room);
    let groups = with_world(|w| {
        let (Some(meta), Some(cell)) = (w.meta_grid.as_ref(), w.cell.as_mut()) else { return Vec::new() };
        let def = &meta.room_defs[room];
        let mut whole = true;
        let mut groups = Vec::new();
        for cx in def.x.div_euclid(8)..=(def.x2 - 1).div_euclid(8) {
            for cy in def.y.div_euclid(8)..=(def.y2 - 1).div_euclid(8) {
                if !def.intersects(cx * 8, cy * 8, 8, 8) {
                    continue;
                }
                let Some(chunk) = cell.chunks.get_mut(&(cx, cy)) else {
                    whole = false;
                    continue;
                };
                if !chunk.saved.spawned_rooms.contains(&def.id) {
                    chunk.saved.spawned_rooms.push(def.id);
                }
                let share = count as f32 * def.get_area_overlapping(cx * 8, cy * 8, 8, 8);
                groups.push(Group { room, chunk: Some((cx, cy)), left: share.ceil() as i32 });
            }
        }
        // Where part of it is yet to load, the rest comes in with it.
        if whole { vec![Group { room, chunk: None, left: count }] } else { groups }
    });
    ROOMS.with(|r| r.borrow_mut().waiting.extend(groups.into_iter().filter(|g| g.left > 0)));
}

/// A chunk has loaded: the rooms of it that somebody had already seen from
/// another one have theirs too.
pub fn chunk_arrives(chunk: (i32, i32)) {
    let players = players();
    let rooms = with_world(|w| {
        let (Some(meta), Some(cell)) = (w.meta_grid.as_ref(), w.cell.as_mut()) else { return Vec::new() };
        let Some(chunk_ref) = cell.chunks.get_mut(&chunk) else { return Vec::new() };
        let mut buildings = Vec::new();
        meta.get_buildings_intersecting(chunk.0 * 8, chunk.1 * 8, 8, 8, &mut buildings);
        let mut rooms = Vec::new();
        for room in buildings.into_iter().flat_map(|b| meta.building_defs[b.0 as usize].rooms.clone()) {
            let def = &meta.room_defs[room.0 as usize];
            let near = players.iter().any(|p| (def.level - p.1 .2.floor() as i32).abs() <= 1);
            if def.done_spawn
                && near
                && !chunk_ref.saved.spawned_rooms.contains(&def.id)
                && def.intersects(chunk.0 * 8, chunk.1 * 8, 8, 8)
            {
                chunk_ref.saved.spawned_rooms.push(def.id);
                rooms.push((room.0 as usize, def.get_area_overlapping(chunk.0 * 8, chunk.1 * 8, 8, 8)));
            }
        }
        rooms
    });
    for (room, share) in rooms {
        let left = (count(room) as f32 * share).ceil() as i32;
        if left > 0 {
            ROOMS.with(|r| r.borrow_mut().waiting.push_back(Group { room, chunk: Some(chunk), left }));
        }
    }
}

/// How many there are in the room, decided once.
fn count(room: usize) -> i32 {
    let known = look_at_world(|w| {
        let meta = w.meta_grid.as_ref()?;
        let def = &meta.room_defs[room];
        let rooms = def.building.map_or(0, |b| meta.building_defs[b.0 as usize].rooms.len());
        Some((def.spawn_count, def.area, rooms as i32, def.name == "emptyoutside", (def.x / 8, def.y / 8)))
    });
    let Some((known, area, rooms, empty, chunk)) = known else { return 0 };
    if known != -1 {
        return known;
    }
    let density = crate::bind_world::meta_chunk_zombie_intensity(chunk.0, chunk.1)
        .map_or(0.0, |i| crate::item_picker::loot_zombie_intensity(i, false, &mut next));
    let n = if nobody() || empty { 0 } else { how_many(area, rooms, density, sandbox("Zombies", 4), &mut next_range) };
    with_world(|w| {
        if let Some(meta) = w.meta_grid.as_mut() {
            meta.room_defs[room].spawn_count = n;
        }
    });
    n
}

/// `getZombieCountForRoom`: for a room of `area` squares in a building of
/// `rooms`, with `population` from the sandbox (1 is the most).
fn how_many(area: i32, rooms: i32, density: f32, population: i32, roll: &mut dyn FnMut(i32, i32) -> i32) -> i32 {
    let by_population = |insane, very_high, high, low, usual| match population {
        1 => insane,
        2 => very_high,
        3 => high,
        5 => low,
        _ => usual,
    };
    let mut odds = by_population(3, 4, 6, 15, 7);
    if density > 4.0 {
        odds = (odds as f32 - (density / 2.0 - 2.0)) as i32;
    }
    if area > 100 {
        odds -= 2;
    }
    if rooms > 100 && area >= 20 {
        // Large buildings always have them, the more the larger the room.
        let mut n = (rooms - 95).min(20) + by_population(10, 7, 5, -10, 0);
        for (under, fewer) in [(30, 6), (50, 10), (70, 13)] {
            if area < under {
                n -= fewer;
            }
        }
        return roll(n, n + 10);
    }
    if roll(0, odds.max(2)) != 0 {
        return 0;
    }
    let mut n = (1.0 + (density / 2.0 - 2.0)) as i32 + by_population(3, 2, 1, -2, 0);
    if area < 30 {
        n -= 4;
    }
    if area > 85 {
        n += 2;
    }
    if rooms < 7 {
        n -= 2;
    }
    let n = n.clamp(0, 7);
    roll(n, n + 2)
}

/// One of them comes in, out of sight if it can be. `false` when there is no
/// more room.
fn one_more(t: &mut Thread, group: Group) -> LuaResult<bool> {
    let squares: Vec<At> = look_at_world(|w| {
        let (Some(meta), Some(cell)) = (w.meta_grid.as_ref(), w.cell.as_ref()) else { return Vec::new() };
        let def = &meta.room_defs[group.room];
        let mine = |x: i32, y: i32| group.chunk.is_none_or(|c| c == (x.div_euclid(8), y.div_euclid(8)));
        let all = def.rects.iter().flat_map(|r| (r.x..r.x + r.w).flat_map(move |x| (r.y..r.y + r.h).map(move |y| (x, y))));
        all.filter(|&(x, y)| mine(x, y) && cell.get_grid_square(x, y, def.level).is_some())
            .map(|(x, y)| (x, y, def.level))
            .collect()
    });
    let hidden = |at: &At| (0..4).all(|p| square_vis(p, at.0, at.1, at.2) & 2 == 0);
    // The hidden ones three times as often as the others.
    let mut choices: Vec<At> = squares.iter().copied().filter(hidden).flat_map(|at| [at, at]).collect();
    choices.extend(squares);
    while !choices.is_empty() {
        let at = choices.swap_remove(next(choices.len() as i32) as usize);
        if !can_stand(t, at)? {
            choices.retain(|c| *c != at);
            continue;
        }
        quiet(group.room);
        let within = |c: i32| c as f32 + next_range(2, 8) as f32 / 10.0;
        let dir = Some(IsoDirections::ALL[next(8) as usize]);
        let order = Order { x: within(at.0), y: within(at.1), z: at.2 as f32, dir, ..Default::default() };
        let made = lua_zombies::make(t, order)?;
        if let Some(z) = &made {
            z.borrow_mut().zombie.indoor_zombie = true;
        }
        return Ok(made.is_some());
    }
    Ok(false)
}

/// Whoever is inside has not set the alarm off.
fn quiet(room: usize) {
    let building = look_at_world(|w| w.meta_grid.as_ref()?.room_defs[room].building.map(|b| b.0 as usize));
    if let Some(building) = building {
        crate::keys::change_building(building, |b| b.alarmed = false);
    }
}

// ---- what there is to work with ----

/// A generator, or in the country a machine, in a shed or a garage.
fn tools(t: &mut Thread, room: usize) -> LuaResult<()> {
    let Some((name, at)) = look_at_world(|w| {
        let def = w.meta_grid.as_ref()?.room_defs.get(room)?;
        Some((def.name.clone(), (def.x, def.y, def.level)))
    }) else {
        return Ok(());
    };
    let Some(odds) = odds_of_tools(&name, sandbox("GeneratorSpawning", 5)) else { return Ok(()) };
    if odds <= 1 || next(odds) == 0 {
        if is_rural(at) {
            workstation(t, room)?;
        }
    }
    if odds <= 1 || next(odds) == 0 {
        let Some(at) = free_square(t, room, |t, at| good(t, at))? else { return Ok(()) };
        let old = is_rural(at);
        let kinds = ["Base.Generator", "Base.Generator_Blue", "Base.Generator_Yellow", "Base.Generator_Old"];
        let kind = kinds[next(if old { 4 } else { 3 }) as usize];
        crate::stories::stage_for(t).generator(kind, at)?;
    }
    Ok(())
}

/// Once in how many, with `GeneratorSpawning` of the sandbox; `None` in
/// another kind of room or without them.
fn odds_of_tools(room: &str, spawning: i32) -> Option<i32> {
    let odds = match room {
        "shed" | "garagestorage" | "farmstorage" => 4,
        "garage" | "storageunit" => 7,
        _ => return None,
    };
    match spawning {
        1 => None,
        2 => Some(odds + 20),
        3 => Some(odds + 3),
        4 => Some(odds + 2),
        6 => Some(odds - 2),
        7 => Some(odds - 3),
        _ => Some(odds),
    }
}

/// `IsoGridSquare.isRural()`: outside the towns.
pub(crate) fn is_rural((x, y, _): At) -> bool {
    crate::keys::zone_name_at(x, y, "Region").is_none_or(|r| r == "General")
}

fn free_square(
    t: &mut Thread,
    room: usize,
    good: impl Fn(&mut Thread, At) -> LuaResult<bool>,
) -> LuaResult<Option<At>> {
    let mut squares: Vec<At> = look_at_world(|w| {
        let (Some(meta), Some(cell)) = (w.meta_grid.as_ref(), w.cell.as_ref()) else { return Vec::new() };
        let def = &meta.room_defs[room];
        let all = def.rects.iter().flat_map(|r| (r.x..r.x + r.w).flat_map(move |x| (r.y..r.y + r.h).map(move |y| (x, y))));
        all.map(|(x, y)| (x, y, def.level)).filter(|&(x, y, z)| cell.get_grid_square(x, y, z).is_some()).collect()
    });
    while !squares.is_empty() {
        let at = squares.swap_remove(next(squares.len() as i32) as usize);
        if crate::new_chunk::free(t, at, true)? && good(t, at)? {
            return Ok(Some(at));
        }
    }
    Ok(None)
}

/// The walls and doors on the sides of a square: its own and those of the
/// next ones to the south and the east.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Sides {
    north: bool,
    west: bool,
    south: bool,
    east: bool,
    door: bool,
    objects: usize,
}

fn sides(at: At) -> Sides {
    crate::bind_climb::with_query_world(|w| {
        let t = &w.sprites.tables;
        let doors = [Some(t.flag.doorN), Some(t.flag.doorW)];
        let mut all = Sides::default();
        let mut of = |(x, y): (i32, i32), f: &mut dyn FnMut(&mut Sides, &dyn Fn(Option<IsoFlagType>) -> bool, usize)| {
            if let Some(s) = w.cell.get_grid_square(x, y, at.2) {
                let s = s.borrow();
                f(&mut all, &|flag| flag.is_some_and(|flag| s.has(flag)), s.objects.len());
            }
        };
        let ([n, west, nw], [door_n, door_w]) = (t.walls, t.door_walls);
        of((at.0, at.1), &mut |all, has, objects| {
            all.north = has(n) || has(nw);
            all.west = has(west) || has(nw);
            all.door = has(door_n) || has(door_w) || has(doors[0]) || has(doors[1]);
            all.objects = objects;
        });
        of((at.0, at.1 + 1), &mut |all, has, _| {
            all.south = has(n);
            all.door |= has(door_n) || has(doors[0]);
        });
        of((at.0 + 1, at.1), &mut |all, has, _| {
            all.east = has(west);
            all.door |= has(door_w) || has(doors[1]);
        });
        Ok(all)
    })
    .unwrap_or_default()
}

/// `isGoodSquare()`: not in the way of a door.
fn good(t: &mut Thread, at: At) -> LuaResult<bool> {
    let s = sides(at);
    Ok(!s.door && s.objects <= 2 && !is(t, at, "HasStairs")? && !is(t, at, "isWaterSquare")?)
}

/// `IsoRoom.spawnRandomWorkstation()`: against a wall if there is a free
/// one.
pub(crate) fn workstation(t: &mut Thread, room: usize) -> LuaResult<()> {
    let by_a_wall = |_: &mut Thread, at: At| {
        let s = sides(at);
        Ok(!s.door && ((s.north || s.west) && s.objects < 3 || (s.south || s.east) && s.objects < 2))
    };
    let at = match free_square(t, room, by_a_wall)? {
        Some(at) => at,
        None => match free_square(t, room, |t, at| good(t, at))? {
            Some(at) => at,
            None => return Ok(()),
        },
    };
    if !is_rural(at) {
        return Ok(());
    }
    let s = sides(at);
    // Its back to the wall: which of the four pictures, in the order of north,
    // west, south and east.
    let back = match s {
        Sides { north: true, west: true, .. } => next(2),
        Sides { north: true, .. } => 0,
        Sides { west: true, .. } => 1,
        Sides { south: true, .. } => 2,
        Sides { east: true, .. } => 3,
        _ => next(4),
    };
    let mut stage = crate::stories::stage_for(t);
    let picture = |sheet: &str, first: i32, order: [i32; 4]| format!("{sheet}_{}", first + order[back as usize]);
    match next(7) {
        0 => stage.add_tile(at, &picture("appliances_refrigeration_01", 48, [0, 1, 2, 3])),
        1 => stage.add_tile(at, &picture("lighting_outdoor_01", 48, [0, 1, 3, 2])),
        2 => stage.barbecue(at, "crafted_02_52"),
        3 => stage.machine(at, "Base.Hand_Press", &format!("crafted_01_{}", 72 + if s.west && !s.north { 1 } else { 0 })),
        4 => stage.machine(at, "Base.Grindstone", &picture("crafted_01", 120, [0, 1, 2, 3])),
        5 => stage.machine(at, "Base.Spinning_Wheel", &picture("crafted_04", 36, [1, 0, 2, 3])),
        _ => stage.machine(at, "Base.Loom", &picture("crafted_04", 72, [0, 1, 2, 3])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_buildings_are_full_and_small_rooms_almost_empty() {
        let least = &mut |from: i32, _: i32| from;
        // A room of a house: the roll comes up, but few fit.
        assert_eq!(how_many(20, 8, 6.0, 4, least), 0);
        assert_eq!(how_many(90, 8, 6.0, 4, least), 4);
        assert_eq!(how_many(90, 8, 6.0, 1, least), 7);
        // The hall of a shopping centre always has its crowd.
        assert_eq!(how_many(200, 150, 0.0, 4, least), 20);
        assert_eq!(how_many(40, 150, 0.0, 4, least), -3);
        // Out of luck.
        assert_eq!(how_many(90, 8, 6.0, 4, &mut |_, to| to - 1), 0);
    }

    #[test]
    fn generators_are_in_sheds_as_often_as_the_sandbox_says() {
        assert_eq!(odds_of_tools("shed", 5), Some(4));
        assert_eq!(odds_of_tools("garage", 7), Some(4));
        assert_eq!(odds_of_tools("shed", 1), None);
        assert_eq!(odds_of_tools("kitchen", 5), None);
    }
}
