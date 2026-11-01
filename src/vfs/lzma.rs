//! LZMA and LZMA2 decoding (docs/specs/streaming.md §15.5), written from the format description.
//!
//! The decoder is *resumable*: [`Lzma::decode`] produces whole symbols until at least `want` output
//! bytes exist, keeping the range coder, probabilities, state, repeat distances and the dictionary
//! between calls, so a reader can pull as much output as it needs. Input comes from a sync
//! [`ByteSource`]. The dictionary is a ring that grows with the output (a header's claim is never
//! allocated up front) and is capped at [`MAX_DICT`]. Every distance, length, size and chunk header
//! is checked, so hostile input gives an error, never a panic or an unbounded allocation.
//!
//! The range coder works modulo 2^32 by specification and the table indices are bounded by
//! construction; the one raw index helper clamps, so the arithmetic lint is relaxed here only.
#![allow(clippy::arithmetic_side_effects)]

/// Largest dictionary accepted (the 7z format allows 4 GiB; real archives use at most 64 MiB-1.5 GiB).
pub const MAX_DICT: usize = 1 << 30;
const NUM_STATES: usize = 12;
const POS_STATES_MAX: usize = 16;
const LEN_CODER: usize = 2 + 2 * POS_STATES_MAX * 8 + 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LzmaError {
    #[error("the compressed data ends early")]
    Truncated,
    #[error("the compressed data is corrupt")]
    Corrupt,
    #[error("the dictionary is larger than {MAX_DICT} bytes")]
    DictTooLarge,
    #[error("the output would exceed its limit")]
    TooLarge,
    #[error("bad coder properties")]
    BadProps,
}

/// Where the compressed bytes come from.
pub trait ByteSource {
    fn byte(&mut self) -> Result<u8, LzmaError>;
}

/// A byte slice as a source.
pub struct SliceSource<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> SliceSource<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        SliceSource { buf, pos: 0 }
    }

    /// Bytes read so far.
    pub fn position(&self) -> usize {
        self.pos
    }
}

impl ByteSource for SliceSource<'_> {
    fn byte(&mut self) -> Result<u8, LzmaError> {
        let b = *self.buf.get(self.pos).ok_or(LzmaError::Truncated)?;
        self.pos = self.pos.saturating_add(1);
        Ok(b)
    }
}

// ---- range decoder -----------------------------------------------------------------------------

#[derive(Default)]
struct Rc {
    range: u32,
    code: u32,
}

impl Rc {
    fn init<S: ByteSource>(&mut self, src: &mut S) -> Result<(), LzmaError> {
        if src.byte()? != 0 {
            return Err(LzmaError::Corrupt);
        }
        self.range = 0xFFFF_FFFF;
        self.code = 0;
        for _ in 0..4 {
            self.code = (self.code << 8) | u32::from(src.byte()?);
        }
        if self.code == self.range {
            return Err(LzmaError::Corrupt);
        }
        Ok(())
    }

    fn normalize<S: ByteSource>(&mut self, src: &mut S) -> Result<(), LzmaError> {
        if self.range < (1 << 24) {
            self.range <<= 8;
            self.code = (self.code << 8) | u32::from(src.byte()?);
        }
        Ok(())
    }

    fn bit<S: ByteSource>(&mut self, prob: &mut u16, src: &mut S) -> Result<u32, LzmaError> {
        self.normalize(src)?;
        let bound = (self.range >> 11) * u32::from(*prob);
        if self.code < bound {
            self.range = bound;
            *prob += (2048 - *prob) >> 5;
            Ok(0)
        } else {
            self.range -= bound;
            self.code -= bound;
            *prob -= *prob >> 5;
            Ok(1)
        }
    }

    fn direct<S: ByteSource>(&mut self, count: u32, src: &mut S) -> Result<u32, LzmaError> {
        let mut result = 0u32;
        for _ in 0..count {
            self.normalize(src)?;
            self.range >>= 1;
            let bit = u32::from(self.code >= self.range);
            if bit == 1 {
                self.code -= self.range;
            }
            result = (result << 1) | bit;
        }
        Ok(result)
    }
}

