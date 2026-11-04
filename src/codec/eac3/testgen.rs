//! A writer of random but valid E-AC-3 frames, for comparing this decoder with another one. ffmpeg's
//! encoder writes six blocks and none of AHT, spectral extension or frame exponent strategies, and
//! films from other encoders do, so the streams are made here: every field is drawn at random within
//! the syntax of Annex E, and the mantissas are random bits of the length the bit allocation asks for.
//! A wrong table or a wrong step then shows as different sound, or the other decoder loses the frame.

use super::tables::{DEFAULT_CPL_BANDS, DEFAULT_SPX_BANDS, FRAME_EXP, HEBAP, SPX_BAND};
use super::{GAQ_BITS, SPX_SUBBANDS, VQ_BITS, ceil_log2};
use crate::codec::ac3::tables::{MANTISSA_BITS, band_of};
use crate::codec::ac3::testgen::Rng;
use crate::codec::ac3::{BINS, CHANNELS, CPL, Delta, Header, LFE, MAX_COUPLING_BANDS, State, crc16};
use crate::codec::flac::BitWriter;

/// What a stream turned on after block 0 (coupling or spectral extension, at which block), for the experiments.
pub static LATE_LOG: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// What one stream may use.
#[derive(Clone, Copy, Debug)]
pub struct Plan {
    /// `fscod` 0 to 2, or 3 + `fscod2` for the half rates.
    pub rate: u32,
    pub blocks: usize,
    pub acmod: u32,
    pub lfe: bool,
    pub coupling: bool,
    pub spx: bool,
    /// Spectral extension noise: random in both decoders, so off for an exact comparison.
    pub spx_noise: bool,
    pub aht: bool,
    pub frame_exps: bool,
    pub short_blocks: bool,
    pub delta: bool,
    /// Transient pre-noise data in the frames (which this decoder reads and does not apply).
    pub transients: bool,
    /// Optional syntax that may be drawn, by bit (see the uses of `extras`): all of it normally.
    pub extras: u32,
    pub frames: usize,
    /// A dependent substream (`strmtyp` 1) instead of an independent one: `Some(map)` with the `chanmap` it sends
    /// (`None` for `chanmape` 0).
    pub dependent: Option<Option<u16>>,
    /// SNR offsets sent per block (`snroffststr` 1 or 2) and the placement rule of their fields, for finding which
    /// one another decoder follows (the values are those of the frame-based stream with the same seed).
    pub snr: (u32, u32),
    /// Spectral extension and coupling may turn on in a block after block 0 (bit 1 coupling, bit 2 SPX).
    pub late: u32,
}

/// Per-frame things the blocks share, as the decoder keeps them.
struct Gen {
    plan: Plan,
    full: usize,
    strmtyp: u32,
    /// The blocks where the coupling and the spectral extension strategies are sent.
    new: [bool; 6],
    cpl_in_use: [bool; 6],
    cpl_exp: [u8; 6],
    ch_exp: [[u8; 5]; 6],
    lfe_exp: [bool; 6],
    aht: [bool; CHANNELS],
    snr_strategy: u32,
    snr_rule: u32,
    /// `csnroffst` and the fine offset of every channel, sent per block.
    snr_vals: (u64, u64),
    blksw: bool,
    bamode: bool,
    fgain: bool,
    dba: bool,
    skip: bool,
    spx_in_use: bool,
    spx_chans: [bool; 5],
    spx_begf: usize,
    spx_begin: usize,
    spx_bands: usize,
    spx_joined: [bool; SPX_SUBBANDS],
    first_spx_co: [bool; 5],
    first_cpl_co: [bool; 5],
    first_cpl_leak: bool,
    cpl_joined: [bool; MAX_COUPLING_BANDS],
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
        (d.offset[0], d.length[0], d.value[0]) = (0, 0, 0);
    }
    w.put(d.segments as u64 - 1, 3);
    for seg in 0..d.segments {
        w.put(u64::from(d.offset[seg]), 5);
        w.put(u64::from(d.length[seg]), 4);
        w.put(u64::from(d.value[seg]), 3);
    }
}

/// Random bits, in pieces the writer takes.
fn noise_bits(rng: &mut Rng, w: &mut BitWriter, mut bits: usize) {
    while bits > 0 {
        let n = bits.min(32);
        w.put(rng.next() & ((1 << n) - 1), n as u32);
        bits -= n;
    }
}

/// A signed value of `bits` bits other than the most negative one.
fn symmetric(rng: &mut Rng, bits: u32) -> u64 {
    let top = 1u64 << (bits - 1);
    let v = rng.below(2 * top - 1) as i64 - (top as i64 - 1);
    (v as u64) & ((1u64 << bits) - 1)
}

