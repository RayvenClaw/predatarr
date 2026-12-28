//! A writer of random but valid DTS core frames, for comparing this decoder with another one. ffmpeg's
//! encoder uses a handful of the core's tools; real films use more, so the frames are made here: every
//! field is drawn at random within the syntax (Huffman, block and plain codes for every bit allocation,
//! both scale factor tables and their books, transients, joint intensity, sum/difference, several
//! subframes, ASPF, DYNF, CPF, both filter banks and both LFE factors). A wrong table or a wrong step then
//! shows as different sound, or the other decoder loses the frame. ADPCM and high frequency VQ
//! are drawn where the plan asks for them.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::huffman::{ABITS_CODES, AUDIO_CODES, SCALE_CODES, TMODE_CODES};
use super::tables::Code;
use super::{BLOCK, PRIMARY};

pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 16
    }
    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    pub fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
    fn range(&mut self, low: i64, high: i64) -> i64 {
        low + self.below((high - low + 1) as u64) as i64
    }
}

/// Writes bits most significant first.
#[derive(Default)]
pub struct Writer {
    pub out: Vec<u8>,
    acc: u64,
    fill: u32,
}

impl Writer {
    pub fn put(&mut self, value: u64, bits: u32) {
        for i in (0..bits).rev() {
            self.acc = (self.acc << 1) | ((value >> i) & 1);
            self.fill += 1;
            if self.fill == 8 {
                self.out.push(self.acc as u8);
                self.acc = 0;
                self.fill = 0;
            }
        }
    }
    fn signed(&mut self, value: i64, bits: u32) {
        self.put(value as u64 & ((1u64 << bits) - 1), bits);
    }
    fn code(&mut self, book: &[Code], level: i64) {
        let &(_, len, code) = book.iter().find(|c| i64::from(c.0) == level).expect("a level of the book");
        self.put(u64::from(code), u32::from(len));
    }
    pub fn align(&mut self) {
        while self.fill != 0 {
            self.put(0, 1);
        }
    }
}

/// What one stream may use.
#[derive(Clone, Copy, Debug)]
pub struct Plan {
    /// SFREQ (table 5-5).
    pub sfreq: u64,
    pub amode: u8,
    pub lff: u8,
    pub perfect: bool,
    /// Blocks of 32 samples per frame (NBLKS + 1): 16, 32 or 64.
    pub blocks: usize,
    pub joint: bool,
    pub sum_difference: bool,
    pub frames: usize,
    /// ADPCM prediction in some subbands, with any of its 4096 vectors.
    pub prediction: bool,
    /// High frequency VQ in the top subbands of every channel.
    pub vq: bool,
}

/// A plan from a number, so that every few numbers cover the layouts, rates and tools.
pub fn plan(i: u64) -> Plan {
    let mut r = Rng(i.wrapping_mul(0x9E37_79B9) | 1);
    for _ in 0..4 {
        r.next();
    }
    Plan {
        sfreq: [13, 8, 3, 12, 7, 2][(i % 6) as usize],
        amode: [9, 2, 5, 8, 7, 0, 6, 1, 3, 4][(i / 2 % 10) as usize],
        lff: (i / 3 % 3) as u8,
        perfect: r.chance(50),
        blocks: [16, 16, 32, 64][r.below(4) as usize],
        joint: r.chance(60),
        sum_difference: r.chance(40),
        frames: 4,
        // Streams 0 to 23 are fixtures from before these two.
        prediction: i >= 24 && i % 4 != 1,
        vq: i >= 24 && !i.is_multiple_of(4),
    }
}

const FULL: [usize; 10] = [1, 2, 2, 2, 2, 3, 3, 4, 4, 5];

struct Channel {
    subs: usize,
    /// Subbands with bit allocation (VQSUB + 1).
    coded: usize,
    joinx: usize,
    thuff: usize,
    shuff: usize,
    bhuff: usize,
    sel: [usize; 10],
}

/// A stream of `plan.frames` frames.
pub fn stream(seed: u64, plan: &Plan) -> Vec<u8> {
    let mut r = Rng(seed.wrapping_mul(0x2545_F491) | 1);
    let mut out = Vec::new();
    for _ in 0..plan.frames {
        // A frame of more than 16384 bytes is drawn again.
        loop {
            let f = frame(&mut r, plan);
            if f.len() <= 16384 {
                out.extend(f);
                break;
            }
        }
    }
    out
}

