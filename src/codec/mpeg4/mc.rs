//! Motion compensation: pictures are padded by repeating their edge pixels (any coordinate is
//! clamped into the plane), half-pel prediction by bilinear interpolation and quarter-pel
//! prediction by the 8-tap filter of ISO/IEC 14496-2 with its mirrored edges. The rounding follows
//! the standard's `rounding_control` (`no_rnd`).

/// One 8-bit plane of a picture; `w` and `h` are the macroblock-aligned size.
#[derive(Clone)]
pub struct Plane {
    pub w: usize,
    pub h: usize,
    pub data: Vec<u8>,
}

impl Plane {
    pub fn new(w: usize, h: usize, fill: u8) -> Plane {
        Plane { w, h, data: vec![fill; w.saturating_mul(h)] }
    }

    #[inline]
    pub fn at(&self, x: i32, y: i32) -> u8 {
        let xc = x.clamp(0, self.w as i32 - 1) as usize;
        let yc = y.clamp(0, self.h as i32 - 1) as usize;
        self.data.get(yc * self.w + xc).copied().unwrap_or(0)
    }

    /// The `w` x `h` window at (`x0`, `y0`), edge pixels repeated, row-major into `out`.
    pub fn window(&self, x0: i32, y0: i32, w: usize, h: usize, out: &mut [u8]) {
        let inside = x0 >= 0
            && y0 >= 0
            && (x0 as usize).saturating_add(w) <= self.w
            && (y0 as usize).saturating_add(h) <= self.h;
        for r in 0..h {
            let Some(dst) = out.get_mut(r * w..(r + 1) * w) else { return };
            if inside {
                let start = (y0 as usize + r) * self.w + x0 as usize;
                if let Some(src) = self.data.get(start..start + w) {
                    dst.copy_from_slice(src);
                    continue;
                }
            }
            for (c, d) in dst.iter_mut().enumerate() {
                *d = self.at(x0 + c as i32, y0 + r as i32);
            }
        }
    }
}

/// Where a block is read from: the whole-pel position and the fractional part (half pels 0..=1 for
/// [`hpel`], quarter pels 0..=3 for [`qpel`]).
#[derive(Clone, Copy)]
pub struct Pos {
    pub x: i32,
    pub y: i32,
    pub fx: u8,
    pub fy: u8,
}

impl Pos {
    pub const fn new(x: i32, y: i32, fx: u8, fy: u8) -> Pos {
        Pos { x, y, fx, fy }
    }
}

const MAX_WIN: usize = 17 * 17;

/// Half-pel prediction of an `n` x `n` block (n = 8 or 16) from the full-pel position (`x`, `y`)
/// plus `fx`, `fy` in {0, 1} half pels. `out` is `n * n` bytes.
pub fn hpel(p: &Plane, pos: Pos, n: usize, no_rnd: bool, out: &mut [u8]) {
    let Pos { x, y, fx, fy } = pos;
    let s = n + 1;
    let mut win = [0u8; MAX_WIN];
    p.window(x, y, s, s, &mut win);
    let rnd = i32::from(!no_rnd);
    for r in 0..n {
        for c in 0..n {
            let g = |dr: usize, dc: usize| i32::from(win.get((r + dr) * s + c + dc).copied().unwrap_or(0));
            let v = match (fx, fy) {
                (0, 0) => g(0, 0),
                (1, 0) => (g(0, 0) + g(0, 1) + rnd) >> 1,
                (0, _) => (g(0, 0) + g(1, 0) + rnd) >> 1,
                _ => (g(0, 0) + g(0, 1) + g(1, 0) + g(1, 1) + 1 + rnd) >> 2,
            };
            if let Some(o) = out.get_mut(r * n + c) {
                *o = v as u8;
            }
        }
    }
}

/// The 8-tap half-sample filter on `n + 1` samples with the edges mirrored; output `i` lies
/// between sample `i` and sample `i + 1`.
#[inline]
fn lowpass8(s: &[i32; 17], n: usize, i: usize, rnd_add: i32) -> u8 {
    let m = |j: i32| -> i32 {
        let j = if j < 0 {
            -j - 1
        } else if j > n as i32 {
            2 * n as i32 + 1 - j
        } else {
            j
        };
        s.get(j as usize).copied().unwrap_or(0)
    };
    let i = i as i32;
    let v = 20 * (m(i) + m(i + 1)) - 6 * (m(i - 1) + m(i + 2)) + 3 * (m(i - 2) + m(i + 3)) - (m(i - 3) + m(i + 4));
    ((v + rnd_add) >> 5).clamp(0, 255) as u8
}

