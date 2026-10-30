//! The 4x4 integer transform, quantisation and the DC transforms of ITU-T H.264 §8.5, in the
//! forward (encoder) direction and exactly as a decoder reconstructs.
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]

/// Largest level magnitude the writer can code (Baseline: level_prefix at most 15).
pub const MAX_LEVEL: i32 = 2063;

const MF: [[i32; 3]; 6] = [
    [13107, 5243, 8066],
    [11916, 4660, 7490],
    [10082, 4194, 6554],
    [9362, 3647, 5825],
    [8192, 3355, 5243],
    [7282, 2893, 4559],
];
const V: [[i32; 3]; 6] = [[10, 16, 13], [11, 18, 14], [13, 20, 16], [14, 23, 18], [16, 25, 20], [18, 29, 23]];

/// Which of the three quantiser positions a raster index of a 4x4 block uses.
const CLASS: [usize; 16] = [0, 2, 0, 2, 2, 1, 2, 1, 0, 2, 0, 2, 2, 1, 2, 1];

/// Chroma QP for a luma QP and chroma_qp_index_offset 0 (Table 8-15).
pub fn chroma_qp(qp: u8) -> u8 {
    const T: [u8; 22] = [29, 30, 31, 32, 32, 33, 34, 34, 35, 35, 36, 36, 37, 37, 37, 38, 38, 38, 39, 39, 39, 39];
    if qp < 30 { qp } else { T[usize::from(qp.min(51) - 30)] }
}

/// Forward core transform of a 4x4 residual (raster order in and out).
pub fn forward4x4(r: &[i16; 16]) -> [i32; 16] {
    let mut t = [0i32; 16];
    for y in 0..4 {
        let x0 = i32::from(r[y * 4]);
        let x1 = i32::from(r[y * 4 + 1]);
        let x2 = i32::from(r[y * 4 + 2]);
        let x3 = i32::from(r[y * 4 + 3]);
        let (a, b, c, d) = (x0 + x3, x1 + x2, x1 - x2, x0 - x3);
        t[y * 4] = a + b;
        t[y * 4 + 1] = 2 * d + c;
        t[y * 4 + 2] = a - b;
        t[y * 4 + 3] = d - 2 * c;
    }
    let mut o = [0i32; 16];
    for x in 0..4 {
        let (x0, x1, x2, x3) = (t[x], t[4 + x], t[8 + x], t[12 + x]);
        let (a, b, c, d) = (x0 + x3, x1 + x2, x1 - x2, x0 - x3);
        o[x] = a + b;
        o[4 + x] = 2 * d + c;
        o[8 + x] = a - b;
        o[12 + x] = d - 2 * c;
    }
    o
}

#[inline]
fn quant_one(w: i32, mf: i32, qbits: u32, f: i32) -> i16 {
    let q = ((w.abs() as i64 * i64::from(mf) + i64::from(f)) >> qbits) as i32;
    (if w < 0 { -q } else { q }).clamp(-MAX_LEVEL, MAX_LEVEL) as i16
}

/// Quantises a transformed block. With `skip_dc` the DC position is left zero (it is coded
/// separately, Intra16x16 and chroma).
pub fn quant4x4(w: &[i32; 16], qp: u8, intra: bool, skip_dc: bool) -> [i16; 16] {
    let qbits = 15 + u32::from(qp / 6);
    let f = (1i32 << qbits) / if intra { 3 } else { 6 };
    let m = &MF[usize::from(qp % 6)];
    let mut z = [0i16; 16];
    for i in usize::from(skip_dc)..16 {
        z[i] = quant_one(w[i], m[CLASS[i]], qbits, f);
    }
    z
}

/// Inverse transform of dequantised coefficients, with the final rounding shift: the residual.
fn inverse4x4(d: &[i32; 16]) -> [i16; 16] {
    let mut t = [0i32; 16];
    for y in 0..4 {
        let (d0, d1, d2, d3) = (d[y * 4], d[y * 4 + 1], d[y * 4 + 2], d[y * 4 + 3]);
        let e0 = d0 + d2;
        let e1 = d0 - d2;
        let e2 = (d1 >> 1) - d3;
        let e3 = d1 + (d3 >> 1);
        t[y * 4] = e0 + e3;
        t[y * 4 + 1] = e1 + e2;
        t[y * 4 + 2] = e1 - e2;
        t[y * 4 + 3] = e0 - e3;
    }
    let mut o = [0i16; 16];
    for x in 0..4 {
        let (d0, d1, d2, d3) = (t[x], t[4 + x], t[8 + x], t[12 + x]);
        let e0 = d0 + d2;
        let e1 = d0 - d2;
        let e2 = (d1 >> 1) - d3;
        let e3 = d1 + (d3 >> 1);
        o[x] = ((e0 + e3 + 32) >> 6) as i16;
        o[4 + x] = ((e1 + e2 + 32) >> 6) as i16;
        o[8 + x] = ((e1 - e2 + 32) >> 6) as i16;
        o[12 + x] = ((e0 - e3 + 32) >> 6) as i16;
    }
    o
}

/// Dequantises and inverse-transforms a block. `dc` replaces the DC coefficient with an already
/// scaled value (Intra16x16 and chroma blocks, whose DC is coded apart).
pub fn reconstruct4x4(levels: &[i16; 16], qp: u8, dc: Option<i32>) -> [i16; 16] {
    let v = &V[usize::from(qp % 6)];
    let shift = u32::from(qp / 6);
    let mut d = [0i32; 16];
    for i in 0..16 {
        d[i] = (i32::from(levels[i]) * v[CLASS[i]]) << shift;
    }
    if let Some(dc) = dc {
        d[0] = dc;
    }
    inverse4x4(&d)
}