/// `probs[i]`, with the index clamped: the vector is never empty, so this cannot panic.
#[allow(clippy::indexing_slicing)]
fn slot(probs: &mut [u16], i: usize) -> &mut u16 {
    let last = probs.len().saturating_sub(1);
    &mut probs[i.min(last)]
}

// ---- dictionary --------------------------------------------------------------------------------

/// The last `cap` output bytes, a ring that grows until it is full.
struct Dict {
    buf: Vec<u8>,
    cap: usize,
    /// Write index once the ring is full.
    pos: usize,
    /// Bytes produced since the last dictionary reset.
    total: u64,
}

impl Dict {
    fn new(cap: usize) -> Self {
        Dict { buf: Vec::new(), cap: cap.max(1), pos: 0, total: 0 }
    }

    fn reset(&mut self) {
        self.buf.clear();
        self.pos = 0;
        self.total = 0;
    }

    fn put(&mut self, b: u8) {
        if self.buf.len() < self.cap {
            self.buf.push(b);
        } else if let Some(slot) = self.buf.get_mut(self.pos) {
            *slot = b;
            self.pos += 1;
            if self.pos >= self.cap {
                self.pos = 0;
            }
        }
        self.total += 1;
    }

    /// Bytes available to refer back to.
    fn filled(&self) -> usize {
        self.buf.len()
    }

    /// The byte `dist` back (1 = the previous byte); 0 if there is none.
    fn get(&self, dist: usize) -> u8 {
        if dist == 0 || dist > self.buf.len() {
            return 0;
        }
        let idx =
            if self.buf.len() < self.cap { self.buf.len() - dist } else { (self.pos + self.cap - dist) % self.cap };
        self.buf.get(idx).copied().unwrap_or(0)
    }
}

// ---- the LZMA decoder --------------------------------------------------------------------------

const IS_MATCH: usize = 0;
const IS_REP: usize = IS_MATCH + NUM_STATES * POS_STATES_MAX;
const IS_REP_G0: usize = IS_REP + NUM_STATES;
const IS_REP_G1: usize = IS_REP_G0 + NUM_STATES;
const IS_REP_G2: usize = IS_REP_G1 + NUM_STATES;
const IS_REP0_LONG: usize = IS_REP_G2 + NUM_STATES;
const POS_SLOT: usize = IS_REP0_LONG + NUM_STATES * POS_STATES_MAX;
const SPEC_POS: usize = POS_SLOT + 4 * 64;
const ALIGN: usize = SPEC_POS + 115;
const LEN: usize = ALIGN + 16;
const REP_LEN: usize = LEN + LEN_CODER;
const LITERAL: usize = REP_LEN + LEN_CODER;

/// What a call to [`Lzma::decode`] reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// More output can follow.
    More,
    /// The stream (or the limit) is complete.
    Done,
}

pub struct Lzma {
    lc: u32,
    lp: u32,
    pb: u32,
    probs: Vec<u16>,
    rc: Rc,
    dict: Dict,
    state: usize,
    reps: [u32; 4],
    /// Output still allowed (`None` = until the end marker).
    remaining: Option<u64>,
    started: bool,
    finished: bool,
}

impl Lzma {
    /// A decoder for the 5-byte LZMA properties (`lc/lp/pb` byte, then the little-endian dictionary
    /// size). `size` is the uncompressed size when known; without it the stream needs an end marker.
    pub fn new(props: &[u8], size: Option<u64>) -> Result<Self, LzmaError> {
        let [d, a, b, c, e] = *<&[u8; 5]>::try_from(props).map_err(|_| LzmaError::BadProps)?;
        let dict = u32::from_le_bytes([a, b, c, e]);
        let mut l = Lzma::with_dict(usize::try_from(dict).unwrap_or(usize::MAX), size)?;
        l.set_props(d)?;
        Ok(l)
    }

    fn with_dict(dict: usize, size: Option<u64>) -> Result<Self, LzmaError> {
        if dict > MAX_DICT {
            return Err(LzmaError::DictTooLarge);
        }
        // The format says a dictionary under 4 KiB is read as 4 KiB.
        Ok(Lzma {
            lc: 0,
            lp: 0,
            pb: 0,
            probs: Vec::new(),
            rc: Rc::default(),
            dict: Dict::new(dict.max(4096)),
            state: 0,
            reps: [0; 4],
            remaining: size,
            started: false,
            finished: false,
        })
    }

