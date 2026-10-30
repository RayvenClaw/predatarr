//! CAVLC residual coding (ITU-T H.264 §9.2): coeff_token, trailing ones, levels, total_zeros and
//! run_before, with the code tables of Tables 9-5, 9-7, 9-8 and 9-10.
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]

use super::bits::BitWriter;

/// coeff_token code lengths, indexed `trailing_ones + 4 * total_coeff`, for the four nC ranges
/// 0..=1, 2..=3, 4..=7 and 8.. (the last is a six-bit fixed-length code).
const COEFF_TOKEN_LEN: [[u8; 68]; 4] = [
    [
        1, 0, 0, 0, 6, 2, 0, 0, 8, 6, 3, 0, 9, 8, 7, 5, 10, 9, 8, 6, 11, 10, 9, 7, 13, 11, 10, 8, 13, 13, 11, 9, 13,
        13, 13, 10, 14, 14, 13, 11, 14, 14, 14, 13, 15, 15, 14, 14, 15, 15, 15, 14, 16, 15, 15, 15, 16, 16, 16, 15, 16,
        16, 16, 16, 16, 16, 16, 16,
    ],
    [
        2, 0, 0, 0, 6, 2, 0, 0, 6, 5, 3, 0, 7, 6, 6, 4, 8, 6, 6, 4, 8, 7, 7, 5, 9, 8, 8, 6, 11, 9, 9, 6, 11, 11, 11, 7,
        12, 11, 11, 9, 12, 12, 12, 11, 12, 12, 12, 11, 13, 13, 13, 12, 13, 13, 13, 13, 13, 14, 13, 13, 14, 14, 14, 13,
        14, 14, 14, 14,
    ],
    [
        4, 0, 0, 0, 6, 4, 0, 0, 6, 5, 4, 0, 6, 5, 5, 4, 7, 5, 5, 4, 7, 5, 5, 4, 7, 6, 6, 4, 7, 6, 6, 4, 8, 7, 7, 5, 8,
        8, 7, 6, 9, 8, 8, 7, 9, 9, 8, 8, 9, 9, 9, 8, 10, 9, 9, 9, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10,
    ],
    [
        6, 0, 0, 0, 6, 6, 0, 0, 6, 6, 6, 0, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6,
        6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6,
    ],
];

const COEFF_TOKEN_BITS: [[u8; 68]; 4] = [
    [
        1, 0, 0, 0, 5, 1, 0, 0, 7, 4, 1, 0, 7, 6, 5, 3, 7, 6, 5, 3, 7, 6, 5, 4, 15, 6, 5, 4, 11, 14, 5, 4, 8, 10, 13,
        4, 15, 14, 9, 4, 11, 10, 13, 12, 15, 14, 9, 12, 11, 10, 13, 8, 15, 1, 9, 12, 11, 14, 13, 8, 7, 10, 9, 12, 4, 6,
        5, 8,
    ],
    [
        3, 0, 0, 0, 11, 2, 0, 0, 7, 7, 3, 0, 7, 10, 9, 5, 7, 6, 5, 4, 4, 6, 5, 6, 7, 6, 5, 8, 15, 6, 5, 4, 11, 14, 13,
        4, 15, 10, 9, 4, 11, 14, 13, 12, 8, 10, 9, 8, 15, 14, 13, 12, 11, 10, 9, 12, 7, 11, 6, 8, 9, 8, 10, 1, 7, 6, 5,
        4,
    ],
    [
        15, 0, 0, 0, 15, 14, 0, 0, 11, 15, 13, 0, 8, 12, 14, 12, 15, 10, 11, 11, 11, 8, 9, 10, 9, 14, 13, 9, 8, 10, 9,
        8, 15, 14, 13, 13, 11, 14, 10, 12, 15, 10, 13, 12, 11, 14, 9, 12, 8, 10, 13, 8, 13, 7, 9, 12, 9, 12, 11, 10, 5,
        8, 7, 6, 1, 4, 3, 2,
    ],
    [
        3, 0, 0, 0, 0, 1, 0, 0, 4, 5, 6, 0, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26,
        27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54,
        55, 56, 57, 58, 59, 60, 61, 62, 63,
    ],
];

