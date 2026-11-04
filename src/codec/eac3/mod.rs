//! An E-AC-3 (Dolby Digital Plus) decoder after ATSC A/52:2012 Annex E (docs/specs/streaming.md
//! §34). It plays independent substream 0 (`strmtyp` 0 and 2) with 1, 2, 3 or 6 blocks, the Adaptive
//! Hybrid Transform and spectral extension, and hands AC-3 frames (`bsid` up to 8) to the AC-3
//! decoder, whose bit allocation, mantissas, coupling and transforms it shares. Frames come from
//! files nobody vetted: each is checked against its CRC, sizes and ranges before it counts, and a
//! frame that fails gives an error, not noise. Indexing stays inside fixed arrays whose indices are
//! validated here or masked by their bit width, so the two lints below are allowed for this module,
//! and `tests::random_frames_never_panic` drives it with damaged input.
#![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
#![allow(clippy::needless_range_loop)] // the loops read like the standard's pseudo code

#[rustfmt::skip]
mod tables;
mod units;
pub use units::*;
#[cfg(test)]
pub(crate) mod testgen;
#[cfg(test)]
mod tests;

use std::sync::OnceLock;

use crate::codec::ac3::{
    self, Ac3Decoder, Ac3Error, BINS, Bits, CHANNELS, CPL, Groups, LFE, MAX_COUPLING_BANDS, State, crc16, drc_gain,
    imdct, read_delta, read_exps, scale,
};
use tables::{
    DEFAULT_CPL_BANDS, DEFAULT_SPX_BANDS, FRAME_EXP, HEBAP, REMAP, SPX_ATTEN, SPX_BAND, VQ1, VQ2, VQ3, VQ4, VQ5, VQ6,
    VQ7,
};

/// Samples in a block, and in the longest syncframe (six blocks).
pub const BLOCK_SAMPLES: usize = 256;
pub const FRAME_SAMPLES: usize = 6 * BLOCK_SAMPLES;
/// Spectral extension sub-bands (table E3.13).
const SPX_SUBBANDS: usize = 17;

/// What the start of a syncframe says. AC-3 frames inside an E-AC-3 track read as independent
/// substream 0 with six blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub sample_rate: u32,
    /// The whole syncframe.
    pub frame_bytes: usize,
    /// 0 independent, 1 dependent, 2 independent and converted from AC-3 (table E2.1).
    pub strmtyp: u8,
    pub substream: u8,
    pub blocks: usize,
    pub acmod: u8,
    pub lfe: bool,
    pub bsid: u8,
    /// The column of the hearing threshold table: `fscod`, or `fscod2` at the half rates.
    pub(crate) rate_code: usize,
    pub(crate) half_rate: bool,
    /// The custom channel map of a dependent substream (`chanmap`, table E2.5), if it sends one and the
    /// bytes at hand reach it.
    pub chanmap: Option<u16>,
}

impl Header {
    /// Samples of one channel in this frame.
    pub fn samples(&self) -> usize {
        self.blocks * BLOCK_SAMPLES
    }

    /// Full bandwidth channels of this audio coding mode.
    pub fn full_channels(&self) -> usize {
        [2, 1, 2, 3, 3, 4, 4, 5][usize::from(self.acmod & 7)]
    }

    /// Whether this is the substream this decoder plays: independent substream 0 (Annex E §3.8).
    pub fn is_main(&self) -> bool {
        self.strmtyp != 1 && self.substream == 0
    }
}

/// Reads the header at the start of `b`: E-AC-3 (`bsid` 11 to 16) or AC-3 (`bsid` up to 8). Annex
/// E §2.3.1.6 has a decoder mute on 9, 10 and above 16.
pub fn parse_header(b: &[u8]) -> Result<Header, Ac3Error> {
    if b.len() < 6 {
        return Err(Ac3Error::Short);
    }
    if b[..2] != [0x0B, 0x77] {
        return Err(Ac3Error::NotAFrame);
    }
    let bsid = b[5] >> 3;
    if bsid <= 8 {
        let h = ac3::parse_header(b)?;
        return Ok(Header {
            sample_rate: h.sample_rate,
            frame_bytes: h.frame_bytes,
            strmtyp: 0,
            substream: 0,
            blocks: 6,
            acmod: h.acmod,
            lfe: h.lfe,
            bsid,
            rate_code: h.fscod,
            half_rate: false,
            chanmap: None,
        });
    }
    let strmtyp = b[2] >> 6;
    if !(11..=16).contains(&bsid) || strmtyp == 3 {
        return Err(Ac3Error::NotAFrame);
    }
    let frmsiz = (usize::from(b[2] & 7) << 8) | usize::from(b[3]);
    let fscod = usize::from(b[4] >> 6);
    let code = usize::from((b[4] >> 4) & 3);
    // Table E2.2 and E2.3; the half rates always have six blocks (table E2.4).
    let (sample_rate, rate_code, blocks) = match (fscod, code) {
        (3, 3) => return Err(Ac3Error::NotAFrame),
        (3, c) => ([24_000, 22_050, 16_000][c], c, 6),
        (f, c) => ([48_000, 44_100, 32_000][f], f, [1, 2, 3, 6][c]),
    };
    Ok(Header {
        sample_rate,
        frame_bytes: (frmsiz + 1) * 2,
        strmtyp,
        substream: (b[2] >> 3) & 7,
        blocks,
        acmod: (b[4] >> 1) & 7,
        lfe: b[4] & 1 == 1,
        bsid,
        rate_code,
        half_rate: fscod == 3,
        chanmap: if strmtyp == 1 { read_chanmap(b, (b[4] >> 1) & 7) } else { None },
    })
}

