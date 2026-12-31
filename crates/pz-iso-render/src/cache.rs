//! `FBORenderLevels`' per-chunk bookkeeping: which level-pair textures are
//! on screen, which exist, and which need re-recording (dirty flags).

use rustc_hash::FxHashMap;

use pz_render::iso::{calculate_min_level, x_to_screen, y_to_screen, PIXELS_PER_LEVEL, TILE_SCALE};
use pz_render::DrawCmd;

use crate::chunk::{dirty, extra_height_for_jumbo_trees, ChunkTexture, FLOOR_HEIGHT};
use crate::Camera;

/// `FBORenderChunk.JUMBO_XXL_HEIGHT`.
const JUMBO_XXL_HEIGHT: i32 = FLOOR_HEIGHT * 16;

/// `FBORenderLevels.calculateRenderBounds(level)` then `calculateOnScreen`
/// for a view of `width` x `height` screen pixels.
pub fn level_on_screen(cam: &Camera, width: u32, height: u32, wx: i32, wy: i32, level: i32) -> bool {
    let min_level = calculate_min_level(level);
    let max_level = min_level + 1;
    let n = max_level - min_level + 1;
    let mut w = (64 * TILE_SCALE * 8) as f32;
    let mut h = (FLOOR_HEIGHT * 8 + PIXELS_PER_LEVEL * n) as f32;
    let (bx, by) = ((wx * 8) as f32, (wy * 8) as f32);
    let mut x = x_to_screen(bx, by);
    let mut y = y_to_screen(bx, by, min_level as f32, 0);
    y -= (PIXELS_PER_LEVEL * n) as f32;
    let dh = extra_height_for_jumbo_trees(min_level, max_level);
    h += dh as f32;
    y -= dh as f32;
    if min_level == 0 {
        let mut y1 = y_to_screen(bx, by, min_level as f32, 0);
        y1 += FLOOR_HEIGHT as f32;
        y1 -= JUMBO_XXL_HEIGHT as f32;
        let dh1 = y - y1;
        if dh1 > 0.0 {
            h += dh1;
            y -= dh1;
        }
    }
    x -= cam.off_x as f32;
    y -= cam.off_y as f32;
    let z = cam.zoom;
    x /= z;
    w /= z;
    x -= w / 2.0;
    y /= z;
    h /= z;
    x + w > 0.0 && x < width as f32 && y + h > 0.0 && y < height as f32
}

/// The state of one level pair's texture.
#[derive(Clone, Copy, Debug, Default)]
struct Pair {
    texture: Option<ChunkTexture>,
    dirty: u64,
    /// What it needs can wait, and it is not its turn.
    later: bool,
    /// For how many frames it has waited.
    waited: u32,
}

/// In how many frames what can wait is done, however much there is: about
/// those there are from one update of the light to the next.
const TURNS: usize = 3;
/// How many textures at least are drawn in a frame when they only wait.
const FEWEST: usize = 2;
/// From how many of its pixels, a side, going into one of the screen's a
/// texture is drawn with half of them, and until how many it is left so.
const FAR: f32 = 2.0;
const NOT_SO_FAR: f32 = 1.9;

/// Chunk texture bookkeeping across frames.
#[derive(Default)]
pub struct ChunkCache {
    pairs: FxHashMap<(i32, i32, i32), Pair>,
    /// Those drawn from now on have half the pixels.
    half: bool,
}

impl ChunkCache {
    /// `invalidateLevel(level, flags)`.
    pub fn invalidate(&mut self, wx: i32, wy: i32, level: i32, flags: u64) {
        self.pairs.entry((wx, wy, calculate_min_level(level))).or_default().dirty |= flags;
    }

    /// The dirty flags waiting on the level pair holding `level` (0 when
    /// clean or unknown).
    pub fn dirty_flags(&self, wx: i32, wy: i32, level: i32) -> u64 {
        self.pairs.get(&(wx, wy, calculate_min_level(level))).map_or(0, |p| p.dirty)
    }

    /// The level pairs drawn into any of `textures` ([`ChunkTexture::id`]).
    pub fn invalidate_textures(&mut self, textures: &[u64], flags: u64) {
        for p in self.pairs.values_mut() {
            if p.texture.is_some_and(|t| textures.contains(&t.id())) {
                p.dirty |= flags;
            }
        }
    }