/// coeff_token for the chroma DC block (nC = -1), indexed like the tables above (total_coeff <= 4).
const CHROMA_DC_TOKEN_LEN: [u8; 20] = [2, 0, 0, 0, 6, 1, 0, 0, 6, 6, 3, 0, 6, 7, 7, 6, 6, 8, 8, 7];
const CHROMA_DC_TOKEN_BITS: [u8; 20] = [1, 0, 0, 0, 7, 1, 0, 0, 4, 6, 1, 0, 3, 3, 2, 5, 2, 3, 2, 0];

/// total_zeros for 4x4 blocks, indexed `[total_coeff - 1][total_zeros]`.
const TOTAL_ZEROS_LEN: [[u8; 16]; 15] = [
    [1, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 9],
    [3, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 6, 6, 6, 6, 0],
    [4, 3, 3, 3, 4, 4, 3, 3, 4, 5, 5, 6, 5, 6, 0, 0],
    [5, 3, 4, 4, 3, 3, 3, 4, 3, 4, 5, 5, 5, 0, 0, 0],
    [4, 4, 4, 3, 3, 3, 3, 3, 4, 5, 4, 5, 0, 0, 0, 0],
    [6, 5, 3, 3, 3, 3, 3, 3, 4, 3, 6, 0, 0, 0, 0, 0],
    [6, 5, 3, 3, 3, 2, 3, 4, 3, 6, 0, 0, 0, 0, 0, 0],
    [6, 4, 5, 3, 2, 2, 3, 3, 6, 0, 0, 0, 0, 0, 0, 0],
    [6, 6, 4, 2, 2, 3, 2, 5, 0, 0, 0, 0, 0, 0, 0, 0],
    [5, 5, 3, 2, 2, 2, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [4, 4, 3, 3, 1, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [4, 4, 2, 1, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [3, 3, 1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [2, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
];
const TOTAL_ZEROS_BITS: [[u8; 16]; 15] = [
    [1, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 1],
    [7, 6, 5, 4, 3, 5, 4, 3, 2, 3, 2, 3, 2, 1, 0, 0],
    [5, 7, 6, 5, 4, 3, 4, 3, 2, 3, 2, 1, 1, 0, 0, 0],
    [3, 7, 5, 4, 6, 5, 4, 3, 3, 2, 2, 1, 0, 0, 0, 0],
    [5, 4, 3, 7, 6, 5, 4, 3, 2, 1, 1, 0, 0, 0, 0, 0],
    [1, 1, 7, 6, 5, 4, 3, 2, 1, 1, 0, 0, 0, 0, 0, 0],
    [1, 1, 5, 4, 3, 3, 2, 1, 1, 0, 0, 0, 0, 0, 0, 0],
    [1, 1, 1, 3, 3, 2, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0],
    [1, 0, 1, 3, 2, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0],
    [1, 0, 1, 3, 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [0, 1, 1, 2, 1, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [0, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [0, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
];

/// total_zeros for the 2x2 chroma DC block, `[total_coeff - 1][total_zeros]`.
const CHROMA_DC_ZEROS_LEN: [[u8; 4]; 3] = [[1, 2, 3, 3], [1, 2, 2, 0], [1, 1, 0, 0]];
const CHROMA_DC_ZEROS_BITS: [[u8; 4]; 3] = [[1, 1, 1, 0], [1, 1, 0, 0], [1, 0, 0, 0]];

/// run_before, `[min(zeros_left, 7) - 1][run]`.
const RUN_LEN: [[u8; 15]; 7] = [
    [1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [1, 2, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [2, 2, 2, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [2, 2, 2, 3, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [2, 2, 3, 3, 3, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [2, 3, 3, 3, 3, 3, 3, 0, 0, 0, 0, 0, 0, 0, 0],
    [3, 3, 3, 3, 3, 3, 3, 4, 5, 6, 7, 8, 9, 10, 11],
];
const RUN_BITS: [[u8; 15]; 7] = [
    [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [3, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [3, 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [3, 2, 3, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [3, 0, 1, 3, 2, 5, 4, 0, 0, 0, 0, 0, 0, 0, 0],
    [7, 6, 5, 4, 3, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1],
];

#[cfg(test)]
thread_local! {
    /// Which table entries were written, for the coverage report of the tests.
    static COVER: std::cell::RefCell<std::collections::HashSet<(u8, u16, u16)>> = std::cell::RefCell::new(std::collections::HashSet::new());
}

#[cfg(test)]
fn cover(category: u8, a: usize, b: usize) {
    COVER.with(|c| {
        c.borrow_mut().insert((category, a as u16, b as u16));
    });
}

#[cfg(not(test))]
#[inline(always)]
fn cover(_category: u8, _a: usize, _b: usize) {}

/// Table entries that have never been written on this thread (test diagnostics).
#[cfg(test)]
pub fn missing_coverage() -> Vec<String> {
    let mut missing = Vec::new();
    COVER.with(|c| {
        let c = c.borrow();
        let mut want = |cat: u8, a: usize, b: usize, what: String| {
            if !c.contains(&(cat, a as u16, b as u16)) {
                missing.push(what);
            }
        };
        for t in 0..4usize {
            for tc in 0..=16usize {
                for t1 in 0..=tc.min(3) {
                    want(0, t, t1 + 4 * tc, format!("coeff_token table {t} t1={t1} tc={tc}"));
                }
            }
        }
        for tc in 0..=4usize {
            for t1 in 0..=tc.min(3) {
                want(1, 0, t1 + 4 * tc, format!("chroma dc token t1={t1} tc={tc}"));
            }
        }
        for tc in 1..=15usize {
            for tz in 0..=(16 - tc) {
                want(2, tc, tz, format!("total_zeros tc={tc} tz={tz}"));
            }
        }
        for tc in 1..=3usize {
            for tz in 0..=(4 - tc) {
                want(3, tc, tz, format!("chroma total_zeros tc={tc} tz={tz}"));
            }
        }
        for zl in 1..=7usize {
            let n = if zl == 7 { 15 } else { zl + 1 };
            for run in 0..n {
                want(4, zl, run, format!("run_before zeros_left={zl}{} run={run}", if zl == 7 { "+" } else { "" }));
            }
        }
        for sl in 0..=6usize {
            for kind in 0..3usize {
                if kind == 1 && sl != 0 {
                    continue;
                }
                want(
                    5,
                    sl,
                    kind,
                    format!("level suffix_length={sl} kind={}", ["normal", "prefix14", "prefix15"][kind]),
                );
            }
        }
    });
    missing
}

/// The largest level magnitude that fits the level_prefix 15 escape (Baseline allows no more).
const MAX_LEVEL: i32 = 2063;

/// Zigzag scan of a 4x4 block: scan position -> raster index (row * 4 + column).
pub const ZIGZAG4: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];

/// What kind of block the coefficients belong to.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A block whose coeff_token uses the neighbour-based nC.
    Luma(u32),
    /// The 2x2 chroma DC block (nC = -1).
    ChromaDc,
}

/// Writes one residual block (`coeffs` in scan order, 4, 15 or 16 of them) and returns its
/// total_coeff, which the neighbours use for their nC.
pub fn write_block(w: &mut BitWriter, coeffs: &[i16], kind: Kind) -> u32 {
    let max = coeffs.len();
    // Nonzero coefficients from the highest frequency down.
    let mut levels = [0i32; 16];
    let mut runs = [0u32; 16];
    let mut total = 0usize;
    let mut last_nz = None;
    for (i, &c) in coeffs.iter().enumerate().rev() {
        if c != 0 {
            if last_nz.is_none() {
                last_nz = Some(i);
            }
            levels[total] = i32::from(c).clamp(-MAX_LEVEL, MAX_LEVEL);
            total += 1;
        }
    }
    // runs[k] = zeros between coefficient k and the next (lower-frequency) coefficient
    {
        let mut k = 0usize;
        let mut zeros = 0u32;
        let mut started = false;
        for &c in coeffs.iter().rev() {
            if c != 0 {
                if started {
                    runs[k - 1] = zeros;
                }
                started = true;
                zeros = 0;
                k += 1;
            } else if started {
                zeros += 1;
            }
        }
        if total > 0 {
            runs[total - 1] = zeros; // zeros below the lowest-frequency coefficient
        }
    }
    let total_zeros: u32 = match last_nz {
        None => 0,
        Some(i) => (i + 1 - total) as u32,
    };
    let mut t1 = 0usize;
    while t1 < total.min(3) && levels[t1].abs() == 1 {
        t1 += 1;
    }

    // coeff_token
    let idx = t1 + 4 * total;
    match kind {
        Kind::ChromaDc => {
            cover(1, 0, idx);
            w.put(u32::from(CHROMA_DC_TOKEN_BITS[idx]), u32::from(CHROMA_DC_TOKEN_LEN[idx]));
        }
        Kind::Luma(nc) => {
            let table = match nc {
                0..=1 => 0,
                2..=3 => 1,
                4..=7 => 2,
                _ => 3,
            };
            cover(0, table, idx);
            w.put(u32::from(COEFF_TOKEN_BITS[table][idx]), u32::from(COEFF_TOKEN_LEN[table][idx]));
        }
    }
    if total == 0 {
        return 0;
    }

    // trailing ones: sign bits
    for lv in levels.iter().take(t1) {
        w.put(u32::from(*lv < 0), 1);
    }
    // remaining levels
    let mut suffix_len: u32 = if total > 10 && t1 < 3 { 1 } else { 0 };
    for (i, &lv) in levels.iter().enumerate().take(total).skip(t1) {
        let mut code: i32 = if lv > 0 { 2 * lv - 2 } else { -2 * lv - 1 };
        if i == t1 && t1 < 3 {
            code -= 2;
        }
        write_level(w, code as u32, suffix_len);
        if suffix_len == 0 {
            suffix_len = 1;
        }
        if lv.abs() > (3 << (suffix_len - 1)) && suffix_len < 6 {
            suffix_len += 1;
        }
    }

    // total_zeros
    if total < max {
        match kind {
            Kind::ChromaDc => {
                cover(3, total, total_zeros as usize);
                let (l, b) = (
                    CHROMA_DC_ZEROS_LEN[total - 1][total_zeros as usize],
                    CHROMA_DC_ZEROS_BITS[total - 1][total_zeros as usize],
                );
                w.put(u32::from(b), u32::from(l));
            }
            Kind::Luma(_) => {
                cover(2, total, total_zeros as usize);
                let (l, b) = (
                    TOTAL_ZEROS_LEN[total - 1][total_zeros as usize],
                    TOTAL_ZEROS_BITS[total - 1][total_zeros as usize],
                );
                w.put(u32::from(b), u32::from(l));
            }
        }
    }
    // run_before for every coefficient but the last
    let mut zeros_left = total_zeros as usize;
    for &run in runs.iter().take(total - 1) {
        if zeros_left == 0 {
            break;
        }
        let t = zeros_left.min(7) - 1;
        let run = run as usize;
        cover(4, t + 1, run);
        w.put(u32::from(RUN_BITS[t][run]), u32::from(RUN_LEN[t][run]));
        zeros_left -= run;
    }
    total as u32
}

fn write_level(w: &mut BitWriter, code: u32, suffix_len: u32) {
    let kind = if suffix_len == 0 {
        if code < 14 {
            0
        } else if code < 30 {
            1
        } else {
            2
        }
    } else if code < (15 << suffix_len) {
        0
    } else {
        2
    };
    cover(5, suffix_len as usize, kind);
    if suffix_len == 0 {
        if code < 14 {
            w.put(1, code + 1); // code zeros then a one
        } else if code < 30 {
            w.put(1, 15); // prefix 14
            w.put(code - 14, 4);
        } else {
            w.put(1, 16); // prefix 15
            w.put(code - 30, 12);
        }
    } else if code < (15 << suffix_len) {
        w.put(1, (code >> suffix_len) + 1);
        w.put(code & ((1 << suffix_len) - 1), suffix_len);
    } else {
        w.put(1, 16);
        w.put(code - (15 << suffix_len), 12);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    /// Every table must be a prefix code: no code is the start of another.
    fn assert_prefix_free(codes: &[(u32, u32)], what: &str) {
        for (i, &(a, la)) in codes.iter().enumerate() {
            for &(b, lb) in codes.iter().skip(i + 1) {
                let (short, ls, long, ll) = if la <= lb { (a, la, b, lb) } else { (b, lb, a, la) };
                assert!(
                    long >> (ll - ls) != short,
                    "{what}: {a:0la$b} and {b:0lb$b} clash",
                    la = la as usize,
                    lb = lb as usize
                );
            }
        }
    }

    fn kraft(codes: &[(u32, u32)]) -> f64 {
        codes.iter().map(|&(_, l)| 0.5f64.powi(l as i32)).sum()
    }

    #[test]
    fn the_coeff_token_tables_are_prefix_codes_with_the_expected_fill() {
        for (t, (lens, bits)) in COEFF_TOKEN_LEN.iter().zip(COEFF_TOKEN_BITS.iter()).enumerate() {
            let mut codes = Vec::new();
            for tc in 0..=16usize {
                for t1 in 0..=tc.min(3) {
                    let i = t1 + 4 * tc;
                    assert!(lens[i] > 0, "table {t} entry t1={t1} tc={tc} has no code");
                    codes.push((u32::from(bits[i]), u32::from(lens[i])));
                }
            }
            assert_eq!(codes.len(), 62);
            assert_prefix_free(&codes, &format!("coeff_token {t}"));
            let k = kraft(&codes);
            assert!(k <= 1.0 + 1e-9, "table {t} oversubscribed: {k}");
            if t == 3 {
                assert!((k - 62.0 / 64.0).abs() < 1e-9);
            }
        }
        let mut chroma = Vec::new();
        for tc in 0..=4usize {
            for t1 in 0..=tc.min(3) {
                let i = t1 + 4 * tc;
                chroma.push((u32::from(CHROMA_DC_TOKEN_BITS[i]), u32::from(CHROMA_DC_TOKEN_LEN[i])));
            }
        }
        assert_eq!(chroma.len(), 14);
        assert_prefix_free(&chroma, "chroma dc token");
        assert!((kraft(&chroma) - 1.0).abs() < 1e-9, "the chroma DC token table is complete");
    }

    #[test]
    fn the_total_zeros_and_run_before_tables_are_complete_prefix_codes() {
        for tc in 1..=15usize {
            let codes: Vec<(u32, u32)> = (0..=(16 - tc))
                .map(|z| (u32::from(TOTAL_ZEROS_BITS[tc - 1][z]), u32::from(TOTAL_ZEROS_LEN[tc - 1][z])))
                .collect();
            assert!(codes.iter().all(|c| c.1 > 0), "total_zeros tc={tc}");
            assert_prefix_free(&codes, &format!("total_zeros {tc}"));
            // Complete, except that tc = 1 leaves the all-zero 9-bit prefix unused... both are < 1
            let k = kraft(&codes);
            assert!(k <= 1.0 + 1e-9 && k > 0.99, "total_zeros tc={tc} kraft {k}");
        }
        for tc in 1..=3usize {
            let codes: Vec<(u32, u32)> = (0..=(4 - tc))
                .map(|z| (u32::from(CHROMA_DC_ZEROS_BITS[tc - 1][z]), u32::from(CHROMA_DC_ZEROS_LEN[tc - 1][z])))
                .collect();
            assert_prefix_free(&codes, &format!("chroma total_zeros {tc}"));
            assert!((kraft(&codes) - 1.0).abs() < 1e-9);
        }
        for zl in 1..=7usize {
            let n = if zl == 7 { 15 } else { zl + 1 };
            let codes: Vec<(u32, u32)> =
                (0..n).map(|r| (u32::from(RUN_BITS[zl - 1][r]), u32::from(RUN_LEN[zl - 1][r]))).collect();
            assert_prefix_free(&codes, &format!("run_before {zl}"));
            let k = kraft(&codes);
            assert!(k <= 1.0 + 1e-9 && k > 0.99, "run_before {zl} kraft {k}");
        }
    }

    #[test]
    fn a_known_block_codes_to_the_bits_of_the_standard_example() {
        // The worked example of the standard (and of Richardson's book): 0 3 -1 0 / 0 -1 1 0 / 1 0 0 0 / 0 0 0 0
        // in zigzag order: 0,3,0,1,-1,-1,0,1,0,0,0,0,0,0,0,0 ; nC = 0.
        let scan = [0i16, 3, 0, 1, -1, -1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
        let mut w = BitWriter::new();
        let n = write_block(&mut w, &scan, Kind::Luma(0));
        assert_eq!(n, 5);
        let len = w.bit_len();
        w.trailing();
        let bits: String = w.into_bytes().iter().map(|b| format!("{b:08b}")).collect();
        assert_eq!(&bits[..len], "000010001110010111101101", "{bits}");
    }

    #[test]
    fn zigzag_is_a_permutation() {
        let mut seen = [false; 16];
        for &z in &ZIGZAG4 {
            seen[z] = true;
        }
        assert!(seen.iter().all(|s| *s));
    }
}
