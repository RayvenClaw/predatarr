//! A test-only writer of intra pictures with random content, for what no ffmpeg encoder produces
//! (a non-zero intra DC threshold, so that the DC travels in the coefficient code). The streams it
//! writes are committed with the hashes ffmpeg computed for them; this module is how they were made:
//! `MPEG4_SYNTH_OUT=<dir> cargo test --lib synth -- --ignored`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use super::tables_data as td;
use super::vlc::{ESCAPE, tables};

pub struct W {
    pub bytes: Vec<u8>,
    cur: u32,
    n: u32,
}

impl W {
    pub fn new() -> W {
        W { bytes: Vec::new(), cur: 0, n: 0 }
    }
    pub fn put(&mut self, bits: u32, value: u32) {
        for i in (0..bits).rev() {
            self.cur = (self.cur << 1) | ((value >> i) & 1);
            self.n += 1;
            if self.n == 8 {
                self.bytes.push(self.cur as u8);
                self.cur = 0;
                self.n = 0;
            }
        }
    }
    /// A `0` and then `1`s up to the byte boundary: how data is padded before a start code.
    pub fn stuff(&mut self) {
        self.put(1, 0);
        while self.n != 0 {
            self.put(1, 1);
        }
    }
}

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }
    pub fn next(&mut self, n: u32) -> u32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) as u32) % n
    }
}

/// What a VOL header can switch on that this decoder refuses (everything false: a plain header).
#[derive(Default, Clone, Copy)]
pub struct VolOpts {
    pub shape: u32,
    pub interlaced: bool,
    pub sprite: bool,
    pub data_partitioning: bool,
    pub scalability: bool,
    pub studio: bool,
}

pub fn vol(w: &mut W, width: u32, height: u32) {
    vol_with(w, width, height, VolOpts::default());
}

pub fn vol_with(w: &mut W, width: u32, height: u32, o: VolOpts) {
    w.put(32, 0x0000_0120);
    w.put(1, 0); // random_accessible_vol
    w.put(8, if o.studio { 14 } else { 1 }); // simple profile
    w.put(1, 0); // is_object_layer_identifier
    w.put(4, 1); // aspect ratio
    w.put(1, 0); // vol_control_parameters
    w.put(2, o.shape);
    w.put(1, 1);
    w.put(16, 25); // time increment resolution
    w.put(1, 1);
    w.put(1, 0); // fixed_vop_rate
    w.put(1, 1);
    w.put(13, width);
    w.put(1, 1);
    w.put(13, height);
    w.put(1, 1);
    w.put(1, u32::from(o.interlaced));
    w.put(1, 1); // obmc_disable
    w.put(1, u32::from(o.sprite)); // sprite_enable
    w.put(1, 0); // not_8_bit
    w.put(1, 0); // quant_type (H.263)
    w.put(1, 1); // complexity_estimation_disable
    w.put(1, 1); // resync_marker_disable
    w.put(1, u32::from(o.data_partitioning));
    w.put(1, u32::from(o.scalability));
    w.stuff();
}

fn put_tcoef(w: &mut W, last: bool, run: u32, level: i32) {
    let rl = &tables().intra_rl;
    let abs = level.unsigned_abs();
    let find = |l: bool, r: u32, v: u32| {
        (0..102usize)
            .find(|&i| (i >= 67) == l && u32::from(td::INTRA_RUN[i]) == r && u32::from(td::INTRA_LEVEL[i]) == v)
    };
    let code = |w: &mut W, i: usize| {
        let (c, len) = td::INTRA_VLC[i];
        w.put(u32::from(len), u32::from(c));
    };
    let sign = u32::from(level < 0);
    if let Some(i) = find(last, run, abs) {
        code(w, i);
        w.put(1, sign);
        return;
    }
    let (esc_c, esc_l) = td::INTRA_VLC[usize::from(ESCAPE)];
    let max_level = u32::from(rl.max_level[usize::from(last)][run as usize]);
    if abs > max_level
        && let Some(i) = find(last, run, abs - max_level)
    {
        w.put(u32::from(esc_l), u32::from(esc_c));
        w.put(1, 0);
        code(w, i);
        w.put(1, sign);
        return;
    }
    let max_run = u32::from(rl.max_run[usize::from(last)][abs.min(64) as usize]);
    if run > max_run
        && let Some(i) = find(last, run - max_run - 1, abs)
    {
        w.put(u32::from(esc_l), u32::from(esc_c));
        w.put(2, 0b10);
        code(w, i);
        w.put(1, sign);
        return;
    }
    w.put(u32::from(esc_l), u32::from(esc_c));
    w.put(2, 0b11);
    w.put(1, u32::from(last));
    w.put(6, run);
    w.put(1, 1);
    w.put(12, (level as u32) & 0xFFF);
    w.put(1, 1);
}

