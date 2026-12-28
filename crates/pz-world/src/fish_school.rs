//! `zombie.iso.FishSchoolManager`: where in the water there are fish. One
//! square in two hundred is a point where they gather (and splash); a point
//! has so many fish, less those that were caught around it in the last five
//! days, and none for three hours after a loud noise. Chum makes a point of
//! its own for a while, and other points have rubbish.

use crate::meta_grid::IsoMetaGrid;
use crate::zones::ZoneId;
use std::collections::HashMap;

/// The zone that counts, in its name, the fish caught around a place.
const ZONE: &str = "Fishing";
/// Minutes until a place where fish were caught has them all again.
const REST: i32 = 7200;
/// Minutes that a noise keeps them away.
const SCARED: i32 = 180;
/// Minutes until chum attracts all it can.
const SPREADS: i32 = 100;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Chum {
    /// `maxForceTime` and `endTime`, in minutes of the calendar.
    full: i32,
    end: i32,
}

#[derive(Clone, Debug, Default)]
pub struct FishSchoolManager {
    /// Where the fish are, until they move. `None` until it is drawn.
    seed: Option<i32>,
    trash_seed: Option<i32>,
    /// Points nobody dares go to, until when.
    scared: HashMap<i64, i32>,
    /// The zone of the points asked about.
    zones: HashMap<i64, Option<ZoneId>>,
    chum: HashMap<i64, Chum>,
    /// `Fishing.NoFishZones`: x1, y1, x2, y2.
    pub no_fish: Vec<[i32; 4]>,
    /// `FishAbundance` of the sandbox over its default.
    pub abundance: f64,
    /// The minute of the calendar.
    now: i32,
}

/// `coordsToHash(x, y)`.
fn key(x: i32, y: i32) -> i64 {
    let natural = |v: i32| if v >= 0 { 2 * i64::from(v) } else { -2 * i64::from(v) - 1 };
    let (a, b) = (natural(x), natural(y));
    let c = if a >= b { a * a + a + b } else { a + b * b } / 2;
    if (x >= 0) == (y >= 0) {
        c
    } else {
        -c - 1
    }
}

/// `procedureRandomFloat(x, y, seed)`: from 0 to 1, always the same.
fn chance(x: i32, y: i32, seed: i32) -> f32 {
    let mix = |v: i32| (i64::from(v) << 13) ^ i64::from(v);
    let (x, y, seed) = (mix(x), mix(y), mix(seed));
    let cube = |v: i64| v.wrapping_mul(v).wrapping_mul(v);
    let t = [
        x.wrapping_mul(790_169),
        cube(x).wrapping_mul(15_731),
        y.wrapping_mul(789_221),
        cube(y).wrapping_mul(16_057),
        seed.wrapping_mul(788_317),
        cube(seed).wrapping_mul(15_401),
        x.wrapping_mul(y).wrapping_mul(209_123),
        y.wrapping_mul(seed).wrapping_mul(209_581),
        x.wrapping_mul(seed).wrapping_mul(208_501),
        x.wrapping_mul(y).wrapping_mul(seed).wrapping_mul(15_749),
        1_376_312_588,
    ];
    let t = t.into_iter().fold(0i64, i64::wrapping_add);
    ((f64::from((t % 1_073_741_824) as f32 / 5.368_709e8) + 2.0) / 4.0) as f32
}

fn apart(ax: i32, ay: i32, bx: i32, by: i32) -> f64 {
    let (dx, dy) = ((bx - ax) as f32, (by - ay) as f32);
    f64::from(dx * dx + dy * dy).sqrt()
}

/// The square of six around a place.
fn around(x: i32, y: i32, n: i32) -> impl Iterator<Item = (i32, i32)> {
    (x - n..=x + n).flat_map(move |x| (y - n..=y + n).map(move |y| (x, y)))
}

