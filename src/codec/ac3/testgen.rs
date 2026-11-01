//! A writer of random but valid AC-3 frames, for comparing this decoder with another one. No common
//! encoder uses short blocks, delta bit allocation, skip fields or every coupling form, and real
//! films do, so the streams are made here: every field is drawn at random within the syntax, and
//! the mantissas are random bits of the length the bit allocation asks for. A wrong table or a wrong
//! step then shows as different sound, or the other decoder loses the frame.

use super::tables::KBPS;
use super::{BINS, BLOCKS, CPL, Delta, Header, LFE, MAX_COUPLING_BANDS, State, crc16, five_eighths};
use crate::codec::flac::BitWriter;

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
}

/// What one stream may use.
#[derive(Clone, Copy, Debug)]
pub struct Plan {
    pub fscod: u32,
    pub acmod: u32,
    pub lfe: bool,
    pub coupling: bool,
    pub short_blocks: bool,
    pub delta: bool,
    pub frames: usize,
}

fn exponent_block(
    rng: &mut Rng,
    w: &mut BitWriter,
    exps: &mut [u8; BINS],
    first: i32,
    start: usize,
    n: usize,
    rep: usize,
) {
    let mut prev = first;
    let mut at = start;
    for _ in 0..n {
        let mut group = 0u64;
        for _ in 0..3 {
            let low = (-2).max(-prev);
            let high = 2.min(22 - prev);
            let d = low + rng.below((high - low + 1) as u64) as i32;
            prev += d;
            group = group * 5 + (d + 2) as u64;
            for _ in 0..rep {
                exps[at] = prev as u8;
                at += 1;
            }
        }
        w.put(group, 7);
    }
}

/// Segments stay inside the bands left above `first`, the channel's first band.
fn delta_of(rng: &mut Rng, w: &mut BitWriter, d: &mut Delta, first: usize) {
    let mut band = first;
    d.segments = 0;
    for seg in 0..1 + rng.below(8) as usize {
        let (offset, length) = (rng.below(8) as usize, rng.below(6) as usize);
        if band + offset + length >= 50 {
            break;
        }
        band += offset + length;
        d.offset[seg] = offset as u8;
        d.length[seg] = length as u8;
        d.value[seg] = rng.below(8) as u8;
        d.segments = seg + 1;
    }
    if d.segments == 0 {
        d.segments = 1;
        d.offset[0] = 0;
        d.length[0] = 0;
        d.value[0] = 0;
    }
    w.put(d.segments as u64 - 1, 3);
    for seg in 0..d.segments {
        w.put(u64::from(d.offset[seg]), 5);
        w.put(u64::from(d.length[seg]), 4);
        w.put(u64::from(d.value[seg]), 3);
    }
}

