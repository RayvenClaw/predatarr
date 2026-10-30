//! Inter prediction (ITU-T H.264 §8.4): padded reference planes, quarter-sample luma and
//! eighth-sample chroma interpolation, motion vector prediction and the motion search.
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]

pub const PAD_Y: usize = 32;
pub const PAD_C: usize = 16;
/// How far (in whole luma samples) a block may reach beyond the picture edge.
pub const REACH: i32 = 24;

/// A reference plane with replicated borders, so interpolation needs no clamping.
pub struct Pad {
    data: Vec<u8>,
    stride: usize,
    pad: usize,
}

impl Pad {
    pub fn new(w: usize, h: usize, pad: usize) -> Self {
        let stride = w + 2 * pad;
        Pad { data: vec![0; stride * (h + 2 * pad)], stride, pad }
    }

    /// Copies a `w` x `h` picture (row stride `sstride`) in and replicates its edges outward.
    pub fn fill(&mut self, src: &[u8], sstride: usize, w: usize, h: usize) {
        let (stride, pad) = (self.stride, self.pad);
        for y in 0..h {
            let row = &src[y * sstride..y * sstride + w];
            let base = (y + pad) * stride;
            self.data[base + pad..base + pad + w].copy_from_slice(row);
            let (l, r) = (row[0], row[w - 1]);
            self.data[base..base + pad].fill(l);
            self.data[base + pad + w..base + stride].fill(r);
        }
        for y in 0..pad {
            let (top, bottom) = (pad * stride, (pad + h - 1) * stride);
            self.data.copy_within(top..top + stride, y * stride);
            self.data.copy_within(bottom..bottom + stride, (pad + h + y) * stride);
        }
    }

    #[inline]
    fn idx(&self, x: i32, y: i32) -> usize {
        ((y + self.pad as i32) as usize) * self.stride + (x + self.pad as i32) as usize
    }

    #[inline]
    pub fn at(&self, x: i32, y: i32) -> u8 {
        self.data[self.idx(x, y)]
    }

    #[inline]
    pub fn row(&self, x: i32, y: i32, n: usize) -> &[u8] {
        let i = self.idx(x, y);
        &self.data[i..i + n]
    }
}

#[inline]
fn clip(v: i32) -> i32 {
    v.clamp(0, 255)
}

#[inline]
fn tap6(a: i32, b: i32, c: i32, d: i32, e: i32, f: i32) -> i32 {
    a - 5 * b + 20 * c + 20 * d - 5 * e + f
}

pub fn sad16(src: &[u8; 256], cand: &[u8; 256]) -> u32 {
    src.iter().zip(cand.iter()).map(|(a, b)| u32::from(a.abs_diff(*b))).sum()
}

/// SAD of a 16x16 source block against the reference at integer position (`x`, `y`).
pub fn sad_at(src: &[u8; 256], r: &Pad, x: i32, y: i32) -> u32 {
    let mut s = 0u32;
    for row in 0..16usize {
        let rr = r.row(x, y + row as i32, 16);
        let sr = &src[row * 16..row * 16 + 16];
        s += sr.iter().zip(rr.iter()).map(|(a, b)| u32::from(a.abs_diff(*b))).sum::<u32>();
    }
    s
}

/// Copies the 16x16 block at integer position (`x`, `y`).
pub fn copy_block(r: &Pad, x: i32, y: i32, out: &mut [u8; 256]) {
    for row in 0..16usize {
        out[row * 16..row * 16 + 16].copy_from_slice(r.row(x, y + row as i32, 16));
    }
}

/// The half-sample planes around a block, from which every quarter position is composed.
/// Planes cover block coordinates -1..=16 in both directions (18 x 18).
pub struct Interp {
    g: [i32; 324],
    hb: [i32; 324],
    hv: [i32; 324],
    hj: [i32; 324],
}

const W: usize = 18;

#[inline]
fn pi(u: i32, v: i32) -> usize {
    ((v + 1) as usize) * W + (u + 1) as usize
}