    fn set_props(&mut self, d: u8) -> Result<(), LzmaError> {
        if d >= 9 * 5 * 5 {
            return Err(LzmaError::BadProps);
        }
        let d = u32::from(d);
        self.lc = d % 9;
        self.lp = (d / 9) % 5;
        self.pb = d / 45;
        self.reset_state();
        Ok(())
    }

    fn reset_state(&mut self) {
        let n = LITERAL + (0x300usize << (self.lc + self.lp));
        self.probs.clear();
        self.probs.resize(n, 1024);
        self.state = 0;
        self.reps = [0; 4];
    }

    /// Decodes until at least `want` more bytes were appended to `out`, or the stream ends.
    pub fn decode<S: ByteSource>(&mut self, src: &mut S, out: &mut Vec<u8>, want: usize) -> Result<Status, LzmaError> {
        if !self.started {
            self.rc.init(src)?;
            self.started = true;
        }
        let target = out.len().saturating_add(want);
        while out.len() < target {
            if self.finished || self.remaining == Some(0) {
                self.finished = true;
                return Ok(Status::Done);
            }
            self.symbol(src, out)?;
        }
        if self.finished || self.remaining == Some(0) { Ok(Status::Done) } else { Ok(Status::More) }
    }

    fn emit(&mut self, b: u8, out: &mut Vec<u8>) {
        self.dict.put(b);
        out.push(b);
        if let Some(r) = self.remaining.as_mut() {
            *r = r.saturating_sub(1);
        }
    }

    fn bittree<S: ByteSource>(&mut self, base: usize, bits: u32, src: &mut S) -> Result<usize, LzmaError> {
        let mut m = 1usize;
        for _ in 0..bits {
            let b = self.rc.bit(slot(&mut self.probs, base + m), src)?;
            m = (m << 1) | b as usize;
        }
        Ok(m - (1 << bits))
    }

    fn bittree_reverse<S: ByteSource>(&mut self, base: usize, bits: u32, src: &mut S) -> Result<u32, LzmaError> {
        let mut m = 1usize;
        let mut sym = 0u32;
        for i in 0..bits {
            let b = self.rc.bit(slot(&mut self.probs, base + m), src)?;
            m = (m << 1) | b as usize;
            sym |= b << i;
        }
        Ok(sym)
    }

    fn length<S: ByteSource>(&mut self, base: usize, pos_state: usize, src: &mut S) -> Result<usize, LzmaError> {
        if self.rc.bit(slot(&mut self.probs, base), src)? == 0 {
            return self.bittree(base + 2 + pos_state * 8 - 1, 3, src);
        }
        if self.rc.bit(slot(&mut self.probs, base + 1), src)? == 0 {
            return Ok(8 + self.bittree(base + 2 + POS_STATES_MAX * 8 + pos_state * 8 - 1, 3, src)?);
        }
        Ok(16 + self.bittree(base + 2 + 2 * POS_STATES_MAX * 8 - 1, 8, src)?)
    }

