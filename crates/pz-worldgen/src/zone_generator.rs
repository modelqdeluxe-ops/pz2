//! `zombie.iso.worldgen.zones.ZoneGenerator`: the zones of the map nobody
//! drew. What kind of forest there is where, which is what searching the
//! ground goes by, comes from the biome images; and the trails of the wild
//! animals are laid through it.

use std::collections::{BTreeMap, HashMap};

use pz_kahlua::{TableRef, Value};
use pz_world::iso_lot::IsoLot;
use pz_world::sprite::IsoSpriteManager;
use pz_world::zones::{AnimalZoneData, Zone, ZoneGeometryType, ZoneKind};
use pz_world::IsoMetaGrid;

use crate::biome_map::BiomeBand;
use crate::java::JavaRandom;
use crate::WorldGen;

/// A side of a cell, in chunks.
const SIDE: usize = 32;

/// `AnimalsPathConfig`, one of `animals_path_config`.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimalsPath {
    pub animal: String,
    pub count: i32,
    pub points: (i32, i32),
    pub radius: (i32, i32),
    pub extension: (i32, i32),
    pub extension_chance: f32,
}

/// `WorldGenReader.loadAnimalsPath(animals_path_config)`.
pub fn load_animals_path(config: &TableRef) -> Vec<AnimalsPath> {
    let mut out = Vec::new();
    for i in 1..=config.len() {
        let Value::Table(t) = config.rawget(&Value::Num(i as f64)) else { continue };
        let number = |key: &str, default: f64| match t.get_str(key) {
            Value::Num(n) => n,
            _ => default,
        };
        // One number, or the least and the most.
        let range = |key: &str| match t.get_str(key) {
            Value::Table(t) => {
                let at = |i: usize| match t.rawget(&Value::Num(i as f64)) {
                    Value::Num(n) => Some(n as i32),
                    _ => None,
                };
                let least = at(1).unwrap_or(-1);
                (least, at(2).unwrap_or(least))
            }
            Value::Num(n) => (n as i32, n as i32),
            _ => (-1, -1),
        };
        let Value::Str(animal) = t.get_str("animal") else { continue };
        out.push(AnimalsPath {
            animal: animal.to_string(),
            count: number("count", 1.0) as i32,
            points: range("points"),
            radius: range("radius"),
            extension: range("extension"),
            extension_chance: number("extension_chance", 1.0) as f32,
        });
    }
    out
}

/// `String.hashCode()`.
fn java_hash(s: &str) -> i32 {
    s.encode_utf16().fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(i32::from(c)))
}

/// The rectangles, in chunks `(x, y, w, h)`, that cover what is false of a
/// cell; it all is true afterwards.
fn rectangles(taken: &mut [bool]) -> Vec<(usize, usize, usize, usize)> {
    let mut out = Vec::new();
    let mut row = 0;
    while row < SIDE {
        let Some(from) = (0..SIDE).find(|x| !taken[row * SIDE + x]) else {
            row += 1;
            continue;
        };
        let to = (from..SIDE).find(|x| taken[row * SIDE + x]).unwrap_or(SIDE);
        let end = (row + 1..SIDE).find(|y| (from..to).any(|x| taken[y * SIDE + x])).unwrap_or(SIDE);
        for y in row..end {
            taken[y * SIDE + from..y * SIDE + to].fill(true);
        }
        out.push((from, row, to - from, end - row));
    }
    out
}

/// The trees of the chunks looked at while the trails of a cell are laid.
#[derive(Default)]
struct Trees {
    lots: HashMap<usize, IsoLot>,
    counts: HashMap<(i32, i32), i32>,
}

