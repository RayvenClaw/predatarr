//! An AC-3 (Dolby Digital) decoder after ATSC A/52:2012 (docs/specs/streaming.md §21). Frames come
//! from files nobody vetted: each is checked against its CRCs, sizes and ranges before it counts,
//! and a frame that fails gives an error, not noise. Indexing stays inside fixed arrays whose
//! indices are validated here or masked by their bit width, so the two lints below are allowed for
//! this module, and `tests::random_frames_never_panic` drives it with damaged input.
#![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
#![allow(clippy::needless_range_loop)] // the loops read like the standard's pseudo code

pub(crate) mod imdct;
pub(crate) mod tables;
#[cfg(test)]
pub(crate) mod testgen;
#[cfg(test)]
pub(crate) mod tests;

use tables::{
    BAND_START, BAP, DB_PER_BIT, FAST_DECAY, FAST_GAIN, FLOOR, HEARING, KBPS, LOG_ADD, MANTISSA_BITS, REMATRIX_START,
    SLOW_DECAY, SLOW_GAIN, band_of,
};

/// Blocks in a syncframe and samples in a block.
pub const BLOCKS: usize = 6;
pub const BLOCK_SAMPLES: usize = 256;
/// Samples of one channel in a syncframe.
pub const FRAME_SAMPLES: usize = BLOCKS * BLOCK_SAMPLES;
pub(crate) const BINS: usize = 256;
/// Index of the low frequency channel and of the coupling channel beside the five full ones.
pub(crate) const LFE: usize = 5;
pub(crate) const CPL: usize = 6;
pub(crate) const CHANNELS: usize = 7;
const BANDS: usize = 50;
pub(crate) const MAX_COUPLING_BANDS: usize = 18;

/// Why a frame gives no sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Ac3Error {
    #[error("not an AC-3 syncframe")]
    NotAFrame,
    #[error("the frame is cut short")]
    Short,
    #[error("the frame fails its CRC")]
    Crc,
    #[error("the frame is damaged: {0}")]
    Bad(&'static str),
    /// A frame of E-AC-3 that this decoder leaves out on purpose (a dependent substream, a second
    /// programme, a coding tool it refuses), not a damaged one.
    #[error("the frame is left out: {0}")]
    Skipped(&'static str),
}

/// What the start of a syncframe says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub sample_rate: u32,
    /// The whole syncframe.
    pub frame_bytes: usize,
    pub acmod: u8,
    pub lfe: bool,
    pub(crate) fscod: usize,
}

impl Header {
    /// Full bandwidth channels of this audio coding mode.
    pub fn full_channels(&self) -> usize {
        [2, 1, 2, 3, 3, 4, 4, 5][usize::from(self.acmod & 7)]
    }
}

/// Reads the header at the start of `b`. Bitstream ids above 8 are the half-rate forms and E-AC-3.
pub fn parse_header(b: &[u8]) -> Result<Header, Ac3Error> {
    if b.len() < 7 {
        return Err(Ac3Error::Short);
    }
    if b[..2] != [0x0B, 0x77] {
        return Err(Ac3Error::NotAFrame);
    }
    let fscod = usize::from(b[4] >> 6);
    let frmsizecod = usize::from(b[4] & 0x3F);
    let bsid = b[5] >> 3;
    if fscod == 3 || frmsizecod > 37 || bsid > 8 {
        return Err(Ac3Error::NotAFrame);
    }
    let kbps = KBPS[frmsizecod >> 1];
    let words = match fscod {
        0 => kbps * 2,
        1 => kbps * 320 / 147 + (frmsizecod & 1) as u32,
        _ => kbps * 3,
    };
    let acmod = b[6] >> 5;
    // Skip the mix levels and surround mode to reach lfeon.
    let mut bit = 3 + 8 * 6;
    if acmod & 1 != 0 && acmod != 1 {
        bit += 2;
    }
    if acmod & 4 != 0 {
        bit += 2;
    }
    if acmod == 2 {
        bit += 2;
    }
    let lfe = b.get(bit / 8).ok_or(Ac3Error::Short)? >> (7 - bit % 8) & 1 == 1;
    Ok(Header { sample_rate: [48_000, 44_100, 32_000][fscod], frame_bytes: words as usize * 2, acmod, lfe, fscod })
}