/// Horizontal filter of `rows` rows of a window with stride `s` (= n + 1) -> `rows` x `n`.
fn h_lowpass(win: &[u8], s: usize, n: usize, rows: usize, rnd_add: i32, out: &mut [u8]) {
    for r in 0..rows {
        let mut row = [0i32; 17];
        for (c, v) in row.iter_mut().enumerate().take(s) {
            *v = i32::from(win.get(r * s + c).copied().unwrap_or(0));
        }
        for c in 0..n {
            if let Some(o) = out.get_mut(r * n + c) {
                *o = lowpass8(&row, n, c, rnd_add);
            }
        }
    }
}

/// Vertical filter of a (n + 1)-row block with stride `stride` -> n x n.
fn v_lowpass(src: &[u8], stride: usize, n: usize, rnd_add: i32, out: &mut [u8]) {
    for c in 0..n {
        let mut col = [0i32; 17];
        for (r, v) in col.iter_mut().enumerate().take(n + 1) {
            *v = i32::from(src.get(r * stride + c).copied().unwrap_or(0));
        }
        for r in 0..n {
            if let Some(o) = out.get_mut(r * n + c) {
                *o = lowpass8(&col, n, r, rnd_add);
            }
        }
    }
}

#[inline]
fn l2(a: u8, b: u8, no_rnd: bool) -> u8 {
    ((i32::from(a) + i32::from(b) + i32::from(!no_rnd)) >> 1) as u8
}

/// Quarter-pel prediction of an `n` x `n` block from the full-pel position (`x`, `y`) plus
/// `fx`, `fy` in 0..=3 quarter pels. `out` is `n * n` bytes.
pub fn qpel(p: &Plane, pos: Pos, n: usize, no_rnd: bool, out: &mut [u8]) {
    let Pos { x, y, fx, fy } = pos;
    let s = n + 1;
    let mut full = [0u8; MAX_WIN];
    p.window(x, y, s, s, &mut full);
    let rnd_add = if no_rnd { 15 } else { 16 };
    let at = |a: &[u8], stride: usize, r: usize, c: usize| a.get(r * stride + c).copied().unwrap_or(0);
    // h(rows) = the horizontal half-pel samples of the first `rows` rows of the window
    let mut half_h = [0u8; MAX_WIN];
    let mut half_hv = [0u8; 16 * 16];
    let mut tmp = [0u8; 16 * 16];
    let dst = |o: &mut [u8], r: usize, c: usize, v: u8| {
        if let Some(d) = o.get_mut(r * n + c) {
            *d = v;
        }
    };
    match (fx, fy) {
        (0, 0) => {
            for r in 0..n {
                for c in 0..n {
                    dst(out, r, c, at(&full, s, r, c));
                }
            }
        }
        (1..=3, 0) => {
            h_lowpass(&full, s, n, n, rnd_add, &mut tmp);
            for r in 0..n {
                for c in 0..n {
                    let h = at(&tmp, n, r, c);
                    let v = match fx {
                        1 => l2(at(&full, s, r, c), h, no_rnd),
                        2 => h,
                        _ => l2(at(&full, s, r, c + 1), h, no_rnd),
                    };
                    dst(out, r, c, v);
                }
            }
        }
        (0, 1..=3) => {
            v_lowpass(&full, s, n, rnd_add, &mut tmp);
            for r in 0..n {
                for c in 0..n {
                    let v0 = at(&tmp, n, r, c);
                    let v = match fy {
                        1 => l2(at(&full, s, r, c), v0, no_rnd),
                        2 => v0,
                        _ => l2(at(&full, s, r + 1, c), v0, no_rnd),
                    };
                    dst(out, r, c, v);
                }
            }
        }
        _ => {
            // Diagonal and centre positions: horizontal half pels of all n + 1 rows, optionally
            // averaged with the full pels they sit next to, then the vertical filter over those.
            h_lowpass(&full, s, n, s, rnd_add, &mut half_h);
            if fx != 2 {
                // columns 0 for fx = 1, columns 1 for fx = 3
                let shift = usize::from(fx == 3);
                for r in 0..s {
                    for c in 0..n {
                        let h = at(&half_h, n, r, c);
                        let g = at(&full, s, r, c + shift);
                        if let Some(d) = half_h.get_mut(r * n + c) {
                            *d = l2(h, g, no_rnd);
                        }
                    }
                }
            }
            match (fx, fy) {
                // the centre column: vertical half pel on the plain horizontal half pels
                (2, 2) => v_lowpass(&half_h, n, n, rnd_add, out),
                (2, _) => {
                    v_lowpass(&half_h, n, n, rnd_add, &mut half_hv);
                    let shift = usize::from(fy == 3);
                    for r in 0..n {
                        for c in 0..n {
                            dst(out, r, c, l2(at(&half_h, n, r + shift, c), at(&half_hv, n, r, c), no_rnd));
                        }
                    }
                }
                (_, 2) => {
                    // fx in {1, 3}: filter vertically the averaged samples, no final average
                    v_lowpass(&half_h, n, n, rnd_add, out);
                }
                _ => {
                    v_lowpass(&half_h, n, n, rnd_add, &mut half_hv);
                    let shift = usize::from(fy == 3);
                    for r in 0..n {
                        for c in 0..n {
                            dst(out, r, c, l2(at(&half_h, n, r + shift, c), at(&half_hv, n, r, c), no_rnd));
                        }
                    }
                }
            }
        }
    }
}