fn frame(r: &mut Rng, p: &Plan) -> Vec<u8> {
    let mut w = Writer::default();
    let chs = FULL[usize::from(p.amode)];
    let cpf = r.chance(15);
    let aspf = r.chance(40);
    let dynf = r.chance(30);
    let lossless = r.chance(10);
    // Constant through a stream, as in real ones: ffmpeg applies the sum/difference after the filter bank, so a
    // change of the flags between frames sounds different there (the standard puts it before, as here).
    let (sumf, sums) = (p.sum_difference && p.amode != 1, p.sum_difference);
    w.put(0x7FFE_8001, 32);
    w.put(1, 1); // FTYPE
    w.put(31, 5); // SHORT
    w.put(u64::from(cpf), 1);
    w.put(p.blocks as u64 - 1, 7);
    w.put(0, 14); // FSIZE, set below
    w.put(u64::from(p.amode), 6);
    w.put(p.sfreq, 4);
    w.put(if lossless { 0x1F } else { r.below(25) }, 5);
    w.put(0, 1);
    w.put(u64::from(dynf), 1);
    w.put(0, 2); // TIMEF, AUXF
    w.put(0, 1 + 3 + 1);
    w.put(u64::from(aspf), 1);
    w.put(u64::from(p.lff), 2);
    w.put(u64::from(r.chance(80)), 1); // HFLAG
    if cpf {
        w.put(r.below(1 << 16), 16);
    }
    w.put(u64::from(p.perfect), 1);
    w.put(7, 4); // VERNUM
    w.put(0, 2 + 3);
    w.put(u64::from(sumf), 1);
    w.put(u64::from(sums), 1);
    w.put(r.below(16), 4);
    // Subframes of 1 to 4 subsubframes that fill the frame.
    let mut sizes = Vec::new();
    let mut left = p.blocks / 8;
    while left > 0 {
        let n = (1 + r.below(4) as usize).min(left);
        sizes.push(n);
        left -= n;
    }
    assert!(sizes.len() <= 16);
    w.put(sizes.len() as u64 - 1, 4);
    w.put(chs as u64 - 1, 3);
    let mut ch: Vec<Channel> = (0..chs)
        .map(|_| Channel {
            subs: 3 + r.below(30) as usize,
            coded: 0,
            joinx: 0,
            thuff: r.below(4) as usize,
            shuff: r.below(7) as usize,
            bhuff: r.below(7) as usize,
            sel: [0; 10],
        })
        .collect();
    if p.joint {
        for c in 1..chs {
            let src = r.below(c as u64) as usize;
            if r.chance(60) && ch[src].subs > 2 {
                ch[c].subs = 2 + r.below(ch[src].subs as u64 - 2) as usize;
                ch[c].joinx = src + 1;
            }
        }
    }
    for c in &mut ch {
        c.coded = if p.vq { 1 + r.below(c.subs as u64 - 1) as usize } else { c.subs };
    }
    for c in &ch {
        w.put(c.subs as u64 - 2, 5);
    }
    for c in &ch {
        w.put(c.coded as u64 - 1, 5); // VQSUB
    }
    for c in &ch {
        w.put(c.joinx as u64, 3);
    }
    for c in &ch {
        w.put(c.thuff as u64, 2);
    }
    for c in &ch {
        w.put(c.shuff as u64, 3);
    }
    for c in &ch {
        w.put(c.bhuff as u64, 3);
    }
    for n in 0..10 {
        let bits = match n {
            0 => 1,
            1..=4 => 2,
            _ => 3,
        };
        for c in &mut ch {
            c.sel[n] = r.below(1 << bits) as usize;
            w.put(c.sel[n] as u64, bits);
        }
    }
    for n in 0..10 {
        for c in &ch {
            if c.sel[n] < AUDIO_CODES[n].len() {
                w.put(r.below(4), 2);
            }
        }
    }
    if cpf {
        w.put(r.below(1 << 16), 16);
    }
    for &ssc in &sizes {
        subframe(r, &mut w, p, &ch, ssc, aspf, dynf, cpf);
    }
    w.align();
    let mut f = w.out;
    // Room for what a real frame might carry after the core; FSIZE is at least 95.
    let size = (f.len() + r.below(8) as usize).max(96).next_multiple_of(4);
    f.resize(size, 0);
    let fsize = (size - 1) as u64;
    // FSIZE takes bits 46 to 59.
    let mut word = u64::from_be_bytes(f[0..8].try_into().unwrap());
    word = (word & !(0x3FFF << 4)) | (fsize << 4);
    f[0..8].copy_from_slice(&word.to_be_bytes());
    f
}

/// A scale factor index the books can reach from `prev`, kept where the output stays moderate.
fn scale_index(r: &mut Rng, w: &mut Writer, shuff: usize, prev: &mut i64) {
    let (low, high) = if shuff == 6 { (20, 80) } else { (10, 40) };
    let mut next = r.range(low, high);
    if shuff < 5 {
        next = next.clamp(*prev - 64, *prev + 64);
        w.code(SCALE_CODES[shuff], next - *prev);
    } else {
        w.put(next as u64, if shuff == 5 { 6 } else { 7 });
    }
    *prev = next;
}

