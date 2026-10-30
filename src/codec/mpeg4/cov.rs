//! Coverage counters for the tests: which decoder paths the streams exercise. Free in release.

// What is counted (indices into the table).
pub const I_MB: usize = 0;
pub const P_INTRA: usize = 1;
pub const P_SKIP: usize = 2;
pub const P_16X16: usize = 3;
pub const P_8X8: usize = 4;
pub const B_DIRECT_SKIP: usize = 5; // modb = 1
pub const B_DIRECT_DELTA: usize = 6;
pub const B_FORWARD: usize = 7;
pub const B_BACKWARD: usize = 8;
pub const B_INTERPOLATE: usize = 9;
pub const B_COLOCATED_SKIPPED: usize = 10;
pub const DQUANT_INTRA: usize = 11;
pub const DQUANT_P: usize = 12;
pub const DQUANT_B: usize = 13;
pub const AC_PRED: usize = 14;
pub const DC_IN_AC: usize = 15; // intra DC coded with the AC table (high quantiser threshold)
pub const AC_RESCALE: usize = 16; // AC prediction across a quantiser change
pub const ESC1: usize = 17;
pub const ESC2: usize = 18;
pub const ESC3: usize = 19;
pub const PACKET_HEADER: usize = 20;
pub const NO_ROUNDING: usize = 21;
pub const DIRECT_8X8: usize = 22;
pub const DIRECT_16X16: usize = 23;
pub const QPEL_LUMA: usize = 24; // 24..40: [fy * 4 + fx] for 16x16 blocks
pub const QPEL_LUMA8: usize = 40; // 40..56 for 8x8 blocks
pub const HPEL_LUMA: usize = 56; // 56..60: [fy * 2 + fx] 16x16
pub const HPEL_LUMA8: usize = 60; // 60..64
pub const HPEL_CHROMA: usize = 64; // 64..68
pub const CHROMA_4MV: usize = 68;
pub const MPEG_QUANT_BLOCK: usize = 69;
pub const MISMATCH_TOGGLE: usize = 70;
pub const DC_LARGE: usize = 71; // dct_dc_size > 8
pub const FIRST_SLICE_PRED: usize = 72; // a predictor affected by a packet start
pub const CONCEALED: usize = 73;
pub const B_DIRECT_8X8_QPEL: usize = 74;
pub const SATURATED: usize = 75; // a dequantised coefficient clamped to 12 bits
#[cfg(test)]
pub const NAMES: [(&str, usize); 30] = [
    ("intra macroblocks of I pictures", I_MB),
    ("intra macroblocks of P pictures", P_INTRA),
    ("skipped P macroblocks", P_SKIP),
    ("P 16x16", P_16X16),
    ("P 8x8 (four vectors)", P_8X8),
    ("B direct, no delta (modb 1)", B_DIRECT_SKIP),
    ("B direct with delta", B_DIRECT_DELTA),
    ("B forward", B_FORWARD),
    ("B backward", B_BACKWARD),
    ("B interpolated", B_INTERPOLATE),
    ("B copy (next P skipped)", B_COLOCATED_SKIPPED),
    ("dquant in intra", DQUANT_INTRA),
    ("dquant in P", DQUANT_P),
    ("dquant in B", DQUANT_B),
    ("AC prediction on", AC_PRED),
    ("intra DC coded with the AC table", DC_IN_AC),
    ("AC prediction rescaled", AC_RESCALE),
    ("escape 1", ESC1),
    ("escape 2", ESC2),
    ("escape 3", ESC3),
    ("video packet headers", PACKET_HEADER),
    ("no_rounding P pictures", NO_ROUNDING),
    ("direct from 8x8 colocated", DIRECT_8X8),
    ("direct from 16x16 colocated", DIRECT_16X16),
    ("chroma from four vectors", CHROMA_4MV),
    ("MPEG-quant blocks", MPEG_QUANT_BLOCK),
    ("mismatch control toggles", MISMATCH_TOGGLE),
    ("predictor affected by a packet start", FIRST_SLICE_PRED),
    ("concealed macroblocks", CONCEALED),
    ("direct 8x8 with quarter pel", B_DIRECT_8X8_QPEL),
];

#[cfg(test)]
pub use self::imp::{count, hit};

#[cfg(not(test))]
#[inline(always)]
pub fn hit(_: usize) {}

#[cfg(test)]
mod imp {
    use std::sync::atomic::{AtomicU32, Ordering};

    pub const N: usize = 160;
    pub static HITS: [AtomicU32; N] = [const { AtomicU32::new(0) }; N];

    pub fn hit(i: usize) {
        if let Some(h) = HITS.get(i) {
            h.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn count(i: usize) -> u32 {
        HITS.get(i).map_or(0, |h| h.load(Ordering::Relaxed))
    }
}
