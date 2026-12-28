//! What happened on the roads: two cars that met, a police roadblock, a flock
//! that nobody minds any more (`randomizedVehicleStory`).
//!
//! Which road has what is decided when a new stretch of it is loaded, and it
//! is told once all the ground it needs is on the map.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_6, PI, TAU};

use pz_kahlua::{LuaResult, Thread, Value};
use pz_vehicles::vehicle::VehicleRef;
use pz_world::zones::Zone;
use pz_world::ZoneId;

use super::cars::Car;
use super::stage::*;
use crate::bind_world::{look_at_world, square_value, with_world};
use crate::keys::zone_name_at;
use crate::new_chunk::ranch;

mod animals;

/// Something that may have happened on a road.
struct Road {
    name: &'static str,
    weight: i32,
    /// The room it needs, across the road and along it.
    wide: i32,
    long: i32,
    /// The days it can happen in; 0, any.
    from: i32,
    until: i32,
    where_: Ground,
    /// Aslant as a whole, instead of each thing on its own.
    aslant: bool,
    tell: fn(&mut Stage<'_>, &Site) -> LuaResult<()>,
}

/// The kind of place a story happens in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ground {
    Any,
    Paved,
    /// In a town with a name.
    Region,
    /// With a farm at hand.
    Farmland,
    /// Woods or fields at hand, and no town.
    Wild,
    /// A road that goes straight along the map.
    Straight,
}

const ROAD: Road =
    Road { name: "", weight: 0, wide: 5, long: 5, from: 0, until: 0, where_: Ground::Any, aslant: false, tell: |_, _| Ok(()) };

const STORIES: [Road; 23] = [
    Road { name: "Utility Vehicle", weight: 70, wide: 8, long: 9, tell: utility_vehicle, ..ROAD },
    Road { name: "Construction Site", weight: 30, wide: 6, long: 6, where_: Ground::Paved, tell: roadworks, ..ROAD },
    Road { name: "Burnt Car", weight: 130, wide: 2, long: 5, tell: burnt_car, ..ROAD },
    Road { name: "Police Blockade Shooting", weight: 10, wide: 8, long: 8, until: 30, where_: Ground::Straight, tell: shooting, ..ROAD },
    Road { name: "Police Blockade", weight: 30, wide: 8, long: 8, until: 30, tell: |s, at| blockade(s, at, "Police").map(|_| ()), ..ROAD },
    Road { name: "Basic Car Crash", weight: 250, wide: 5, long: 7, tell: crash, ..ROAD },
    Road { name: "Ambulance Crash", weight: 50, wide: 5, long: 7, tell: ambulance, ..ROAD },
    Road { name: "Basic Car Crash Corpse", weight: 100, wide: 6, long: 11, aslant: true, tell: run_over, ..ROAD },
    Road { name: "Changing Tire", weight: 30, aslant: true, tell: changing_tire, ..ROAD },
    Road { name: "Flipped Crash", weight: 40, wide: 8, long: 8, tell: |s, at| on_its_roof(s, at, 0.3, false), ..ROAD },
    Road { name: "Bandits on Road", weight: 30, wide: 7, long: 9, from: 30, tell: bandits, ..ROAD },
    Road { name: "Trailer Crash", weight: 45, wide: 5, long: 12, tell: trailer_crash, ..ROAD },
    Road { name: "Crash Horde", weight: 10, wide: 8, long: 8, from: 60, tell: |s, at| on_its_roof(s, at, 0.7, true), ..ROAD },
    Road { name: "Car Crash Deer", weight: 10, long: 11, where_: Ground::Wild, aslant: true, tell: animals::deer, ..ROAD },
    Road { name: "Dead End", weight: 10, tell: dead_end, ..ROAD },
    Road { name: "Regional Profession Vehicle", weight: 30, wide: 2, where_: Ground::Region, tell: of_the_region, ..ROAD },
    Road { name: "Roadkill", weight: 10, long: 11, from: 30, where_: Ground::Farmland, aslant: true, tell: animals::cattle_hit, ..ROAD },
    Road { name: "Small Roadkill", weight: 10, wide: 4, long: 11, where_: Ground::Wild, aslant: true, tell: animals::small_one_hit, ..ROAD },
    Road { name: "Animal On Road", weight: 10, wide: 2, long: 2, from: 30, where_: Ground::Farmland, tell: animals::stray, ..ROAD },
    Road { name: "Herd On Road", weight: 10, wide: 4, long: 4, from: 30, where_: Ground::Farmland, tell: animals::herd, ..ROAD },
    Road { name: "Livestock Trailer On Road", weight: 45, wide: 5, long: 12, tell: animals::trailer, ..ROAD },
    Road { name: "Rich Jerk", weight: 10, tell: rich_jerk, ..ROAD },
    Road { name: "Plonkies", weight: 1, tell: plonkies, ..ROAD },
];

/// Straight on, for whatever is laid on a road before it is turned with it.
const AHEAD: f32 = -FRAC_PI_2;

/// Where on a road it happens, and which way it goes.
struct Site {
    x: f32,
    y: f32,
    /// How much what is laid straight on (`AHEAD`) turns to follow the road.
    turn: f32,
    /// Of the road.
    width: i32,
    along_x: bool,
    zone: (i32, i32, i32, i32, i32),
    /// The stretch it began with.
    chunk: (i32, i32),
    /// The room the story asks for.
    room: (i32, i32),
}