#[allow(clippy::too_many_arguments)]
fn subframe(r: &mut Rng, w: &mut Writer, p: &Plan, ch: &[Channel], ssc: usize, aspf: bool, dynf: bool, cpf: bool) {
    w.put(ssc as u64 - 1, 2);
    w.put(0, 3); // PSC
    let mut predicted = 0;
    for _ in ch.iter().flat_map(|c| 0..c.subs) {
        let pmode = p.prediction && r.chance(40);
        predicted += usize::from(pmode);
        w.put(u64::from(pmode), 1);
    }
    for _ in 0..predicted {
        w.put(r.below(4096), 12);
    }
    let mut abits = [[0usize; 32]; PRIMARY];
    for (k, c) in ch.iter().enumerate() {
        let top = match c.bhuff {
            0..=4 => 12,
            5 => 15,
            _ => 26,
        };
        for n in 0..c.coded {
            let a = if r.chance(15) && c.bhuff > 4 {
                0
            } else if r.chance(70) {
                r.range(1, 10.min(top))
            } else {
                r.range(1, top)
            };
            abits[k][n] = a as usize;
            match c.bhuff {
                b @ 0..=4 => w.code(ABITS_CODES[b], a),
                5 => w.put(a as u64, 4),
                _ => w.put(a as u64, 5),
            }
        }
    }
    let mut tmode = [[0usize; 32]; PRIMARY];
    if ssc > 1 {
        for (k, c) in ch.iter().enumerate() {
            for n in 0..c.coded {
                if abits[k][n] > 0 {
                    tmode[k][n] = if r.chance(70) { 0 } else { r.range(1, ssc as i64 - 1) as usize };
                    w.code(TMODE_CODES[c.thuff], tmode[k][n] as i64);
                }
            }
        }
    }
    for (k, c) in ch.iter().enumerate() {
        let mut prev = 0;
        for n in 0..c.coded {
            if abits[k][n] > 0 {
                scale_index(r, w, c.shuff, &mut prev);
                if tmode[k][n] > 0 {
                    scale_index(r, w, c.shuff, &mut prev);
                }
            }
        }
        for _ in c.coded..c.subs {
            scale_index(r, w, c.shuff, &mut prev);
        }
    }
    let mut join_shuff = [0usize; PRIMARY];
    for (k, c) in ch.iter().enumerate() {
        if c.joinx > 0 {
            join_shuff[k] = r.below(6) as usize;
            w.put(join_shuff[k] as u64, 3);
        }
    }
    for (k, c) in ch.iter().enumerate() {
        if c.joinx > 0 {
            for _ in c.subs..ch[c.joinx - 1].subs {
                match join_shuff[k] {
                    s @ 0..=4 => w.code(SCALE_CODES[s], r.range(-40, 10)),
                    _ => w.put(r.below(12), 6),
                }
            }
        }
    }
    if dynf {
        w.put(r.below(256), 8);
    }
    if cpf {
        w.put(r.below(1 << 16), 16);
    }
    for c in ch {
        for _ in c.coded..c.subs {
            w.put(r.below(1024), 10);
        }
    }
    if p.lff > 0 {
        for _ in 0..2 * usize::from(p.lff) * ssc {
            w.signed(r.range(-128, 127), 8);
        }
        w.put(r.range(60, 110) as u64, 8);
    }
    for sss in 0..ssc {
        for (k, c) in ch.iter().enumerate() {
            for n in 0..c.coded {
                let a = abits[k][n];
                if a == 0 {
                    continue;
                }
                let sel = if a <= 10 { c.sel[a - 1] } else { 99 };
                if a <= 10 && sel < AUDIO_CODES[a - 1].len() {
                    let book = AUDIO_CODES[a - 1][sel];
                    for _ in 0..8 {
                        let level = book[r.below(book.len() as u64) as usize].0;
                        w.code(book, i64::from(level));
                    }
                } else if a <= 7 {
                    let (levels, bits) = BLOCK[a - 1];
                    for _ in 0..2 {
                        let code = r.below((levels as u64).pow(4));
                        w.put(code, bits);
                    }
                } else {
                    let bits = a as u32 - 3;
                    let half = 1i64 << (bits - 1);
                    for _ in 0..8 {
                        w.signed(r.range(-half + 1, half - 1), bits);
                    }
                }
            }
        }
        if sss == ssc - 1 || aspf {
            w.put(0xFFFF, 16);
        }
    }
}