    /// Every level pair of a chunk (`invalidateAll`).
    pub fn invalidate_chunk(&mut self, wx: i32, wy: i32, flags: u64) {
        for ((x, y, _), p) in self.pairs.iter_mut() {
            if (*x, *y) == (wx, wy) {
                p.dirty |= flags;
            }
        }
    }

    /// `FBORenderCell.invalidateAll`: every level pair of every chunk.
    pub fn invalidate_all(&mut self, flags: u64) {
        for p in self.pairs.values_mut() {
            p.dirty |= flags;
        }
    }

    /// Applies a frame's [`crate::weather::SurfaceChecks`] result: water
    /// quality changes redraw the on-screen chunks' level 0
    /// (`checkWaterQualityOption`, `REDRAW`), the low-quality puddle and
    /// snow checks every texture (`invalidateAll(CUTAWAYS)`). Re-initialising
    /// the puddles (`reinit_puddles`) is the caller's.
    pub fn apply_surface_checks(&mut self, inv: &crate::weather::SurfaceInvalidation) {
        if inv.level_zero {
            for ((_, _, l), p) in self.pairs.iter_mut() {
                if *l == 0 {
                    p.dirty |= dirty::REDRAW;
                }
            }
        }
        if inv.all {
            self.invalidate_all(dirty::CUTAWAYS);
        }
    }

    /// Before a frame's [`Self::begin_level`]s: which of the pairs
    /// `on_screen` can wait. The light is worked out some fifteen times a
    /// second, and with every step of a player that of many squares changes:
    /// up to thirty textures of two million pixels would be drawn in one
    /// frame, and none in the next ones. They take turns, those that have waited
    /// longest and then the nearest to the player `at` first; so do those
    /// that were drawn with half their pixels and are now seen from near.
    /// `across`: how many of their pixels go into one of the screen's.
    pub fn sort_out(&mut self, on_screen: &[(i32, i32, i32)], at: (f32, f32), across: f32) {
        self.half = across >= FAR;
        let mut wait = Vec::new();
        for k in on_screen {
            let Some(p) = self.pairs.get_mut(k) else { continue };
            let blurred = across < NOT_SO_FAR && p.texture.is_some_and(|t| t.half);
            p.later = p.texture.is_some() && p.dirty & !dirty::LIGHTING == 0 && (p.dirty != 0 || blurred);
            if p.later {
                let middle = |n: i32| (n * 8 + 4) as f32;
                let away = (middle(k.0) - at.0).hypot(middle(k.1) - at.1);
                wait.push((std::cmp::Reverse(p.waited), away, *k));
                p.waited += 1;
                p.dirty |= dirty::LIGHTING;
            }
        }
        wait.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
        for (.., k) in wait.iter().take(wait.len().div_ceil(TURNS).max(FEWEST)) {
            self.pairs.entry(*k).and_modify(|p| p.later = false);
        }
    }

    /// For one on-screen level pair: the texture to use and whether it must
    /// be recorded this frame (new, resized or dirty). Clears its dirty
    /// flags.
    pub fn begin_level(&mut self, wx: i32, wy: i32, level: i32, chunk_min: i32, chunk_max: i32) -> (ChunkTexture, bool) {
        let mut tex = ChunkTexture::new(wx, wy, level, chunk_min, chunk_max);
        let p = self.pairs.entry((wx, wy, calculate_min_level(level))).or_default();
        // How it was drawn does not make it another.
        let same = p.texture.filter(|t| ChunkTexture { half: false, ..*t } == tex);
        if let Some(old) = same.filter(|_| p.dirty == 0 || p.later) {
            return (old, false);
        }
        tex.half = self.half;
        if p.texture.is_none() {
            p.dirty |= dirty::CREATE;
        }
        p.texture = Some(tex);
        (p.dirty, p.later, p.waited) = (0, false, 0);
        (tex, true)
    }