type Spot = (f32, f32, f32);

impl Site {
    /// `x` to the right of the middle, `y` behind it.
    fn at(&self, x: f32, y: f32) -> Spot {
        let (sin, cos) = self.turn.sin_cos();
        (self.x + x * cos - y * sin, self.y + x * sin + y * cos, 0.0)
    }

    fn way(&self, way: f32) -> f32 {
        way + self.turn
    }

    /// Almost straight on.
    fn ahead(&self) -> f32 {
        self.way(AHEAD + slant())
    }

    /// Across the road, almost, to one side or the other.
    fn across(&self, right: bool) -> f32 {
        self.way(if right { 0.0 } else { PI } + slant())
    }

    /// The middle of the road where it crosses the first stretch
    /// (`getCenterOfChunk`).
    fn middle(&self) -> At {
        middle(self.zone, self.chunk, self.along_x)
    }
}

fn slant() -> f32 {
    float(-FRAC_PI_6, FRAC_PI_6)
}

fn square_of((x, y, z): Spot) -> At {
    (x.floor() as i32, y.floor() as i32, z.floor() as i32)
}

// ---- where and when ----

struct Pending {
    story: &'static Road,
    zone: ZoneId,
    chunk: (i32, i32),
    /// The chunks it needs, first and last.
    needs: (i32, i32, i32, i32),
}

#[derive(Default)]
struct Waiting {
    new: VecDeque<(i32, i32)>,
    pending: Vec<Pending>,
    /// Some chunk has come since the last look at `pending`.
    any_came: bool,
}

thread_local! {
    static WAITING: RefCell<Waiting> = RefCell::default();
}

pub(super) fn reset() {
    WAITING.with(|w| *w.borrow_mut() = Waiting::default());
}

pub(super) fn chunk_arrives(chunk: (i32, i32), new: bool) {
    WAITING.with(|w| {
        let mut w = w.borrow_mut();
        w.any_came = true;
        if new {
            w.new.push_back(chunk);
        }
    });
}

/// Decides about a new stretch of the map or tells one of the stories that
/// have all their ground. `false` when there is nothing to do.
pub(super) fn next(t: &mut Thread) -> bool {
    if let Some(chunk) = WAITING.with(|w| w.borrow_mut().new.pop_front()) {
        let decided = decide(&mut Stage::new(t), chunk);
        if let Err(e) = decided {
            eprintln!("What happened on the roads of {chunk:?}: {e}");
        }
        return true;
    }
    let ready = WAITING.with(|w| {
        let w = &mut *w.borrow_mut();
        if !w.any_came {
            return None;
        }
        w.pending.retain(|p| loaded(p.chunk));
        let ready = w.pending.iter().position(|p| {
            let (x1, y1, x2, y2) = p.needs;
            (x1..=x2).all(|x| (y1..=y2).all(|y| super::choose::has_arrived((x, y)) && loaded((x, y))))
        });
        if ready.is_none() {
            w.any_came = false;
        }
        ready.map(|i| w.pending.remove(i))
    });
    let Some(p) = ready else { return false };
    if let Err(e) = tell(&mut Stage::new(t), &p) {
        eprintln!("{} at {:?}: {e}", p.story.name, p.chunk);
    }
    true
}

fn loaded(chunk: (i32, i32)) -> bool {
    look_at_world(|w| w.cell.as_ref().is_some_and(|c| c.chunks.contains_key(&chunk)))
}

fn zone_of(id: ZoneId) -> Option<Zone> {
    look_at_world(|w| w.meta_grid.as_ref().map(|m| m.zone(id).clone()))
}

/// How many roads of how many have a story, by the sandbox (`doRandomStory`).
fn one_of(option: i32) -> Option<i32> {
    match option {
        1 => None,
        2 => Some(2000),
        4 => Some(600),
        5 => Some(350),
        6 => Some(100),
        7 => Some(0),
        _ => Some(1000),
    }
}