impl Trees {
    /// `getTrees(chunkX, chunkY)`: squares with one on the ground floor.
    fn of(&mut self, meta: &IsoMetaGrid, sprites: &IsoSpriteManager, x: i32, y: i32) -> i32 {
        if let Some(n) = self.counts.get(&(x, y)) {
            return *n;
        }
        let (cx, cy) = (x.div_euclid(32), y.div_euclid(32));
        let mut n = 0;
        if let Some(&first) = meta.info_headers.get(&pz_world::map_files::header_name(cx, cy)) {
            let (mut trees, mut done) = ([false; 64], [false; 64]);
            let after = meta.map_files[first].priority + 1;
            let others = (after..meta.map_files.len()).filter(|&i| meta.map_files[i].has_cell(cx, cy));
            for mf in std::iter::once(first).chain(others) {
                if done.iter().all(|d| *d) {
                    break;
                }
                let lot = self.lots.entry(mf).or_default();
                lot.load(&meta.map_files, mf, cx, cy, x, y);
                let Some(info) = lot.info(&meta.map_files) else { continue };
                if lot.min_level > 0 || lot.max_level <= 0 {
                    continue;
                }
                for i in 0..64 {
                    let Some(tiles) = lot.square_tiles(i + (-info.min_level) as usize * 64).filter(|t| !t.is_empty() && !done[i]) else { continue };
                    done[i] = true;
                    trees[i] = tiles.iter().any(|&t| {
                        let sprite = info.tiles_used.get(t as usize).and_then(|name| sprites.by_name(name));
                        sprite.is_some_and(|s| s.tile_type == sprites.tables.ty.tree)
                    });
                }
            }
            n = trees.iter().filter(|t| **t).count() as i32;
        }
        self.counts.insert((x, y), n);
        n
    }
}

/// `nextInt(max - min + 1) + min`.
fn between(rnd: &mut JavaRandom, (min, max): (i32, i32)) -> i32 {
    rnd.next_int_bound((max - min + 1).max(1)) + min
}

/// The trail through `points`, as `new AnimalZone(...)` with its geometry.
fn trail(points: Vec<i32>, bounds: (i32, i32, i32, i32), action: &str, animal: Option<&str>, spawns: bool) -> Zone {
    let (x, y, w, h) = bounds;
    let mut zone = Zone::new("", "Animal", x, y, 0, w, h);
    zone.kind = ZoneKind::Animal(AnimalZoneData {
        action: Some(action.to_string()),
        animal_type: animal.map(str::to_string),
        spawn_animal: spawns,
        ..Default::default()
    });
    zone.geometry_type = ZoneGeometryType::Polyline;
    zone.points = points;
    zone.polyline_width = 0;
    zone
}

/// The bounds of a trail of two points, as the original has them.
fn between_points(p: &[i32]) -> (i32, i32, i32, i32) {
    (p[0], p[1], p[2] - p[0] + 1, p[3] - p[1] + 1)
}

impl WorldGen {
    /// `IsoMetaChunk.doesHaveForaging()`.
    fn has_foraging(&self, meta: &IsoMetaGrid, x: i32, y: i32) -> bool {
        meta.chunk_zones(x, y).any(|z| self.biome_map.entries.values().any(|e| e.zone.as_deref() == Some(z.zone_type.as_str())))
    }

    /// `genForaging(chunkX, chunkY)` for a cell: the chunks without a zone
    /// to search in have those of the biome image. The number of zones.
    pub fn gen_foraging(&self, meta: &mut IsoMetaGrid, cell_x: i32, cell_y: i32) -> usize {
        if meta.get_cell_data(cell_x, cell_y).is_none() {
            return 0;
        }
        let (x0, y0) = (cell_x * 32, cell_y * 32);
        // What each colour has already: where it is not asked for, all.
        let mut wanted: BTreeMap<i32, Vec<bool>> = BTreeMap::new();
        for y in 0..SIDE {
            for x in 0..SIDE {
                let (cx, cy) = (x0 + x as i32, y0 + y as i32);
                if self.has_foraging(meta, cx, cy) {
                    continue;
                }
                let samples = self.biome_map.zones(cx, cy, BiomeBand::Zone).unwrap_or_else(|| vec![255]);
                for pixel in samples {
                    wanted.entry(pixel).or_insert_with(|| vec![true; SIDE * SIDE])[y * SIDE + x] = false;
                }
            }
        }
        // As a `HashMap` of so many goes through them.
        let buckets = if wanted.len() > 12 { 32 } else { 16 };
        let mut wanted: Vec<_> = wanted.into_iter().collect();
        wanted.sort_by_key(|(pixel, _)| (pixel % buckets, *pixel));
        let mut made = 0;
        for (pixel, mut taken) in wanted {
            let Some(name) = self.biome_map.entry(pixel).and_then(|e| e.zone.clone()) else { continue };
            for (x, y, w, h) in rectangles(&mut taken) {
                let at = |a: i32, b: usize| (a + b as i32) * 8;
                meta.register_zone("", &name, at(x0, x), at(y0, y), 0, w as i32 * 8, h as i32 * 8);
                made += 1;
            }
        }
        made
    }