/// One block; false when the mantissas no longer fit in `limit` bits.
fn block(rng: &mut Rng, w: &mut BitWriter, st: &mut State, plan: &Plan, blk: usize, limit: usize, start: bool) -> bool {
    let full = st.full;
    for ch in 0..full {
        // ffmpeg mixes its overlap around the first time channels differ in block length, whatever
        // the output layout: that first time is put here, where the overlap is still silence.
        let short = if start { ch == 0 } else { plan.short_blocks && rng.chance(50) };
        w.put(u64::from(short), 1);
    }
    for _ in 0..full {
        w.put(0, 1); // dither is random in both decoders
    }
    for _ in 0..1 + usize::from(st.acmod == 0) {
        // In dual mono ffmpeg gives each channel the other's gain, unlike section 7.7.1.2.
        let on = st.acmod != 0 && rng.chance(30);
        w.put(u64::from(on), 1);
        if on {
            w.put(0x80 + rng.below(0x60), 8);
        }
    }

    // Coupling.
    let new_cpl = blk == 0 || rng.chance(25);
    w.put(u64::from(new_cpl), 1);
    if new_cpl {
        st.coupling = plan.coupling && full >= 2 && st.acmod != 0 && rng.chance(80);
        w.put(u64::from(st.coupling), 1);
        st.in_coupling = [false; 5];
        if st.coupling {
            let first = rng.below(full as u64) as usize;
            for ch in 0..full {
                st.in_coupling[ch] = ch == first || rng.chance(70);
                w.put(u64::from(st.in_coupling[ch]), 1);
            }
            if st.acmod == 2 {
                st.phase_in_use = rng.chance(50);
                w.put(u64::from(st.phase_in_use), 1);
            }
            let begin = rng.below(8) as usize;
            let end = begin.saturating_sub(2) + rng.below(5) as usize + 1;
            let end = end.min(15);
            w.put(begin as u64, 4);
            w.put(end as u64, 4);
            let mut joined = [false; MAX_COUPLING_BANDS];
            for flag in joined.iter_mut().take(end + 3).skip(begin + 1) {
                *flag = rng.chance(40);
                w.put(u64::from(*flag), 1);
            }
            st.set_coupling_range(begin, end, &joined);
        } else {
            st.phase_in_use = false;
        }
    }
    if st.coupling {
        let mut any = false;
        for ch in (0..full).filter(|&c| st.in_coupling[c]) {
            // New coordinates after a new strategy, as ranges may have changed.
            let new = blk == 0 || new_cpl || rng.chance(50);
            w.put(u64::from(new), 1);
            if new {
                any = true;
                let master = rng.below(4);
                w.put(master, 2);
                for band in 0..st.cpl_bands {
                    let exp = rng.below(16) as u32;
                    let mant = rng.below(16) as u32;
                    w.put(u64::from(exp), 4);
                    w.put(u64::from(mant), 4);
                    let v = if exp == 15 { mant as f32 / 16.0 } else { (mant + 16) as f32 / 32.0 };
                    st.coord[ch][band] = v * 2f32.powi(-((exp + 3 * master as u32) as i32));
                }
            }
        }
        if st.acmod == 2 && st.phase_in_use && any {
            for band in 0..st.cpl_bands {
                st.phase[band] = rng.chance(50);
                w.put(u64::from(st.phase[band]), 1);
            }
        }
    }
    if st.acmod == 2 {
        let new = blk == 0 || rng.chance(50);
        w.put(u64::from(new), 1);
        if new {
            let bands = match (st.coupling, st.cpl_begin) {
                (true, 0) => 2,
                (true, 1 | 2) => 3,
                _ => 4,
            };
            st.rematrix = [false; 4];
            for flag in st.rematrix.iter_mut().take(bands) {
                *flag = rng.chance(50);
                w.put(u64::from(*flag), 1);
            }
        }
    }

    // Exponents. After a coupling change every channel needs new ones.
    let fresh = |rng: &mut Rng| 1 + rng.below(3) as usize;
    let cpl_strategy = if st.coupling {
        let s = if blk == 0 || new_cpl || rng.chance(60) { fresh(rng) } else { 0 };
        w.put(s as u64, 2);
        s
    } else {
        0
    };
    let mut strategy = [0usize; 5];
    for ch in 0..full {
        strategy[ch] = if blk == 0 || new_cpl || rng.chance(60) { fresh(rng) } else { 0 };
        w.put(strategy[ch] as u64, 2);
    }
    let lfe_new = st.lfe && (blk == 0 || rng.chance(50));
    if st.lfe {
        w.put(u64::from(lfe_new), 1);
    }
    for ch in 0..full {
        if strategy[ch] != 0 {
            if st.in_coupling[ch] {
                st.end[ch] = st.cpl_start;
            } else {
                let code = rng.below(61) as usize;
                w.put(code as u64, 6);
                st.end[ch] = (code + 12) * 3 + 37;
            }
        }
    }
    if cpl_strategy != 0 {
        let rep = 1 << (cpl_strategy - 1);
        let abs = 3 + rng.below(8) as i32;
        w.put(abs as u64, 4);
        let groups = (st.end[CPL] - st.cpl_start) / (3 * rep);
        exponent_block(rng, w, &mut st.exps[CPL], abs * 2, st.cpl_start, groups, rep);
    }
    for ch in 0..full {
        if strategy[ch] != 0 {
            let rep = 1 << (strategy[ch] - 1);
            let abs = 4 + rng.below(10) as i32;
            w.put(abs as u64, 4);
            st.exps[ch][0] = abs as u8;
            let groups = (st.end[ch] + 3 * rep - 4) / (3 * rep);
            exponent_block(rng, w, &mut st.exps[ch], abs, 1, groups, rep);
            w.put(rng.below(4), 2);
        }
    }
    if lfe_new {
        let abs = 4 + rng.below(10) as i32;
        w.put(abs as u64, 4);
        st.exps[LFE][0] = abs as u8;
        exponent_block(rng, w, &mut st.exps[LFE], abs, 1, 2, 1);
    }

    // Bit allocation.
    let new_ba = blk == 0 || rng.chance(30);
    w.put(u64::from(new_ba), 1);
    if new_ba {
        st.sdcycod = rng.below(4) as usize;
        st.fdcycod = rng.below(4) as usize;
        st.sgaincod = rng.below(4) as usize;
        st.dbpbcod = rng.below(4) as usize;
        st.floorcod = rng.below(8) as usize;
        for (v, bits) in [(st.sdcycod, 2), (st.fdcycod, 2), (st.sgaincod, 2), (st.dbpbcod, 2), (st.floorcod, 3)] {
            w.put(v as u64, bits);
        }
    }
    let new_snr = blk == 0 || new_cpl || rng.chance(40);
    w.put(u64::from(new_snr), 1);
    if new_snr {
        st.csnr = 8 + rng.below(16) as i32;
        w.put(st.csnr as u64, 6);
        let one = |rng: &mut Rng, w: &mut BitWriter, st: &mut State, ch: usize| {
            st.fsnr[ch] = rng.below(16) as i32;
            st.fgain[ch] = rng.below(8) as usize;
            w.put(st.fsnr[ch] as u64, 4);
            w.put(st.fgain[ch] as u64, 3);
        };
        if st.coupling {
            one(rng, w, st, CPL);
        }
        for ch in 0..full {
            one(rng, w, st, ch);
        }
        if st.lfe {
            one(rng, w, st, LFE);
        }
    }
    if st.coupling {
        let new = blk == 0 || new_cpl || rng.chance(30);
        w.put(u64::from(new), 1);
        if new {
            st.cpl_fleak = rng.below(8) as i32;
            st.cpl_sleak = rng.below(8) as i32;
            w.put(st.cpl_fleak as u64, 3);
            w.put(st.cpl_sleak as u64, 3);
        }
    }
    // Segments of a former coupling range may not fit the new one; they end with this block.
    let drop_cpl = new_cpl && st.delta[CPL].segments > 0;
    let new_delta = plan.delta && (drop_cpl || rng.chance(50));
    w.put(u64::from(new_delta), 1);
    if new_delta {
        // Reuse only what this frame sent: A/52 starts each frame with none, ffmpeg keeps the last.
        let draw = |rng: &mut Rng, reuse: bool| if reuse { rng.below(3) as u8 } else { 1 + rng.below(2) as u8 };
        if st.coupling {
            st.delta[CPL].mode = draw(rng, st.delta[CPL].segments > 0 && !new_cpl);
            w.put(u64::from(st.delta[CPL].mode), 2);
        }
        for ch in 0..full {
            st.delta[ch].mode = draw(rng, st.delta[ch].segments > 0);
            w.put(u64::from(st.delta[ch].mode), 2);
        }
        if st.coupling && st.delta[CPL].mode == 1 {
            let first = super::band_of(st.cpl_start);
            delta_of(rng, w, &mut st.delta[CPL], first);
        }
        if drop_cpl && st.delta[CPL].mode != 1 {
            st.delta[CPL] = Delta { mode: 2, ..Delta::default() };
        }
        for ch in 0..full {
            if st.delta[ch].mode == 1 {
                delta_of(rng, w, &mut st.delta[ch], 0);
            }
        }
    }
    let skip = rng.chance(20);
    w.put(u64::from(skip), 1);
    if skip {
        let bytes = rng.below(20);
        w.put(bytes, 9);
        for _ in 0..bytes {
            w.put(rng.below(256), 8);
        }
    }

    // Mantissas, in the order of the syntax, with leftovers of groups shared across channels.
    let mut groups = [0u32; 3];
    let mut write = |rng: &mut Rng, w: &mut BitWriter, bap: u8| match bap {
        0 => {}
        1 | 2 | 4 => {
            let (slot, per, bits, top) = match bap {
                1 => (0, 3, 5, 27),
                2 => (1, 3, 7, 125),
                _ => (2, 2, 7, 121),
            };
            if groups[slot] == 0 {
                w.put(rng.below(top), bits);
                groups[slot] = per;
            }
            groups[slot] -= 1;
        }
        3 => w.put(rng.below(7), 3),
        5 => w.put(rng.below(15), 4),
        _ => {
            let bits = super::MANTISSA_BITS[usize::from(bap) - 6];
            w.put(rng.next() & ((1 << bits) - 1), bits);
        }
    };
    let mut bap = [0u8; BINS];
    let mut got_cpl = false;
    for ch in 0..full {
        st.allocate(ch, &mut bap);
        for &p in bap.iter().take(st.end[ch]) {
            write(rng, w, p);
        }
        if st.coupling && st.in_coupling[ch] && !got_cpl {
            st.allocate(CPL, &mut bap);
            for &p in &bap[st.cpl_start..st.end[CPL]] {
                write(rng, w, p);
            }
            got_cpl = true;
        }
        if w.bit_len() > limit {
            return false;
        }
    }
    if st.lfe {
        st.allocate(LFE, &mut bap);
        for &p in bap.iter().take(7) {
            write(rng, w, p);
        }
    }
    w.bit_len() <= limit
}