/// `IsoChunk.addRandomCarCrash` for the roads of a new chunk.
fn decide(s: &mut Stage<'_>, chunk: (i32, i32)) -> LuaResult<()> {
    let asked = super::asked();
    let option = if asked.is_some() { 7 } else { crate::bind_sandbox::current_int("VehicleStoryChance").unwrap_or(3) };
    let Some(odds) = one_of(option) else { return Ok(()) };
    let roads = look_at_world(|w| {
        let Some(meta) = w.meta_grid.as_ref() else { return Vec::new() };
        let zones = meta.get_chunk_data(chunk.0, chunk.1).map_or_else(Vec::new, |c| c.zones().to_vec());
        zones.into_iter().filter(|&id| meta.zone(id).zone_type == "Nav").collect()
    });
    for id in roads {
        if odds > 0 && roll(odds) > 25 {
            continue;
        }
        let busy = pz_vehicles::manager::with_cell_vehicles(|all| all.iter().any(|v| v.st().chunk == Some(chunk)));
        let Some(zone) = zone_of(id) else { continue };
        if busy || wet(chunk) || zone_is_wet(&zone) {
            continue;
        }
        let day = days();
        let mut fits = Vec::new();
        for story in &STORIES {
            let in_time = (story.from == 0 || day >= story.from as f32) && (story.until == 0 || day <= story.until as f32);
            if asked.map_or(in_time, |name| name == story.name) && is_valid(s, story, &zone, chunk)? {
                fits.push(story);
            }
        }
        let mut n = roll(fits.iter().map(|r| r.weight).sum::<i32>().max(1));
        let story = fits.into_iter().find(|r| {
            n -= r.weight;
            n < 0
        });
        let Some(story) = story else { continue };
        let Some(p) = spawn_point(story, &zone, chunk) else { continue };
        let (x1, y1, x2, y2) = bounds((p.x, p.y), p.direction, story.wide as f32, story.long as f32);
        let needs = (x1.div_euclid(8), y1.div_euclid(8), (x2 - 1).div_euclid(8), (y2 - 1).div_euclid(8));
        // A chunk has one story, the last that is found for it.
        WAITING.with(|w| {
            let w = &mut *w.borrow_mut();
            w.pending.retain(|p| p.chunk != chunk);
            w.pending.push(Pending { story, zone: id, chunk, needs });
            w.any_came = true;
        });
    }
    Ok(())
}