    /// `genAnimalsPath(chunkX, chunkY)` for a cell: trails for the kinds of
    /// `animals_path_config` through the woods of one that has none.
    /// `chance` is the sandbox's `AnimalPathChance`. The number of trails.
    pub fn gen_animals_path(&self, meta: &mut IsoMetaGrid, sprites: &IsoSpriteManager, chance: i32, cell_x: i32, cell_y: i32) -> usize {
        let chance = match chance {
            1 => return 0,
            2 => 0.01,
            3 => 0.05,
            4 => 0.1,
            5 => 0.2,
            _ => 0.65f32,
        };
        if meta.get_cell_data(cell_x, cell_y).is_none_or(|c| !c.animal_zones.is_empty()) {
            return 0;
        }
        meta.add_cell_to_save(cell_x, cell_y);
        let (x0, y0) = (cell_x * 256, cell_y * 256);
        let mut trees = Trees::default();
        let mut taken: Vec<(i32, i32, i32, i32)> = Vec::new();
        let mut made = 0;
        for (index, config) in self.animals_path.iter().enumerate() {
            let offset = java_hash(&config.animal).wrapping_add(index as i32);
            let mut rnd = self.params.random(cell_x, cell_y, i64::from(offset));
            let none = |(min, max): (i32, i32)| min < 0 || min == 0 && max == 0;
            if none(config.points) || none(config.radius) || none(config.extension) {
                continue;
            }
            for _ in 0..config.count {
                if rnd.next_float() > chance {
                    continue;
                }
                let widest = config.radius.1;
                let room = (256 - 2 * widest).max(1);
                let centre_x = widest + rnd.next_int_bound(room);
                let centre_y = widest + rnd.next_int_bound(room);
                let count = between(&mut rnd, config.points);
                let turn = rnd.next_int_bound(360);
                let mut points = Vec::new();
                let mut side_trails: Vec<Zone> = Vec::new();
                for i in 0..count {
                    let radius = f64::from(between(&mut rnd, config.radius));
                    let angle = (360.0 / f64::from(count) * f64::from(i) + f64::from(turn)).to_radians();
                    let inside = |v: f64, from: i32| v.max(f64::from(from + 1)).min(f64::from(from + 256 - 2)) as i32;
                    let x = inside(radius * angle.cos() + f64::from(centre_x + x0), x0);
                    let y = inside(radius * angle.sin() + f64::from(centre_y + y0), y0);
                    points.extend([x, y]);
                    let so_far = side_trails.len();
                    if rnd.next_float() < config.extension_chance || i == count - 2 && so_far == 0 || i == count - 1 && so_far == 1 {
                        let action = if so_far % 2 == 0 { "Eat" } else { "Sleep" };
                        let (to_x, to_y) = clearing(&mut trees, meta, sprites, (x, y), config.extension, &mut rnd);
                        let p = vec![x, y, to_x, to_y];
                        let bounds = between_points(&p);
                        side_trails.push(trail(p, bounds, action, None, false));
                    }
                }
                let free = points.chunks_exact(2).all(|p| {
                    let (x, y) = (p[0], p[1]);
                    if taken.iter().any(|&(l, t, r, b)| x >= l && x < r && y >= t && y < b) {
                        return false;
                    }
                    let (cx, cy) = (x.div_euclid(8), y.div_euclid(8));
                    let busy = meta.chunk_zones(cx, cy).any(|z| ["TrailerPark", "TownZone", "Vegitation", "Water"].iter().any(|t| z.zone_type.eq_ignore_ascii_case(t)));
                    !busy && self.has_foraging(meta, cx, cy)
                });
                if !free || points.len() < 4 {
                    continue;
                }
                let xs = || points.iter().step_by(2).copied();
                let ys = || points.iter().skip(1).step_by(2).copied();
                let (l, r) = (xs().min().unwrap_or(0), xs().max().unwrap_or(0));
                let (t, b) = (ys().min().unwrap_or(0), ys().max().unwrap_or(0));
                taken.push((l, t, r, b));
                let n = points.len();
                let back = vec![points[n - 2], points[n - 1], points[0], points[1]];
                let kind = Some(config.animal.as_str());
                let around = trail(points, (l, t, r - l + 1, b - t + 1), "Follow", kind, true);
                let bounds = between_points(&back);
                meta.register_animal_zone_def(around);
                meta.register_animal_zone_def(trail(back, bounds, "Follow", kind, false));
                for z in side_trails {
                    meta.register_animal_zone_def(z);
                }
                made += 1;
            }
        }
        made
    }
}

