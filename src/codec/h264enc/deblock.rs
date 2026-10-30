//! The in-loop deblocking filter (ITU-T H.264 §8.7) for a frame of 16x16 macroblocks, one slice,
//! filter offsets 0, 4:2:0.
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]

const ALPHA: [u8; 52] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 4, 5, 6, 7, 8, 9, 10, 12, 13, 15, 17, 20, 22, 25, 28, 32, 36,
    40, 45, 50, 56, 63, 71, 80, 90, 101, 113, 127, 144, 162, 182, 203, 226, 255, 255,
];
const BETA: [u8; 52] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11,
    11, 12, 12, 13, 13, 14, 14, 15, 15, 16, 16, 17, 17, 18, 18,
];
/// tc0 for bS 1, 2, 3 per indexA.
const TC0: [[u8; 3]; 52] = [
    [0, 0, 0],
    [0, 0, 0],
    [0, 0, 0],
    [0, 0, 0],
    [0, 0, 0],
    [0, 0, 0],
    [0, 0, 0],
    [0, 0, 0],
    [0, 0, 0],
    [0, 0, 0],
    [0, 0, 0],
    [0, 0, 0],
    [0, 0, 0],
    [0, 0, 0],
    [0, 0, 0],
    [0, 0, 0],
    [0, 0, 0],
    [0, 0, 1],
    [0, 0, 1],
    [0, 0, 1],
    [0, 0, 1],
    [0, 1, 1],
    [0, 1, 1],
    [1, 1, 1],
    [1, 1, 1],
    [1, 1, 1],
    [1, 1, 1],
    [1, 1, 2],
    [1, 1, 2],
    [1, 1, 2],
    [1, 1, 2],
    [1, 2, 3],
    [1, 2, 3],
    [2, 2, 3],
    [2, 2, 4],
    [2, 3, 4],
    [2, 3, 4],
    [3, 3, 5],
    [3, 4, 6],
    [3, 4, 6],
    [4, 5, 7],
    [4, 5, 8],
    [4, 6, 9],
    [5, 7, 10],
    [6, 8, 11],
    [6, 8, 13],
    [7, 10, 14],
    [8, 11, 16],
    [9, 12, 18],
    [10, 13, 20],
    [11, 15, 23],
    [13, 17, 25],
];

/// One picture's planes (macroblock-aligned, no padding between rows beyond the width).
pub struct Planes {
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
    pub ystride: usize,
    pub cstride: usize,
}

/// What the filter needs to know about each macroblock.
pub struct MbInfo<'a> {
    pub mbw: usize,
    pub mbh: usize,
    pub intra: &'a [bool],
    pub mv: &'a [(i16, i16)],
    /// Non-zero coefficient count per 4x4 luma block, raster over the whole picture.
    pub nnz: &'a [u8],
}

/// Filters the whole picture in macroblock order (vertical edges, then horizontal edges).
pub fn deblock(pic: &mut Planes, info: &MbInfo, qp: u8, qpc: u8) {
    let w4 = info.mbw * 4;
    for mby in 0..info.mbh {
        for mbx in 0..info.mbw {
            let mb = mby * info.mbw + mbx;
            // Vertical edges (filtering across x), then horizontal edges.
            for dir in 0..2 {
                let mut bs = [[0u8; 4]; 4]; // [edge][position along the edge in 4x4 units]
                for (e, row) in bs.iter_mut().enumerate() {
                    if (dir == 0 && e == 0 && mbx == 0) || (dir == 1 && e == 0 && mby == 0) {
                        continue;
                    }
                    for (k, slot) in row.iter_mut().enumerate() {
                        let (qx, qy) = if dir == 0 { (mbx * 4 + e, mby * 4 + k) } else { (mbx * 4 + k, mby * 4 + e) };
                        let (px, py) = if dir == 0 { (qx - 1, qy) } else { (qx, qy - 1) };
                        let mbq = (qy / 4) * info.mbw + qx / 4;
                        let mbp = (py / 4) * info.mbw + px / 4;
                        *slot = if info.intra[mbq] || info.intra[mbp] {
                            if e == 0 { 4 } else { 3 }
                        } else if info.nnz[qy * w4 + qx] > 0 || info.nnz[py * w4 + px] > 0 {
                            2
                        } else {
                            let (a, b) = (info.mv[mbq], info.mv[mbp]);
                            u8::from(
                                (i32::from(a.0) - i32::from(b.0)).abs() >= 4
                                    || (i32::from(a.1) - i32::from(b.1)).abs() >= 4,
                            )
                        };
                    }
                }
                filter_luma(pic, mbx, mby, dir, &bs, qp);
                filter_chroma(pic, mbx, mby, dir, &bs, qpc);
            }
            let _ = mb;
        }
    }
}