fn tell(s: &mut Stage<'_>, p: &Pending) -> LuaResult<()> {
    let Some(zone) = zone_of(p.zone) else { return Ok(()) };
    if zone_is_wet(&zone) || !is_valid(s, p.story, &zone, p.chunk)? {
        return Ok(());
    }
    // The point is drawn again: along a road that turns it may be another.
    let Some(point) = spawn_point(p.story, &zone, p.chunk) else { return Ok(()) };
    let back = if one_in(2) { PI } else { 0.0 };
    let whole = if p.story.aslant { slant() } else { 0.0 };
    let site = Site {
        x: point.x,
        y: point.y,
        turn: point.direction + back + whole + FRAC_PI_2,
        width: point.width,
        along_x: point.along_x,
        zone: (zone.x, zone.y, zone.z, zone.w, zone.h),
        chunk: p.chunk,
        room: (p.story.wide, p.story.long),
    };
    with_world(|w| {
        if let Some(meta) = w.meta_grid.as_mut() {
            meta.zone_mut(p.zone).hour_last_seen += 1;
        }
    });
    super::note(p.story.name, (point.x as i32, point.y as i32));
    (p.story.tell)(s, &site)
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Point {
    x: f32,
    y: f32,
    direction: f32,
    width: i32,
    along_x: bool,
}

/// Where a story goes on a road that crosses a chunk (`getSpawnPoint`).
fn spawn_point(story: &Road, zone: &Zone, chunk: (i32, i32)) -> Option<Point> {
    let (wide, long) = (story.wide, story.long);
    let half = long as f32 / 2.0;
    if zone.is_rectangle() {
        let within = |chunk: i32, from: i32, size: i32| {
            (chunk as f32 * 8.0 + 4.0).max(from as f32 + half).min((from + size) as f32 - half)
        };
        let (x, y, w, h) = (zone.x, zone.y, zone.w, zone.h);
        return if w > 30 && h < 15 {
            (h >= wide).then(|| Point {
                x: within(chunk.0, x, w),
                y: y as f32 + h as f32 / 2.0,
                direction: 0.0,
                width: h,
                along_x: true,
            })
        } else if h > 30 && w < 15 {
            (w >= wide).then(|| Point {
                x: x as f32 + w as f32 / 2.0,
                y: within(chunk.1, y, h),
                direction: -FRAC_PI_2,
                width: w,
                along_x: false,
            })
        } else {
            None
        };
    }
    if !zone.is_polyline() || zone.polyline_width <= 0 || zone.polyline_width < wide {
        return None;
    }
    let (cx, cy) = (chunk.0 * 8, chunk.1 * 8);
    let (segment, t1, t2) = zone.get_clipped_segment_of_polyline(cx, cy, cx + 8, cy + 8)?;
    let odd = if zone.polyline_width % 2 == 0 { 0.0 } else { 0.5 };
    let p = |i: usize| zone.points[segment as usize * 2 + i] as f32 + odd;
    let (x, y, dx, dy) = (p(0), p(1), p(2) - p(0), p(3) - p(1));
    let length = dx.hypot(dy);
    if length < long as f32 {
        return None;
    }
    let end = half / length;
    let (from, to) = ((t1 as f32 - end).max(end), (t2 as f32 + end).min(1.0 - end));
    let t = from + (to - from) * float(0.0, 1.0);
    Some(Point { x: x + dx * t, y: y + dy * t, direction: dy.atan2(dx), width: zone.polyline_width, along_x: false })
}

/// The squares a rectangle at an angle touches (`getAABB`).
pub(super) fn bounds((x, y): (f32, f32), way: f32, wide: f32, long: f32) -> (i32, i32, i32, i32) {
    let (sin, cos) = way.sin_cos();
    let dx = (cos * long / 2.0).abs() + (sin * wide / 2.0).abs();
    let dy = (sin * long / 2.0).abs() + (cos * wide / 2.0).abs();
    ((x - dx).floor() as i32, (y - dy).floor() as i32, (x + dx).ceil() as i32, (y + dy).ceil() as i32)
}

fn middle((x, y, z, w, h): (i32, i32, i32, i32, i32), chunk: (i32, i32), along_x: bool) -> At {
    let shared = |from: i32, size: i32, chunk: i32| (from.max(chunk * 8) + (from + size).min((chunk + 1) * 8)) / 2;
    if along_x {
        (shared(x, w, chunk.0), (y + y + h) / 2, z)
    } else {
        ((x + x + w) / 2, shared(y, h, chunk.1), z)
    }
}

/// Whether there is water in a chunk, or something of it is missing.
fn wet((cx, cy): (i32, i32)) -> bool {
    crate::bind_climb::with_query_world(|w| {
        Ok((0..64).any(|i| {
            let square = w.cell.get_grid_square(cx * 8 + i % 8, cy * 8 + i / 8, 0);
            square.is_none_or(|s| w.env().sq_has(&s.borrow(), "water"))
        }))
    })
    .unwrap_or(true)
}

fn zone_is_wet(zone: &Zone) -> bool {
    let chunks = |from: i32, size: i32| from.div_euclid(8)..=(from + size - 1).div_euclid(8);
    chunks(zone.x, zone.w).any(|cx| chunks(zone.y, zone.h).any(|cy| loaded((cx, cy)) && wet((cx, cy))))
}

/// Asphalt, of which these are the worn edges.
fn is_pavement(floor: &str) -> bool {
    const EDGES: [&str; 6] = ["01_16", "01_21", "01_48", "01_53", "01_54", "01_55"];
    floor.strip_prefix("blends_street_").map_or(floor.starts_with("blends_street"), |rest| !EDGES.iter().any(|e| rest.starts_with(e)))
}

fn is_valid(s: &mut Stage<'_>, story: &Road, zone: &Zone, chunk: (i32, i32)) -> LuaResult<bool> {
    if zone.hour_last_seen != 0 || zone.have_construction || spawn_point(story, zone, chunk).is_none() {
        return Ok(false);
    }
    let along_x = zone.is_rectangle() && zone.w > 30 && zone.h < 15;
    let at = middle((zone.x, zone.y, zone.z, zone.w, zone.h), chunk, along_x);
    if there(at) && !on_a_road(s, zone, at)? {
        return Ok(false);
    }
    Ok(match story.where_ {
        Ground::Any => true,
        Ground::Straight => zone.is_rectangle(),
        Ground::Paved => s.floor_picture(at)?.is_some_and(|f| is_pavement(&f)),
        Ground::Region => there(at) && zone_name_at(at.0, at.1, "Region").is_some_and(|r| r != "General"),
        Ground::Farmland => there(at) && around(at, &["Farm", "FarmLand", "Ranch"]),
        Ground::Wild => {
            there(at) && around(at, &["Farm", "FarmLand", "Forest", "DeepForest"]) && !around(at, &["TownZone", "TrailerPark"])
        }
    })
}

/// Whether there is asphalt, gravel or sand near the middle.
fn on_a_road(s: &mut Stage<'_>, zone: &Zone, (x, y, z): At) -> LuaResult<bool> {
    for i in 0..100 {
        let at = (x - 5 + i / 10, y - 5 + i % 10, z);
        if !there(at) || !zone.contains(at.0, at.1, at.2) {
            continue;
        }
        let floor = square_value(at.0, at.1, at.2);
        let floor = s.call(&floor, "getFloor", &[])?;
        let props = s.call(&floor, "getProperties", &[])?;
        let step = if props.is_nil() { Value::Nil } else { s.call(&props, "get", &[Value::str("FootstepMaterial")])? };
        if matches!(step.as_str(), Some("Gravel" | "Sand")) || s.floor_picture(at)?.is_some_and(|f| f.contains("street")) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the loaded map has ground of one of these kinds within 150
/// squares.
fn around((x, y, _): At, kinds: &[&str]) -> bool {
    look_at_world(|w| {
        let Some(meta) = w.meta_grid.as_ref() else { return false };
        let Some(cell) = w.cell.as_ref() else { return false };
        (0..900).any(|i| {
            let (x, y) = (x + (i / 30 - 15) * 10, y + (i % 30 - 15) * 10);
            cell.chunks.contains_key(&(x.div_euclid(8), y.div_euclid(8)))
                && meta.get_zone_at(x, y, 0).is_some_and(|id| kinds.contains(&meta.zone(id).zone_type.as_str()))
        })
    })
}

// ---- the things that lie there ----

impl Stage<'_> {
    /// A thing at an exact place of the road.
    fn at_spot(&mut self, kind: &str, spot: Spot) -> LuaResult<Option<pz_inventory::shared::ItemRef>> {
        let at = square_of(spot);
        if !there(at) {
            return Ok(None);
        }
        let within = |c: f32| (c - c.floor()).max(0.001);
        self.put(kind, at, (within(spot.0), within(spot.1), 0.0))
    }

    /// What it pulls (`addTrailer`).
    pub fn tows(&mut self, v: &VehicleRef, what: Car<'_>) -> LuaResult<Option<VehicleRef>> {
        let front = v.forward_vector();
        self.trailer(v, towards(front.z.atan2(front.x)), what)
    }

    /// Crushed on one side. Another vehicle takes its place, unless there is
    /// no such wreck.
    pub fn smash(&mut self, v: &VehicleRef, side: &str) -> LuaResult<VehicleRef> {
        let value = pz_vehicles::lua::vehicle_value(v);
        let wreck = self.call(&value, "setSmashed", &[Value::str(side)])?;
        Ok(pz_vehicles::lua::vehicle_from_value(&wreck).unwrap_or_else(|| v.clone()))
    }
}

fn bloody(v: &VehicleRef, side: &str, much: f32) {
    v.set_blood_intensity(side, much);
    v.update_damage_overlay_later();
}

const BAD: Car<'_> = Car { zone: Some("bad"), kind: None, loot: None, skin: None, on_its_roof: false, crashed: true };

/// One that stopped for good, with a wheel or the tank to blame: hardly
/// used, no rust.
fn broken_down(s: &mut Stage<'_>, v: &VehicleRef, right: bool) -> LuaResult<()> {
    hardly_used(s, v)?;
    if let Some(wheel) = v.part_by_id(rear_wheel(right)) {
        wheel.set_condition(0);
    }
    if let Some(tank) = v.part_by_id("GasTank") {
        let tank = pz_vehicles::lua::part_value(&tank);
        s.call(&tank, "setContainerContentAmount", &[Value::from(0.0)])?;
    }
    Ok(())
}

fn hardly_used(s: &mut Stage<'_>, v: &VehicleRef) -> LuaResult<()> {
    let value = pz_vehicles::lua::vehicle_value(v);
    s.call(&value, "setGeneralPartCondition", &[Value::from(0.7), Value::from(40.0)])?;
    s.call(&value, "setRust", &[Value::from(0.0)])?;
    Ok(())
}

fn rear_wheel(right: bool) -> &'static str {
    if right { "TireRearRight" } else { "TireRearLeft" }
}

fn side(right: bool) -> &'static str {
    if right { "Right" } else { "Left" }
}