/// CRC-16 with polynomial 0x8005 and no reflection; a right part leaves 0.
pub(crate) fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &b in data {
        crc ^= u16::from(b) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x8005 } else { crc << 1 };
        }
    }
    crc
}

/// Bytes of the first 5/8 of a frame (table 7.34).
pub(crate) fn five_eighths(frame_bytes: usize) -> usize {
    ((frame_bytes >> 2) + (frame_bytes >> 4)) << 1
}

pub(crate) struct Bits<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) pos: usize,
}

impl Bits<'_> {
    pub(crate) fn get(&mut self, n: u32) -> Result<u32, Ac3Error> {
        let mut v = 0u32;
        for _ in 0..n {
            let byte = *self.data.get(self.pos / 8).ok_or(Ac3Error::Bad("more bits than the frame holds"))?;
            v = (v << 1) | u32::from(byte >> (7 - self.pos % 8) & 1);
            self.pos += 1;
        }
        Ok(v)
    }

    pub(crate) fn flag(&mut self) -> Result<bool, Ac3Error> {
        Ok(self.get(1)? == 1)
    }

    pub(crate) fn skip(&mut self, n: usize) {
        self.pos += n;
    }
}

/// Delta bit allocation of one channel.
#[derive(Clone, Copy, Default)]
pub(crate) struct Delta {
    pub mode: u8,
    pub segments: usize,
    pub offset: [u8; 8],
    pub length: [u8; 8],
    pub value: [u8; 8],
}

/// What a block says, and what later blocks of the frame reuse.
#[derive(Clone)]
pub(crate) struct State {
    pub fscod: usize,
    pub acmod: u8,
    pub full: usize,
    pub lfe: bool,
    pub short: [bool; 5],
    pub dither: [bool; 5],
    pub drc: [f32; 2],
    pub coupling: bool,
    pub in_coupling: [bool; 5],
    pub phase_in_use: bool,
    pub cpl_begin: usize,
    pub cpl_end: usize,
    /// Band of each coupling sub-band, by sub-band number.
    pub sub_to_band: [usize; MAX_COUPLING_BANDS],
    pub cpl_bands: usize,
    pub coord: [[f32; MAX_COUPLING_BANDS]; 5],
    pub phase: [bool; MAX_COUPLING_BANDS],
    pub rematrix: [bool; 4],
    pub exps: [[u8; BINS]; CHANNELS],
    /// One past the last coded bin of each channel; for coupling also its first.
    pub end: [usize; CHANNELS],
    pub cpl_start: usize,
    pub sdcycod: usize,
    pub fdcycod: usize,
    pub sgaincod: usize,
    pub dbpbcod: usize,
    pub floorcod: usize,
    pub csnr: i32,
    pub fsnr: [i32; CHANNELS],
    pub fgain: [usize; CHANNELS],
    pub cpl_fleak: i32,
    pub cpl_sleak: i32,
    pub delta: [Delta; CHANNELS],
}

impl State {
    pub(crate) fn new(h: &Header) -> Box<State> {
        Box::new(State {
            fscod: h.fscod,
            acmod: h.acmod,
            full: h.full_channels(),
            lfe: h.lfe,
            short: [false; 5],
            dither: [false; 5],
            drc: [1.0; 2],
            coupling: false,
            in_coupling: [false; 5],
            phase_in_use: false,
            cpl_begin: 0,
            cpl_end: 0,
            sub_to_band: [0; MAX_COUPLING_BANDS],
            cpl_bands: 0,
            coord: [[0.0; MAX_COUPLING_BANDS]; 5],
            phase: [false; MAX_COUPLING_BANDS],
            rematrix: [false; 4],
            exps: [[0; BINS]; CHANNELS],
            end: [0, 0, 0, 0, 0, 7, 0],
            cpl_start: 0,
            sdcycod: 0,
            fdcycod: 0,
            sgaincod: 0,
            dbpbcod: 0,
            floorcod: 0,
            csnr: 0,
            fsnr: [0; CHANNELS],
            fgain: [0; CHANNELS],
            cpl_fleak: 0,
            cpl_sleak: 0,
            delta: [Delta::default(); CHANNELS],
        })
    }

