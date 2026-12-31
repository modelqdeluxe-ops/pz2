//! `BinkCopyToBuffer` with surface type 6 (32-bit RGBA): the decoded
//! YCrCb 4:2:0 planes to RGBA bytes.
//!
//! The arithmetic was fitted black-box against the game's Bink library
//! (planes from `BinkGetFrameBuffersInfo` against its RGBA output) and
//! matches it on every pixel of the frames compared (see
//! `oracle_frames_match`):
//! - chroma is upsampled bilinearly from centre-sited samples with weights
//!   9/3/3/1, the neighbour clamped at the plane edges;
//! - a 2x2 ordered dither (0, 128, 192, 64 in 1/256 units) is added to the
//!   scaled luma;
//! - the matrix is BT.601 studio range in fixed point.

/// One 8-bit plane.
#[derive(Clone, Copy, Debug)]
pub struct Plane<'a> {
    pub data: &'a [u8],
    pub pitch: usize,
}


/// A decoded frame: luma `width` x `height`, chroma `(width + 1) / 2` x
/// `(height + 1) / 2`, and the alpha plane at luma size when the file has
/// one.
#[derive(Clone, Copy, Debug)]
pub struct FramePlanes<'a> {
    pub width: usize,
    pub height: usize,
    pub y: Plane<'a>,
    pub cr: Plane<'a>,
    pub cb: Plane<'a>,
    pub a: Option<Plane<'a>>,
}

const DITHER: [i16; 4] = [0, 128, 192, 64];

/// `(k * s + more) >> 13` for `s` of [`upsample`], in 16 bits: eight times
/// `s` fits them, and then it is the upper half of the product.
#[cfg_attr(target_arch = "x86_64", allow(dead_code))]
fn times<const K: i16, const MORE: bool>(s: i16) -> i16 {
    let product = i32::from(8 * s) * i32::from(K);
    // Adding a quarter to the lower half carries when it has three.
    let carry = if MORE { (product as u16) >> 14 } else { 0 };
    (product >> 16) as i16 + ((carry & (carry >> 1)) & 1) as i16
}

/// Sixteen pixels: `(298 * luma + dither + 32 * colour - offset) >> 8` of
/// each colour, in 16 bits, as then the processor does eight at once.
#[cfg_attr(target_arch = "x86_64", allow(dead_code))]
fn paint_one_by_one(luma: &[u8; 16], cr: &[i16; 16], cb: &[i16; 16], dither: [i16; 2], out: &mut [u8; 64]) {
    for (i, px) in out.chunks_exact_mut(4).enumerate() {
        let l = i16::from(luma[i]);
        // 298 is 256 and 42.
        let light = |offset: i16| 8 * l + ((42 * l + dither[i & 1] - offset) >> 5);
        let r = light(4992) + times::<6536, false>(cr[i]);
        let g = light(4640) + times::<-3332, false>(cr[i]) + times::<-1603, true>(cb[i]);
        let b = light(5056) + times::<8265, true>(cb[i]);
        let byte = |v: i16| (v >> 3).clamp(0, 255) as u8;
        px.copy_from_slice(&[byte(r), byte(g), byte(b), 255]);
    }
}

#[cfg(not(target_arch = "x86_64"))]
use paint_one_by_one as paint;

/// [`paint_one_by_one`] with what every processor of 64 bits has.
#[cfg(target_arch = "x86_64")]
fn paint(luma: &[u8; 16], cr: &[i16; 16], cb: &[i16; 16], dither: [i16; 2], out: &mut [u8; 64]) {
    use std::arch::x86_64::*;
    // Safety: SSE2 is part of x86-64, and what is read and written is as long
    // as the arrays.
    unsafe {
        let all = |v: i16| _mm_set1_epi16(v);
        let eight = |from: &[i16; 16], at: usize| _mm_slli_epi16::<3>(_mm_loadu_si128(from.as_ptr().add(at).cast()));
        // `times`, of eight times the number.
        let times = |s, k: i16| _mm_mulhi_epi16(s, all(k));
        let times_more = |s, k: i16| {
            let low = _mm_mullo_epi16(s, all(k));
            let carry = _mm_srli_epi16::<15>(_mm_and_si128(low, _mm_slli_epi16::<1>(low)));
            _mm_add_epi16(_mm_mulhi_epi16(s, all(k)), carry)
        };
        let dither = _mm_unpacklo_epi16(all(dither[0]), all(dither[1]));
        let none = _mm_setzero_si128();
        let luma = _mm_loadu_si128(luma.as_ptr().cast());
        let half = |l, at: usize| {
            let (sr, sb) = (eight(cr, at), eight(cb, at));
            let whole = _mm_slli_epi16::<3>(l);
            let rest = _mm_add_epi16(_mm_mullo_epi16(l, all(42)), dither);
            let light = |offset: i16| _mm_add_epi16(whole, _mm_srai_epi16::<5>(_mm_sub_epi16(rest, all(offset))));
            let r = _mm_add_epi16(light(4992), times(sr, 6536));
            let g = _mm_add_epi16(light(4640), _mm_add_epi16(times(sr, -3332), times_more(sb, -1603)));
            let b = _mm_add_epi16(light(5056), times_more(sb, 8265));
            [r, g, b].map(|c| _mm_srai_epi16::<3>(c))
        };
        let [r0, g0, b0] = half(_mm_unpacklo_epi8(luma, none), 0);
        let [r1, g1, b1] = half(_mm_unpackhi_epi8(luma, none), 8);
        let (r, g, b) = (_mm_packus_epi16(r0, r1), _mm_packus_epi16(g0, g1), _mm_packus_epi16(b0, b1));
        let full = _mm_set1_epi8(-1);
        let (rg0, rg1) = (_mm_unpacklo_epi8(r, g), _mm_unpackhi_epi8(r, g));
        let (ba0, ba1) = (_mm_unpacklo_epi8(b, full), _mm_unpackhi_epi8(b, full));
        let four = [_mm_unpacklo_epi16(rg0, ba0), _mm_unpackhi_epi16(rg0, ba0), _mm_unpacklo_epi16(rg1, ba1), _mm_unpackhi_epi16(rg1, ba1)];
        for (px, v) in out.chunks_exact_mut(16).zip(four) {
            _mm_storeu_si128(px.as_mut_ptr().cast(), v);
        }
    }
}