    fn symbol<S: ByteSource>(&mut self, src: &mut S, out: &mut Vec<u8>) -> Result<(), LzmaError> {
        let pb_mask = (1usize << self.pb) - 1;
        let pos_state = (self.dict.total as usize) & pb_mask;
        let st = self.state;
        if self.rc.bit(slot(&mut self.probs, IS_MATCH + st * POS_STATES_MAX + pos_state), src)? == 0 {
            return self.literal(src, out);
        }
        let len;
        if self.rc.bit(slot(&mut self.probs, IS_REP + st), src)? == 0 {
            // A match with a new distance.
            self.reps = [0, self.reps[0], self.reps[1], self.reps[2]];
            len = self.length(LEN, pos_state, src)?;
            self.state = if st < 7 { 7 } else { 10 };
            let dist = self.distance(len, src)?;
            if dist == 0xFFFF_FFFF {
                self.finished = true; // the end marker
                return Ok(());
            }
            self.reps[0] = dist;
        } else {
            if self.dict.filled() == 0 {
                return Err(LzmaError::Corrupt);
            }
            if self.rc.bit(slot(&mut self.probs, IS_REP_G0 + st), src)? == 0 {
                if self.rc.bit(slot(&mut self.probs, IS_REP0_LONG + st * POS_STATES_MAX + pos_state), src)? == 0 {
                    // A one-byte repeat of the last distance.
                    self.state = if st < 7 { 9 } else { 11 };
                    let b = self.dict.get(self.reps[0] as usize + 1);
                    self.emit(b, out);
                    return Ok(());
                }
            } else {
                let dist;
                if self.rc.bit(slot(&mut self.probs, IS_REP_G1 + st), src)? == 0 {
                    dist = self.reps[1];
                } else {
                    if self.rc.bit(slot(&mut self.probs, IS_REP_G2 + st), src)? == 0 {
                        dist = self.reps[2];
                    } else {
                        dist = self.reps[3];
                        self.reps[3] = self.reps[2];
                    }
                    self.reps[2] = self.reps[1];
                }
                self.reps[1] = self.reps[0];
                self.reps[0] = dist;
            }
            len = self.length(REP_LEN, pos_state, src)?;
            self.state = if st < 7 { 8 } else { 11 };
        }
        // Copy `len + 2` bytes from `reps[0] + 1` back, clamped to the output still allowed.
        let dist = self.reps[0] as usize + 1;
        if dist > self.dict.filled() {
            return Err(LzmaError::Corrupt);
        }
        let mut n = len + 2;
        if let Some(r) = self.remaining {
            n = n.min(usize::try_from(r).unwrap_or(usize::MAX));
        }
        for _ in 0..n {
            let b = self.dict.get(dist);
            self.emit(b, out);
        }
        Ok(())
    }

    fn literal<S: ByteSource>(&mut self, src: &mut S, out: &mut Vec<u8>) -> Result<(), LzmaError> {
        let prev = u32::from(self.dict.get(1));
        let lp_mask = (1u64 << self.lp) - 1;
        let lit_state = (((self.dict.total & lp_mask) as u32) << self.lc) + (prev >> (8 - self.lc));
        let base = LITERAL + 0x300 * lit_state as usize;
        let mut sym = 1usize;
        if self.state >= 7 {
            let mut match_byte = usize::from(self.dict.get(self.reps[0] as usize + 1));
            let mut offset = 0x100usize;
            while sym < 0x100 {
                match_byte <<= 1;
                let match_bit = match_byte & offset;
                let b = self.rc.bit(slot(&mut self.probs, base + offset + match_bit + sym), src)? as usize;
                sym = (sym << 1) | b;
                if b == 0 {
                    offset &= !match_bit;
                } else {
                    offset &= match_bit;
                }
            }
        } else {
            while sym < 0x100 {
                let b = self.rc.bit(slot(&mut self.probs, base + sym), src)? as usize;
                sym = (sym << 1) | b;
            }
        }
        self.emit((sym & 0xFF) as u8, out);
        self.state = if self.state < 4 {
            0
        } else if self.state < 10 {
            self.state - 3
        } else {
            self.state - 6
        };
        Ok(())
    }

    fn distance<S: ByteSource>(&mut self, len: usize, src: &mut S) -> Result<u32, LzmaError> {
        let len_state = len.min(3);
        let slot_no = self.bittree(POS_SLOT + len_state * 64, 6, src)? as u32;
        if slot_no < 4 {
            return Ok(slot_no);
        }
        let bits = (slot_no >> 1) - 1;
        let mut dist = (2 | (slot_no & 1)) << bits;
        if slot_no < 14 {
            dist += self.bittree_reverse(SPEC_POS + dist as usize - slot_no as usize - 1, bits, src)?;
        } else {
            dist += self.rc.direct(bits - 4, src)? << 4;
            dist += self.bittree_reverse(ALIGN, 4, src)?;
        }
        Ok(dist)
    }
}

// ---- LZMA2 -------------------------------------------------------------------------------------