    pub(crate) fn set_coupling_range(&mut self, begin: usize, end: usize, joined: &[bool; MAX_COUPLING_BANDS]) {
        self.set_coupling_subbands(begin, end + 3, joined);
    }

    /// Coupling from sub-band `begin` to before `stop` (`cplendf + 3`), with `begin < stop <= 18`.
    pub(crate) fn set_coupling_subbands(&mut self, begin: usize, stop: usize, joined: &[bool; MAX_COUPLING_BANDS]) {
        self.cpl_begin = begin;
        self.cpl_end = stop;
        self.cpl_start = begin * 12 + 37;
        self.end[CPL] = stop * 12 + 37;
        let mut band = 0;
        for sub in begin..stop {
            if sub > begin && !joined[sub] {
                band += 1;
            }
            self.sub_to_band[sub] = band;
        }
        self.cpl_bands = band + 1;
    }

    /// The bit allocation pointers of channel `ch` (section 7.2.2).
    pub(crate) fn allocate(&self, ch: usize, bap: &mut [u8; BINS]) {
        self.allocate_with(ch, bap, &BAP);
    }

    /// [`State::allocate`] with another final table: E-AC-3's `hebaptab` for AHT channels.
    pub(crate) fn allocate_with(&self, ch: usize, bap: &mut [u8; BINS], table: &[u8; 64]) {
        *bap = [0; BINS];
        let is_cpl = ch == CPL;
        let is_lfe = ch == LFE;
        let (start, end) = (if is_cpl { self.cpl_start } else { 0 }, self.end[ch]);
        if end <= start {
            return;
        }
        let snr = (((self.csnr - 15) << 4) + self.fsnr[ch]) << 2;
        if snr == -960 {
            return;
        }
        let sdecay = SLOW_DECAY[self.sdcycod];
        let fdecay = FAST_DECAY[self.fdcycod];
        let sgain = SLOW_GAIN[self.sgaincod];
        let dbknee = DB_PER_BIT[self.dbpbcod];
        let floor = FLOOR[self.floorcod];
        let fgain = FAST_GAIN[self.fgain[ch]];

        let mut psd = [0i32; BINS];
        for (p, &e) in psd.iter_mut().zip(&self.exps[ch]).take(end).skip(start) {
            *p = 3072 - (i32::from(e) << 7);
        }

        // Integration into the bands.
        let mut band_psd = [0i32; BANDS];
        let mut bin = start;
        let mut band = band_of(start);
        loop {
            let last = BAND_START[band + 1].min(end);
            band_psd[band] = psd[bin];
            bin += 1;
            while bin < last {
                let diff = band_psd[band] - psd[bin];
                let at = (diff.abs() >> 1).min(255) as usize;
                band_psd[band] = band_psd[band].max(psd[bin]) + LOG_ADD[at];
                bin += 1;
            }
            band += 1;
            if band >= BANDS || end <= BAND_START[band] {
                break;
            }
        }

        // The excitation function.
        let band_start = band_of(start);
        let band_end = band_of(end - 1) + 1;
        let mut excite = [0i32; BANDS];
        let (mut fast_leak, mut slow_leak) =
            if is_cpl { ((self.cpl_fleak << 8) + 768, (self.cpl_sleak << 8) + 768) } else { (0, 0) };
        let low = |a: i32, b0: i32, b1: i32, top: i32| {
            if b0 + 256 == b1 {
                top
            } else if b0 > b1 {
                (a - 64).max(0)
            } else {
                a
            }
        };
        let mut begin = band_start;
        if band_start == 0 {
            let mut lowcomp = low(0, band_psd[0], band_psd[1], 384);
            excite[0] = band_psd[0] - fgain - lowcomp;
            lowcomp = low(lowcomp, band_psd[1], band_psd[2], 384);
            excite[1] = band_psd[1] - fgain - lowcomp;
            begin = 7;
            for b in 2..7 {
                if !(is_lfe && b == 6) {
                    lowcomp = low(lowcomp, band_psd[b], band_psd[b + 1], 384);
                }
                fast_leak = band_psd[b] - fgain;
                slow_leak = band_psd[b] - sgain;
                excite[b] = fast_leak - lowcomp;
                if !(is_lfe && b == 6) && band_psd[b] <= band_psd[b + 1] {
                    begin = b + 1;
                    break;
                }
            }
            for b in begin..band_end.min(22) {
                if !(is_lfe && b == 6) {
                    lowcomp = if b < 7 {
                        low(lowcomp, band_psd[b], band_psd[b + 1], 384)
                    } else if b < 20 {
                        low(lowcomp, band_psd[b], band_psd[b + 1], 320)
                    } else {
                        (lowcomp - 128).max(0)
                    };
                }
                fast_leak = (fast_leak - fdecay).max(band_psd[b] - fgain);
                slow_leak = (slow_leak - sdecay).max(band_psd[b] - sgain);
                excite[b] = (fast_leak - lowcomp).max(slow_leak);
            }
            begin = 22;
        }
        for b in begin..band_end {
            fast_leak = (fast_leak - fdecay).max(band_psd[b] - fgain);
            slow_leak = (slow_leak - sdecay).max(band_psd[b] - sgain);
            excite[b] = fast_leak.max(slow_leak);
        }

        // The masking curve.
        let mut mask = [0i32; BANDS];
        for b in band_start..band_end {
            let knee = dbknee - band_psd[b];
            if knee > 0 {
                excite[b] += knee >> 2;
            }
            mask[b] = HEARING[b][self.fscod].max(excite[b]);
        }

        // From the channel's first band, as every decoder in use counts: the coupling channel's
        // bands are numbered from its own start, though section 7.2.2.6 writes 0.
        let d = &self.delta[ch];
        if !is_lfe && matches!(d.mode, 0 | 1) {
            let mut b = band_start;
            for seg in 0..d.segments {
                b += usize::from(d.offset[seg]);
                let change = if d.value[seg] >= 4 {
                    (i32::from(d.value[seg]) - 3) << 7
                } else {
                    (i32::from(d.value[seg]) - 4) << 7
                };
                for _ in 0..d.length[seg] {
                    if b < BANDS {
                        mask[b] += change;
                    }
                    b += 1;
                }
            }
        }

        // The pointers.
        let mut bin = start;
        let mut band = band_start;
        loop {
            let m = ((mask[band] - snr - floor).max(0) & 0x1FE0) + floor;
            let last = BAND_START[band + 1].min(end);
            while bin < last {
                bap[bin] = table[((psd[bin] - m) >> 5).clamp(0, 63) as usize];
                bin += 1;
            }
            band += 1;
            if band >= BANDS || end <= BAND_START[band] {
                break;
            }
        }
    }
}