/// The chroma samples of luma row `y` at every luma column, 16 times their
/// value, around 0.
fn upsample(plane: &Plane<'_>, y: usize, cw: usize, ch: usize, mid: &mut [i16], out: &mut [i16]) {
    let cy = y >> 1;
    let near = if y & 1 == 1 { (cy + 1).min(ch - 1) } else { cy.saturating_sub(1) };
    let row = |y: usize| &plane.data[y * plane.pitch..y * plane.pitch + cw];
    // `mid` has its first and last sample twice.
    for ((m, &a), &b) in mid[1..=cw].iter_mut().zip(row(cy)).zip(row(near)) {
        *m = 3 * i16::from(a) + i16::from(b);
    }
    mid[0] = mid[1];
    mid[cw + 1] = mid[cw];
    for (pair, m) in out.chunks_exact_mut(2).zip(mid.windows(3)) {
        let c = 3 * m[1] - 2048;
        pair[0] = c + m[0];
        pair[1] = c + m[2];
    }
}

/// Converts `p` into `dst` (`pitch` bytes per row, at least `4 * width`).
pub fn copy_rgba(p: &FramePlanes<'_>, dst: &mut [u8], pitch: usize) {
    let (w, h) = (p.width, p.height);
    if w == 0 || h == 0 {
        return;
    }
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let mut mid = vec![0; cw + 2];
    let mut cr = vec![0; 2 * cw];
    let mut cb = vec![0; 2 * cw];
    for y in 0..h {
        upsample(&p.cr, y, cw, ch, &mut mid, &mut cr);
        upsample(&p.cb, y, cw, ch, &mut mid, &mut cb);
        let dither: [i16; 2] = DITHER[2 * (y & 1)..][..2].try_into().unwrap();
        let luma = &p.y.data[y * p.y.pitch..][..w];
        let row = &mut dst[y * pitch..][..4 * w];
        let sixteen = row.chunks_mut(64).zip(luma.chunks(16)).zip(cr.chunks(16)).zip(cb.chunks(16));
        for (((px, l), sr), sb) in sixteen {
            if let (Ok(px), Ok(l), Ok(sr), Ok(sb)) = (<&mut [u8; 64]>::try_from(&mut *px), l.try_into(), sr.try_into(), sb.try_into()) {
                paint(l, sr, sb, dither, px);
                continue;
            }
            // What is left of the row.
            let (mut all, mut lumas, mut reds, mut blues) = ([0; 64], [0; 16], [0; 16], [0; 16]);
            lumas[..l.len()].copy_from_slice(l);
            reds[..sr.len()].copy_from_slice(sr);
            blues[..sb.len()].copy_from_slice(sb);
            paint(&lumas, &reds, &blues, dither, &mut all);
            px.copy_from_slice(&all[..px.len()]);
        }
        if let Some(a) = &p.a {
            for (px, &a) in row.chunks_exact_mut(4).zip(&a.data[y * a.pitch..]) {
                px[3] = a;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(w: usize, h: usize, y: u8, cr: u8, cb: u8) -> Vec<u8> {
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let yp = vec![y; w * h];
        let crp = vec![cr; cw * ch];
        let cbp = vec![cb; cw * ch];
        let p = FramePlanes {
            width: w,
            height: h,
            y: Plane { data: &yp, pitch: w },
            cr: Plane { data: &crp, pitch: cw },
            cb: Plane { data: &cbp, pitch: cw },
            a: None,
        };
        let mut out = vec![0; 4 * w * h];
        copy_rgba(&p, &mut out, 4 * w);
        out
    }

    #[test]
    fn many_at_once_are_the_same_as_one_by_one() {
        let mut seed = 7u32;
        let mut next = |most: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) % most
        };
        for _ in 0..20_000 {
            let luma = std::array::from_fn(|_| next(256) as u8);
            // Sixteen times a sample, around 0.
            let mut chroma = || std::array::from_fn(|_| next(4081) as i16 - 2048);
            let (cr, cb) = (chroma(), chroma());
            let (mut fast, mut slow, mut plain) = ([0; 64], [0; 64], [0; 64]);
            paint(&luma, &cr, &cb, [192, 64], &mut fast);
            paint_one_by_one(&luma, &cr, &cb, [192, 64], &mut slow);
            for (i, px) in plain.chunks_exact_mut(4).enumerate() {
                let yy = 298 * i32::from(luma[i]) + [192, 64][i & 1];
                let (sr, sb) = (i32::from(cr[i]), i32::from(cb[i]));
                let r = (yy + 32 * ((6536 * sr) >> 13) - 4992) >> 8;
                let g = (yy + 32 * ((-3332 * sr) >> 13) + 32 * ((-1603 * sb + 2048) >> 13) - 4640) >> 8;
                let b = (yy + 32 * ((8265 * sb + 2048) >> 13) - 5056) >> 8;
                px.copy_from_slice(&[r, g, b, 255].map(|v| v.clamp(0, 255) as u8));
            }
            assert_eq!(slow, plain);
            assert_eq!(fast, plain);
        }
    }

    #[test]
    fn grey_levels_and_range() {
        // Studio black and white with neutral chroma, all four dither
        // positions.
        let black = flat(2, 2, 16, 128, 128);
        assert!(black.chunks(4).all(|px| px[3] == 255 && px[..3].iter().all(|&c| c <= 1)), "{black:?}");
        let white = flat(2, 2, 235, 128, 128);
        assert!(white.chunks(4).all(|px| px[..3].iter().all(|&c| c >= 253)), "{white:?}");
        let mid = flat(2, 2, 126, 128, 128);
        assert!(mid.chunks(4).all(|px| (127..=129).contains(&px[0])));
    }

    #[test]
    fn saturated_chroma_clamps() {
        let red = flat(2, 2, 81, 240, 90);
        assert!(red.chunks(4).all(|px| px[0] > 250 && px[1] < 5 && px[2] < 5), "{red:?}");
        let blue = flat(2, 2, 41, 110, 240);
        assert!(blue.chunks(4).all(|px| px[2] > 250 && px[0] < 5), "{blue:?}");
    }

    #[test]
    fn odd_sizes_clamp_chroma_edges() {
        // 3x3 luma has 2x2 chroma; the last column/row reuse the edge.
        let out = flat(3, 3, 100, 128, 128);
        assert_eq!(out.len(), 36);
    }

    /// Parity with the game's Bink library: `PZ_BINK_ORACLE` lists
    /// `dir:width` pairs (comma separated) of dumps holding
    /// `frame_NNNN.{y,cr,cb,rgba}` (tightly packed planes and the
    /// library's RGBA for the same frame).
    #[test]
    fn oracle_frames_match() {
        let Ok(list) = std::env::var("PZ_BINK_ORACLE") else { return };
        let mut checked = 0;
        for item in list.split(',') {
            let (dir, w) = item.rsplit_once(':').expect("dir:width");
            let w: usize = w.parse().unwrap();
            let mut names: Vec<_> = std::fs::read_dir(dir)
                .unwrap()
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .filter(|n| n.ends_with(".rgba"))
                .collect();
            names.sort();
            for n in names {
                let stem = n.trim_end_matches(".rgba");
                let read = |ext: &str| std::fs::read(format!("{dir}/{stem}.{ext}")).unwrap();
                let (yp, crp, cbp, rgba) = (read("y"), read("cr"), read("cb"), read("rgba"));
                let h = yp.len() / w;
                let cw = w.div_ceil(2);
                let p = FramePlanes {
                    width: w,
                    height: h,
                    y: Plane { data: &yp, pitch: w },
                    cr: Plane { data: &crp, pitch: cw },
                    cb: Plane { data: &cbp, pitch: cw },
                    a: None,
                };
                let mut out = vec![0; 4 * w * h];
                copy_rgba(&p, &mut out, 4 * w);
                let bad = out.iter().zip(&rgba).filter(|(a, b)| a != b).count();
                assert_eq!(bad, 0, "{dir}/{stem}: {bad} bytes differ");
                checked += 1;
            }
        }
        assert!(checked > 0);
    }
}