/// The one that crosses and is hit from the side.
fn hit(s: &mut Stage<'_>, site: &Site, y: f32, right: bool) -> LuaResult<()> {
    let car = Car { crashed: false, ..BAD };
    if let Some(v) = s.car(site.at(0.0, y), site.across(right), car)? {
        let v = s.smash(&v, side(right))?;
        bloody(&v, side(right), 1.0);
    }
    Ok(())
}

// ---- the stories ----

fn utility_vehicle(s: &mut Stage<'_>, site: &Site) -> LuaResult<()> {
    struct Van {
        zone: Option<&'static str>,
        kind: Option<&'static str>,
        who: &'static str,
        men: bool,
        loot: Option<&'static str>,
        tools: Option<(&'static str, i32)>,
        tows: bool,
    }
    let of = |zone, who, tows| Van { zone: Some(zone), kind: None, who, men: false, loot: None, tools: None, tows };
    let van = match roll(7) {
        0 => Van {
            zone: None,
            kind: Some("Base.VanUtility"),
            who: "ConstructionWorker",
            men: true,
            loot: Some("ConstructionWorker"),
            tools: Some(("utilityToolClutter", roll(3))),
            tows: true,
        },
        1 => of("police", "Police", false),
        2 => of("fire", "Fireman", false),
        3 => of("ranger", "Ranger", true),
        4 => Van {
            men: true,
            loot: Some("Carpenter"),
            tools: Some(("carpentryToolClutter", between(2, 6))),
            ..of("carpenter", "ConstructionWorker", true)
        },
        5 => of("postal", "Postal", false),
        _ => of("fossoil", "Fossoil", false),
    };
    let car = Car { zone: van.zone, kind: van.kind, loot: van.loot, crashed: true, ..Default::default() };
    let Some(v) = s.car(site.at(0.0, -2.0), site.ahead(), car)? else { return Ok(()) };
    let who = s.driver_of(&v, van.who);
    s.zombies_by(&v, between(2, 5), Some(&who), van.men.then_some(0))?;
    if van.tows && one_in(7) && there(square_of(site.at(0.0, 3.0))) {
        let trailer = Car { zone: van.zone, kind: Some("Base.Trailer"), loot: van.loot, ..Default::default() };
        s.tows(&v, trailer)?;
    }
    if let Some((list, n)) = van.tools {
        for _ in 0..n {
            if let Some(kind) = some(list) {
                s.at_spot(&kind, site.at(float(-3.5, 3.5), float(-3.5, 3.5)))?;
            }
        }
    }
    Ok(())
}

fn roadworks(s: &mut Stage<'_>, site: &Site) -> LuaResult<()> {
    const TOOLS: [&str; 8] = [
        "Base.PickAxe",
        "Base.Shovel",
        "Base.Shovel2",
        "Base.Hammer",
        "Base.LeadPipe",
        "Base.PipeWrench",
        "Base.Sledgehammer",
        "Base.Sledgehammer2",
    ];
    let r = if one_in(2) { 1.0 } else { -1.0 };
    let car = Car { crashed: true, ..Car::of(pick(&["Base.PickUpTruck", "Base.VanUtility"])).with("ConstructionWorker") };
    if let Some(v) = s.car(site.at(-r * 2.0, 0.0), site.ahead(), car)? {
        let who = s.driver_of(&v, "ConstructionWorker");
        s.zombies_by(&v, between(2, 5), Some(&who), Some(0))?;
        s.zombies_by(&v, 1, Some("Foreman"), Some(0))?;
    }
    let hole = square_of(site.at(r * 1.5, 1.5));
    if there(hole) {
        s.add_tile(hole, "street_decoration_01_15")?;
        for way in [E, W, S, N] {
            if there(beside(hole, way)) {
                s.add_tile(beside(hole, way), "street_decoration_01_26")?;
            }
        }
    }
    for _ in 0..roll(3) {
        s.at_spot(pick(&TOOLS), site.at(r * float(0.0, 3.0), -float(0.7, 2.3)))?;
    }
    Ok(())
}

fn burnt_car(s: &mut Stage<'_>, site: &Site) -> LuaResult<()> {
    let car = Car { crashed: true, ..Car::from("normalburnt") };
    if let Some(v) = s.car(site.at(0.0, 0.0), site.ahead(), car)? {
        s.smash(&v, "right")?;
    }
    Ok(())
}

/// Two police cars across the road.
fn blockade(s: &mut Stage<'_>, site: &Site, outfit: &str) -> LuaResult<Option<VehicleRef>> {
    let (x, y) = if site.width >= 10 { (2.5, 0.0) } else { (1.5, 1.0) };
    let right = one_in(2);
    let kind = if one_in(3) { "Base.PickUpVanLightsPolice" } else { "Base.CarLightsPolice" };
    let riot = outfit == "PoliceRiot";
    let mut first = None;
    for (x, y, right) in [(-x, y, right), (x, -y, !right)] {
        let way = site.way(if right { 0.0 } else { PI } + float(-PI / 18.0, PI / 18.0));
        let Some(v) = s.car(site.at(x, y), way, Car { crashed: true, ..Car::of(kind) })? else { continue };
        if one_in(3) {
            v.set_headlights_on(true);
            v.set_lightbar_lights_mode(2);
            // It has been on since the first day.
            if let Some(battery) = v.battery() {
                battery.st_mut().last_updated = 0.0;
            }
        }
        let own = s.driver_of(&v, outfit);
        let swat = v.script().is_some_and(|k| k.borrow().zombie_type().is_some_and(|l| l.iter().any(|o| o == "Police_SWAT")));
        let who = if riot && !swat { outfit } else { &own };
        s.zombies_by(&v, between(2, 4), Some(who), riot.then_some(0))?;
        first.get_or_insert(v);
    }
    Ok(first)
}

fn shooting(s: &mut Stage<'_>, site: &Site) -> LuaResult<()> {
    let car = blockade(s, site, "PoliceRiot")?;
    let y = if site.width >= 10 { 0.0 } else { 1.0 };
    let before = one_in(2);
    // The barrier, along the grid.
    let (x, py, _) = site.at(0.0, if before { -y - 2.5 } else { y + 2.5 });
    let half = site.width as f32 / 2.0;
    let across = if site.along_x { py } else { x };
    let (from, to) = ((across - half).floor() as i32, (across + half).floor() as i32 - 1);
    for i in from..=to {
        let at = if site.along_x { (x.floor() as i32, i, site.zone.2) } else { (i, py.floor() as i32, site.zone.2) };
        if there(at) {
            let picture = match (i == from || i == to, site.along_x) {
                (true, _) => "street_decoration_01_26",
                (_, true) => "construction_01_9",
                _ => "construction_01_8",
            };
            s.add_tile(at, picture)?;
        }
    }
    let Some(car) = car else { return Ok(()) };
    for _ in 0..between(7, 15) {
        let behind = if before { between(-7, -4) as f32 - y } else { between(5, 8) as f32 + y };
        let spot = site.at(float(1.0 - half, half - 1.0), behind);
        let way = site.way(angle(any_way()));
        s.body_at(square_of(spot), (spot.0, spot.1, way), false, &Body { blood: 10, crawler: 10, ..Default::default() })?;
        let away = match site.along_x {
            true if spot.0 < car.x() => PI,
            true => 0.0,
            false if spot.1 < car.y() => -FRAC_PI_2,
            false => FRAC_PI_2,
        };
        s.trail(spot, away, 5);
    }
    Ok(())
}

fn crash(s: &mut Stage<'_>, site: &Site) -> LuaResult<()> {
    let right = one_in(2);
    let smashed = one_in(3);
    let cars = [(1.0, site.ahead(), "Front"), (-2.5, site.across(right), side(right))];
    for (i, (y, way, area)) in cars.into_iter().enumerate() {
        let Some(mut v) = s.car(site.at(0.0, y), way, BAD)? else { continue };
        if smashed {
            v = s.smash(&v, area)?;
            bloody(&v, area, 1.0);
        }
        if i == 0 && percent(40) {
            let own = s.driver_of(&v, "");
            s.zombies_by(&v, between(2, 5), Some(own.as_str()).filter(|o| !o.is_empty()), None)?;
        }
    }
    Ok(())
}

fn ambulance(s: &mut Stage<'_>, site: &Site) -> LuaResult<()> {
    let car = Car { crashed: true, ..Car::of("Base.VanAmbulance") };
    if let Some(v) = s.car(site.at(0.0, 1.0), site.ahead(), car)? {
        s.zombies_by(&v, between(1, 3), Some("AmbulanceDriver"), None)?;
        for who in s.zombies_by(&v, between(1, 3), Some("HospitalPatient"), None)? {
            crate::lua_zombies::dress(s.t, &who, crate::lua_zombies::Dress::Bandaged);
        }
    }
    s.car(site.at(0.0, -2.5), site.across(one_in(2)), Car { crashed: false, ..BAD })?;
    Ok(())
}

/// The car that has hit something, which lies further on. Gives where and
/// which way it was thrown.
fn front_first(s: &mut Stage<'_>, site: &Site) -> LuaResult<Option<(Spot, f32)>> {
    let Some(v) = s.car(site.at(0.0, 2.5), site.way(AHEAD), BAD)? else { return Ok(None) };
    let v = s.smash(&v, "Front")?;
    bloody(&v, "Front", 1.0);
    Ok(Some(thrown(site)))
}

fn thrown(site: &Site) -> (Spot, f32) {
    (site.at(0.0, 2.5 - between(4, 7) as f32), site.way(AHEAD + PI))
}

fn run_over(s: &mut Stage<'_>, site: &Site) -> LuaResult<()> {
    let Some((spot, way)) = front_first(s, site)? else { return Ok(()) };
    s.body_at(square_of(spot), (spot.0, spot.1, way), false, &Body { blood: 35, crawler: 30, ..Default::default() })?;
    if there(square_of(spot)) {
        s.trail(spot, way, 15);
    }
    Ok(())
}

fn changing_tire(s: &mut Stage<'_>, site: &Site) -> LuaResult<()> {
    let right = one_in(2);
    let r = if right { 1.0 } else { -1.0 };
    let car = Car { crashed: true, ..Car::from("good") };
    let Some(v) = s.car(site.at(r * -1.5, 0.0), site.way(AHEAD), car)? else { return Ok(()) };
    hardly_used(s, &v)?;
    if let Some(wheel) = v.part_by_id(rear_wheel(right)) {
        let (vehicle, part) = (pz_vehicles::lua::vehicle_value(&v), pz_vehicles::lua::part_value(&wheel));
        let n = s.call(&part, "getWheelIndex", &[])?;
        s.call(&vehicle, "setTireRemoved", &[n, Value::Bool(true)])?;
        s.call(&part, "setModelVisible", &[Value::str("InflatedTirePlusWheel"), Value::Bool(false)])?;
        s.call(&part, "setInventoryItem", &[Value::Nil])?;
    }
    s.zombies_by(&v, 2, None, None)?;
    let size = v.script().map_or(1, |k| k.borrow().mechanic_type());
    let new = site.at(0.0, 0.0);
    if let Some(tire) = s.at_spot(&format!("Base.ModernTire{size}"), new)? {
        let tire = crate::bind_items::item_value(&tire);
        let most = s.call(&tire, "getMaxCapacity", &[])?;
        s.call(&tire, "setItemCapacity", &[most])?;
        s.blood(square_of(new), between(10, 20))?;
    }
    s.at_spot(if one_in(2) { "Base.LugWrench" } else { "Base.TireIron" }, site.at(r * 0.8, -0.2))?;
    s.at_spot("Base.Jack", site.at(r * 1.2, 0.2))?;
    if let Some(tire) = s.at_spot(&format!("Base.OldTire{size}"), site.at(r * 2.0, 0.0))? {
        crate::bind_items::outcomes::set_condition(s.t, &tire, 0)?;
    }
    Ok(())
}

/// A car upside down and those who were in it.
fn on_its_roof(s: &mut Stage<'_>, site: &Site, least_blood: f32, found: bool) -> LuaResult<()> {
    let burnt = one_in(5);
    let (x, y, z) = site.at(0.0, 0.0);
    let car = Car { on_its_roof: true, ..Car::from(if burnt { "normalburnt" } else { "bad" }) };
    let Some(v) = s.car((x, y, z + 0.25), site.ahead(), car)? else { return Ok(()) };
    let v = s.smash(&v, pick(&["Front", "Rear", "Left", "Right"]))?;
    for area in ["Front", "Rear", "Left", "Right"] {
        bloody(&v, area, float(least_blood, 1.0));
    }
    let own = if found { s.driver_of(&v, "") } else { String::new() };
    let outfit = Some(own.as_str()).filter(|o| !o.is_empty());
    for who in s.zombies_by(&v, between(2, 4), outfit, None)? {
        s.thrown_out(&who, burnt)?;
    }
    if found {
        s.zombies_by(&v, between(12, 20), None, None)?;
    }
    Ok(())
}

fn bandits(s: &mut Stage<'_>, site: &Site) -> LuaResult<()> {
    let ours = s.car(site.at(0.0, 2.0), site.ahead(), BAD)?;
    let ours = match ours {
        Some(v) => {
            let v = s.smash(&v, "Front")?;
            s.zombies_by(&v, between(3, 6), Some("Bandit"), None)?;
            Some(v)
        }
        None => None,
    };
    if let Some(v) = s.car(site.at(0.0, -1.5), site.across(one_in(2)), BAD)? {
        s.zombies_by(&v, between(3, 5), None, None)?;
    }
    let Some(ours) = ours else { return Ok(()) };
    for _ in 0..between(3, 6) {
        let spot = site.at(float(-3.0, 3.0), float(-4.5, 1.5));
        let way = site.way(float(0.0, TAU));
        s.body_at(square_of(spot), (spot.0, spot.1, way), false, &Body { blood: 6, ..Default::default() })?;
        s.trail(spot, (spot.1 - ours.y()).atan2(spot.0 - ours.x()), 15);
    }
    Ok(())
}

fn trailer_crash(s: &mut Stage<'_>, site: &Site) -> LuaResult<()> {
    let right = one_in(2);
    let car = Car { crashed: true, ..Car::of("Base.PickUpVan") };
    if let Some(v) = s.car(site.at(0.0, -1.5), site.ahead(), car)? {
        let v = s.smash(&v, "Front")?;
        let kind = pick(&["Base.Trailer", "Base.TrailerCover", "Base.Trailer_Livestock"]);
        let kind = if one_in(6) { "Base.TrailerAdvert" } else { kind };
        if let Some(trailer) = s.tows(&v, Car::of(kind))? {
            if one_in(3) {
                let trailer = pz_vehicles::lua::vehicle_value(&trailer);
                let (x, z) = (s.call(&trailer, "getAngleX", &[])?, s.call(&trailer, "getAngleZ", &[])?);
                s.call(&trailer, "setAngles", &[x, Value::from(f64::from(float(90.0, 110.0))), z])?;
            }
        }
        if percent(40) {
            s.zombies_by(&v, between(2, 5), None, None)?;
        }
    }
    hit(s, site, -5.0, right)
}

/// A car that broke down, with a wheel flat and the tank empty, and what
/// they took out of it.
fn stopped(
    s: &mut Stage<'_>,
    site: &Site,
    car: Car<'_>,
    who: (i32, &str, Option<i32>),
    things: impl FnOnce(&mut Stage<'_>, &dyn Fn() -> At) -> LuaResult<()>,
) -> LuaResult<()> {
    let r = if one_in(2) { 1.0 } else { -1.0 };
    let Some(v) = s.car(site.at(-r * 2.0, 0.0), site.ahead(), Car { crashed: true, ..car })? else { return Ok(()) };
    broken_down(s, &v, one_in(2))?;
    s.zombies_by(&v, who.0, Some(who.1), who.2)?;
    things(s, &|| square_of(site.at(r * float(0.0, 3.0), -float(0.7, 2.3))))
}

fn dead_end(s: &mut Stage<'_>, site: &Site) -> LuaResult<()> {
    let kind = pick(&["Base.CarNormal", "Base.CarStationWagon", "Base.CarStationWagon2", "Base.SUV"]);
    stopped(s, site, Car::of(kind).with("Evacuee"), (between(1, 4), "Evacuee", None), |s, spot| {
        for _ in 0..between(2, 5) {
            let at = spot();
            s.litter(at, "deadEndClutter")?;
            s.blood(at, between(10, 20))?;
        }
        if one_in(4) {
            let at = spot();
            s.drop(at, "Base.FirstAidKit")?;
            s.blood(at, between(10, 20))?;
        }
        Ok(())
    })
}

fn rich_jerk(s: &mut Stage<'_>, site: &Site) -> LuaResult<()> {
    let who = if one_in(2) { "Gaudy" } else { "Classy" };
    stopped(s, site, Car::of("Base.CarLuxury").with("Rich"), (1, who, Some(0)), |s, spot| {
        for _ in 0..between(2, 5) {
            let at = spot();
            s.litter(at, "richJerkClutter")?;
            s.blood(at, between(10, 20))?;
        }
        let at = spot();
        s.drop(at, "Base.Briefcase_Money")?;
        s.blood(at, between(10, 20))
    })
}

fn plonkies(s: &mut Stage<'_>, site: &Site) -> LuaResult<()> {
    stopped(s, site, Car::of("Base.StepVan_Plonkies"), (1, "PlonkiesGuy", Some(0)), |s, spot| {
        for _ in 0..between(2, 5) {
            s.drop(spot(), "Base.Plonkies")?;
        }
        Ok(())
    })
}

/// Whatever drives around in that town, which its own Lua chooses.
fn of_the_region(s: &mut Stage<'_>, site: &Site) -> LuaResult<()> {
    let at = square_of(site.at(0.0, 0.0));
    let way = site.ahead();
    let region = zone_name_at(at.0, at.1, "Region").unwrap_or_else(|| "General".into());
    let function = crate::bind_item_container::function_object(s.t, "ProfessionVehicles.OnCreateRegion");
    if there(at) && !function.is_nil() {
        let dir = crate::expose::enum_value(crate::bind_iso_enums::ISO_DIRECTIONS, &format!("{:?}", towards(way)));
        let args = [Value::str(&region), square_value(at.0, at.1, at.2), dir];
        crate::global_objects::pcall_logged(s.t, &function, &args);
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn spot_of(name: &str, zone: &Zone, chunk: (i32, i32)) -> Option<(f32, f32, bool)> {
    let story = STORIES.iter().find(|s| s.name == name)?;
    spawn_point(story, zone, chunk).map(|p| (p.x, p.y, p.along_x))
}
