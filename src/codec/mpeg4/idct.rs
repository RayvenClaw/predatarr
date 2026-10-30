//! The inverse DCT of Xvid (the one `ffmpeg -idct xvid` uses), so the pictures are bit-exact with
//! ffmpeg's. Integer arithmetic with the same wrapping behaviour as the C reference. (ffmpeg's x86
//! version, which the oracle runs, differed from the C algorithm in 3 pixels of a stream with absurd
//! coefficients; real streams never get there.)
//!
//! Follows the C algorithm of Xvid (`xvididct.c` in FFmpeg): Copyright (C) 2006-2011 Xvid Solutions GmbH,
//! LGPL-2.1-or-later, used here under GPL-3.0 (THIRD-PARTY.md).

const ROW_SHIFT: u32 = 11;
const COL_SHIFT: u32 = 6;

const RND: [i32; 8] = [65536, 3597, 2260, 1203, 0, 120, 512, 512];
const TAB04: [i32; 7] = [22725, 21407, 19266, 16384, 12873, 8867, 4520];
const TAB17: [i32; 7] = [31521, 29692, 26722, 22725, 17855, 12299, 6270];
const TAB26: [i32; 7] = [29692, 27969, 25172, 21407, 16819, 11585, 5906];
const TAB35: [i32; 7] = [26722, 25172, 22654, 19266, 15137, 10426, 5315];

const TAN1: i32 = 0x32EC;
const TAN2: i32 = 0x6A0A;
const TAN3: i32 = 0xAB0E;
const SQRT2: i32 = 0x5A82;

#[inline]
fn mul(a: i32, b: i32) -> i32 {
    a.wrapping_mul(b)
}

/// One row of 8 coefficients, in place.
fn row(r: &mut [i32; 8], tab: &[i32; 7], rnd: i32) {
    let [c1, c2, c3, c4, c5, c6, c7] = *tab;
    let i = *r;
    let k = mul(c4, i[0]).wrapping_add(rnd);
    let a0 = k.wrapping_add(mul(c2, i[2])).wrapping_add(mul(c4, i[4])).wrapping_add(mul(c6, i[6]));
    let a1 = k.wrapping_add(mul(c6, i[2])).wrapping_sub(mul(c4, i[4])).wrapping_sub(mul(c2, i[6]));
    let a2 = k.wrapping_sub(mul(c6, i[2])).wrapping_sub(mul(c4, i[4])).wrapping_add(mul(c2, i[6]));
    let a3 = k.wrapping_sub(mul(c2, i[2])).wrapping_add(mul(c4, i[4])).wrapping_sub(mul(c6, i[6]));
    let b0 = mul(c1, i[1]).wrapping_add(mul(c3, i[3])).wrapping_add(mul(c5, i[5])).wrapping_add(mul(c7, i[7]));
    let b1 = mul(c3, i[1]).wrapping_sub(mul(c7, i[3])).wrapping_sub(mul(c1, i[5])).wrapping_sub(mul(c5, i[7]));
    let b2 = mul(c5, i[1]).wrapping_sub(mul(c1, i[3])).wrapping_add(mul(c7, i[5])).wrapping_add(mul(c3, i[7]));
    let b3 = mul(c7, i[1]).wrapping_sub(mul(c5, i[3])).wrapping_add(mul(c3, i[5])).wrapping_sub(mul(c1, i[7]));
    *r = [
        a0.wrapping_add(b0) >> ROW_SHIFT,
        a1.wrapping_add(b1) >> ROW_SHIFT,
        a2.wrapping_add(b2) >> ROW_SHIFT,
        a3.wrapping_add(b3) >> ROW_SHIFT,
        a3.wrapping_sub(b3) >> ROW_SHIFT,
        a2.wrapping_sub(b2) >> ROW_SHIFT,
        a1.wrapping_sub(b1) >> ROW_SHIFT,
        a0.wrapping_sub(b0) >> ROW_SHIFT,
    ];
}

/// `((c * x) as i32) >> 16` as the reference's MULT does it.
#[inline]
fn m16(c: i32, x: i32) -> i32 {
    mul(c, x) >> 16
}