/// Writes `pred` (n x n) into the plane at (`x`, `y`): replacing (`avg` false) or averaging with what
/// is there (bidirectional prediction: `(old + new + 1) >> 1`).
pub fn store(dst: &mut Plane, x: usize, y: usize, n: usize, pred: &[u8], avg: bool) {
    for r in 0..n {
        let start = (y + r) * dst.w + x;
        let Some(row) = dst.data.get_mut(start..start + n) else { return };
        let Some(src) = pred.get(r * n..(r + 1) * n) else { return };
        if avg {
            for (d, s) in row.iter_mut().zip(src) {
                *d = ((u16::from(*d) + u16::from(*s) + 1) >> 1) as u8;
            }
        } else {
            row.copy_from_slice(src);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    fn gradient(w: usize, h: usize) -> Plane {
        let mut p = Plane::new(w, h, 0);
        for y in 0..h {
            for x in 0..w {
                p.data[y * w + x] = ((x * 7 + y * 13 + (x * y) % 11) % 256) as u8;
            }
        }
        p
    }

    #[test]
    fn whole_pel_positions_copy_and_the_edges_repeat() {
        let p = gradient(32, 32);
        let mut out = [0u8; 64];
        hpel(&p, Pos::new(8, 8, 0, 0), 8, false, &mut out);
        assert_eq!(out[0], p.at(8, 8));
        assert_eq!(out[63], p.at(15, 15));
        // far outside: every pixel is the corner pixel
        hpel(&p, Pos::new(-50, -50, 0, 0), 8, false, &mut out);
        assert!(out.iter().all(|v| *v == p.at(0, 0)));
        qpel(&p, Pos::new(100, 100, 3, 1), 8, false, &mut out);
        assert!(out.iter().all(|v| *v == p.at(31, 31)), "a flat area stays flat under the filter");
    }

    #[test]
    fn half_pel_rounding_follows_the_rounding_control() {
        let mut p = Plane::new(16, 16, 0);
        p.data[0] = 1;
        p.data[1] = 2;
        let mut out = [0u8; 64];
        hpel(&p, Pos::new(0, 0, 1, 0), 8, false, &mut out);
        assert_eq!(out[0], 2); // (1 + 2 + 1) >> 1
        hpel(&p, Pos::new(0, 0, 1, 0), 8, true, &mut out);
        assert_eq!(out[0], 1); // (1 + 2) >> 1
    }

    #[test]
    fn the_quarter_pel_filter_is_the_standards_on_a_ramp() {
        // On a linear ramp the 8-tap filter is exact: the sample between x and x+1 is x + 0.5.
        let mut p = Plane::new(32, 32, 0);
        for y in 0..32 {
            for x in 0..32 {
                p.data[y * 32 + x] = (x * 4) as u8;
            }
        }
        let mut out = [0u8; 64];
        qpel(&p, Pos::new(8, 8, 2, 0), 8, false, &mut out);
        assert_eq!(out[0], 8 * 4 + 2);
        qpel(&p, Pos::new(8, 8, 1, 0), 8, false, &mut out);
        assert_eq!(out[0], 33); // the full pel (32) and the half pel (34) averaged, rounded up
    }

    #[test]
    fn averaging_stores_round_up() {
        let mut d = Plane::new(8, 8, 10);
        store(&mut d, 0, 0, 8, &[11u8; 64], true);
        assert_eq!(d.data[0], 11);
        store(&mut d, 0, 0, 8, &[20u8; 64], false);
        assert_eq!(d.data[0], 20);
    }
}