/// Grouped mantissas left over within a block.
#[derive(Default)]
pub(crate) struct Groups {
    b1: [f32; 2],
    n1: usize,
    b2: [f32; 2],
    n2: usize,
    b4: f32,
    n4: usize,
}

fn level(code: u32, levels: u32) -> f32 {
    let code = code.min(levels - 1);
    (2.0 * code as f32 - (levels as f32 - 1.0)) / levels as f32
}

impl Groups {
    pub(crate) fn read(&mut self, b: &mut Bits<'_>, bap: u8) -> Result<f32, Ac3Error> {
        Ok(match bap {
            1 => {
                if self.n1 > 0 {
                    self.n1 -= 1;
                    self.b1[self.n1]
                } else {
                    let v = b.get(5)?;
                    self.b1 = [level(v % 3, 3), level(v % 9 / 3, 3)];
                    self.n1 = 2;
                    level(v / 9, 3)
                }
            }
            2 => {
                if self.n2 > 0 {
                    self.n2 -= 1;
                    self.b2[self.n2]
                } else {
                    let v = b.get(7)?;
                    self.b2 = [level(v % 5, 5), level(v % 25 / 5, 5)];
                    self.n2 = 2;
                    level(v / 25, 5)
                }
            }
            3 => level(b.get(3)?, 7),
            4 => {
                if self.n4 > 0 {
                    self.n4 = 0;
                    self.b4
                } else {
                    let v = b.get(7)?;
                    self.b4 = level(v % 11, 11);
                    self.n4 = 1;
                    level(v / 11, 11)
                }
            }
            5 => level(b.get(4)?, 15),
            _ => {
                let bits = MANTISSA_BITS[usize::from(bap) - 6];
                let v = b.get(bits)? as i32;
                let signed = (v << (32 - bits)) >> (32 - bits);
                signed as f32 / (1u32 << (bits - 1)) as f32
            }
        })
    }
}