/// The mantissas of an AHT channel for the whole frame.
fn aht_mantissas(rng: &mut Rng, w: &mut BitWriter, st: &State, ch: usize) {
    let (start, end) = match ch {
        CPL => (st.cpl_start, st.end[CPL]),
        LFE => (0, 7),
        _ => (0, st.end[ch]),
    };
    let mut hebap = [0u8; BINS];
    st.allocate_with(ch, &mut hebap, &HEBAP);
    let gaqmod = rng.below(4) as u32;
    w.put(u64::from(gaqmod), 2);
    let endbap = if gaqmod < 2 { 12 } else { 17 };
    let active = hebap[start..end].iter().filter(|&&h| h > 7 && h < endbap).count();
    let mut gains = vec![1u8; active];
    match gaqmod {
        1 | 2 => {
            for g in &mut gains {
                let on = rng.chance(50);
                w.put(u64::from(on), 1);
                if on {
                    *g = if gaqmod == 1 { 2 } else { 4 };
                }
            }
        }
        3 => {
            for n in 0..active.div_ceil(3) {
                let code = rng.below(27);
                w.put(code, 5);
                for (k, mapped) in [code / 9, code % 9 / 3, code % 3].into_iter().enumerate() {
                    if let Some(g) = gains.get_mut(3 * n + k) {
                        *g = [1, 2, 4][mapped as usize];
                    }
                }
            }
        }
        _ => {}
    }
    let mut next = 0;
    for &h in &hebap[start..end] {
        if h >= 8 {
            let m = GAQ_BITS[usize::from(h - 8)];
            let gain = if h < endbap {
                next += 1;
                gains[next - 1]
            } else {
                1
            };
            for _ in 0..6 {
                if gain == 1 {
                    w.put(symmetric(rng, m), m);
                    continue;
                }
                let (small, large) = if gain == 2 { (m - 1, m - 1) } else { (m - 2, m) };
                if rng.chance(30) {
                    w.put(1 << (small - 1), small); // the tag of a large mantissa
                    w.put(rng.next() & ((1 << large) - 1), large);
                } else {
                    w.put(symmetric(rng, small), small);
                }
            }
        } else if h > 0 {
            let bits = VQ_BITS[usize::from(h - 1)];
            w.put(rng.next() & ((1 << bits) - 1), bits);
        }
    }
}

/// Spectral extension and coupling strategies of a block where they are new.
fn strategies(rng: &mut Rng, w: &mut BitWriter, st: &mut State, g: &mut Gen, blk: usize) {
    let full = g.full;
    let plan = g.plan;
    let was_on = g.spx_in_use;
    g.spx_in_use = plan.spx && rng.chance(85);
    // Likewise for spectral extension: ffmpeg and the standard part where it turns on mid-frame.
    if blk > 0 && !was_on && plan.late & 2 == 0 {
        g.spx_in_use = false;
    }
    if g.spx_in_use
        && blk > 0
        && !was_on
        && let Ok(mut log) = LATE_LOG.lock()
    {
        log.push_str(&format!("spx@{blk} acmod{} ", st.acmod));
    }
    w.put(u64::from(g.spx_in_use), 1);
    if g.spx_in_use {
        loop {
            let begf = rng.below(8) as usize;
            let endf = rng.below(8) as usize;
            let strtf = rng.below(4) as usize;
            let begin = if begf < 6 { begf + 2 } else { begf * 2 - 3 };
            let end = if endf < 3 { endf + 5 } else { endf * 2 + 3 };
            if end <= begin || strtf >= begin {
                continue;
            }
            let mut joined = g.spx_joined;
            let write_bands = rng.chance(60);
            if write_bands {
                for flag in joined.iter_mut().take(end).skip(begin + 1) {
                    *flag = rng.chance(40);
                }
            }
            // Without noise the last band must be at least 1/16 of the end bin wide.
            let mut last = 12;
            for sub in (begin + 1..end).rev() {
                if !joined[sub] {
                    break;
                }
                last += 12;
            }
            if !plan.spx_noise && last * 16 < SPX_BAND[end] {
                continue;
            }
            for ch in 0..full {
                g.spx_chans[ch] = st.acmod == 1 || ch == 0 || rng.chance(70);
                if st.acmod != 1 {
                    w.put(u64::from(g.spx_chans[ch]), 1);
                }
            }
            w.put(strtf as u64, 2);
            w.put(begf as u64, 3);
            w.put(endf as u64, 3);
            w.put(u64::from(write_bands), 1);
            if write_bands {
                for &flag in joined.iter().take(end).skip(begin + 1) {
                    w.put(u64::from(flag), 1);
                }
            }
            g.spx_joined = joined;
            g.spx_begf = begf;
            g.spx_begin = begin;
            g.spx_bands = 1 + (begin + 1..end).filter(|&s| !joined[s]).count();
            break;
        }
    } else {
        g.spx_chans = [false; 5];
        g.first_spx_co = [true; 5];
    }
    let _ = blk;
}