/// `chanmape` and `chanmap` of a dependent substream (Annex E §2.2.2, table E1.2), behind `dialnorm` and `compr`.
fn read_chanmap(frame: &[u8], acmod: u8) -> Option<u16> {
    let mut b = Bits { data: frame, pos: 16 + 29 };
    for _ in 0..1 + usize::from(acmod == 0) {
        b.skip(5); // dialnorm
        if b.flag().ok()? {
            b.skip(8); // compr
        }
    }
    if b.flag().ok()? { u16::try_from(b.get(16).ok()?).ok() } else { None }
}

/// One decoded syncframe: `channels` planes of `header.samples()` samples (the rest of each plane is
/// silence), in bitstream order with the low frequency channel last, at nominal level 1.0.
pub struct Decoded {
    pub header: Header,
    pub channels: usize,
    pub pcm: Box<[[f32; FRAME_SAMPLES]; 6]>,
}

/// Spectral extension as the blocks of a frame set it (Annex E §2.3.3, §3.6).
#[derive(Clone, Copy, Default)]
struct Spx {
    in_use: bool,
    chans: [bool; 5],
    begf: usize,
    /// First bin copied, first bin made, one past the last made.
    copy_start: usize,
    begin: usize,
    end: usize,
    bands: usize,
    size: [usize; SPX_SUBBANDS],
    /// `spxbndstrc`, by sub-band: joined to the band before.
    joined: [bool; SPX_SUBBANDS],
    first_co: [bool; 5],
    co: [[f32; SPX_SUBBANDS]; 5],
    noise: [[f32; SPX_SUBBANDS]; 5],
    signal: [[f32; SPX_SUBBANDS]; 5],
    /// `spxattencod` of the channels that have one.
    atten: [Option<usize>; 5],
}

/// The mantissas of the channels coded with the Adaptive Hybrid Transform, read in the first block
/// and turned back into one set of coefficients per block (Annex E §3.4).
struct Aht {
    /// By channel (coupling and LFE at their usual indices), bin and block, before the exponent.
    coef: [[[f32; 6]; BINS]; CHANNELS],
    hebap: [[u8; BINS]; CHANNELS],
}

/// What `audfrm` says, and what the blocks of a frame pass on.
struct Frame {
    strmtyp: u8,
    blksw: bool,
    dith: bool,
    bamode: bool,
    fgain: bool,
    dba: bool,
    skip: bool,
    cpl_new: [bool; 6],
    cpl_in_use: [bool; 6],
    cpl_exp: [u8; 6],
    ch_exp: [[u8; 5]; 6],
    lfe_exp: [bool; 6],
    aht_in_use: [bool; CHANNELS],
    frm_csnr: i32,
    frm_fsnr: i32,
    spx: Spx,
    first_cpl_co: [bool; 5],
    first_cpl_leak: bool,
    cpl_joined: [bool; MAX_COUPLING_BANDS],
    have_exps: [bool; CHANNELS],
    have_ba: bool,
    aht: Option<Box<Aht>>,
}

/// Keeps the half block that overlaps into the next frame, shared with AC-3 frames in the track.
#[derive(Default)]
pub struct Eac3Decoder {
    ac3: Ac3Decoder,
}

/// Bits of a vector quantizer index, by hebap 1 to 7 (table E3.2).
const VQ_BITS: [u32; 7] = [2, 3, 4, 5, 7, 8, 9];
/// Bits of a gain adaptive mantissa, by hebap 8 to 19 (table E3.2).
const GAQ_BITS: [u32; 12] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14, 16];

/// The inverse DCT of Annex E §3.4.5: `C(k, m) = 2 Σ R_j X(k, j) cos(j (2m + 1) π / 12)`.
fn idct() -> &'static [[f32; 6]; 6] {
    static T: OnceLock<[[f32; 6]; 6]> = OnceLock::new();
    T.get_or_init(|| {
        let mut t = [[0f32; 6]; 6];
        for (m, row) in t.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                let r = if j == 0 { std::f64::consts::FRAC_1_SQRT_2 } else { 1.0 };
                let a = (j * (2 * m + 1)) as f64 * std::f64::consts::PI / 12.0;
                *v = (std::f64::consts::SQRT_2 * r * a.cos()) as f32;
            }
        }
        t
    })
}

fn signed(v: u32, bits: u32) -> i32 {
    ((v << (32 - bits)) as i32) >> (32 - bits)
}

fn fraction(v: i32, bits: u32) -> f32 {
    v as f32 / (1u32 << (bits - 1)) as f32
}