    /// `freeFBOsForLevel` for every pair not in `keep`: its texture is
    /// released.
    pub fn free_except(&mut self, keep: &[(i32, i32, i32)], out: &mut Vec<DrawCmd>) {
        let keep: rustc_hash::FxHashSet<_> = keep.iter().copied().collect();
        self.pairs.retain(|k, p| {
            if keep.contains(k) {
                return true;
            }
            if let Some(t) = p.texture {
                out.push(DrawCmd::ChunkFree(t.id()));
            }
            false
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_once_until_dirty() {
        let mut c = ChunkCache::default();
        assert!(c.begin_level(1, 2, 0, 0, 0).1);
        assert!(!c.begin_level(1, 2, 0, 0, 0).1);
        c.invalidate(1, 2, 0, dirty::LIGHTING);
        assert!(c.begin_level(1, 2, 0, 0, 0).1);
        // The chunk gained a level: its texture now holds both levels.
        assert!(c.begin_level(1, 2, 0, 0, 1).1);
        assert!(!c.begin_level(1, 2, 1, 0, 1).1);
        let mut out = Vec::new();
        c.free_except(&[], &mut out);
        assert_eq!(out.len(), 1);
    }

    /// Light that fades is drawn over some frames, the nearest first, and
    /// all of it; what is new or changed is not kept waiting.
    #[test]
    fn what_fades_takes_turns() {
        let mut c = ChunkCache::default();
        let all: Vec<(i32, i32, i32)> = (0..30).map(|x| (x, 0, 0)).collect();
        let frame = |c: &mut ChunkCache, across: f32| -> Vec<i32> {
            c.sort_out(&all, (4.0, 4.0), across);
            all.iter().filter(|k| c.begin_level(k.0, k.1, 0, 0, 0).1).map(|k| k.0).collect()
        };
        assert_eq!(frame(&mut c, 1.0).len(), 30, "new");
        assert!(frame(&mut c, 1.0).is_empty());
        for x in 0..30 {
            c.invalidate(x, 0, 0, dirty::LIGHTING);
        }
        c.invalidate(29, 0, 0, dirty::REDRAW);
        assert_eq!(frame(&mut c, 1.0), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 29]);
        // Those near change on, but the others have waited longer.
        c.invalidate(0, 0, 0, dirty::LIGHTING);
        assert_eq!(frame(&mut c, 1.0), [10, 11, 12, 13, 14, 15, 16]);
        let mut rest: Vec<i32> = (0..8).flat_map(|_| frame(&mut c, 1.0)).collect();
        rest.sort();
        assert_eq!(rest, [0].into_iter().chain(17..29).collect::<Vec<_>>());
        assert!(frame(&mut c, 1.0).is_empty());
    }

    /// From far they have half the pixels, those drawn before then as they
    /// were; from near again they get them back, little by little.
    #[test]
    fn from_far_they_have_half_the_pixels() {
        let mut c = ChunkCache::default();
        let all: Vec<(i32, i32, i32)> = (0..12).map(|x| (x, 0, 0)).collect();
        let frame = |c: &mut ChunkCache, across: f32| -> (usize, usize) {
            c.sort_out(&all, (4.0, 4.0), across);
            let now: Vec<_> = all.iter().map(|k| c.begin_level(k.0, k.1, 0, 0, 0)).collect();
            (now.iter().filter(|t| t.1).count(), now.iter().filter(|t| t.0.half).count())
        };
        assert_eq!(frame(&mut c, 1.0), (12, 0));
        assert_eq!(frame(&mut c, 2.0), (0, 0));
        c.invalidate(3, 0, 0, dirty::OBJECT_ADD);
        assert_eq!(frame(&mut c, 2.0), (1, 1));
        c.invalidate_all(dirty::REDRAW);
        assert_eq!(frame(&mut c, 3.5), (12, 12));
        assert_eq!(frame(&mut c, 1.95), (0, 12), "not for so little");
        assert_eq!(frame(&mut c, 1.0), (4, 8));
        assert_eq!((0..5).map(|_| frame(&mut c, 1.0).0).sum::<usize>(), 8);
        assert_eq!(frame(&mut c, 1.0), (0, 0));
    }

    #[test]
    fn surface_checks_redraw_the_textures() {
        let mut c = ChunkCache::default();
        c.begin_level(0, 0, 0, 0, 3);
        c.begin_level(0, 0, 2, 0, 3);
        c.apply_surface_checks(&crate::weather::SurfaceInvalidation { level_zero: true, ..Default::default() });
        assert!(c.begin_level(0, 0, 0, 0, 3).1);
        assert!(!c.begin_level(0, 0, 2, 0, 3).1);
        c.apply_surface_checks(&crate::weather::SurfaceInvalidation { all: true, ..Default::default() });
        assert!(c.begin_level(0, 0, 0, 0, 3).1);
        assert!(c.begin_level(0, 0, 2, 0, 3).1);
    }

    #[test]
    fn on_screen_bounds() {
        let cam = Camera::centred(4.0, 4.0, 0.0, 256, 128, 1.0);
        assert!(level_on_screen(&cam, 256, 128, 0, 0, 0));
        assert!(!level_on_screen(&cam, 256, 128, 10, 10, 0));
    }
}