fn filter_luma(pic: &mut Planes, mbx: usize, mby: usize, dir: usize, bs: &[[u8; 4]; 4], qp: u8) {
    let idx = usize::from(qp.min(51));
    let (alpha, beta) = (i32::from(ALPHA[idx]), i32::from(BETA[idx]));
    if alpha == 0 {
        return;
    }
    let stride = pic.ystride;
    let (step_across, step_along) = if dir == 0 { (1usize, stride) } else { (stride, 1usize) };
    for (e, row) in bs.iter().enumerate() {
        for (k, &s) in row.iter().enumerate() {
            if s == 0 {
                continue;
            }
            for i in 0..4 {
                let (x, y) = if dir == 0 {
                    (mbx * 16 + e * 4, mby * 16 + k * 4 + i)
                } else {
                    (mbx * 16 + k * 4 + i, mby * 16 + e * 4)
                };
                let q0 = y * stride + x;
                let tc0 = if s < 4 { i32::from(TC0[idx][usize::from(s) - 1]) } else { 0 };
                filter_line(&mut pic.y, q0, step_across, s, alpha, beta, tc0, true);
                let _ = step_along;
            }
        }
    }
}

fn filter_chroma(pic: &mut Planes, mbx: usize, mby: usize, dir: usize, bs: &[[u8; 4]; 4], qpc: u8) {
    let idx = usize::from(qpc.min(51));
    let (alpha, beta) = (i32::from(ALPHA[idx]), i32::from(BETA[idx]));
    if alpha == 0 {
        return;
    }
    let stride = pic.cstride;
    let step_across = if dir == 0 { 1 } else { stride };
    // Chroma edges: 0 and 4 (samples), i.e. luma edges 0 and 2; 8 lines along the edge, line l uses
    // the bS of the luma 4x4 block l / 2.
    for ce in 0..2usize {
        let e = ce * 2;
        for l in 0..8usize {
            let s = bs[e][l / 2];
            if s == 0 {
                continue;
            }
            let (x, y) = if dir == 0 { (mbx * 8 + ce * 4, mby * 8 + l) } else { (mbx * 8 + l, mby * 8 + ce * 4) };
            let q0 = y * stride + x;
            let tc0 = if s < 4 { i32::from(TC0[idx][usize::from(s) - 1]) } else { 0 };
            filter_line(&mut pic.u, q0, step_across, s, alpha, beta, tc0, false);
            filter_line(&mut pic.v, q0, step_across, s, alpha, beta, tc0, false);
        }
    }
}