/// Forward luma DC transform and quantisation of the 16 block DCs (raster block order).
pub fn quant_luma_dc(dc: &[i32; 16], qp: u8, intra: bool) -> [i16; 16] {
    let h = hadamard4(dc);
    let qbits = 15 + u32::from(qp / 6);
    let f = (1i32 << qbits) / if intra { 3 } else { 6 };
    let mf = MF[usize::from(qp % 6)][0];
    let mut z = [0i16; 16];
    for i in 0..16 {
        // the standard halves the Hadamard output before quantising it with one more bit
        z[i] = quant_one(h[i] / 2, mf, qbits + 1, 2 * f);
    }
    z
}

/// Decoder-side luma DC: inverse Hadamard and scaling of the DC levels (raster block order).
pub fn dequant_luma_dc(levels: &[i16; 16], qp: u8) -> [i32; 16] {
    let mut c = [0i32; 16];
    for i in 0..16 {
        c[i] = i32::from(levels[i]);
    }
    let f = hadamard4(&c);
    let ls = 16 * V[usize::from(qp % 6)][0];
    let s = u32::from(qp / 6);
    let mut out = [0i32; 16];
    for i in 0..16 {
        out[i] = if s >= 6 { (f[i] * ls) << (s - 6) } else { (f[i] * ls + (1 << (5 - s))) >> (6 - s) };
    }
    out
}

fn hadamard4(m: &[i32; 16]) -> [i32; 16] {
    let mut t = [0i32; 16];
    for y in 0..4 {
        let (a, b, c, d) = (m[y * 4], m[y * 4 + 1], m[y * 4 + 2], m[y * 4 + 3]);
        t[y * 4] = a + b + c + d;
        t[y * 4 + 1] = a + b - c - d;
        t[y * 4 + 2] = a - b - c + d;
        t[y * 4 + 3] = a - b + c - d;
    }
    let mut o = [0i32; 16];
    for x in 0..4 {
        let (a, b, c, d) = (t[x], t[4 + x], t[8 + x], t[12 + x]);
        o[x] = a + b + c + d;
        o[4 + x] = a + b - c - d;
        o[8 + x] = a - b - c + d;
        o[12 + x] = a - b + c - d;
    }
    o
}

/// Forward chroma DC transform (2x2) and quantisation of the four block DCs.
pub fn quant_chroma_dc(dc: &[i32; 4], qpc: u8, intra: bool) -> [i16; 4] {
    let h = hadamard2(dc);
    let qbits = 15 + u32::from(qpc / 6);
    let f = (1i32 << qbits) / if intra { 3 } else { 6 };
    let mf = MF[usize::from(qpc % 6)][0];
    let mut z = [0i16; 4];
    for i in 0..4 {
        z[i] = quant_one(h[i], mf, qbits + 1, 2 * f);
    }
    z
}

/// Decoder-side chroma DC scaling.
pub fn dequant_chroma_dc(levels: &[i16; 4], qpc: u8) -> [i32; 4] {
    let c = [i32::from(levels[0]), i32::from(levels[1]), i32::from(levels[2]), i32::from(levels[3])];
    let f = hadamard2(&c);
    let ls = 16 * V[usize::from(qpc % 6)][0];
    let s = u32::from(qpc / 6);
    let mut out = [0i32; 4];
    for i in 0..4 {
        out[i] = ((f[i] * ls) << s) >> 5;
    }
    out
}

fn hadamard2(m: &[i32; 4]) -> [i32; 4] {
    [m[0] + m[1] + m[2] + m[3], m[0] - m[1] + m[2] - m[3], m[0] + m[1] - m[2] - m[3], m[0] - m[1] - m[2] + m[3]]
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn a_flat_residual_survives_the_round_trip_at_low_qp() {
        let r = [10i16; 16];
        let w = forward4x4(&r);
        // flat 10 -> DC 160, everything else 0
        assert_eq!(w[0], 160);
        assert!(w[1..].iter().all(|v| *v == 0));
        let z = quant4x4(&w, 4, true, false);
        let back = reconstruct4x4(&z, 4, None);
        assert!(back.iter().all(|v| (i32::from(*v) - 10).abs() <= 1), "{back:?}");
    }

    #[test]
    fn a_textured_residual_comes_back_close_at_qp_zero() {
        let mut r = [0i16; 16];
        for (i, v) in r.iter_mut().enumerate() {
            *v = ((i as i16 * 37) % 41) - 20;
        }
        let z = quant4x4(&forward4x4(&r), 0, true, false);
        let back = reconstruct4x4(&z, 0, None);
        for (a, b) in r.iter().zip(back.iter()) {
            assert!((i32::from(*a) - i32::from(*b)).abs() <= 1, "{r:?} vs {back:?}");
        }
    }

    #[test]
    fn dc_transforms_round_trip_a_flat_block_set() {
        let dc = [160i32; 16];
        let z = quant_luma_dc(&dc, 10, true);
        let back = dequant_luma_dc(&z, 10);
        // every block DC comes back near 160 (value before the final 1/64 scaling is the transform DC)
        for v in back {
            assert!((v - 640).abs() < 100, "{v}");
        }
        let c = [100i32, 100, 100, 100];
        let zc = quant_chroma_dc(&c, 20, true);
        assert!(zc[0] != 0 && zc[1..].iter().all(|v| *v == 0));
    }

    #[test]
    fn chroma_qp_follows_the_standard_table() {
        assert_eq!(chroma_qp(29), 29);
        assert_eq!(chroma_qp(30), 29);
        assert_eq!(chroma_qp(37), 34);
        assert_eq!(chroma_qp(51), 39);
    }
}