/// The value for crc1 that leaves the first 5/8 of a frame with a remainder of 0.
fn solve_crc1(rest: &[u8]) -> u16 {
    let target = crc16(rest);
    // The CRC is linear: find the 16 bits at the front that cancel what the rest leaves.
    let mut basis = Vec::new();
    for bit in 0..16 {
        let mut probe = vec![0u8; rest.len() + 2];
        probe[..2].copy_from_slice(&(1u16 << bit).to_be_bytes());
        basis.push(crc16(&probe));
    }
    // A small Gaussian elimination over the 16 columns.
    let mut rows: Vec<(u16, u16)> = basis.iter().enumerate().map(|(b, &c)| (c, 1u16 << b)).collect();
    let (mut want, mut solution) = (target, 0u16);
    for bit in (0..16).rev() {
        let mask = 1u16 << bit;
        let Some(p) = rows.iter().position(|r| r.0 & mask != 0) else { continue };
        let pivot = rows.remove(p);
        for r in &mut rows {
            if r.0 & mask != 0 {
                r.0 ^= pivot.0;
                r.1 ^= pivot.1;
            }
        }
        if want & mask != 0 {
            want ^= pivot.0;
            solution ^= pivot.1;
        }
    }
    assert_eq!(want, 0);
    solution
}