/// `applyRandomLookup`: where a side trail from `(x, y)` ends: a chunk near
/// it with hardly any tree, or anywhere if there is none.
fn clearing(trees: &mut Trees, meta: &IsoMetaGrid, sprites: &IsoSpriteManager, (x, y): (i32, i32), extension: (i32, i32), rnd: &mut JavaRandom) -> (i32, i32) {
    let (cx, cy) = (x / 8, y / 8);
    let r = (extension.1 as f32 / 8.0).ceil() as i32;
    let mut open = Vec::new();
    for dx in -r..=r {
        for dy in -r..=r {
            if dx * dx + dy * dy <= r * r && trees.of(meta, sprites, cx + dx, cy + dy) <= 3 {
                open.push((cx + dx, cy + dy));
            }
        }
    }
    if !open.is_empty() {
        let (ox, oy) = open[rnd.next_int_bound(open.len() as i32) as usize];
        return (ox * 8 + 4, oy * 8 + 4);
    }
    // Degrees taken for radians: the original's.
    let turn = f64::from(rnd.next_int_bound(360));
    let radius = f64::from(between(rnd, extension));
    ((radius * turn.cos()) as i32 + x, (radius * turn.sin()) as i32 + y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rectangles_cover_what_is_missing_once() {
        let mut taken = vec![true; SIDE * SIDE];
        let gaps = [(3, 4), (4, 4), (5, 4), (3, 5), (4, 5), (5, 5), (4, 6), (31, 31), (0, 0)];
        for (x, y) in gaps {
            taken[y * SIDE + x] = false;
        }
        let found = rectangles(&mut taken);
        assert_eq!(found, [(0, 0, 1, 1), (3, 4, 3, 2), (4, 6, 1, 1), (31, 31, 1, 1)]);
        assert!(taken.iter().all(|t| *t));
        assert_eq!(rectangles(&mut vec![false; SIDE * SIDE]), [(0, 0, SIDE, SIDE)]);
    }

    #[test]
    fn the_settings_of_the_trails_are_read() {
        let list = |v: &[f64]| {
            let t = TableRef::new();
            for (i, n) in v.iter().enumerate() {
                t.rawset(Value::Num(i as f64 + 1.0), Value::Num(*n));
            }
            Value::Table(t)
        };
        let hare = TableRef::new();
        hare.set_str("animal", Value::from("hare"));
        hare.set_str("count", Value::Num(3.0));
        hare.set_str("points", list(&[5.0, 10.0]));
        hare.set_str("radius", Value::Num(20.0));
        let config = TableRef::new();
        config.rawset(Value::Num(1.0), Value::Table(hare));
        config.rawset(Value::Num(2.0), Value::Table(TableRef::new()));
        let read = load_animals_path(&config);
        assert_eq!(read.len(), 1);
        assert_eq!((read[0].count, read[0].points, read[0].radius, read[0].extension), (3, (5, 10), (20, 20), (-1, -1)));
        assert_eq!(java_hash("deer"), 3079406);
    }
}