/// One block; false when the mantissas no longer fit in `limit` bits.
#[allow(clippy::too_many_lines)]
fn block(rng: &mut Rng, w: &mut BitWriter, st: &mut State, g: &mut Gen, blk: usize, limit: usize, start: bool) -> bool {
    let full = g.full;
    let plan = g.plan;
    if g.blksw {
        for ch in 0..full {
            // ffmpeg mixes its overlap around the first time channels differ in block length.
            let short = if start { ch == 0 } else { plan.short_blocks && rng.chance(50) };
            st.short[ch] = short;
            w.put(u64::from(short), 1);
        }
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

    // Spectral extension, drawn with the coupling strategy (both are new in the same blocks).
    let new = g.new[blk];
    if blk > 0 {
        w.put(u64::from(new), 1);
    }
    if new {
        strategies(rng, w, st, g, blk);
    }
    if g.spx_in_use {
        for ch in 0..full {
            if !g.spx_chans[ch] {
                g.first_spx_co[ch] = true;
                continue;
            }
            let first = std::mem::take(&mut g.first_spx_co[ch]);
            let new_co = first || new || rng.chance(50);
            if !first {
                w.put(u64::from(new_co), 1);
            }
            if new_co {
                w.put(if plan.spx_noise { rng.below(32) } else { 31 }, 5);
                w.put(rng.below(4), 2);
                for _ in 0..g.spx_bands {
                    w.put(rng.below(16), 4);
                    w.put(rng.below(4), 2);
                }
            }
        }
    }

    // Coupling.
    if new && st.acmod > 1 {
        if g.cpl_in_use[blk] {
            w.put(0, 1); // no enhanced coupling
            for ch in 0..full {
                st.in_coupling[ch] = st.acmod == 2 || ch == 0 || plan.late & 4 != 0 || rng.chance(70);
                if st.acmod != 2 {
                    w.put(u64::from(st.in_coupling[ch]), 1);
                }
            }
            if st.acmod == 2 {
                st.phase_in_use = plan.late & 16 == 0 && rng.chance(50);
                w.put(u64::from(st.phase_in_use), 1);
            }
            let (begin, stop) = if g.spx_in_use {
                let stop = if g.spx_begf < 6 { g.spx_begf + 1 } else { g.spx_begf * 2 - 4 };
                let begin = rng.below(stop as u64) as usize;
                w.put(begin as u64, 4);
                (begin, stop)
            } else {
                let begin = rng.below(8) as usize;
                let endf = (begin.saturating_sub(2) + rng.below(5) as usize + 1).min(15);
                w.put(begin as u64, 4);
                w.put(endf as u64, 4);
                (begin, endf + 3)
            };
            let write = plan.late & 8 == 0 && rng.chance(60);
            w.put(u64::from(write), 1);
            if write {
                for sub in begin + 1..stop {
                    g.cpl_joined[sub] = rng.chance(40);
                    w.put(u64::from(g.cpl_joined[sub]), 1);
                }
            }
            st.set_coupling_subbands(begin, stop, &g.cpl_joined);
        } else {
            st.in_coupling = [false; 5];
            st.phase_in_use = false;
            g.first_cpl_co = [true; 5];
            g.first_cpl_leak = true;
        }
    }
    st.coupling = g.cpl_in_use[blk];
    if st.coupling {
        let mut any = false;
        for ch in 0..full {
            if !st.in_coupling[ch] {
                g.first_cpl_co[ch] = true;
                continue;
            }
            let first = std::mem::take(&mut g.first_cpl_co[ch]);
            let new_co = first || new || rng.chance(50);
            if !first {
                w.put(u64::from(new_co), 1);
            }
            if new_co {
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
        let fresh = blk == 0 || rng.chance(50);
        if blk > 0 {
            w.put(u64::from(fresh), 1);
        }
        if fresh {
            let bands = if st.coupling {
                match st.cpl_begin {
                    0 => 2,
                    1 | 2 => 3,
                    _ => 4,
                }
            } else if g.spx_in_use && g.spx_begf < 2 {
                3
            } else {
                4
            };
            for _ in 0..bands {
                w.put(u64::from(rng.chance(50)), 1);
            }
        }
    }

    // Bandwidths and exponents.
    for ch in 0..full {
        if g.ch_exp[blk][ch] != 0 {
            st.end[ch] = if st.in_coupling[ch] && st.coupling {
                st.cpl_start
            } else if g.spx_in_use && g.spx_chans[ch] {
                SPX_BAND[g.spx_begin]
            } else {
                // ffmpeg dithers the empty bins of an AHT channel whatever dithflag says, so those channels stay
                // narrow and well supplied with bits: no empty bins to compare.
                let code = rng.below(if g.aht[ch] { 16 } else { 61 }) as usize;
                w.put(code as u64, 6);
                (code + 12) * 3 + 37
            };
        }
    }
    if st.coupling && g.cpl_exp[blk] != 0 {
        let rep = 1 << (g.cpl_exp[blk] - 1);
        let abs = 3 + rng.below(8) as i32;
        w.put(abs as u64, 4);
        let groups = (st.end[CPL] - st.cpl_start) / (3 * rep);
        exponent_block(rng, w, &mut st.exps[CPL], abs * 2, st.cpl_start, groups, rep);
    }
    for ch in 0..full {
        if g.ch_exp[blk][ch] != 0 {
            let rep = 1 << (g.ch_exp[blk][ch] - 1);
            let abs = 4 + rng.below(10) as i32;
            w.put(abs as u64, 4);
            st.exps[ch][0] = abs as u8;
            let groups = (st.end[ch] + 3 * rep - 4) / (3 * rep);
            exponent_block(rng, w, &mut st.exps[ch], abs, 1, groups, rep);
            w.put(rng.below(4), 2);
        }
    }
    if st.lfe && g.lfe_exp[blk] {
        let abs = 4 + rng.below(10) as i32;
        w.put(abs as u64, 4);
        st.exps[LFE][0] = abs as u8;
        exponent_block(rng, w, &mut st.exps[LFE], abs, 1, 2, 1);
    }

    // Bit allocation.
    if g.bamode {
        let fresh = blk == 0 || rng.chance(30);
        w.put(u64::from(fresh), 1);
        if fresh {
            st.sdcycod = rng.below(4) as usize;
            st.fdcycod = rng.below(4) as usize;
            st.sgaincod = rng.below(4) as usize;
            st.dbpbcod = rng.below(4) as usize;
            st.floorcod = rng.below(8) as usize;
            for (v, bits) in [(st.sdcycod, 2), (st.fdcycod, 2), (st.sgaincod, 2), (st.dbpbcod, 2), (st.floorcod, 3)] {
                w.put(v as u64, bits);
            }
        }
    } else {
        (st.sdcycod, st.fdcycod, st.sgaincod, st.dbpbcod, st.floorcod) = (2, 1, 1, 2, 7);
    }
    snr_fields(w, st, g, blk);
    let fgain = g.fgain && rng.chance(60);
    if g.fgain {
        w.put(u64::from(fgain), 1);
    }
    if !g.fgain || (blk == 0 && !fgain) {
        st.fgain = [4; CHANNELS];
    }
    if fgain {
        for ch in st.coupling.then_some(CPL).into_iter().chain(0..full).chain(st.lfe.then_some(LFE)) {
            st.fgain[ch] = rng.below(8) as usize;
            w.put(st.fgain[ch] as u64, 3);
        }
    }
    if g.strmtyp == 0 {
        let on = plan.extras & 512 != 0 && rng.chance(30);
        w.put(u64::from(on), 1);
        if on {
            w.put(rng.below(1024), 10);
        }
    }
    if st.coupling {
        let first = std::mem::take(&mut g.first_cpl_leak);
        let fresh = first || new || rng.chance(30);
        if !first {
            w.put(u64::from(fresh), 1);
        }
        if fresh {
            st.cpl_fleak = rng.below(8) as i32;
            st.cpl_sleak = rng.below(8) as i32;
            w.put(st.cpl_fleak as u64, 3);
            w.put(st.cpl_sleak as u64, 3);
        }
    }
    if g.dba {
        // Segments of a former coupling range may not fit the new one; they end with this block.
        let drop_cpl = new && st.delta[CPL].segments > 0;
        let new_delta = drop_cpl || rng.chance(50);
        w.put(u64::from(new_delta), 1);
        if new_delta {
            // Reuse only what this frame sent: A/52 starts each frame with none, ffmpeg keeps the last.
            let draw = |rng: &mut Rng, reuse: bool| if reuse { rng.below(3) as u8 } else { 1 + rng.below(2) as u8 };
            if st.coupling {
                st.delta[CPL].mode = draw(rng, st.delta[CPL].segments > 0 && !new);
                w.put(u64::from(st.delta[CPL].mode), 2);
            }
            for ch in 0..full {
                st.delta[ch].mode = draw(rng, st.delta[ch].segments > 0);
                w.put(u64::from(st.delta[ch].mode), 2);
            }
            if st.coupling && st.delta[CPL].mode == 1 {
                delta_of(rng, w, &mut st.delta[CPL], band_of(st.cpl_start));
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
    }
    if g.skip {
        let skip = rng.chance(20);
        w.put(u64::from(skip), 1);
        if skip {
            let bytes = rng.below(20);
            w.put(bytes, 9);
            noise_bits(rng, w, bytes as usize * 8);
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
            let bits = MANTISSA_BITS[usize::from(bap) - 6];
            w.put(rng.next() & ((1 << bits) - 1), bits);
        }
    };
    let mut bap = [0u8; BINS];
    let mut got_cpl = false;
    for ch in 0..full {
        if g.aht[ch] {
            if blk == 0 {
                aht_mantissas(rng, w, st, ch);
            }
        } else {
            st.allocate(ch, &mut bap);
            for &p in bap.iter().take(st.end[ch]) {
                write(rng, w, p);
            }
        }
        if st.coupling && st.in_coupling[ch] && !got_cpl {
            if g.aht[CPL] {
                if blk == 0 {
                    aht_mantissas(rng, w, st, CPL);
                }
            } else {
                st.allocate(CPL, &mut bap);
                for &p in &bap[st.cpl_start..st.end[CPL]] {
                    write(rng, w, p);
                }
            }
            got_cpl = true;
        }
        if w.bit_len() > limit {
            return false;
        }
    }
    if st.lfe {
        if g.aht[LFE] {
            if blk == 0 {
                aht_mantissas(rng, w, st, LFE);
            }
        } else {
            st.allocate(LFE, &mut bap);
            for &p in bap.iter().take(7) {
                write(rng, w, p);
            }
        }
    }
    w.bit_len() <= limit
}

/// `bsi` with every optional part drawn at random.
fn bsi(rng: &mut Rng, w: &mut BitWriter, plan: &Plan, strmtyp: u32) {
    let acmod = plan.acmod;
    let half = plan.rate >= 3;
    for _ in 0..1 + usize::from(acmod == 0) {
        w.put(27, 5); // dialnorm
        let compr = plan.extras & 1024 != 0 && rng.chance(30);
        w.put(u64::from(compr), 1);
        if compr {
            w.put(rng.below(256), 8);
        }
    }
    if strmtyp == 1 {
        w.put(u64::from(plan.dependent.flatten().is_some()), 1); // chanmape
        if let Some(map) = plan.dependent.flatten() {
            w.put(u64::from(map), 16);
        }
    }
    let optional = |rng: &mut Rng, w: &mut BitWriter, bits: usize| {
        let on = rng.chance(40);
        w.put(u64::from(on), 1);
        if on {
            noise_bits(rng, w, bits);
        }
    };
    let mixmdate = plan.extras & 1 != 0 && rng.chance(40);
    w.put(u64::from(mixmdate), 1);
    if mixmdate {
        if acmod > 2 {
            w.put(rng.below(4), 2);
        }
        if acmod & 1 != 0 && acmod > 2 {
            noise_bits(rng, w, 6);
        }
        if acmod & 4 != 0 {
            noise_bits(rng, w, 6);
        }
        if plan.lfe {
            optional(rng, w, 5);
        }
        if strmtyp == 0 {
            optional(rng, w, 6);
            if acmod == 0 {
                optional(rng, w, 6);
            }
            optional(rng, w, 6);
            let mixdef = rng.below(4);
            w.put(mixdef, 2);
            match mixdef {
                1 => noise_bits(rng, w, 5),
                2 => noise_bits(rng, w, 12),
                3 => {
                    let len = rng.below(4) as usize;
                    w.put(len as u64, 5);
                    noise_bits(rng, w, 8 * (len + 2));
                }
                _ => {}
            }
            if acmod < 2 {
                for _ in 0..1 + usize::from(acmod == 0) {
                    optional(rng, w, 14);
                }
            }
            let mixcfg = rng.chance(30);
            w.put(u64::from(mixcfg), 1);
            if mixcfg {
                if plan.blocks == 1 {
                    noise_bits(rng, w, 5);
                } else {
                    for _ in 0..plan.blocks {
                        optional(rng, w, 5);
                    }
                }
            }
        }
    }
    let infomdate = plan.extras & 2 != 0 && rng.chance(40);
    w.put(u64::from(infomdate), 1);
    if infomdate {
        noise_bits(rng, w, 5);
        if acmod == 2 {
            noise_bits(rng, w, 4);
        }
        if acmod >= 6 {
            noise_bits(rng, w, 2);
        }
        for _ in 0..1 + usize::from(acmod == 0) {
            optional(rng, w, 8);
        }
        if !half {
            w.put(0, 1); // sourcefscod
        }
    }
    if strmtyp == 0 && plan.blocks != 6 {
        w.put(rng.below(2), 1); // convsync
    }
    if strmtyp == 2 {
        let blkid = plan.blocks == 6 || rng.chance(50);
        if plan.blocks != 6 {
            w.put(u64::from(blkid), 1);
        }
        if blkid {
            noise_bits(rng, w, 6);
        }
    }
    let addbsie = plan.extras & 4 != 0 && rng.chance(20);
    w.put(u64::from(addbsie), 1);
    if addbsie {
        let bytes = rng.below(4) as usize;
        w.put(bytes as u64, 6);
        // Zeros: newer decoders read flags (Atmos) from the first bytes.
        w.put(0, 8);
        noise_bits(rng, w, bytes * 8);
    }
}

/// One finished syncframe; `None` when a draw did not fit (try another).
#[allow(clippy::too_many_lines)]
fn frame(rng: &mut Rng, plan: &Plan, first: bool) -> Option<Vec<u8>> {
    let words = 1100 + rng.below(949) as usize;
    let bytes = words * 2;
    let blocks = plan.blocks;
    let six = blocks == 6;
    let acmod = plan.acmod;
    let full = [2, 1, 2, 3, 3, 4, 4, 5][acmod as usize];
    let strmtyp = if plan.dependent.is_some() {
        1
    } else if plan.extras & 8 != 0 && rng.chance(20) {
        2
    } else {
        0
    };
    let mut w = BitWriter::default();
    w.put(0x0B77, 16);
    w.put(strmtyp, 2);
    w.put(0, 3);
    w.put(words as u64 - 1, 11);
    if plan.rate >= 3 {
        w.put(3, 2);
        w.put(u64::from(plan.rate - 3), 2);
    } else {
        w.put(u64::from(plan.rate), 2);
        w.put([0, 0, 1, 2, 2, 2, 3][blocks] as u64, 2);
    }
    w.put(u64::from(acmod), 3);
    w.put(u64::from(plan.lfe), 1);
    w.put(16, 5);
    bsi(rng, &mut w, plan, strmtyp as u32);

    let header = Header {
        sample_rate: 0,
        frame_bytes: bytes,
        acmod: acmod as u8,
        lfe: plan.lfe,
        fscod: (plan.rate % 3) as usize,
    };
    let mut st = State::new(&header);
    let expstre = !six || !plan.frame_exps;
    let ahte = six && plan.aht;
    if six {
        w.put(u64::from(expstre), 1);
        w.put(u64::from(ahte), 1);
    }
    let mut g = Gen {
        plan: *plan,
        full,
        strmtyp: strmtyp as u32,
        new: [false; 6],
        cpl_in_use: [false; 6],
        cpl_exp: [0; 6],
        ch_exp: [[0; 5]; 6],
        lfe_exp: [false; 6],
        aht: [false; CHANNELS],
        snr_strategy: plan.snr.0,
        snr_rule: plan.snr.1,
        snr_vals: (0, 0),
        blksw: first || (plan.short_blocks && rng.chance(70)),
        bamode: plan.extras & 64 != 0 && rng.chance(60),
        fgain: plan.extras & 128 != 0 && rng.chance(50),
        dba: plan.delta && rng.chance(70),
        skip: plan.extras & 32 != 0 && rng.chance(40),
        spx_in_use: false,
        spx_chans: [false; 5],
        spx_begf: 0,
        spx_begin: 0,
        spx_bands: 0,
        spx_joined: DEFAULT_SPX_BANDS,
        first_spx_co: [true; 5],
        first_cpl_co: [true; 5],
        first_cpl_leak: true,
        cpl_joined: DEFAULT_CPL_BANDS,
    };
    let transproce = plan.transients && rng.chance(60);
    let spxattene = plan.spx && rng.chance(60);
    w.put(u64::from(g.snr_strategy), 2);
    for flag in [transproce, g.blksw, true, g.bamode, g.fgain, g.dba, g.skip, spxattene] {
        w.put(u64::from(flag), 1);
    }
    // Strategies change only where every channel can send new exponents: not with AHT or frame
    // exponent strategies, which send them once.
    let fixed = ahte || !expstre;
    for blk in 0..blocks {
        g.new[blk] = blk == 0 || (!fixed && rng.chance(25));
    }
    if acmod > 1 {
        for blk in 0..blocks {
            if blk > 0 {
                w.put(u64::from(g.new[blk]), 1);
            }
            g.cpl_in_use[blk] = if g.new[blk] {
                // Coupling that was off in an earlier block of the frame stays off: ffmpeg does not agree with the
                // standard on turning it on mid-frame (docs/specs/streaming.md §34.4).
                let allowed = blk == 0 || g.cpl_in_use[blk - 1] || plan.late & 1 != 0;
                let on = allowed && plan.coupling && rng.chance(if ahte { 90 } else { 75 });
                if on
                    && blk > 0
                    && !g.cpl_in_use[blk - 1]
                    && let Ok(mut log) = LATE_LOG.lock()
                {
                    log.push_str(&format!("cpl@{blk} acmod{} ", st.acmod));
                }
                w.put(u64::from(on), 1);
                on
            } else {
                g.cpl_in_use[blk - 1]
            };
        }
    }
    let wants_aht: [bool; CHANNELS] = std::array::from_fn(|_| ahte && rng.chance(60));
    let fresh = |rng: &mut Rng| 1 + rng.below(3) as u8;
    if expstre {
        for blk in 0..blocks {
            if g.cpl_in_use[blk] {
                let s = if blk == 0 || g.new[blk] {
                    fresh(rng)
                } else if wants_aht[CPL] || !rng.chance(60) {
                    0
                } else {
                    fresh(rng)
                };
                g.cpl_exp[blk] = s;
                w.put(u64::from(s), 2);
            }
            for ch in 0..full {
                let s = if blk == 0 || g.new[blk] {
                    fresh(rng)
                } else if wants_aht[ch] || !rng.chance(60) {
                    0
                } else {
                    fresh(rng)
                };
                g.ch_exp[blk][ch] = s;
                w.put(u64::from(s), 2);
            }
        }
    } else {
        if acmod > 1 && g.cpl_in_use.contains(&true) {
            let row = if wants_aht[CPL] { 0 } else { rng.below(32) as usize };
            w.put(row as u64, 5);
            g.cpl_exp = FRAME_EXP[row];
        }
        for ch in 0..full {
            let row = if wants_aht[ch] { 0 } else { rng.below(32) as usize };
            w.put(row as u64, 5);
            for blk in 0..6 {
                g.ch_exp[blk][ch] = FRAME_EXP[row][blk];
            }
        }
    }
    if plan.lfe {
        for blk in 0..blocks {
            g.lfe_exp[blk] = blk == 0 || (!wants_aht[LFE] && rng.chance(50));
            w.put(u64::from(g.lfe_exp[blk]), 1);
        }
    }
    if strmtyp == 0 {
        let conv = six || rng.chance(50);
        if !six {
            w.put(u64::from(conv), 1);
        }
        if conv {
            noise_bits(rng, &mut w, 5 * full);
        }
    }
    if ahte {
        let coupled = g.cpl_in_use.iter().filter(|&&c| c).count();
        let regs = (0..6).filter(|&blk| g.new[blk] || g.cpl_exp[blk] != 0).count();
        if coupled == 6 && regs == 1 {
            g.aht[CPL] = rng.chance(60);
            w.put(u64::from(g.aht[CPL]), 1);
        }
        for ch in 0..full {
            if (0..6).filter(|&blk| g.ch_exp[blk][ch] != 0).count() == 1 {
                g.aht[ch] = rng.chance(70);
                w.put(u64::from(g.aht[ch]), 1);
            }
        }
        if plan.lfe && g.lfe_exp.iter().filter(|&&e| e).count() == 1 {
            g.aht[LFE] = rng.chance(60);
            w.put(u64::from(g.aht[LFE]), 1);
        }
    }
    {
        st.csnr = (if ahte { 30 } else { 8 }) + rng.below(16) as i32;
        let f = rng.below(16) as i32;
        if g.snr_strategy == 0 {
            w.put(st.csnr as u64, 6);
            w.put(f as u64, 4);
        }
        g.snr_vals = (st.csnr as u64, f as u64);
        st.fsnr = [f; CHANNELS];
    }
    if transproce {
        for _ in 0..full {
            let on = rng.chance(50);
            w.put(u64::from(on), 1);
            if on {
                noise_bits(rng, &mut w, 18);
            }
        }
    }
    if spxattene {
        for _ in 0..full {
            let on = rng.chance(50);
            w.put(u64::from(on), 1);
            if on {
                w.put(rng.below(32), 5);
            }
        }
    }
    if blocks > 1 {
        let on = plan.extras & 16 != 0 && rng.chance(40);
        w.put(u64::from(on), 1);
        if on {
            noise_bits(rng, &mut w, (blocks - 1) * (4 + ceil_log2(words)));
        }
    }

    let limit = (bytes - 4) * 8;
    for blk in 0..blocks {
        if !block(rng, &mut w, &mut st, &mut g, blk, limit, first && blk == 0) {
            return None;
        }
    }
    let mut out = w.into_bytes();
    if out.len() > bytes - 3 {
        return None;
    }
    out.resize(bytes, 0);
    let n = out.len();
    let crc = crc16(&out[2..n - 2]);
    out[n - 2..].copy_from_slice(&crc.to_be_bytes());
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

/// The plan of test stream `i`: every channel mode, block count and tool, in turn.
pub fn plan(i: u64) -> Plan {
    let half = i % 11 == 5;
    let blocks = if half { 6 } else { [6, 1, 6, 2, 6, 3][(i % 6) as usize] };
    Plan {
        rate: if half { 3 + (i % 3) as u32 } else { (i % 3) as u32 },
        blocks,
        acmod: (i % 8) as u32,
        lfe: i.is_multiple_of(2),
        coupling: i % 3 != 1,
        spx: i % 4 != 3,
        spx_noise: false,
        aht: blocks == 6 && i % 5 < 3,
        frame_exps: blocks == 6 && i % 7 >= 3,
        short_blocks: i % 4 != 2,
        delta: i % 5 >= 2,
        transients: i.is_multiple_of(3),
        extras: u32::MAX,
        frames: 6,
        dependent: None,
        snr: (0, 0),
        late: 0,
    }
}

/// Rewrites a six block frame of a full rate as the half rate with the same code (48 kHz as 24, 44.1 as 22.05,
/// 32 as 16 kHz): the bits stay and so does the bit allocation, which the half rate takes from the rate it
/// halves (Annex E §2.3.1.5), so the frame decodes like the full-rate one. ffmpeg's parser and decoder refuse
/// the half rates, so this is how they are tested.
pub(crate) fn make_half_rate(frame: &mut [u8]) {
    assert!(frame[4] >> 6 < 3 && (frame[4] >> 4) & 3 == 3, "a six block frame at a full rate");
    let fscod2 = frame[4] >> 6;
    frame[4] = (3 << 6) | (fscod2 << 4) | (frame[4] & 0x0F);
    let n = frame.len();
    let crc = crc16(&frame[2..n - 2]);
    frame[n - 2..].copy_from_slice(&crc.to_be_bytes());
}

/// A stream of access units: each frame of `main` followed by the frame of each of `deps` at the same position
/// (same block count and rate, as Annex E §2.3.1.2 asks), the way a 7.1 file holds them.
pub fn access_units(seed: u64, main: &Plan, deps: &[Plan]) -> Vec<u8> {
    let split = |s: Vec<u8>| -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let mut at = 0;
        while at < s.len() {
            let Ok(h) = super::parse_header(&s[at..]) else { break };
            let n = h.frame_bytes;
            out.push(s[at..at + n].to_vec());
            at += n;
        }
        out
    };
    let mains = split(stream(seed, main));
    let deps: Vec<Vec<Vec<u8>>> =
        deps.iter().enumerate().map(|(k, p)| split(stream(seed + 1000 + k as u64, p))).collect();
    let mut out = Vec::new();
    for (i, m) in mains.iter().enumerate() {
        out.extend_from_slice(m);
        for d in &deps {
            out.extend_from_slice(&d[i]);
        }
    }
    out
}

/// The SNR offsets of a block under `snroffststr` 1 or 2, written where `g.snr_rule` puts them. Every block says
/// the values of the frame-based stream, so the sound is the same whichever rule a decoder reads. Rules: 0 the
/// text of Annex E (block 0 has no `snroffste`, later blocks have one); 1 a flag in block 0 and nothing later;
/// 2 a flag in block 0 and the fields without a flag later; 3 a flag in every block; 4 block 0 without a flag
/// and nothing later.
fn snr_fields(w: &mut BitWriter, st: &State, g: &Gen, blk: usize) {
    if g.snr_strategy == 0 {
        return;
    }
    let (csnr, f) = g.snr_vals;
    let sent = blk % 2 == 1;
    let (flag, fields) = match (g.snr_rule, blk) {
        (0, 0) => (None, true),
        (0, _) => (Some(sent), sent),
        (1, 0) | (2, 0) | (3, 0) => (Some(true), true),
        (1, _) => (None, false),
        (2, _) => (None, true),
        (3, _) => (Some(sent), sent),
        (_, 0) => (None, true),
        _ => (None, false),
    };
    if let Some(flag) = flag {
        w.put(u64::from(flag), 1);
    }
    if fields {
        w.put(csnr, 6);
        if g.snr_strategy == 1 {
            w.put(f, 4);
        } else {
            let count = usize::from(st.coupling) + g.full + usize::from(st.lfe);
            for _ in 0..count {
                w.put(f, 4);
            }
        }
    }
}