/// One decoded syncframe: `channels` planes of `FRAME_SAMPLES` samples, in bitstream order with the
/// low frequency channel last, at nominal level 1.0.
pub struct Decoded {
    pub header: Header,
    pub channels: usize,
    pub pcm: Box<[[f32; FRAME_SAMPLES]; 6]>,
}

/// Keeps the half block that overlaps into the next frame.
pub struct Ac3Decoder {
    pub(crate) delay: Box<[[f32; BLOCK_SAMPLES]; 6]>,
    noise: u32,
}

impl Default for Ac3Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Ac3Decoder {
    pub fn new() -> Self {
        Ac3Decoder { delay: Box::new([[0.0; BLOCK_SAMPLES]; 6]), noise: 0x2545_F491 }
    }

    /// A uniform value in ±0.707 (section 7.3.4).
    pub(crate) fn dither(&mut self) -> f32 {
        let mut x = self.noise;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.noise = x;
        (x as i32 as f32 / i32::MAX as f32) * 0.707
    }

    /// Decodes the syncframe at the start of `frame`. After an error the next frame starts without
    /// its overlap, which is short and rare.
    pub fn decode(&mut self, frame: &[u8]) -> Result<Decoded, Ac3Error> {
        let result = self.decode_checked(frame);
        if result.is_err() {
            *self.delay = [[0.0; BLOCK_SAMPLES]; 6];
        }
        result
    }

    fn decode_checked(&mut self, frame: &[u8]) -> Result<Decoded, Ac3Error> {
        let h = parse_header(frame)?;
        let body = frame.get(..h.frame_bytes).ok_or(Ac3Error::Short)?;
        if crc16(&body[2..five_eighths(h.frame_bytes)]) != 0 || crc16(&body[2..]) != 0 {
            return Err(Ac3Error::Crc);
        }
        self.decode_body(&h, body)
    }

    fn decode_body(&mut self, h: &Header, body: &[u8]) -> Result<Decoded, Ac3Error> {
        let mut b = Bits { data: body, pos: 0 };
        skip_bsi(&mut b, h.acmod)?;
        let mut st = State::new(h);
        let mut pcm = Box::new([[0f32; FRAME_SAMPLES]; 6]);
        let lfe_plane = st.full;
        for blk in 0..BLOCKS {
            let mut coef = Box::new([[0f32; BINS]; 6]);
            self.read_block(&mut b, &mut st, blk, &mut coef)?;
            let range = blk * BLOCK_SAMPLES..(blk + 1) * BLOCK_SAMPLES;
            for ch in 0..st.full {
                imdct::block(&coef[ch], st.short[ch], &mut self.delay[ch], &mut pcm[ch][range.clone()]);
            }
            if st.lfe {
                imdct::block(&coef[LFE], false, &mut self.delay[LFE], &mut pcm[lfe_plane][range]);
            }
        }
        Ok(Decoded { header: *h, channels: st.full + usize::from(st.lfe), pcm })
    }