/// The dictionary size an LZMA2 property byte stands for.
pub fn lzma2_dict_size(prop: u8) -> Result<usize, LzmaError> {
    if prop > 40 {
        return Err(LzmaError::BadProps);
    }
    if prop == 40 {
        return Ok(usize::MAX);
    }
    let size = (2u64 | u64::from(prop & 1)) << (u32::from(prop / 2) + 11);
    usize::try_from(size).map_err(|_| LzmaError::DictTooLarge)
}

/// Reads at most `left` bytes from the inner source (one LZMA2 chunk's packed data).
struct Limited<'a, S: ByteSource> {
    inner: &'a mut S,
    left: usize,
}

impl<S: ByteSource> ByteSource for Limited<'_, S> {
    fn byte(&mut self) -> Result<u8, LzmaError> {
        if self.left == 0 {
            return Err(LzmaError::Corrupt);
        }
        self.left -= 1;
        self.inner.byte()
    }
}

enum Chunk {
    /// Between chunks.
    Header,
    Uncompressed {
        left: usize,
    },
    Lzma {
        unpacked_left: usize,
        packed_left: usize,
    },
}

pub struct Lzma2 {
    lzma: Lzma,
    chunk: Chunk,
    need_dict_reset: bool,
    need_props: bool,
    finished: bool,
}

impl Lzma2 {
    /// `prop` is the single LZMA2 property byte (the dictionary size). `max_dict` caps it further.
    pub fn new(prop: u8, max_dict: usize) -> Result<Self, LzmaError> {
        let dict = lzma2_dict_size(prop)?;
        let dict = dict.min(max_dict).min(MAX_DICT);
        Ok(Lzma2 {
            lzma: Lzma::with_dict(dict, None)?,
            chunk: Chunk::Header,
            need_dict_reset: true,
            need_props: true,
            finished: false,
        })
    }

    /// Decodes until at least `want` more bytes were appended to `out`, or the stream ends.
    pub fn decode<S: ByteSource>(&mut self, src: &mut S, out: &mut Vec<u8>, want: usize) -> Result<Status, LzmaError> {
        let target = out.len().saturating_add(want);
        while out.len() < target {
            if self.finished {
                return Ok(Status::Done);
            }
            match self.chunk {
                Chunk::Header => self.header(src)?,
                Chunk::Uncompressed { left } => {
                    let n = left.min(target - out.len());
                    for _ in 0..n {
                        let b = src.byte()?;
                        self.lzma.dict.put(b);
                        out.push(b);
                    }
                    self.chunk = if left == n { Chunk::Header } else { Chunk::Uncompressed { left: left - n } };
                }
                Chunk::Lzma { unpacked_left, packed_left } => {
                    let before = out.len();
                    let want_now = unpacked_left.min(target - out.len());
                    // The packed bytes of this chunk are the only ones the range coder may read.
                    let mut limited = Limited { inner: src, left: packed_left };
                    self.lzma.decode(&mut limited, out, want_now)?;
                    let produced = out.len() - before;
                    // An end marker inside a chunk: nothing more can come, and the loop would spin.
                    if produced == 0 {
                        return Err(LzmaError::Corrupt);
                    }
                    let packed_left = limited.left;
                    let unpacked_left = unpacked_left - produced;
                    if unpacked_left == 0 {
                        // Skip what the range coder did not need (normally nothing).
                        for _ in 0..packed_left {
                            src.byte()?;
                        }
                        self.chunk = Chunk::Header;
                    } else {
                        self.chunk = Chunk::Lzma { unpacked_left, packed_left };
                    }
                }
            }
        }
        Ok(if self.finished { Status::Done } else { Status::More })
    }

