//! Intra prediction (ITU-T H.264 §8.3): Intra4x4 (nine modes), Intra16x16 (four modes) and chroma
//! (four modes), computed from the neighbouring reconstructed samples.
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]

#[inline]
fn clip(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// Neighbours of a 4x4 block.
pub struct Nb4 {
    /// p[0..8, -1]: four above, four above-right (substituted when unavailable).
    pub top: [u8; 8],
    pub left: [u8; 4],
    pub corner: u8,
    pub has_top: bool,
    pub has_left: bool,
}

impl Nb4 {
    fn t(&self, i: i32) -> i32 {
        if i < 0 { i32::from(self.corner) } else { i32::from(self.top[i as usize]) }
    }
    fn l(&self, j: i32) -> i32 {
        if j < 0 { i32::from(self.corner) } else { i32::from(self.left[j as usize]) }
    }
    /// Whether `mode` may be used with the neighbours available.
    pub fn allows(&self, mode: u8) -> bool {
        match mode {
            0 | 3 | 7 => self.has_top,
            1 | 8 => self.has_left,
            2 => true,
            _ => self.has_top && self.has_left,
        }
    }
}

/// Intra4x4 prediction in `mode` (0 vertical .. 8 horizontal-up); the caller checks `allows`.
pub fn pred4x4(mode: u8, nb: &Nb4, out: &mut [u8; 16]) {
    for y in 0..4i32 {
        for x in 0..4i32 {
            let v = match mode {
                0 => nb.t(x),
                1 => nb.l(y),
                2 => {
                    let st: i32 = (0..4).map(|i| nb.t(i)).sum();
                    let sl: i32 = (0..4).map(|i| nb.l(i)).sum();
                    match (nb.has_top, nb.has_left) {
                        (true, true) => (st + sl + 4) >> 3,
                        (false, true) => (sl + 2) >> 2,
                        (true, false) => (st + 2) >> 2,
                        _ => 128,
                    }
                }
                3 => {
                    if x == 3 && y == 3 {
                        (nb.t(6) + 3 * nb.t(7) + 2) >> 2
                    } else {
                        (nb.t(x + y) + 2 * nb.t(x + y + 1) + nb.t(x + y + 2) + 2) >> 2
                    }
                }
                4 => {
                    if x > y {
                        (nb.t(x - y - 2) + 2 * nb.t(x - y - 1) + nb.t(x - y) + 2) >> 2
                    } else if x < y {
                        (nb.l(y - x - 2) + 2 * nb.l(y - x - 1) + nb.l(y - x) + 2) >> 2
                    } else {
                        (nb.t(0) + 2 * nb.t(-1) + nb.l(0) + 2) >> 2
                    }
                }
                5 => {
                    let z = 2 * x - y;
                    if z >= 0 && z % 2 == 0 {
                        (nb.t(x - (y >> 1) - 1) + nb.t(x - (y >> 1)) + 1) >> 1
                    } else if z >= 0 {
                        (nb.t(x - (y >> 1) - 2) + 2 * nb.t(x - (y >> 1) - 1) + nb.t(x - (y >> 1)) + 2) >> 2
                    } else if z == -1 {
                        (nb.l(0) + 2 * nb.l(-1) + nb.t(0) + 2) >> 2
                    } else {
                        (nb.l(y - 1) + 2 * nb.l(y - 2) + nb.l(y - 3) + 2) >> 2
                    }
                }
                6 => {
                    let z = 2 * y - x;
                    if z >= 0 && z % 2 == 0 {
                        (nb.l(y - (x >> 1) - 1) + nb.l(y - (x >> 1)) + 1) >> 1
                    } else if z >= 0 {
                        (nb.l(y - (x >> 1) - 2) + 2 * nb.l(y - (x >> 1) - 1) + nb.l(y - (x >> 1)) + 2) >> 2
                    } else if z == -1 {
                        (nb.l(0) + 2 * nb.l(-1) + nb.t(0) + 2) >> 2
                    } else {
                        (nb.t(x - 1) + 2 * nb.t(x - 2) + nb.t(x - 3) + 2) >> 2
                    }
                }
                7 => {
                    if y % 2 == 0 {
                        (nb.t(x + (y >> 1)) + nb.t(x + (y >> 1) + 1) + 1) >> 1
                    } else {
                        (nb.t(x + (y >> 1)) + 2 * nb.t(x + (y >> 1) + 1) + nb.t(x + (y >> 1) + 2) + 2) >> 2
                    }
                }
                _ => {
                    let z = x + 2 * y;
                    if z > 5 {
                        nb.l(3)
                    } else if z == 5 {
                        (nb.l(2) + 3 * nb.l(3) + 2) >> 2
                    } else if z % 2 == 0 {
                        (nb.l(y + (x >> 1)) + nb.l(y + (x >> 1) + 1) + 1) >> 1
                    } else {
                        (nb.l(y + (x >> 1)) + 2 * nb.l(y + (x >> 1) + 1) + nb.l(y + (x >> 1) + 2) + 2) >> 2
                    }
                }
            };
            out[(y * 4 + x) as usize] = v as u8;
        }
    }
}

/// Neighbours of a square block of `N` samples (16 for Intra16x16, 8 for chroma).
pub struct NbBlock<const N: usize> {
    pub top: [u8; N],
    pub left: [u8; N],
    pub corner: u8,
    pub has_top: bool,
    pub has_left: bool,
}

impl<const N: usize> NbBlock<N> {
    /// Whether `mode` may be used. Intra16x16 modes: 0 vertical, 1 horizontal, 2 DC, 3 plane;
    /// chroma modes: 0 DC, 1 horizontal, 2 vertical, 3 plane.
    pub fn allows(&self, mode: u8, chroma: bool) -> bool {
        let m = if chroma { [2, 1, 0, 3][usize::from(mode.min(3))] } else { mode };
        match m {
            0 => self.has_top,
            1 => self.has_left,
            2 => true,
            _ => self.has_top && self.has_left,
        }
    }
}

/// Intra16x16 prediction (modes 0 vertical, 1 horizontal, 2 DC, 3 plane) into a 16x16 block.
pub fn pred16(mode: u8, nb: &NbBlock<16>, out: &mut [u8; 256]) {
    match mode {
        0 => {
            for y in 0..16 {
                out[y * 16..y * 16 + 16].copy_from_slice(&nb.top);
            }
        }
        1 => {
            for y in 0..16 {
                out[y * 16..y * 16 + 16].fill(nb.left[y]);
            }
        }
        2 => {
            let st: i32 = nb.top.iter().map(|v| i32::from(*v)).sum();
            let sl: i32 = nb.left.iter().map(|v| i32::from(*v)).sum();
            let dc = match (nb.has_top, nb.has_left) {
                (true, true) => (st + sl + 16) >> 5,
                (false, true) => (sl + 8) >> 4,
                (true, false) => (st + 8) >> 4,
                _ => 128,
            };
            out.fill(dc as u8);
        }
        _ => plane(nb, out, 16, 5, 7),
    }
}

/// Chroma prediction (modes 0 DC, 1 horizontal, 2 vertical, 3 plane) into an 8x8 block.
pub fn pred_chroma(mode: u8, nb: &NbBlock<8>, out: &mut [u8; 64]) {
    match mode {
        0 => {
            for by in 0..2usize {
                for bx in 0..2usize {
                    let st: i32 = nb.top[bx * 4..bx * 4 + 4].iter().map(|v| i32::from(*v)).sum();
                    let sl: i32 = nb.left[by * 4..by * 4 + 4].iter().map(|v| i32::from(*v)).sum();
                    let dc = if (bx == 0 && by == 0) || (bx == 1 && by == 1) {
                        match (nb.has_top, nb.has_left) {
                            (true, true) => (st + sl + 4) >> 3,
                            (false, true) => (sl + 2) >> 2,
                            (true, false) => (st + 2) >> 2,
                            _ => 128,
                        }
                    } else if bx == 1 {
                        // above-right block: prefers the top samples
                        if nb.has_top {
                            (st + 2) >> 2
                        } else if nb.has_left {
                            (sl + 2) >> 2
                        } else {
                            128
                        }
                    } else if nb.has_left {
                        // below-left block: prefers the left samples
                        (sl + 2) >> 2
                    } else if nb.has_top {
                        (st + 2) >> 2
                    } else {
                        128
                    };
                    for y in 0..4 {
                        for x in 0..4 {
                            out[(by * 4 + y) * 8 + bx * 4 + x] = dc as u8;
                        }
                    }
                }
            }
        }
        1 => {
            for y in 0..8 {
                out[y * 8..y * 8 + 8].fill(nb.left[y]);
            }
        }
        2 => {
            for y in 0..8 {
                out[y * 8..y * 8 + 8].copy_from_slice(&nb.top);
            }
        }
        _ => plane(nb, out, 8, 34, 3),
    }
}

/// The plane predictor shared by Intra16x16 (`mul` 5, centre 7) and chroma (`mul` 34, centre 3).
fn plane<const N: usize>(nb: &NbBlock<N>, out: &mut [u8], n: usize, mul: i32, c: i32) {
    let top = |i: i32| if i < 0 { i32::from(nb.corner) } else { i32::from(nb.top[i as usize]) };
    let left = |i: i32| if i < 0 { i32::from(nb.corner) } else { i32::from(nb.left[i as usize]) };
    let half = (n / 2) as i32;
    let mut h = 0;
    let mut v = 0;
    for i in 0..half {
        h += (i + 1) * (top(half + i) - top(half - 2 - i));
        v += (i + 1) * (left(half + i) - left(half - 2 - i));
    }
    let a = 16 * (i32::from(nb.left[n - 1]) + i32::from(nb.top[n - 1]));
    let b = (mul * h + 32) >> 6;
    let cc = (mul * v + 32) >> 6;
    for y in 0..n {
        for x in 0..n {
            out[y * n + x] = clip((a + b * (x as i32 - c) + cc * (y as i32 - c) + 16) >> 5);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn dc_and_directional_modes_have_the_obvious_values() {
        let nb =
            Nb4 { top: [10, 20, 30, 40, 50, 60, 70, 80], left: [1, 2, 3, 4], corner: 5, has_top: true, has_left: true };
        let mut o = [0u8; 16];
        pred4x4(0, &nb, &mut o);
        assert_eq!(&o[12..16], &[10, 20, 30, 40]);
        pred4x4(1, &nb, &mut o);
        assert_eq!((o[0], o[4], o[8], o[12]), (1, 2, 3, 4));
        pred4x4(2, &nb, &mut o);
        assert_eq!(o[0], (100 + 10 + 4) >> 3);
        pred4x4(8, &nb, &mut o);
        assert_eq!(o[15], 4);
    }

    #[test]
    fn plane_of_a_gradient_reproduces_the_gradient() {
        let mut top = [0u8; 16];
        let mut left = [0u8; 16];
        for i in 0..16 {
            top[i] = (50 + 2 * i) as u8;
            left[i] = (50 + 2 * i) as u8;
        }
        let nb = NbBlock::<16> { top, left, corner: 48, has_top: true, has_left: true };
        let mut o = [0u8; 256];
        pred16(3, &nb, &mut o);
        // a diagonal gradient: pred(x, y) = 50 + 2x + 2y + 2 (corner-anchored)
        assert!((i32::from(o[0]) - 52).abs() <= 2, "{}", o[0]);
        assert!(o[255] > o[0]);
    }
}