    fn read_block(
        &mut self,
        b: &mut Bits<'_>,
        st: &mut State,
        blk: usize,
        coef: &mut [[f32; BINS]; 6],
    ) -> Result<(), Ac3Error> {
        let full = st.full;
        for ch in 0..full {
            st.short[ch] = b.flag()?;
        }
        for ch in 0..full {
            st.dither[ch] = b.flag()?;
        }
        for i in 0..1 + usize::from(st.acmod == 0) {
            if b.flag()? {
                st.drc[i] = drc_gain(b.get(8)?);
            }
        }

        read_coupling(b, st, blk)?;

        if st.acmod == 2 {
            if b.flag()? {
                let bands = match (st.coupling, st.cpl_begin) {
                    (true, 0) => 2,
                    (true, 1 | 2) => 3,
                    _ => 4,
                };
                st.rematrix = [false; 4];
                for flag in st.rematrix.iter_mut().take(bands) {
                    *flag = b.flag()?;
                }
            } else if blk == 0 {
                return Err(Ac3Error::Bad("no rematrixing flags in block 0"));
            }
        }

        read_exponents(b, st, blk)?;
        read_allocation(b, st, blk)?;

        if b.flag()? {
            let bytes = b.get(9)? as usize;
            b.skip(bytes * 8);
        }

        // Mantissas: each channel in turn, the coupling channel after the first that is coupled.
        let mut baps = Box::new([[0u8; BINS]; CHANNELS]);
        for ch in 0..full {
            st.allocate(ch, &mut baps[ch]);
        }
        if st.coupling {
            st.allocate(CPL, &mut baps[CPL]);
        }
        if st.lfe {
            st.allocate(LFE, &mut baps[LFE]);
        }
        let mut groups = Groups::default();
        let mut cpl = [0f32; BINS];
        let mut got_cpl = false;
        for ch in 0..full {
            for bin in 0..st.end[ch] {
                let bap = baps[ch][bin];
                let m = if bap != 0 {
                    groups.read(b, bap)?
                } else if st.dither[ch] {
                    self.dither()
                } else {
                    0.0
                };
                coef[ch][bin] = scale(m, st.exps[ch][bin]);
            }
            if st.coupling && st.in_coupling[ch] && !got_cpl {
                for bin in st.cpl_start..st.end[CPL] {
                    let bap = baps[CPL][bin];
                    if bap != 0 {
                        cpl[bin] = scale(groups.read(b, bap)?, st.exps[CPL][bin]);
                    }
                }
                got_cpl = true;
            }
        }
        if st.lfe {
            for bin in 0..7 {
                let bap = baps[LFE][bin];
                if bap != 0 {
                    coef[LFE][bin] = scale(groups.read(b, bap)?, st.exps[LFE][bin]);
                }
            }
        }

        // Back from the coupling channel; dither comes after, so each channel gets its own.
        if st.coupling {
            for ch in (0..full).filter(|&c| st.in_coupling[c]) {
                for sub in st.cpl_begin..st.cpl_end {
                    let band = st.sub_to_band[sub];
                    let negate = st.phase_in_use && ch == 1 && st.phase[band];
                    let gain = st.coord[ch][band] * 8.0 * if negate { -1.0 } else { 1.0 };
                    for i in 0..12 {
                        let bin = sub * 12 + i + 37;
                        let value = if baps[CPL][bin] != 0 {
                            cpl[bin]
                        } else if st.dither[ch] {
                            scale(self.dither(), st.exps[CPL][bin])
                        } else {
                            0.0
                        };
                        coef[ch][bin] = value * gain;
                    }
                }
            }
        }

        if st.acmod == 2 {
            let end = st.end[0].min(st.end[1]);
            for band in 0..4 {
                if st.rematrix[band] {
                    for bin in REMATRIX_START[band]..REMATRIX_START[band + 1].min(end) {
                        let (l, r) = (coef[0][bin], coef[1][bin]);
                        coef[0][bin] = l + r;
                        coef[1][bin] = l - r;
                    }
                }
            }
        }

        for ch in 0..6 {
            let gain = if st.acmod == 0 && ch == 1 { st.drc[1] } else { st.drc[0] };
            if gain != 1.0 {
                coef[ch].iter_mut().for_each(|c| *c *= gain);
            }
        }
        Ok(())
    }

    /// Decodes without the CRC check, so that the tests can reach the parser with any bytes.
    #[cfg(test)]
    fn decode_unchecked(&mut self, frame: &[u8]) -> Result<Decoded, Ac3Error> {
        let h = parse_header(frame)?;
        self.decode_body(&h, frame.get(..h.frame_bytes).ok_or(Ac3Error::Short)?)
    }
}

pub(crate) fn scale(m: f32, exp: u8) -> f32 {
    m * f32::from_bits((127 - u32::from(exp)) << 23)
}

/// The gain of a `dynrng` byte (section 7.7.1.2).
pub(crate) fn drc_gain(v: u32) -> f32 {
    let shift = ((v >> 5) as i32 ^ 4) - 4;
    2f32.powi(shift) * (32 + (v & 31)) as f32 / 32.0
}