    fn header<S: ByteSource>(&mut self, src: &mut S) -> Result<(), LzmaError> {
        let control = src.byte()?;
        if control == 0 {
            self.finished = true;
            return Ok(());
        }
        if control < 0x80 {
            // 1: uncompressed, dictionary reset; 2: uncompressed, no reset; the rest is invalid.
            if control > 2 {
                return Err(LzmaError::Corrupt);
            }
            if control == 1 {
                self.lzma.dict.reset();
                self.need_dict_reset = false;
            } else if self.need_dict_reset {
                return Err(LzmaError::Corrupt);
            }
            let size = (usize::from(src.byte()?) << 8 | usize::from(src.byte()?)) + 1;
            self.chunk = Chunk::Uncompressed { left: size };
            return Ok(());
        }
        let unpacked =
            ((usize::from(control & 0x1F) << 16) | (usize::from(src.byte()?) << 8) | usize::from(src.byte()?)) + 1;
        let packed = (usize::from(src.byte()?) << 8 | usize::from(src.byte()?)) + 1;
        let mode = (control >> 5) & 3;
        if mode == 3 {
            self.lzma.dict.reset();
            self.need_dict_reset = false;
        } else if self.need_dict_reset {
            return Err(LzmaError::Corrupt);
        }
        if mode >= 2 {
            let p = src.byte()?;
            self.lzma.set_props(p)?;
            if self.lzma.lc + self.lzma.lp > 4 {
                return Err(LzmaError::BadProps);
            }
            self.need_props = false;
        } else if self.need_props {
            return Err(LzmaError::Corrupt);
        } else if mode == 1 {
            self.lzma.reset_state();
        }
        // Every LZMA chunk starts a fresh range coder.
        self.lzma.started = false;
        self.lzma.finished = false;
        self.lzma.remaining = Some(unpacked as u64);
        self.chunk = Chunk::Lzma { unpacked_left: unpacked, packed_left: packed };
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    fn fx(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/fixtures/lzma/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    /// Decodes a `.lzma` (alone) file: 13-byte header (props, dict, 8-byte size) then the stream.
    fn alone(data: &[u8], chunk: usize) -> Result<Vec<u8>, LzmaError> {
        let size = u64::from_le_bytes(data[5..13].try_into().unwrap());
        let size = if size == u64::MAX { None } else { Some(size) };
        let mut l = Lzma::new(&data[..5], size)?;
        let mut src = SliceSource::new(&data[13..]);
        let mut out = Vec::new();
        while l.decode(&mut src, &mut out, chunk)? == Status::More {}
        Ok(out)
    }

    fn lzma2(data: &[u8], prop: u8, chunk: usize) -> Result<Vec<u8>, LzmaError> {
        let mut l = Lzma2::new(prop, MAX_DICT)?;
        let mut src = SliceSource::new(data);
        let mut out = Vec::new();
        while l.decode(&mut src, &mut out, chunk)? == Status::More {}
        Ok(out)
    }

    #[test]
    fn lzma_alone_matches_xz() {
        for f in ["text", "rep", "rand", "empty"] {
            let want = fx(&format!("{f}.bin"));
            for v in ["d64k", "lp2", "lc4"] {
                let data = fx(&format!("{f}.{v}.lzma"));
                // whole, and pulled in awkward slices (resumability)
                for chunk in [usize::MAX / 2, 1, 7, 4096] {
                    assert_eq!(alone(&data, chunk).unwrap(), want, "{f}.{v} chunk {chunk}");
                }
            }
        }
    }

    #[test]
    fn lzma2_matches_xz() {
        for f in ["text", "rep", "rand", "empty"] {
            let want = fx(&format!("{f}.bin"));
            for (v, prop) in [("d64k", 8u8), ("small", 0u8)] {
                let data = fx(&format!("{f}.{v}.lzma2"));
                for chunk in [usize::MAX / 2, 1, 1000] {
                    assert_eq!(lzma2(&data, prop, chunk).unwrap(), want, "{f}.{v} chunk {chunk}");
                }
            }
        }
    }

    #[test]
    fn truncated_and_corrupt_input_errors_without_panic() {
        let data = fx("text.d64k.lzma");
        for cut in [14, 20, 100, data.len() / 2, data.len() - 1] {
            let r = alone(&data[..cut], usize::MAX / 2);
            assert!(r.is_err(), "cut {cut}");
        }
        // flip bytes everywhere: must never panic (errors or wrong output are both fine)
        for i in (13..data.len()).step_by(37) {
            let mut d = data.clone();
            d[i] ^= 0xA5;
            let _ = alone(&d, usize::MAX / 2);
        }
        let d2 = fx("text.d64k.lzma2");
        for i in (0..d2.len()).step_by(41) {
            let mut d = d2.clone();
            d[i] ^= 0x5A;
            let _ = lzma2(&d, 8, usize::MAX / 2);
        }
        assert!(lzma2(&d2[..d2.len() / 2], 8, usize::MAX / 2).is_err());
    }

    #[test]
    fn bad_properties_are_refused() {
        assert_eq!(Lzma::new(&[225, 0, 0, 1, 0], None).err(), Some(LzmaError::BadProps));
        assert_eq!(Lzma::new(&[93, 0], None).err(), Some(LzmaError::BadProps));
        assert_eq!(Lzma::new(&[93, 0, 0, 0, 0x80], None).err(), Some(LzmaError::DictTooLarge));
        assert_eq!(lzma2_dict_size(41), Err(LzmaError::BadProps));
        assert_eq!(lzma2_dict_size(0), Ok(4096));
    }

    /// The range coder's writing side, for symbols whose probabilities are all still at their start.
    struct RangeEncoder {
        low: u64,
        range: u32,
        cache: u8,
        cache_size: u64,
        out: Vec<u8>,
    }

    impl RangeEncoder {
        fn new() -> Self {
            RangeEncoder { low: 0, range: u32::MAX, cache: 0, cache_size: 1, out: Vec::new() }
        }

        fn shift_low(&mut self) {
            if self.low < 0xFF00_0000 || self.low > 0xFFFF_FFFF {
                let carry = (self.low >> 32) as u8;
                let mut byte = self.cache;
                for _ in 0..self.cache_size {
                    self.out.push(byte.wrapping_add(carry));
                    byte = 0xFF;
                }
                self.cache_size = 0;
                self.cache = (self.low >> 24) as u8;
            }
            self.cache_size += 1;
            self.low = (self.low & 0x00FF_FFFF) << 8;
        }

        fn normalize(&mut self) {
            while self.range < 1 << 24 {
                self.range <<= 8;
                self.shift_low();
            }
        }

        /// One bit under a probability that has not moved from 1/2.
        fn bit(&mut self, bit: u32) {
            let bound = (self.range >> 11) * 1024;
            if bit == 0 {
                self.range = bound;
            } else {
                self.low += u64::from(bound);
                self.range -= bound;
            }
            self.normalize();
        }

        fn direct(&mut self, bit: u32) {
            self.range >>= 1;
            if bit == 1 {
                self.low += u64::from(self.range);
            }
            self.normalize();
        }

        fn finish(mut self) -> Vec<u8> {
            for _ in 0..5 {
                self.shift_low();
            }
            self.out
        }
    }

    /// An LZMA end marker as the first symbol of a stream.
    fn end_marker() -> Vec<u8> {
        let mut rc = RangeEncoder::new();
        for bit in [1, 0] {
            rc.bit(bit); // a match with a new distance
        }
        for _ in 0..4 {
            rc.bit(0); // the shortest length
        }
        for _ in 0..6 {
            rc.bit(1); // distance slot 63
        }
        for _ in 0..26 {
            rc.direct(1);
        }
        for _ in 0..4 {
            rc.bit(1); // together the distance 0xFFFF_FFFF
        }
        rc.finish()
    }

    #[test]
    fn an_end_marker_inside_an_lzma2_chunk_is_corrupt_rather_than_endless() {
        let packed = end_marker();
        let mut data = vec![0xE0, 0, 0xFF];
        data.extend(u16::try_from(packed.len() - 1).unwrap().to_be_bytes());
        data.push(93);
        data.extend(packed);
        let (done, finished) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = done.send(lzma2(&data, 8, 1024));
        });
        let result = finished.recv_timeout(std::time::Duration::from_secs(10));
        assert_eq!(result, Ok(Err(LzmaError::Corrupt)), "the decoder has to return");
    }

    #[test]
    fn lzma2_requires_a_dictionary_reset_first() {
        // control 0x02 (uncompressed without reset) as the very first chunk
        assert_eq!(lzma2(&[2, 0, 0, b'x', 0], 0, 10), Err(LzmaError::Corrupt));
    }
}