impl Interp {
    /// Builds the planes for the block whose integer origin in the reference is (`x`, `y`).
    pub fn new(r: &Pad, x: i32, y: i32) -> Self {
        let mut s = Interp { g: [0; 324], hb: [0; 324], hv: [0; 324], hj: [0; 324] };
        // horizontal intermediates b1 for rows -3..=19
        let mut b1 = [[0i32; W]; 23];
        for (ri, row) in b1.iter_mut().enumerate() {
            let v = ri as i32 - 3;
            for u in -1..=16i32 {
                let p = |k: i32| i32::from(r.at(x + u + k, y + v));
                row[(u + 1) as usize] = tap6(p(-2), p(-1), p(0), p(1), p(2), p(3));
            }
        }
        for v in -1..=16i32 {
            for u in -1..=16i32 {
                let i = pi(u, v);
                s.g[i] = i32::from(r.at(x + u, y + v));
                s.hb[i] = clip((b1[(v + 3) as usize][(u + 1) as usize] + 16) >> 5);
                let q = |k: i32| i32::from(r.at(x + u, y + v + k));
                s.hv[i] = clip((tap6(q(-2), q(-1), q(0), q(1), q(2), q(3)) + 16) >> 5);
                let c = |k: i32| b1[(v + 3 + k) as usize][(u + 1) as usize];
                s.hj[i] = clip((tap6(c(-2), c(-1), c(0), c(1), c(2), c(3)) + 512) >> 10);
            }
        }
        s
    }

    /// The 16x16 prediction for the fractional position (`fx`, `fy`) (quarter samples, 0..=3) from
    /// the block whose origin is (`ox`, `oy`) (-1 or 0) relative to the planes' origin.
    pub fn block(&self, fx: i32, fy: i32, ox: i32, oy: i32, out: &mut [u8; 256]) {
        for v in 0..16i32 {
            for u in 0..16i32 {
                let (a, b) = (u + ox, v + oy);
                let g = |du: i32, dv: i32| self.g[pi(a + du, b + dv)];
                let hb = |du: i32, dv: i32| self.hb[pi(a + du, b + dv)];
                let hv = |du: i32, dv: i32| self.hv[pi(a + du, b + dv)];
                let hj = self.hj[pi(a, b)];
                let p = match (fx, fy) {
                    (0, 0) => g(0, 0),
                    (1, 0) => (g(0, 0) + hb(0, 0) + 1) >> 1,
                    (2, 0) => hb(0, 0),
                    (3, 0) => (g(1, 0) + hb(0, 0) + 1) >> 1,
                    (0, 1) => (g(0, 0) + hv(0, 0) + 1) >> 1,
                    (0, 2) => hv(0, 0),
                    (0, 3) => (g(0, 1) + hv(0, 0) + 1) >> 1,
                    (1, 1) => (hb(0, 0) + hv(0, 0) + 1) >> 1,
                    (2, 1) => (hb(0, 0) + hj + 1) >> 1,
                    (3, 1) => (hb(0, 0) + hv(1, 0) + 1) >> 1,
                    (1, 2) => (hv(0, 0) + hj + 1) >> 1,
                    (2, 2) => hj,
                    (3, 2) => (hj + hv(1, 0) + 1) >> 1,
                    (1, 3) => (hv(0, 0) + hb(0, 1) + 1) >> 1,
                    (2, 3) => (hj + hb(0, 1) + 1) >> 1,
                    _ => (hv(1, 0) + hb(0, 1) + 1) >> 1,
                };
                out[(v * 16 + u) as usize] = p as u8;
            }
        }
    }
}

/// The 16x16 luma prediction for a motion vector in quarter samples, block at (`bx`, `by`).
pub fn mc_luma(r: &Pad, bx: i32, by: i32, mvx: i32, mvy: i32, out: &mut [u8; 256]) {
    let (x, y) = (bx + (mvx >> 2), by + (mvy >> 2));
    let (fx, fy) = (mvx & 3, mvy & 3);
    if fx == 0 && fy == 0 {
        copy_block(r, x, y, out);
    } else {
        Interp::new(r, x, y).block(fx, fy, 0, 0, out);
    }
}

/// The 8x8 chroma prediction (eighth-sample bilinear), block at chroma position (`bx`, `by`).
pub fn mc_chroma(r: &Pad, bx: i32, by: i32, mvx: i32, mvy: i32, out: &mut [u8; 64]) {
    let (x, y) = (bx + (mvx >> 3), by + (mvy >> 3));
    let (fx, fy) = (mvx & 7, mvy & 7);
    for v in 0..8i32 {
        for u in 0..8i32 {
            let a = i32::from(r.at(x + u, y + v));
            let b = i32::from(r.at(x + u + 1, y + v));
            let c = i32::from(r.at(x + u, y + v + 1));
            let d = i32::from(r.at(x + u + 1, y + v + 1));
            out[(v * 8 + u) as usize] =
                (((8 - fx) * (8 - fy) * a + fx * (8 - fy) * b + (8 - fx) * fy * c + fx * fy * d + 32) >> 6) as u8;
        }
    }
}

/// A macroblock's motion as the neighbours see it.
#[derive(Clone, Copy)]
pub struct Nbr {
    pub available: bool,
    pub inter: bool,
    pub mv: (i32, i32),
}

fn median(a: i32, b: i32, c: i32) -> i32 {
    a.max(b).min(a.min(b).max(c))
}