fn skip_bsi(b: &mut Bits<'_>, acmod: u8) -> Result<(), Ac3Error> {
    b.skip(16 + 16 + 8 + 5 + 3 + 3); // sync, crc1, rate and size, bsid, bsmod, acmod
    if acmod & 1 != 0 && acmod != 1 {
        b.skip(2);
    }
    if acmod & 4 != 0 {
        b.skip(2);
    }
    if acmod == 2 {
        b.skip(2);
    }
    b.skip(1); // lfeon
    for _ in 0..1 + usize::from(acmod == 0) {
        b.skip(5); // dialnorm
        for bits in [8, 8, 7] {
            if b.flag()? {
                b.skip(bits); // compr, langcod, mixlevel and roomtyp
            }
        }
    }
    b.skip(2); // copyrightb, origbs
    for _ in 0..2 {
        if b.flag()? {
            b.skip(14); // timecod1, timecod2 (or xbsi1, xbsi2)
        }
    }
    if b.flag()? {
        let bytes = b.get(6)? as usize + 1;
        b.skip(bytes * 8);
    }
    Ok(())
}

fn read_coupling(b: &mut Bits<'_>, st: &mut State, blk: usize) -> Result<(), Ac3Error> {
    let full = st.full;
    if b.flag()? {
        st.coupling = b.flag()?;
        st.in_coupling = [false; 5];
        if st.coupling {
            for ch in 0..full {
                st.in_coupling[ch] = b.flag()?;
            }
            if st.acmod == 2 {
                st.phase_in_use = b.flag()?;
            }
            let begin = b.get(4)? as usize;
            let end = b.get(4)? as usize;
            if begin >= end + 3 {
                return Err(Ac3Error::Bad("the coupling range is empty"));
            }
            let mut joined = [false; MAX_COUPLING_BANDS];
            for flag in joined.iter_mut().take(end + 3).skip(begin + 1) {
                *flag = b.flag()?;
            }
            st.set_coupling_range(begin, end, &joined);
        } else {
            st.phase_in_use = false;
        }
    } else if blk == 0 {
        return Err(Ac3Error::Bad("no coupling strategy in block 0"));
    }
    if !st.coupling {
        return Ok(());
    }
    let mut any = false;
    for ch in (0..full).filter(|&c| st.in_coupling[c]) {
        if b.flag()? {
            any = true;
            let master = b.get(2)?;
            for band in 0..st.cpl_bands {
                let exp = b.get(4)?;
                let mant = b.get(4)?;
                let value = if exp == 15 { mant as f32 / 16.0 } else { (mant + 16) as f32 / 32.0 };
                st.coord[ch][band] = value * 2f32.powi(-((exp + 3 * master) as i32));
            }
        } else if blk == 0 {
            return Err(Ac3Error::Bad("no coupling coordinates in block 0"));
        }
    }
    if st.acmod == 2 && st.phase_in_use && any {
        for band in 0..st.cpl_bands {
            st.phase[band] = b.flag()?;
        }
    }
    Ok(())
}

/// Fills `exps` from `start`; `ngroups` groups of three deltas, each held for `repeat` bins.
pub(crate) fn read_exps(
    b: &mut Bits<'_>,
    exps: &mut [u8; BINS],
    mut prev: i32,
    start: usize,
    ngroups: usize,
    repeat: usize,
) -> Result<(), Ac3Error> {
    let mut at = start;
    for _ in 0..ngroups {
        let group = b.get(7)?;
        if group > 124 {
            return Err(Ac3Error::Bad("an exponent group out of range"));
        }
        for delta in [group / 25, group % 25 / 5, group % 5] {
            prev += delta as i32 - 2;
            if !(0..=24).contains(&prev) {
                return Err(Ac3Error::Bad("an exponent out of range"));
            }
            for _ in 0..repeat {
                *exps.get_mut(at).ok_or(Ac3Error::Bad("too many exponents"))? = prev as u8;
                at += 1;
            }
        }
    }
    Ok(())
}