impl FishSchoolManager {
    /// `init()`: another world, whose `fishingData.bin` is `saved`.
    pub fn init(&mut self, saved: Option<&[u8]>, now: i32) {
        let no_fish = std::mem::take(&mut self.no_fish);
        *self = Self { no_fish, abundance: self.abundance, now, ..Default::default() };
        if let Some(bytes) = saved {
            self.load(bytes);
        }
        self.generate_seed();
    }

    /// `generateSeed()`: only what there is none of.
    pub fn generate_seed(&mut self) {
        self.seed.get_or_insert_with(|| pz_core::random::next(100_000));
        self.trash_seed.get_or_insert_with(|| pz_core::random::next(100_000));
    }

    /// `updateSeed()`: the fish go somewhere else.
    pub fn update_seed(&mut self) {
        self.scared.clear();
        self.zones.clear();
        self.seed = Some(pz_core::random::next(100_000));
    }

    pub fn seed(&self) -> i32 {
        self.seed.unwrap_or(-1)
    }

    /// `updateFishingData()`: true when another minute has gone by.
    pub fn update(&mut self, now: i32, meta: Option<&mut IsoMetaGrid>) -> bool {
        if now == self.now {
            return false;
        }
        self.now = now;
        self.scared.retain(|_, until| now <= *until);
        self.chum.retain(|_, c| now <= c.end);
        if let Some(meta) = meta {
            for id in self.zones.values().flatten() {
                let zone = meta.zone_mut(*id);
                if now > zone.last_action_timestamp + REST {
                    zone.name = "0".into();
                    zone.last_action_timestamp = now;
                }
            }
        }
        true
    }

    /// `isFishPoint(x, y)`.
    pub fn is_point(&self, x: i32, y: i32) -> bool {
        chance(x, y, self.seed()) > 0.995
            && !self.no_fish.iter().any(|z| x >= z[0] && x <= z[2] && y >= z[1] && y <= z[3])
    }

    /// `getFishPointRadius(x, y)`.
    fn radius(&self, x: i32, y: i32) -> f32 {
        chance(x, y, self.seed().wrapping_add(6599))
    }

    /// `getNumberOfFishInPoint(x, y)`.
    fn fish_in(&mut self, x: i32, y: i32, meta: Option<&IsoMetaGrid>) -> i32 {
        let all = f64::from(chance(x, y, self.seed().wrapping_add(7297)) * 40.0) * self.abundance;
        let Some(meta) = meta else { return all as i32 };
        let zone = self.zones.entry(key(x, y)).or_insert_with(|| fishing_zone(meta, x, y));
        let caught = zone.map_or(0, |id| meta.zone(id).name.parse().unwrap_or(0));
        all as i32 - caught
    }

    /// `getFishAbundance(x, y)`.
    pub fn abundance_at(&mut self, x: i32, y: i32, meta: Option<&IsoMetaGrid>) -> f64 {
        let mut fish = 0;
        for (px, py) in around(x, y, 6) {
            let point = key(px, py);
            if self.scared.contains_key(&point) {
                continue;
            }
            let away = apart(x, y, px, py);
            if self.is_point(px, py) {
                let radius = f64::from(self.radius(px, py) + 2.0);
                if away <= radius {
                    fish += self.fish_in(px, py, meta);
                } else if away <= radius + 1.5 {
                    fish = (f64::from(fish) + f64::from(self.fish_in(px, py, meta)) * 0.5) as i32;
                }
            }
            if let Some(chum) = self.chum.get(&point) {
                let most = if away <= 3.0 {
                    15
                } else if away <= 4.5 {
                    7
                } else {
                    0
                };
                fish += most * (SPREADS - (chum.full - self.now).max(0)) / SPREADS;
            }
        }
        f64::from(fish.max(0))
    }

    /// `getTrashAbundance(x, y)`.
    pub fn trash_at(&self, x: i32, y: i32) -> f64 {
        let seed = self.trash_seed.unwrap_or(-1);
        let of = |x, y, n: i32| chance(x, y, seed.wrapping_add(n));
        around(x, y, 6)
            .find(|&(px, py)| {
                of(px, py, 9281) > 0.99 && apart(x, y, px, py) < f64::from(4.0 * of(px, py, 8573) + 2.0)
            })
            .map_or(0.05, |(px, py)| f64::from(of(px, py, 9601)) / 2.0 + 0.05)
    }