/// Motion vector prediction for a 16x16 partition (§8.4.1.3) from the left, above and above-right
/// (or above-left) neighbours.
pub fn predict_mv(a: Nbr, b: Nbr, c: Nbr) -> (i32, i32) {
    if !b.available && !c.available && a.available {
        return a.mv;
    }
    let refs = [a, b, c].iter().filter(|n| n.available && n.inter).count();
    if refs == 1 {
        for n in [a, b, c] {
            if n.available && n.inter {
                return n.mv;
            }
        }
    }
    let mv = |n: Nbr| if n.available && n.inter { n.mv } else { (0, 0) };
    let (ma, mb, mc) = (mv(a), mv(b), mv(c));
    (median(ma.0, mb.0, mc.0), median(ma.1, mb.1, mc.1))
}

/// The motion vector of a P_Skip macroblock (§8.4.1.1).
pub fn skip_mv(a: Nbr, b: Nbr, mvp: (i32, i32)) -> (i32, i32) {
    let zero = |n: Nbr| n.available && n.inter && n.mv == (0, 0);
    if !a.available || !b.available || zero(a) || zero(b) { (0, 0) } else { mvp }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn gradient_pad() -> Pad {
        let (w, h) = (48usize, 48usize);
        let src: Vec<u8> = (0..w * h).map(|i| (((i % w) * 5 + (i / w) * 3) % 251) as u8).collect();
        let mut p = Pad::new(w, h, PAD_Y);
        p.fill(&src, w, w, h);
        p
    }

    #[test]
    fn integer_vectors_copy_and_borders_replicate() {
        let p = gradient_pad();
        let mut out = [0u8; 256];
        mc_luma(&p, 16, 16, 8, 4, &mut out); // (+2, +1) samples
        assert_eq!(out[0], p.at(18, 17));
        mc_luma(&p, 0, 0, -40, -40, &mut out); // far outside: the corner sample
        assert_eq!(out[0], p.at(0, 0));
        assert_eq!(p.at(-20, -20), p.at(0, 0));
    }

    #[test]
    fn half_sample_positions_of_a_linear_ramp_are_the_midpoints() {
        let (w, h) = (48usize, 48usize);
        let src: Vec<u8> = (0..w * h).map(|i| (10 + (i % w) * 4) as u8).collect();
        let mut p = Pad::new(w, h, PAD_Y);
        p.fill(&src, w, w, h);
        let mut out = [0u8; 256];
        mc_luma(&p, 16, 16, 2, 0, &mut out); // half sample right
        assert_eq!(out[0], 10 + 16 * 4 + 2);
        mc_luma(&p, 16, 16, 1, 0, &mut out); // quarter right
        assert_eq!(out[0], ((10 + 16 * 4) + (10 + 16 * 4 + 2) + 1) as u8 >> 1);
    }

    #[test]
    fn the_quarter_sample_planes_agree_with_the_direct_vector_path() {
        let p = gradient_pad();
        let it = Interp::new(&p, 16, 16);
        for fy in 0..4 {
            for fx in 0..4 {
                let (mut a, mut b) = ([0u8; 256], [0u8; 256]);
                it.block(fx, fy, 0, 0, &mut a);
                mc_luma(&p, 16, 16, fx, fy, &mut b);
                assert_eq!(a, b);
                // and with a block origin one sample up-left
                let mut c = [0u8; 256];
                it.block(fx, fy, -1, -1, &mut c);
                mc_luma(&p, 16, 16, fx - 4, fy - 4, &mut b);
                assert_eq!(c, b, "{fx} {fy}");
            }
        }
    }

    #[test]
    fn mv_prediction_follows_the_standard_rules() {
        let n = |av, inter, mv| Nbr { available: av, inter, mv };
        // only the left is there: take it
        assert_eq!(predict_mv(n(true, true, (4, 8)), n(false, false, (0, 0)), n(false, false, (0, 0))), (4, 8));
        // exactly one inter neighbour: take it
        assert_eq!(predict_mv(n(true, false, (0, 0)), n(true, true, (12, -4)), n(true, false, (0, 0))), (12, -4));
        // median of three
        assert_eq!(predict_mv(n(true, true, (1, 9)), n(true, true, (5, 2)), n(true, true, (3, 4))), (3, 4));
        assert_eq!(skip_mv(n(true, true, (0, 0)), n(true, true, (5, 5)), (4, 4)), (0, 0));
        assert_eq!(skip_mv(n(true, true, (1, 0)), n(true, true, (5, 5)), (4, 4)), (4, 4));
        assert_eq!(skip_mv(n(false, false, (0, 0)), n(true, true, (5, 5)), (4, 4)), (0, 0));
    }
}