fn read_exponents(b: &mut Bits<'_>, st: &mut State, blk: usize) -> Result<(), Ac3Error> {
    let full = st.full;
    let cpl_strategy = if st.coupling { b.get(2)? as usize } else { 0 };
    let mut strategy = [0usize; 5];
    for s in strategy.iter_mut().take(full) {
        *s = b.get(2)? as usize;
    }
    let lfe_new = st.lfe && b.flag()?;
    if blk == 0 && ((st.coupling && cpl_strategy == 0) || strategy[..full].contains(&0) || (st.lfe && !lfe_new)) {
        return Err(Ac3Error::Bad("exponents reused in block 0"));
    }
    for ch in 0..full {
        if strategy[ch] != 0 {
            if st.in_coupling[ch] {
                st.end[ch] = st.cpl_start;
            } else {
                let code = b.get(6)? as usize;
                if code > 60 {
                    return Err(Ac3Error::Bad("a channel bandwidth out of range"));
                }
                st.end[ch] = (code + 12) * 3 + 37;
            }
        }
    }
    if st.coupling && cpl_strategy != 0 {
        let repeat = 1 << (cpl_strategy - 1);
        let abs = (b.get(4)? << 1) as i32;
        let groups = (st.end[CPL] - st.cpl_start) / (3 * repeat);
        read_exps(b, &mut st.exps[CPL], abs, st.cpl_start, groups, repeat)?;
    }
    for ch in 0..full {
        if strategy[ch] != 0 {
            let repeat = 1 << (strategy[ch] - 1);
            let abs = b.get(4)?;
            st.exps[ch][0] = abs as u8;
            let groups = (st.end[ch] + 3 * repeat - 4) / (3 * repeat);
            read_exps(b, &mut st.exps[ch], abs as i32, 1, groups, repeat)?;
            b.skip(2); // gainrng
        }
    }
    if lfe_new {
        let abs = b.get(4)?;
        st.exps[LFE][0] = abs as u8;
        read_exps(b, &mut st.exps[LFE], abs as i32, 1, 2, 1)?;
    }
    Ok(())
}

pub(crate) fn read_delta(b: &mut Bits<'_>, d: &mut Delta) -> Result<(), Ac3Error> {
    d.segments = b.get(3)? as usize + 1;
    for seg in 0..d.segments {
        d.offset[seg] = b.get(5)? as u8;
        d.length[seg] = b.get(4)? as u8;
        d.value[seg] = b.get(3)? as u8;
    }
    Ok(())
}

fn read_allocation(b: &mut Bits<'_>, st: &mut State, blk: usize) -> Result<(), Ac3Error> {
    let full = st.full;
    if b.flag()? {
        st.sdcycod = b.get(2)? as usize;
        st.fdcycod = b.get(2)? as usize;
        st.sgaincod = b.get(2)? as usize;
        st.dbpbcod = b.get(2)? as usize;
        st.floorcod = b.get(3)? as usize;
    } else if blk == 0 {
        return Err(Ac3Error::Bad("no bit allocation in block 0"));
    }
    if b.flag()? {
        st.csnr = b.get(6)? as i32;
        let mut read = |b: &mut Bits<'_>, ch: usize| -> Result<(), Ac3Error> {
            st.fsnr[ch] = b.get(4)? as i32;
            st.fgain[ch] = b.get(3)? as usize;
            Ok(())
        };
        if st.coupling {
            read(b, CPL)?;
        }
        for ch in 0..full {
            read(b, ch)?;
        }
        if st.lfe {
            read(b, LFE)?;
        }
    } else if blk == 0 {
        return Err(Ac3Error::Bad("no SNR offsets in block 0"));
    }
    if st.coupling {
        if b.flag()? {
            st.cpl_fleak = b.get(3)? as i32;
            st.cpl_sleak = b.get(3)? as i32;
        } else if blk == 0 {
            return Err(Ac3Error::Bad("no coupling leak in block 0"));
        }
    }
    if b.flag()? {
        if st.coupling {
            st.delta[CPL].mode = b.get(2)? as u8;
        }
        for ch in 0..full {
            st.delta[ch].mode = b.get(2)? as u8;
        }
        if (st.coupling && st.delta[CPL].mode == 3) || st.delta[..full].iter().any(|d| d.mode == 3) {
            return Err(Ac3Error::Bad("a reserved delta bit allocation mode"));
        }
        if st.coupling && st.delta[CPL].mode == 1 {
            read_delta(b, &mut st.delta[CPL])?;
        }
        for ch in 0..full {
            if st.delta[ch].mode == 1 {
                read_delta(b, &mut st.delta[ch])?;
            }
        }
    }
    Ok(())
}