/// One mantissa of a GAQ bin of `hebap` 8 to 19 with gain 1, 2 or 4 (tables E3.5 and E3.6).
fn gaq_mantissa(b: &mut Bits<'_>, hebap: u8, gain: u8) -> Result<f32, Ac3Error> {
    let row = usize::from(hebap - 8);
    let m = GAQ_BITS[row];
    let remap = |x: f32, column: usize| match REMAP[row][usize::from(x < 0.0)][column] {
        Some((a, k)) => x + f32::from(a) / 32768.0 * x + f32::from(k) / 32768.0,
        None => x,
    };
    let (small, large, column) = match gain {
        1 => return Ok(remap(fraction(signed(b.get(m)?, m), m), 0)),
        2 => (m - 1, m - 1, 1),
        _ => (m - 2, m, 2),
    };
    let v = signed(b.get(small)?, small);
    if v == -(1 << (small - 1)) {
        // The tag: a large mantissa follows, at full level.
        Ok(remap(fraction(signed(b.get(large)?, large), large), column))
    } else {
        // A symmetric quantizer of 2^small - 1 points, divided by the gain (tables E3.5, E3.6).
        Ok(fraction(v, small) / f32::from(gain))
    }
}

fn vector(hebap: u8, index: usize) -> &'static [i16; 6] {
    match hebap {
        1 => &VQ1[index & 3],
        2 => &VQ2[index & 7],
        3 => &VQ3[index & 15],
        4 => &VQ4[index & 31],
        5 => &VQ5[index & 127],
        6 => &VQ6[index & 255],
        _ => &VQ7[index & 511],
    }
}

/// `ceiling(log2(words))` of the block start information (Annex E §2.3.2.27).
fn ceil_log2(words: usize) -> usize {
    (usize::BITS - words.saturating_sub(1).leading_zeros()) as usize
}