/// Filters one line of samples across an edge; `q0` is the index of the first sample after the edge.
#[allow(clippy::too_many_arguments)]
fn filter_line(buf: &mut [u8], q0i: usize, step: usize, bs: u8, alpha: i32, beta: i32, tc0: i32, luma: bool) {
    let p = |buf: &[u8], n: usize| i32::from(buf[q0i - (n + 1) * step]);
    let q = |buf: &[u8], n: usize| i32::from(buf[q0i + n * step]);
    let (p0, p1, q0, q1) = (p(buf, 0), p(buf, 1), q(buf, 0), q(buf, 1));
    if (p0 - q0).abs() >= alpha || (p1 - p0).abs() >= beta || (q1 - q0).abs() >= beta {
        return;
    }
    if bs < 4 {
        let (mut tc, mut ap_ok, mut aq_ok) = (tc0 + 1, false, false);
        let (p2, q2) = if luma { (p(buf, 2), q(buf, 2)) } else { (0, 0) };
        if luma {
            ap_ok = (p2 - p0).abs() < beta;
            aq_ok = (q2 - q0).abs() < beta;
            tc = tc0 + i32::from(ap_ok) + i32::from(aq_ok);
        }
        let delta = ((((q0 - p0) << 2) + (p1 - q1) + 4) >> 3).clamp(-tc, tc);
        buf[q0i - step] = (p0 + delta).clamp(0, 255) as u8;
        buf[q0i] = (q0 - delta).clamp(0, 255) as u8;
        if luma {
            if ap_ok {
                buf[q0i - 2 * step] = (p1 + ((p2 + ((p0 + q0 + 1) >> 1) - (p1 << 1)) >> 1).clamp(-tc0, tc0)) as u8;
            }
            if aq_ok {
                buf[q0i + step] = (q1 + ((q2 + ((p0 + q0 + 1) >> 1) - (q1 << 1)) >> 1).clamp(-tc0, tc0)) as u8;
            }
        }
    } else if luma {
        let (p2, p3, q2, q3) = (p(buf, 2), p(buf, 3), q(buf, 2), q(buf, 3));
        let small = (p0 - q0).abs() < ((alpha >> 2) + 2);
        if small && (p2 - p0).abs() < beta {
            buf[q0i - step] = ((p2 + 2 * p1 + 2 * p0 + 2 * q0 + q1 + 4) >> 3) as u8;
            buf[q0i - 2 * step] = ((p2 + p1 + p0 + q0 + 2) >> 2) as u8;
            buf[q0i - 3 * step] = ((2 * p3 + 3 * p2 + p1 + p0 + q0 + 4) >> 3) as u8;
        } else {
            buf[q0i - step] = ((2 * p1 + p0 + q1 + 2) >> 2) as u8;
        }
        if small && (q2 - q0).abs() < beta {
            buf[q0i] = ((p1 + 2 * p0 + 2 * q0 + 2 * q1 + q2 + 4) >> 3) as u8;
            buf[q0i + step] = ((p0 + q0 + q1 + q2 + 2) >> 2) as u8;
            buf[q0i + 2 * step] = ((2 * q3 + 3 * q2 + q1 + q0 + p0 + 4) >> 3) as u8;
        } else {
            buf[q0i] = ((2 * q1 + q0 + p1 + 2) >> 2) as u8;
        }
    } else {
        buf[q0i - step] = ((2 * p1 + p0 + q1 + 2) >> 2) as u8;
        buf[q0i] = ((2 * q1 + q0 + p1 + 2) >> 2) as u8;
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn the_tables_have_the_documented_anchor_values() {
        assert_eq!((ALPHA[16], ALPHA[51], BETA[16], BETA[51]), (4, 255, 2, 18));
        assert_eq!(TC0[17], [0, 0, 1]);
        assert_eq!(TC0[51], [13, 17, 25]);
        assert!(ALPHA.windows(2).all(|w| w[0] <= w[1]) && BETA.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn a_small_step_across_an_intra_edge_is_smoothed_and_a_big_one_is_kept() {
        let mut pic =
            Planes { y: vec![100; 32 * 16], u: vec![128; 16 * 8], v: vec![128; 16 * 8], ystride: 32, cstride: 16 };
        for y in 0..16 {
            for x in 16..32 {
                pic.y[y * 32 + x] = 108;
            }
        }
        let intra = [true, true];
        let mv = [(0, 0), (0, 0)];
        let nnz = [0u8; 32];
        let info = MbInfo { mbw: 2, mbh: 1, intra: &intra, mv: &mv, nnz: &nnz };
        deblock(&mut pic, &info, 30, 29);
        // the step at x = 16 is spread over both sides
        assert!(pic.y[15] > 100 && pic.y[16] < 108, "{} {}", pic.y[15], pic.y[16]);
        // a huge step stays
        let mut pic2 =
            Planes { y: vec![0; 32 * 16], u: vec![128; 16 * 8], v: vec![128; 16 * 8], ystride: 32, cstride: 16 };
        for y in 0..16 {
            for x in 16..32 {
                pic2.y[y * 32 + x] = 200;
            }
        }
        deblock(&mut pic2, &info, 30, 29);
        assert_eq!((pic2.y[15], pic2.y[16]), (0, 200));
    }
}