    /// `catchFish(x, y)`.
    pub fn catch_fish(&mut self, x: i32, y: i32, meta: &mut IsoMetaGrid) {
        let id = fishing_zone(meta, x, y).unwrap_or_else(|| {
            let id = meta.register_zone("0", ZONE, x - 20, y - 20, 0, 40, 40);
            meta.zone_mut(id).last_action_timestamp = self.now;
            id
        });
        let zone = meta.zone_mut(id);
        zone.name = (zone.name.parse().unwrap_or(0) + 1).to_string();
        zone.last_action_timestamp = self.now;
        for (px, py) in around(x, y, 20) {
            if self.is_point(px, py) {
                self.zones.insert(key(px, py), Some(id));
            }
        }
    }

    /// `addChum(x, y, force)`: `force` is how many minutes it lasts once it
    /// has spread.
    pub fn add_chum(&mut self, x: i32, y: i32, force: i32) {
        let full = self.now + SPREADS;
        self.chum.insert(key(x, y), Chum { full, end: full + force });
    }

    /// `addSoundNoise(x, y, radius)`.
    pub fn add_sound_noise(&mut self, x: i32, y: i32, radius: i32) {
        for (px, py) in around(x, y, radius) {
            let point = key(px, py);
            if apart(x, y, px, py) <= f64::from(radius) && (self.is_point(px, py) || self.chum.contains_key(&point)) {
                self.scared.insert(point, self.now + SCARED);
            }
        }
    }

    /// The splashes at a square of water in `frames` sixtieths of a second:
    /// where, if there is one (`generateSplashes`).
    pub fn splash(&mut self, x: i32, y: i32, frames: f32, meta: Option<&IsoMetaGrid>) -> Option<(i32, i32)> {
        let point = key(x, y);
        if self.scared.contains_key(&point) {
            return None;
        }
        let now = |one_in: i32| pz_core::random::next_float(0.0, one_in.max(1) as f32) < frames;
        let radius = if self.is_point(x, y) {
            let fish = self.fish_in(x, y, meta);
            (fish > 0 && now(12 + (30 - fish) * 2)).then(|| self.radius(x, y))
        } else {
            let chum = self.chum.get(&point)?;
            now((chum.full - self.now).max(5) * 2 + 60).then_some(0.3)
        }?;
        let radius = 0.5 * radius + 1.0;
        let at = |c: i32| pz_core::random::next_float(c as f32 - radius, c as f32 + radius);
        let (sx, sy) = (at(x), at(y));
        ((sx - x as f32).hypot(sy - y as f32) <= radius).then(|| (sx.floor() as i32, sy.floor() as i32))
    }

    /// Whether anything can happen at a square, for [`Self::splash`].
    pub fn stirs(&self, x: i32, y: i32) -> bool {
        self.is_point(x, y) || self.chum.contains_key(&key(x, y))
    }

    /// `fishingData.bin`.
    pub fn save(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for n in [self.seed(), self.trash_seed.unwrap_or(-1), self.chum.len() as i32] {
            out.extend(n.to_be_bytes());
        }
        for (point, chum) in &self.chum {
            out.extend(point.to_be_bytes());
            out.extend(chum.full.to_be_bytes());
            out.extend(chum.end.to_be_bytes());
        }
        out
    }