impl Eac3Decoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Decodes the syncframe at the start of `frame`. A frame of another substream is
    /// [`Ac3Error::Skipped`] and leaves the decoder as it was; after any other error the next frame
    /// starts without its overlap.
    pub fn decode(&mut self, frame: &[u8]) -> Result<Decoded, Ac3Error> {
        let h = parse_header(frame)?;
        if !h.is_main() {
            return Err(Ac3Error::Skipped("not independent substream 0"));
        }
        if h.bsid <= 8 {
            let d = self.ac3.decode(frame)?;
            return Ok(Decoded { header: h, channels: d.channels, pcm: d.pcm });
        }
        let result = self.decode_checked(&h, frame);
        if result.is_err() {
            *self.ac3.delay = [[0.0; BLOCK_SAMPLES]; 6];
        }
        result
    }

    /// Decodes a frame of a dependent substream (`strmtyp` 1): the channels it adds to, or replaces in, its
    /// independent substream (Annex E §3.8.2). Each dependent substream needs a decoder of its own.
    pub fn decode_dependent(&mut self, frame: &[u8]) -> Result<Decoded, Ac3Error> {
        let h = parse_header(frame)?;
        if h.strmtyp != 1 || h.bsid <= 8 {
            return Err(Ac3Error::Skipped("not a dependent substream"));
        }
        let result = self.decode_checked(&h, frame);
        if result.is_err() {
            *self.ac3.delay = [[0.0; BLOCK_SAMPLES]; 6];
        }
        result
    }

    fn decode_checked(&mut self, h: &Header, frame: &[u8]) -> Result<Decoded, Ac3Error> {
        let body = frame.get(..h.frame_bytes).ok_or(Ac3Error::Short)?;
        // One CRC over the whole frame but the sync word (Annex E §3.2).
        if body.len() < 8 || crc16(&body[2..]) != 0 {
            return Err(Ac3Error::Crc);
        }
        self.decode_body(h, body)
    }

    /// Decodes without the CRC check, so that the tests can reach the parser with any bytes.
    #[cfg(test)]
    fn decode_unchecked(&mut self, frame: &[u8]) -> Result<Decoded, Ac3Error> {
        let h = parse_header(frame)?;
        if !h.is_main() || h.bsid <= 8 {
            return Err(Ac3Error::Skipped("not E-AC-3"));
        }
        let result = self.decode_body(&h, frame.get(..h.frame_bytes).ok_or(Ac3Error::Short)?);
        if result.is_err() {
            *self.ac3.delay = [[0.0; BLOCK_SAMPLES]; 6];
        }
        result
    }

    fn decode_body(&mut self, h: &Header, body: &[u8]) -> Result<Decoded, Ac3Error> {
        let mut b = Bits { data: body, pos: 16 + 29 }; // sync word, then bsi up to bsid
        read_bsi(&mut b, h)?;
        let mut fr = read_audfrm(&mut b, h, body.len() / 2)?;
        let ac3h = ac3::Header {
            sample_rate: h.sample_rate,
            frame_bytes: h.frame_bytes,
            acmod: h.acmod,
            lfe: h.lfe,
            fscod: h.rate_code,
        };
        let mut st = State::new(&ac3h);
        let mut pcm = Box::new([[0f32; FRAME_SAMPLES]; 6]);
        let lfe_plane = st.full;
        for blk in 0..h.blocks {
            let mut coef = Box::new([[0f32; BINS]; 6]);
            self.read_block(&mut b, &mut fr, &mut st, blk, &mut coef)?;
            let range = blk * BLOCK_SAMPLES..(blk + 1) * BLOCK_SAMPLES;
            for ch in 0..st.full {
                imdct::block(&coef[ch], st.short[ch], &mut self.ac3.delay[ch], &mut pcm[ch][range.clone()]);
            }
            if st.lfe {
                imdct::block(&coef[LFE], false, &mut self.ac3.delay[LFE], &mut pcm[lfe_plane][range]);
            }
        }
        Ok(Decoded { header: *h, channels: st.full + usize::from(st.lfe), pcm })
    }

    /// Uniform noise of unit variance (spectral extension's `noise()`, Annex E §3.6.4.2.4).
    fn noise(&mut self) -> f32 {
        self.ac3.dither() * (3f32.sqrt() / 0.707)
    }

    fn read_block(
        &mut self,
        b: &mut Bits<'_>,
        fr: &mut Frame,
        st: &mut State,
        blk: usize,
        coef: &mut [[f32; BINS]; 6],
    ) -> Result<(), Ac3Error> {
        let full = st.full;
        for ch in 0..full {
            st.short[ch] = fr.blksw && b.flag()?;
        }
        for ch in 0..full {
            st.dither[ch] = !fr.dith || b.flag()?;
        }
        for i in 0..1 + usize::from(st.acmod == 0) {
            if b.flag()? {
                st.drc[i] = drc_gain(b.get(8)?);
            }
        }
        read_spx(b, fr, st, blk)?;
        read_coupling(b, fr, st, blk)?;

        if st.acmod == 2 && (blk == 0 || b.flag()?) {
            // nrematbd, Annex E §3.3.2.
            let bands = if st.coupling {
                match st.cpl_begin {
                    0 => 2,
                    1 | 2 => 3,
                    _ => 4,
                }
            } else if fr.spx.in_use && fr.spx.begf < 2 {
                3
            } else {
                4
            };
            st.rematrix = [false; 4];
            for flag in st.rematrix.iter_mut().take(bands) {
                *flag = b.flag()?;
            }
        }

        read_exponents(b, fr, st, blk)?;
        read_allocation(b, fr, st, blk)?;

        // Mantissas: each channel in turn, the coupling channel after the first that is coupled.
        let mut baps = Box::new([[0u8; BINS]; CHANNELS]);
        for ch in (0..full).chain(st.coupling.then_some(CPL)).chain(st.lfe.then_some(LFE)) {
            if !fr.aht_in_use[ch] {
                st.allocate(ch, &mut baps[ch]);
            }
        }
        let mut groups = Groups::default();
        let mut cpl = [0f32; BINS];
        let mut got_cpl = false;
        for ch in 0..full {
            if fr.aht_in_use[ch] {
                if blk == 0 {
                    read_aht(b, fr, st, ch)?;
                }
            } else {
                for bin in 0..st.end[ch] {
                    let bap = baps[ch][bin];
                    let m = if bap != 0 {
                        groups.read(b, bap)?
                    } else if st.dither[ch] {
                        self.ac3.dither()
                    } else {
                        0.0
                    };
                    coef[ch][bin] = scale(m, st.exps[ch][bin]);
                }
            }
            if st.coupling && st.in_coupling[ch] && !got_cpl {
                if fr.aht_in_use[CPL] {
                    if blk == 0 {
                        read_aht(b, fr, st, CPL)?;
                    }
                } else {
                    for bin in st.cpl_start..st.end[CPL] {
                        let bap = baps[CPL][bin];
                        if bap != 0 {
                            cpl[bin] = scale(groups.read(b, bap)?, st.exps[CPL][bin]);
                        }
                    }
                }
                got_cpl = true;
            }
        }
        if st.lfe {
            if fr.aht_in_use[LFE] {
                if blk == 0 {
                    read_aht(b, fr, st, LFE)?;
                }
            } else {
                for bin in 0..7 {
                    let bap = baps[LFE][bin];
                    if bap != 0 {
                        coef[LFE][bin] = scale(groups.read(b, bap)?, st.exps[LFE][bin]);
                    }
                }
            }
        }

        // The block's coefficients of the AHT channels, from what the first block read.
        if let Some(aht) = &fr.aht {
            for ch in (0..full).chain(st.coupling.then_some(CPL)).chain(st.lfe.then_some(LFE)) {
                if !fr.aht_in_use[ch] {
                    continue;
                }
                baps[ch] = aht.hebap[ch];
                let (start, end) = match ch {
                    CPL => (st.cpl_start, st.end[CPL]),
                    LFE => (0, 7),
                    _ => (0, st.end[ch]),
                };
                for bin in start..end {
                    let value = if aht.hebap[ch][bin] != 0 {
                        scale(aht.coef[ch][bin][blk], st.exps[ch][bin])
                    } else if ch < 5 && st.dither[ch] {
                        scale(self.ac3.dither(), st.exps[ch][bin])
                    } else {
                        0.0
                    };
                    if ch == CPL {
                        cpl[bin] = value;
                    } else {
                        coef[ch][bin] = value;
                    }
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
                            scale(self.ac3.dither(), st.exps[CPL][bin])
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
                    for bin in ac3::tables::REMATRIX_START[band]..ac3::tables::REMATRIX_START[band + 1].min(end) {
                        let (l, r) = (coef[0][bin], coef[1][bin]);
                        coef[0][bin] = l + r;
                        coef[1][bin] = l - r;
                    }
                }
            }
        }

        if fr.spx.in_use {
            for ch in (0..full).filter(|&c| fr.spx.chans[c]) {
                self.extend(&fr.spx, ch, &mut coef[ch]);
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

    /// High frequency synthesis of channel `ch` (Annex E §3.6.4).
    fn extend(&mut self, s: &Spx, ch: usize, c: &mut [f32; BINS]) {
        let mut wrapped = [false; SPX_SUBBANDS];
        let (mut copy, mut insert) = (s.copy_start, s.begin);
        for bnd in 0..s.bands {
            let size = s.size[bnd];
            if copy + size > s.begin {
                copy = s.copy_start;
                wrapped[bnd] = true;
            }
            for _ in 0..size {
                if copy == s.begin {
                    copy = s.copy_start;
                }
                c[insert] = c[copy];
                insert += 1;
                copy += 1;
            }
        }
        let mut rms = [0f32; SPX_SUBBANDS];
        let mut at = s.begin;
        for bnd in 0..s.bands {
            let size = s.size[bnd];
            let sum: f32 = c[at..at + size].iter().map(|v| v * v).sum();
            rms[bnd] = (sum / size as f32).sqrt();
            at += size;
        }
        if let Some(code) = s.atten[ch] {
            // A notch of five bins around the border, and around every place the copy wrapped.
            let a = SPX_ATTEN[code];
            let notch = |c: &mut [f32; BINS], centre: usize| {
                for (k, g) in [a[0], a[1], a[2], a[1], a[0]].into_iter().enumerate() {
                    c[centre - 2 + k] *= g;
                }
            };
            notch(c, s.begin);
            let mut start = s.begin + s.size[0];
            for bnd in 1..s.bands {
                if wrapped[bnd] {
                    notch(c, start);
                }
                start += s.size[bnd];
            }
        }
        let mut at = s.begin;
        for bnd in 0..s.bands {
            let noise = rms[bnd] * s.noise[ch][bnd];
            let signal = s.signal[ch][bnd];
            let gain = s.co[ch][bnd] * 32.0;
            for bin in at..at + s.size[bnd] {
                let n = if noise != 0.0 { self.noise() * noise } else { 0.0 };
                c[bin] = (c[bin] * signal + n) * gain;
            }
            at += s.size[bnd];
        }
    }
}

/// Reads `bsi` past `bsid`, keeping nothing: mixing and informational metadata are not used (§34.1).
fn read_bsi(b: &mut Bits<'_>, h: &Header) -> Result<(), Ac3Error> {
    let acmod = h.acmod;
    for _ in 0..1 + usize::from(acmod == 0) {
        b.skip(5); // dialnorm
        if b.flag()? {
            b.skip(8); // compr
        }
    }
    if h.strmtyp == 1 && b.flag()? {
        b.skip(16); // chanmap
    }
    if b.flag()? {
        // mixmdate
        if acmod > 2 {
            b.skip(2);
        }
        if acmod & 1 != 0 && acmod > 2 {
            b.skip(6);
        }
        if acmod & 4 != 0 {
            b.skip(6);
        }
        if h.lfe && b.flag()? {
            b.skip(5);
        }
        if h.strmtyp == 0 {
            if b.flag()? {
                b.skip(6); // pgmscl
            }
            if acmod == 0 && b.flag()? {
                b.skip(6);
            }
            if b.flag()? {
                b.skip(6); // extpgmscl
            }
            match b.get(2)? {
                1 => b.skip(5),
                2 => b.skip(12),
                3 => {
                    // mixdeflen counts the whole field, its newer parts included.
                    let len = b.get(5)? as usize;
                    b.skip(8 * (len + 2));
                }
                _ => {}
            }
            if acmod < 2 {
                for _ in 0..1 + usize::from(acmod == 0) {
                    if b.flag()? {
                        b.skip(14); // panmean, paninfo
                    }
                }
            }
            if b.flag()? {
                // frmmixcfginfoe
                if h.blocks == 1 {
                    b.skip(5);
                } else {
                    for _ in 0..h.blocks {
                        if b.flag()? {
                            b.skip(5);
                        }
                    }
                }
            }
        }
    }
    if b.flag()? {
        // infomdate
        b.skip(5);
        if acmod == 2 {
            b.skip(4);
        }
        if acmod >= 6 {
            b.skip(2);
        }
        for _ in 0..1 + usize::from(acmod == 0) {
            if b.flag()? {
                b.skip(8);
            }
        }
        if !h.half_rate {
            b.skip(1); // sourcefscod
        }
    }
    if h.strmtyp == 0 && h.blocks != 6 {
        b.skip(1); // convsync
    }
    if h.strmtyp == 2 && (h.blocks == 6 || b.flag()?) {
        b.skip(6); // frmsizecod
    }
    if b.flag()? {
        let bytes = b.get(6)? as usize + 1;
        b.skip(bytes * 8);
    }
    Ok(())
}

fn read_audfrm(b: &mut Bits<'_>, h: &Header, words: usize) -> Result<Box<Frame>, Ac3Error> {
    let blocks = h.blocks;
    let full = h.full_channels();
    let six = blocks == 6;
    let (expstre, ahte) = if six { (b.flag()?, b.flag()?) } else { (true, false) };
    let snr_strategy = b.get(2)?;
    if snr_strategy == 3 {
        return Err(Ac3Error::Bad("a reserved SNR offset strategy"));
    }
    if snr_strategy != 0 {
        // ffmpeg and the text of Annex E disagree about where these offsets lie (§34.2).
        return Err(Ac3Error::Skipped("SNR offsets sent per block"));
    }
    let transproce = b.flag()?;
    let mut fr = Box::new(Frame {
        strmtyp: h.strmtyp,
        blksw: b.flag()?,
        dith: b.flag()?,
        bamode: b.flag()?,
        fgain: b.flag()?,
        dba: b.flag()?,
        skip: b.flag()?,
        cpl_new: [false; 6],
        cpl_in_use: [false; 6],
        cpl_exp: [0; 6],
        ch_exp: [[0; 5]; 6],
        lfe_exp: [false; 6],
        aht_in_use: [false; CHANNELS],
        frm_csnr: 0,
        frm_fsnr: 0,
        spx: Spx { first_co: [true; 5], joined: DEFAULT_SPX_BANDS, ..Spx::default() },
        first_cpl_co: [true; 5],
        first_cpl_leak: true,
        cpl_joined: DEFAULT_CPL_BANDS,
        have_exps: [false; CHANNELS],
        have_ba: false,
        aht: None,
    });
    let spxattene = b.flag()?;
    if h.acmod > 1 {
        fr.cpl_new[0] = true;
        fr.cpl_in_use[0] = b.flag()?;
        for blk in 1..blocks {
            fr.cpl_new[blk] = b.flag()?;
            fr.cpl_in_use[blk] = if fr.cpl_new[blk] { b.flag()? } else { fr.cpl_in_use[blk - 1] };
            if fr.cpl_in_use[blk] && !fr.cpl_in_use[blk - 1] {
                return Err(Ac3Error::Skipped("coupling switched on after block 0"));
            }
        }
    }
    if expstre {
        for blk in 0..blocks {
            if fr.cpl_in_use[blk] {
                fr.cpl_exp[blk] = b.get(2)? as u8;
            }
            for ch in 0..full {
                fr.ch_exp[blk][ch] = b.get(2)? as u8;
            }
        }
    } else {
        // Frame strategies (table E2.10); only six-block frames have them.
        if h.acmod > 1 && fr.cpl_in_use.contains(&true) {
            let row = FRAME_EXP[b.get(5)? as usize];
            fr.cpl_exp = row;
        }
        for ch in 0..full {
            let row = FRAME_EXP[b.get(5)? as usize];
            for blk in 0..6 {
                fr.ch_exp[blk][ch] = row[blk];
            }
        }
    }
    if h.lfe {
        for blk in 0..blocks {
            fr.lfe_exp[blk] = b.flag()?;
        }
    }
    if h.strmtyp == 0 && (six || b.flag()?) {
        b.skip(5 * full); // convexpstr
    }
    if ahte {
        // AHT needs exponents sent once in the frame (Annex E §3.4.2).
        let coupled = fr.cpl_in_use.iter().filter(|&&c| c).count();
        let cpl_regs = (0..6).filter(|&blk| fr.cpl_new[blk] || fr.cpl_exp[blk] != 0).count();
        fr.aht_in_use[CPL] = coupled == 6 && cpl_regs == 1 && b.flag()?;
        for ch in 0..full {
            let regs = (0..6).filter(|&blk| fr.ch_exp[blk][ch] != 0).count();
            fr.aht_in_use[ch] = regs == 1 && b.flag()?;
        }
        let lfe_regs = fr.lfe_exp.iter().filter(|&&e| e).count();
        fr.aht_in_use[LFE] = h.lfe && lfe_regs == 1 && b.flag()?;
        if fr.aht_in_use.contains(&true) {
            fr.aht = Some(Box::new(Aht { coef: [[[0.0; 6]; BINS]; CHANNELS], hebap: [[0; BINS]; CHANNELS] }));
        }
    }
    if snr_strategy == 0 {
        fr.frm_csnr = b.get(6)? as i32;
        fr.frm_fsnr = b.get(4)? as i32;
    }
    if transproce {
        // Transient pre-noise processing: read, not applied (§34.2).
        for _ in 0..full {
            if b.flag()? {
                b.skip(10 + 8);
            }
        }
    }
    if spxattene {
        for ch in 0..full {
            if b.flag()? {
                fr.spx.atten[ch] = Some(b.get(5)? as usize);
            }
        }
    }
    if blocks > 1 && b.flag()? {
        b.skip((blocks - 1) * (4 + ceil_log2(words)));
    }
    Ok(fr)
}

fn read_spx(b: &mut Bits<'_>, fr: &mut Frame, st: &State, blk: usize) -> Result<(), Ac3Error> {
    let full = st.full;
    let s = &mut fr.spx;
    if blk == 0 || b.flag()? {
        let was = s.in_use;
        s.in_use = b.flag()?;
        if s.in_use && !was && blk > 0 {
            // ffmpeg and the text of Annex E part ways here and no encoder is known to do it (§34.2).
            return Err(Ac3Error::Skipped("spectral extension switched on after block 0"));
        }
        if s.in_use {
            for ch in 0..full {
                s.chans[ch] = st.acmod == 1 || b.flag()?;
            }
            let strtf = b.get(2)? as usize;
            let begf = b.get(3)? as usize;
            let endf = b.get(3)? as usize;
            let begin = if begf < 6 { begf + 2 } else { begf * 2 - 3 };
            let end = if endf < 3 { endf + 5 } else { endf * 2 + 3 };
            if end <= begin || strtf >= begin {
                return Err(Ac3Error::Bad("an empty spectral extension range"));
            }
            if b.flag()? {
                for sub in begin + 1..end {
                    s.joined[sub] = b.flag()?;
                }
            }
            s.begf = begf;
            s.copy_start = SPX_BAND[strtf];
            s.begin = SPX_BAND[begin];
            s.end = SPX_BAND[end];
            s.bands = 1;
            s.size = [0; SPX_SUBBANDS];
            s.size[0] = 12;
            for sub in begin + 1..end {
                if s.joined[sub] {
                    s.size[s.bands - 1] += 12;
                } else {
                    s.size[s.bands] = 12;
                    s.bands += 1;
                }
            }
        } else {
            s.chans = [false; 5];
            s.first_co = [true; 5];
        }
    }
    if !s.in_use {
        return Ok(());
    }
    for ch in 0..full {
        if !s.chans[ch] {
            s.first_co[ch] = true;
            continue;
        }
        let new = std::mem::take(&mut s.first_co[ch]) || b.flag()?;
        if new {
            let offset = b.get(5)? as f32 / 32.0;
            let master = b.get(2)?;
            let mut at = s.begin;
            for bnd in 0..s.bands {
                let exp = b.get(4)?;
                let mant = b.get(2)?;
                let value = if exp == 15 { mant as f32 / 4.0 } else { (mant + 4) as f32 / 8.0 };
                s.co[ch][bnd] = value * 2f32.powi(-((exp + 3 * master) as i32));
                let size = s.size[bnd];
                let ratio = ((at as f32 + 0.5 * size as f32) / s.end as f32 - offset).clamp(0.0, 1.0);
                s.noise[ch][bnd] = ratio.sqrt();
                s.signal[ch][bnd] = (1.0 - ratio).sqrt();
                at += size;
            }
        }
    }
    Ok(())
}

fn read_coupling(b: &mut Bits<'_>, fr: &mut Frame, st: &mut State, blk: usize) -> Result<(), Ac3Error> {
    let full = st.full;
    if fr.cpl_new[blk] {
        if fr.cpl_in_use[blk] {
            if b.flag()? {
                return Err(Ac3Error::Skipped("enhanced coupling"));
            }
            for ch in 0..full {
                st.in_coupling[ch] = st.acmod == 2 || b.flag()?;
            }
            st.phase_in_use = st.acmod == 2 && b.flag()?;
            let begin = b.get(4)? as usize;
            // With spectral extension the coupling ends where it starts (Annex E §3.3.1).
            let stop = if !fr.spx.in_use {
                b.get(4)? as usize + 3
            } else if fr.spx.begf < 6 {
                fr.spx.begf + 1
            } else {
                fr.spx.begf * 2 - 4
            };
            if begin >= stop {
                return Err(Ac3Error::Bad("the coupling range is empty"));
            }
            if b.flag()? {
                for sub in begin + 1..stop {
                    fr.cpl_joined[sub] = b.flag()?;
                }
            }
            st.set_coupling_subbands(begin, stop, &fr.cpl_joined);
        } else {
            st.in_coupling = [false; 5];
            st.phase_in_use = false;
            fr.first_cpl_co = [true; 5];
            fr.first_cpl_leak = true;
        }
    }
    st.coupling = fr.cpl_in_use[blk];
    if !st.coupling {
        return Ok(());
    }
    let mut any = false;
    for ch in 0..full {
        if !st.in_coupling[ch] {
            fr.first_cpl_co[ch] = true;
            continue;
        }
        if std::mem::take(&mut fr.first_cpl_co[ch]) || b.flag()? {
            any = true;
            let master = b.get(2)?;
            for band in 0..st.cpl_bands {
                let exp = b.get(4)?;
                let mant = b.get(4)?;
                let value = if exp == 15 { mant as f32 / 16.0 } else { (mant + 16) as f32 / 32.0 };
                st.coord[ch][band] = value * 2f32.powi(-((exp + 3 * master) as i32));
            }
        }
    }
    if st.acmod == 2 && st.phase_in_use && any {
        for band in 0..st.cpl_bands {
            st.phase[band] = b.flag()?;
        }
    }
    Ok(())
}

fn read_exponents(b: &mut Bits<'_>, fr: &mut Frame, st: &mut State, blk: usize) -> Result<(), Ac3Error> {
    let full = st.full;
    for ch in 0..full {
        if fr.ch_exp[blk][ch] != 0 {
            st.end[ch] = if st.in_coupling[ch] {
                st.cpl_start
            } else if fr.spx.in_use && fr.spx.chans[ch] {
                fr.spx.begin
            } else {
                let code = b.get(6)? as usize;
                if code > 60 {
                    return Err(Ac3Error::Bad("a channel bandwidth out of range"));
                }
                (code + 12) * 3 + 37
            };
        }
    }
    let unsent = Ac3Error::Bad("exponents reused before any were sent");
    if st.coupling {
        let strategy = fr.cpl_exp[blk];
        if strategy != 0 {
            let repeat = 1 << (strategy - 1);
            let abs = (b.get(4)? << 1) as i32;
            let groups = (st.end[CPL] - st.cpl_start) / (3 * repeat);
            read_exps(b, &mut st.exps[CPL], abs, st.cpl_start, groups, repeat)?;
            fr.have_exps[CPL] = true;
        } else if !fr.have_exps[CPL] {
            return Err(unsent);
        }
    }
    for ch in 0..full {
        let strategy = fr.ch_exp[blk][ch];
        if strategy != 0 {
            let repeat = 1 << (strategy - 1);
            let abs = b.get(4)?;
            st.exps[ch][0] = abs as u8;
            let groups = (st.end[ch] + 3 * repeat - 4) / (3 * repeat);
            read_exps(b, &mut st.exps[ch], abs as i32, 1, groups, repeat)?;
            b.skip(2); // gainrng
            fr.have_exps[ch] = true;
        } else if !fr.have_exps[ch] {
            return Err(unsent);
        }
    }
    if st.lfe {
        if fr.lfe_exp[blk] {
            let abs = b.get(4)?;
            st.exps[LFE][0] = abs as u8;
            read_exps(b, &mut st.exps[LFE], abs as i32, 1, 2, 1)?;
            fr.have_exps[LFE] = true;
        } else if !fr.have_exps[LFE] {
            return Err(unsent);
        }
    }
    Ok(())
}

fn read_allocation(b: &mut Bits<'_>, fr: &mut Frame, st: &mut State, blk: usize) -> Result<(), Ac3Error> {
    let full = st.full;
    if !fr.bamode {
        // The defaults of audblk when bamode is 0.
        (st.sdcycod, st.fdcycod, st.sgaincod, st.dbpbcod, st.floorcod) = (2, 1, 1, 2, 7);
    } else if b.flag()? {
        st.sdcycod = b.get(2)? as usize;
        st.fdcycod = b.get(2)? as usize;
        st.sgaincod = b.get(2)? as usize;
        st.dbpbcod = b.get(2)? as usize;
        st.floorcod = b.get(3)? as usize;
        fr.have_ba = true;
    } else if !fr.have_ba {
        return Err(Ac3Error::Bad("no bit allocation parameters in the frame"));
    }
    st.csnr = fr.frm_csnr;
    st.fsnr = [fr.frm_fsnr; CHANNELS];
    if fr.fgain && b.flag()? {
        if st.coupling {
            st.fgain[CPL] = b.get(3)? as usize;
        }
        for ch in 0..full {
            st.fgain[ch] = b.get(3)? as usize;
        }
        if st.lfe {
            st.fgain[LFE] = b.get(3)? as usize;
        }
    } else if !fr.fgain || blk == 0 {
        // Section 2.3.3.28: absent in block 0, the defaults serve the whole frame; later blocks reuse.
        st.fgain = [4; CHANNELS];
    }
    if fr.strmtyp == 0 && b.flag()? {
        b.skip(10); // convsnroffst
    }
    if st.coupling && (std::mem::take(&mut fr.first_cpl_leak) || b.flag()?) {
        st.cpl_fleak = b.get(3)? as i32;
        st.cpl_sleak = b.get(3)? as i32;
    }
    if fr.dba && b.flag()? {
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
    if fr.skip && b.flag()? {
        let bytes = b.get(9)? as usize;
        b.skip(bytes * 8);
    }
    Ok(())
}

/// Reads the mantissas of an AHT channel (`ch`, or the coupling or LFE channel) for the whole
/// frame and turns them back into six blocks of coefficients (Annex E §3.4).
fn read_aht(b: &mut Bits<'_>, fr: &mut Frame, st: &State, ch: usize) -> Result<(), Ac3Error> {
    let Some(aht) = fr.aht.as_deref_mut() else { return Err(Ac3Error::Bad("AHT without its state")) };
    let (start, end) = match ch {
        CPL => (st.cpl_start, st.end[CPL]),
        LFE => (0, 7),
        _ => (0, st.end[ch]),
    };
    let mut hebap = [0u8; BINS];
    st.allocate_with(ch, &mut hebap, &HEBAP);
    let gaqmod = b.get(2)?;
    let endbap = if gaqmod < 2 { 12 } else { 17 };
    let active = hebap[start..end].iter().filter(|&&h| h > 7 && h < endbap).count();
    let mut gains = [1u8; BINS];
    match gaqmod {
        1 | 2 => {
            for g in gains.iter_mut().take(active) {
                if b.flag()? {
                    *g = if gaqmod == 1 { 2 } else { 4 };
                }
            }
        }
        3 => {
            for n in 0..active.div_ceil(3) {
                let code = b.get(5)?;
                if code >= 27 {
                    return Err(Ac3Error::Bad("a gain triplet out of range"));
                }
                for (k, mapped) in [code / 9, code % 9 / 3, code % 3].into_iter().enumerate() {
                    if let Some(g) = gains.get_mut(3 * n + k).filter(|_| 3 * n + k < active) {
                        *g = [1, 2, 4][mapped as usize];
                    }
                }
            }
        }
        _ => {}
    }
    let t = idct();
    let mut next = 0;
    for bin in start..end {
        let h = hebap[bin];
        let mut x = [0f32; 6];
        if h >= 8 {
            let gain = if h < endbap {
                next += 1;
                gains[next - 1]
            } else {
                1
            };
            for v in &mut x {
                *v = gaq_mantissa(b, h, gain)?;
            }
        } else if h > 0 {
            let index = b.get(VQ_BITS[usize::from(h - 1)])? as usize;
            for (v, q) in x.iter_mut().zip(vector(h, index)) {
                *v = f32::from(*q) / 32768.0;
            }
        }
        for m in 0..6 {
            aht.coef[ch][bin][m] = t[m].iter().zip(&x).map(|(c, v)| c * v).sum();
        }
    }
    aht.hebap[ch] = hebap;
    Ok(())
}