/// One intra picture of `mbw` x `mbh` macroblocks with random content.
pub fn intra_vop(w: &mut W, rng: &mut Rng, mbw: u32, mbh: u32, time: u32, threshold_index: u32, qscale: u32) {
    w.put(32, 0x0000_01B6);
    w.put(2, 0); // I
    w.put(1, 0); // no modulo time base
    w.put(1, 1);
    w.put(5, time);
    w.put(1, 1);
    w.put(1, 1); // vop_coded
    w.put(3, threshold_index);
    w.put(5, qscale);
    let threshold = u32::from(td::DC_THRESHOLD[threshold_index as usize]);
    let mut q = qscale;
    for _ in 0..mbw * mbh {
        let dq = rng.next(4) == 0;
        let dq_choice = rng.next(4);
        let coded: Vec<bool> = (0..6).map(|_| rng.next(3) != 0).collect();
        let cbp = coded.iter().fold(0u32, |a, c| (a << 1) | u32::from(*c));
        let sym = if dq { 4 } else { 0 } | (cbp & 3) as usize;
        w.put(u32::from(td::INTRA_MCBPC_BITS[sym]), u32::from(td::INTRA_MCBPC_CODE[sym]));
        w.put(1, rng.next(2)); // ac_pred
        let cbpy = (cbp >> 2) as usize;
        w.put(u32::from(td::CBPY[cbpy].1), u32::from(td::CBPY[cbpy].0));
        let use_dc_vlc = q < threshold;
        if dq {
            w.put(2, dq_choice);
            let d = [-1i32, -2, 1, 2][dq_choice as usize];
            q = (q as i32 + d).clamp(1, 31) as u32;
        }
        for (n, c) in coded.iter().enumerate() {
            let mut start = 0u32;
            if use_dc_vlc {
                let diff = rng.next(7) as i32 - 3;
                let size = 32 - diff.unsigned_abs().leading_zeros();
                let (code, len) = if n < 4 { td::DC_LUM[size as usize] } else { td::DC_CHROM[size as usize] };
                w.put(u32::from(len), u32::from(code));
                if size > 0 {
                    let v = if diff > 0 { diff } else { diff + (1 << size) - 1 };
                    w.put(size, v as u32);
                }
                start = 1;
            }
            if *c {
                // 1..=5 coefficients at increasing positions; the DC position only without the DC code
                let count = 1 + rng.next(5);
                let mut pos = Vec::new();
                let mut p = start;
                for _ in 0..count {
                    p += rng.next(12);
                    if p > 63 {
                        break;
                    }
                    pos.push(p);
                    p += 1;
                }
                if pos.is_empty() {
                    pos.push(start + 1);
                }
                let mut prev: i32 = start as i32 - 1;
                for (i, p) in pos.iter().enumerate() {
                    let run = (*p as i32 - prev - 1) as u32;
                    let big = rng.next(12) == 0;
                    // every dequantised value stays far inside 12 bits: the standard saturates, ffmpeg does not, and the
                    // x86 inverse DCT differed from the C algorithm in a few pixels on such a stream
                    let cap = ((511 - q as i32) / (2 * q as i32)).max(1) as u32;
                    let mag = if *p == 0 {
                        1 + rng.next(3)
                    } else if big {
                        (cap / 2 + rng.next(cap / 2 + 1)).max(1)
                    } else {
                        1 + rng.next(8.min(cap))
                    } as i32;
                    let level = if rng.next(2) == 0 { mag } else { -mag };
                    put_tcoef(w, i + 1 == pos.len(), run, level);
                    prev = *p as i32;
                }
            } else if !use_dc_vlc {
                // an uncoded block has no coefficients at all, not even the DC
            }
        }
    }
    w.stuff();
}

/// The whole stream: a VOL header and `pictures` intra pictures with all intra DC thresholds.
pub fn stream(seed: u64, pictures: u32) -> Vec<u8> {
    let mut w = W::new();
    let mut rng = Rng::new(seed);
    vol(&mut w, 64, 48);
    for i in 0..pictures {
        // thresholds 0..=7 (99, 13..23, 0) with quantisers on both sides of them
        let idx = i % 8;
        let qscale = [4, 10, 14, 16, 18, 20, 22, 25][(i / 8 % 8) as usize].min(31);
        intra_vop(&mut w, &mut rng, 4, 3, i % 25, idx, qscale);
    }
    w.bytes
}

/// How many dequantised coefficients the decoder had to saturate in `stream`.
fn saturations(stream: &[u8]) -> u32 {
    use super::cov::{self, count};
    let before = count(cov::SATURATED);
    let mut d = super::Mpeg4Decoder::new();
    let starts: Vec<usize> = (0..stream.len() - 3).filter(|&i| stream[i..i + 4] == [0, 0, 1, 0xB6]).collect();
    for (k, s) in starts.iter().enumerate() {
        let from = if k == 0 { 0 } else { *s };
        let to = starts.get(k + 1).copied().unwrap_or(stream.len());
        d.decode(&stream[from..to]).unwrap();
    }
    count(cov::SATURATED) - before
}

#[test]
#[ignore = "writes the committed stream: MPEG4_SYNTH_OUT=<dir> cargo test --lib synth -- --ignored"]
fn writes_the_synthetic_intra_stream() {
    let dir = std::env::var("MPEG4_SYNTH_OUT").expect("MPEG4_SYNTH_OUT");
    // a stream in which nothing saturates: the standard clamps to 12 bits, ffmpeg does not
    let seed = (1u64..200).find(|s| saturations(&stream(*s, 64)) == 0).expect("a seed without saturation");
    println!("seed {seed}");
    std::fs::write(std::path::Path::new(&dir).join("synth_intra.m4v"), stream(seed, 64)).unwrap();
}