    fn load(&mut self, bytes: &[u8]) {
        let int = |at: usize| Some(i32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
        let (Some(seed), Some(trash), Some(n)) = (int(0), int(4), int(8)) else { return };
        self.seed = (seed != -1).then_some(seed);
        self.trash_seed = (trash != -1).then_some(trash);
        for at in (0..n.max(0) as usize).map(|i| 12 + i * 16) {
            let Some(point) = bytes.get(at..at + 8).and_then(|b| b.try_into().ok()) else { return };
            let (Some(full), Some(end)) = (int(at + 8), int(at + 12)) else { return };
            self.chum.insert(i64::from_be_bytes(point), Chum { full, end });
        }
    }
}

fn fishing_zone(meta: &IsoMetaGrid, x: i32, y: i32) -> Option<ZoneId> {
    meta.get_zones_at(x, y, 0).into_iter().find(|id| meta.zone(*id).zone_type == ZONE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lake() -> FishSchoolManager {
        let mut m = FishSchoolManager { abundance: 1.0, ..Default::default() };
        m.init(None, 1000);
        m.seed = Some(1234);
        m.trash_seed = Some(77);
        m
    }

    fn a_point(m: &mut FishSchoolManager) -> (i32, i32) {
        let points: Vec<_> = around(500, 500, 60).filter(|p| m.is_point(p.0, p.1)).collect();
        points.into_iter().find(|p| m.fish_in(p.0, p.1, None) > 5).expect("a lake has fish")
    }

    #[test]
    fn fish_gather_in_a_few_places() {
        let mut m = lake();
        let points = around(500, 500, 200).filter(|p| m.is_point(p.0, p.1)).count();
        // One in two hundred of 160 801.
        assert!((400..1300).contains(&points), "{points}");
        let (x, y) = a_point(&mut m);
        let there = m.abundance_at(x, y, None);
        assert!(there > 5.0, "{there}");
        m.abundance = 0.0;
        assert_eq!(m.abundance_at(x, y, None), 0.0);
        m.abundance = 1.0;
        m.no_fish.push([x - 10, y - 10, x + 10, y + 10]);
        assert_eq!(m.abundance_at(x, y, None), 0.0);
    }

    #[test]
    fn noise_keeps_them_away_for_three_hours() {
        let mut m = lake();
        let (x, y) = a_point(&mut m);
        let before = m.abundance_at(x, y, None);
        m.add_sound_noise(x, y, 12);
        assert_eq!(m.abundance_at(x, y, None), 0.0);
        m.update(1000 + SCARED, None);
        assert_eq!(m.abundance_at(x, y, None), 0.0);
        m.update(1001 + SCARED, None);
        assert_eq!(m.abundance_at(x, y, None), before);
    }

    #[test]
    fn chum_spreads_lasts_and_is_saved() {
        let mut m = lake();
        let calm = around(500, 500, 60).find(|p| m.abundance_at(p.0, p.1, None) == 0.0).unwrap();
        m.add_chum(calm.0, calm.1, 60);
        assert_eq!(m.abundance_at(calm.0, calm.1, None), 0.0);
        m.update(1050, None);
        assert_eq!(m.abundance_at(calm.0, calm.1, None), 7.0);
        m.update(1101, None);
        assert_eq!(m.abundance_at(calm.0, calm.1, None), 15.0);
        let mut again = FishSchoolManager { abundance: 1.0, ..Default::default() };
        again.init(Some(&m.save()), 1101);
        assert_eq!((again.seed(), again.trash_seed), (1234, Some(77)));
        assert_eq!(again.abundance_at(calm.0, calm.1, None), 15.0);
        again.update(1161, None);
        assert_eq!(again.abundance_at(calm.0, calm.1, None), 0.0);
    }

    #[test]
    fn every_square_has_its_own_number() {
        let mut seen = std::collections::HashSet::new();
        for (x, y) in around(0, 0, 0).chain(around(300, 300, 40)) {
            assert!(seen.insert(key(x, y)), "{x} {y}");
        }
        assert_eq!((key(0, 0), key(1, 0), key(0, 1)), (0, 3, 2));
    }

    #[test]
    fn rubbish_is_somewhere_too() {
        let m = lake();
        let all: Vec<f64> = around(500, 500, 40).map(|p| m.trash_at(p.0, p.1)).collect();
        assert!(all.iter().any(|t| *t == 0.05) && all.iter().any(|t| *t > 0.05));
        assert!(all.iter().all(|t| (0.05..=0.55).contains(t)));
    }
}