/// One finished syncframe; `None` when a draw did not fit (try another).
fn frame(rng: &mut Rng, plan: &Plan, first: bool) -> Option<Vec<u8>> {
    let code = 36 + rng.below(2) as usize; // 640 kbit/s: room for what is drawn
    let kbps = KBPS[code >> 1];
    let words = match plan.fscod {
        0 => kbps * 2,
        1 => kbps * 320 / 147 + (code & 1) as u32,
        _ => kbps * 3,
    } as usize;
    let bytes = words * 2;
    let mut w = BitWriter::default();
    w.put(0x0B77, 16);
    w.put(0, 16);
    w.put(u64::from(plan.fscod), 2);
    w.put(code as u64, 6);
    w.put(8, 5);
    w.put(0, 3);
    let acmod = plan.acmod;
    w.put(u64::from(acmod), 3);
    if acmod & 1 != 0 && acmod != 1 {
        w.put(rng.below(3), 2);
    }
    if acmod & 4 != 0 {
        w.put(rng.below(3), 2);
    }
    if acmod == 2 {
        w.put(0, 2);
    }
    w.put(u64::from(plan.lfe), 1);
    for _ in 0..1 + usize::from(acmod == 0) {
        w.put(27, 5);
        w.put(0, 1);
        w.put(0, 1);
        w.put(0, 1);
    }
    w.put(0b10, 2);
    w.put(0, 3); // no time codes, no additional bsi
    let h =
        Header { sample_rate: 0, frame_bytes: bytes, acmod: acmod as u8, lfe: plan.lfe, fscod: plan.fscod as usize };
    let mut st = State::new(&h);
    let limit = (bytes - 4) * 8;
    for blk in 0..BLOCKS {
        if !block(rng, &mut w, &mut st, plan, blk, limit, first && blk == 0) {
            return None;
        }
    }
    let mut out = w.into_bytes();
    if out.len() > bytes - 3 {
        return None;
    }
    out.resize(bytes, 0);
    let n58 = five_eighths(bytes);
    let c1 = solve_crc1(&out[4..n58]);
    out[2..4].copy_from_slice(&c1.to_be_bytes());
    let n = out.len();
    let c2 = crc16(&out[2..n - 2]);
    out[n - 2..].copy_from_slice(&c2.to_be_bytes());
    Some(out)
}

/// A stream of `plan.frames` frames.
pub fn stream(seed: u64, plan: &Plan) -> Vec<u8> {
    let mut rng = Rng(seed | 1);
    let mut out = Vec::new();
    let mut made = 0;
    while made < plan.frames {
        if let Some(f) = frame(&mut rng, plan, made == 0) {
            out.extend(f);
            made += 1;
        }
    }
    out
}

/// The plan of test stream `i`: every channel mode and each feature, in turn.
pub fn plan(i: u64) -> Plan {
    Plan {
        fscod: (i % 3) as u32,
        acmod: (i % 8) as u32,
        lfe: i.is_multiple_of(2),
        coupling: i % 3 != 1,
        short_blocks: i % 4 != 2,
        delta: i % 5 >= 2,
        frames: 6,
    }
}