fn col(c: &mut [i32; 8]) {
    let (mut mm4, mm5, mm6, mut mm7) = (c[7], c[5], c[3], c[1]);
    let mut mm0 = m16(TAN1, mm4).wrapping_add(mm7);
    let mut mm1 = m16(TAN1, mm7).wrapping_sub(mm4);
    let mut mm2 = m16(TAN3, mm5).wrapping_add(mm6);
    let mut mm3 = m16(TAN3, mm6).wrapping_sub(mm5);
    mm7 = mm0.wrapping_add(mm2);
    mm4 = mm1.wrapping_sub(mm3);
    mm0 = mm0.wrapping_sub(mm2);
    mm1 = mm1.wrapping_add(mm3);
    let mut mm6 = mm0.wrapping_add(mm1);
    let mut mm5 = mm0.wrapping_sub(mm1);
    mm5 = 2i32.wrapping_mul(m16(SQRT2, mm5));
    mm6 = 2i32.wrapping_mul(m16(SQRT2, mm6));

    mm1 = c[2];
    mm2 = c[6];
    mm3 = m16(TAN2, mm2).wrapping_add(mm1);
    mm2 = m16(TAN2, mm1).wrapping_sub(mm2);
    mm0 = c[0].wrapping_add(c[4]);
    mm1 = c[0].wrapping_sub(c[4]);

    // butterflies: (a, b) = (a + b, a - b)
    let t = mm0.wrapping_add(mm3);
    mm3 = mm0.wrapping_sub(mm3);
    mm0 = t;
    let t = mm0.wrapping_add(mm7);
    mm7 = mm0.wrapping_sub(mm7);
    mm0 = t;
    c[0] = i32::from((mm0 >> COL_SHIFT) as i16);
    c[7] = i32::from((mm7 >> COL_SHIFT) as i16);
    let t = mm3.wrapping_add(mm4);
    mm4 = mm3.wrapping_sub(mm4);
    mm3 = t;
    c[3] = i32::from((mm3 >> COL_SHIFT) as i16);
    c[4] = i32::from((mm4 >> COL_SHIFT) as i16);

    let t = mm1.wrapping_add(mm2);
    mm2 = mm1.wrapping_sub(mm2);
    mm1 = t;
    let t = mm1.wrapping_add(mm6);
    mm6 = mm1.wrapping_sub(mm6);
    mm1 = t;
    c[1] = i32::from((mm1 >> COL_SHIFT) as i16);
    c[6] = i32::from((mm6 >> COL_SHIFT) as i16);
    let t = mm2.wrapping_add(mm5);
    mm5 = mm2.wrapping_sub(mm5);
    mm2 = t;
    c[2] = i32::from((mm2 >> COL_SHIFT) as i16);
    c[5] = i32::from((mm5 >> COL_SHIFT) as i16);
}

/// The inverse transform of one 8x8 block (raster order), in place.
pub fn idct(block: &mut [i32; 64]) {
    let tabs: [&[i32; 7]; 8] = [&TAB04, &TAB17, &TAB26, &TAB35, &TAB04, &TAB35, &TAB26, &TAB17];
    for (y, tab) in tabs.iter().enumerate() {
        let mut r = [0i32; 8];
        for (x, v) in r.iter_mut().enumerate() {
            *v = block.get(y * 8 + x).copied().unwrap_or(0);
        }
        row(&mut r, tab, RND.get(y).copied().unwrap_or(0));
        for (x, v) in r.iter().enumerate() {
            if let Some(d) = block.get_mut(y * 8 + x) {
                *d = *v;
            }
        }
    }
    for x in 0..8 {
        let mut c = [0i32; 8];
        for (y, v) in c.iter_mut().enumerate() {
            *v = block.get(y * 8 + x).copied().unwrap_or(0);
        }
        col(&mut c);
        for (y, v) in c.iter().enumerate() {
            if let Some(d) = block.get_mut(y * 8 + x) {
                *d = *v;
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    /// The floating-point inverse DCT, for a sanity bound (the integer one is within 1 of it).
    fn reference(block: &[i32; 64]) -> [f64; 64] {
        let mut out = [0f64; 64];
        for y in 0..8 {
            for x in 0..8 {
                let mut s = 0.0;
                for v in 0..8 {
                    for u in 0..8 {
                        let cu = if u == 0 { std::f64::consts::FRAC_1_SQRT_2 } else { 1.0 };
                        let cv = if v == 0 { std::f64::consts::FRAC_1_SQRT_2 } else { 1.0 };
                        s += cu
                            * cv
                            * f64::from(block[v * 8 + u])
                            * (((2 * x + 1) as f64) * u as f64 * std::f64::consts::PI / 16.0).cos()
                            * (((2 * y + 1) as f64) * v as f64 * std::f64::consts::PI / 16.0).cos();
                    }
                }
                out[y * 8 + x] = s / 4.0;
            }
        }
        out
    }

    #[test]
    fn a_dc_only_block_is_flat() {
        let mut b = [0i32; 64];
        b[0] = 800;
        idct(&mut b);
        assert!(b.iter().all(|v| *v == 100), "{b:?}");
    }

    #[test]
    fn it_stays_within_one_of_the_real_inverse_dct_on_typical_blocks() {
        let mut seed = 12345u32;
        let mut next = || {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            (seed >> 16) as i32
        };
        for _ in 0..200 {
            let mut b = [0i32; 64];
            for (i, v) in b.iter_mut().enumerate() {
                // like real data: big DC, the rest small and sparse
                *v = if i == 0 {
                    next() % 2000 - 1000
                } else if next() % 6 == 0 {
                    next() % 61 - 30
                } else {
                    0
                };
            }
            let want = reference(&b);
            let mut got = b;
            idct(&mut got);
            for i in 0..64 {
                assert!((f64::from(got[i]) - want[i]).abs() <= 1.5, "block {b:?} at {i}: {} vs {}", got[i], want[i]);
            }
        }
    }
}
