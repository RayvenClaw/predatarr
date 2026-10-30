//! An MPEG-4 part 2 (XviD, DivX, ISO/IEC 14496-2) Simple and Advanced Simple profile video decoder
//! (docs/specs/streaming.md §17.2). The input is untrusted: sizes are bounded by
//! [`MAX_PIXELS`](super::MAX_PIXELS), every buffer is sized from the picture, loops are bounded by the
//! input, and a damaged picture is concealed from the previous one instead of failing.
//!
//! Arithmetic here is on values bounded by construction (8-bit samples, 12-bit coefficients,
//! picture sizes of at most `MAX_PIXELS`, 16-bit time fields in `i64`), so the module allows
//! `arithmetic_side_effects`; the property tests run in debug builds, where an overflow would panic.
#![allow(clippy::arithmetic_side_effects)]

mod bits;
mod cov;
mod idct;
mod mb;
mod mc;
mod tables_data;
mod vlc;

#[cfg(test)]
mod synth;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use self::bits::Bits;
use self::mc::Plane;
use super::{Frame, MAX_PIXELS};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Mpeg4Error {
    /// A feature this decoder does not implement, named.
    #[error("unsupported MPEG-4 video: {0}")]
    Unsupported(&'static str),
    #[error("corrupt MPEG-4 video: {0}")]
    Corrupt(&'static str),
    /// A picture arrived before any VOL header (the codec configuration).
    #[error("no MPEG-4 video header seen yet")]
    NoConfig,
}

const SIMPLE_VO_TYPE: u32 = 1;
const ADV_SIMPLE_VO_TYPE: u32 = 17;
const MAX_TIME_BASE_STEPS: i64 = 1 << 16;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Pt {
    I,
    P,
    B,
}

/// What a VOL header (video object layer) set up.
#[derive(Clone)]
pub(crate) struct Vol {
    pub width: u32,
    pub height: u32,
    pub mb_w: usize,
    pub mb_h: usize,
    pub vo_type: u32,
    pub vol_control: bool,
    pub low_delay: bool,
    pub time_resolution: u32,
    pub time_increment_bits: u32,
    pub quant_precision: u32,
    pub mpeg_quant: bool,
    pub intra_matrix: [u8; 64],
    pub inter_matrix: [u8; 64],
    pub quarter_sample: bool,
    /// Bits to skip in each VOP header for the complexity estimation header (I, P, B).
    pub cplx_i: u32,
    pub cplx_p: u32,
    pub cplx_b: u32,
}

/// What a VOP header (video object plane) says.
pub(crate) struct Vop {
    pub pt: Pt,
    pub no_rounding: bool,
    pub intra_dc_threshold: u8,
    pub qscale: i32,
    pub f_code: u32,
    pub b_code: u32,
}

/// A decoded picture and what B-frames need from it later (direct mode).
pub(crate) struct Picture {
    pub planes: [Plane; 3],
    /// Motion vectors of the 8x8 blocks, `(2 * mb_h) x (2 * mb_w)`, in the units they were coded in.
    pub mvs: Vec<[i32; 2]>,
    pub meta: Vec<mb::MbMeta>,
}

#[derive(Default)]
struct Timing {
    time_base: i64,
    last_time_base: i64,
    last_non_b_time: i64,
    pp_time: i64,
    pb_time: i64,
}

#[derive(Default)]
struct Quirks {
    divx_version: Option<u32>,
    xvid_build: Option<u32>,
    lavc_build: Option<u32>,
    divx_packed: bool,
}

pub struct Mpeg4Decoder {
    vol: Option<Vol>,
    timing: Timing,
    quirks: Quirks,
    /// The reference picture before the newest one (the forward reference of a B-picture).
    last: Option<Arc<Picture>>,
    /// The newest reference picture (I or P): the backward reference of a B-picture.
    next: Option<Arc<Picture>>,
    picture_number: u64,
    /// A packet was seen that held two VOPs: the stream is "packed", and a lone N-VOP is a stub.
    packed_seen: bool,
    last_shown: Option<Frame>,
}

impl Default for Mpeg4Decoder {
    fn default() -> Self {
        Self::new()
    }
}

// ---- header parsing ------------------------------------------------------------------------------

fn marker(b: &mut Bits) {
    let _ = b.get(1);
}

fn parse_vol(b: &mut Bits, pictures_seen: u64) -> Result<Vol, Mpeg4Error> {
    use Mpeg4Error::{Corrupt, Unsupported};
    b.skip(1); // random_accessible_vol
    let vo_type = b.get(8);
    if vo_type == 14 || vo_type == 15 {
        return Err(Unsupported("studio profile"));
    }
    let verid = if b.bit() {
        let v = b.get(4);
        b.skip(3);
        v
    } else {
        1
    };
    if b.get(4) == 15 {
        b.skip(16); // extended pixel aspect ratio
    }
    let vol_control = b.bit();
    let mut low_delay = false;
    if vol_control {
        b.skip(2); // chroma_format
        low_delay = b.bit();
        if b.bit() {
            // vbv parameters
            b.skip(15 + 1 + 15 + 1 + 15 + 1 + 3 + 11 + 1 + 15 + 1);
        }
    } else if pictures_seen == 0 {
        low_delay = matches!(vo_type, SIMPLE_VO_TYPE | ADV_SIMPLE_VO_TYPE);
    }
    let shape = b.get(2);
    if shape != 0 {
        return Err(Unsupported("binary or gray shape"));
    }
    marker(b);
    let time_resolution = b.get(16);
    if time_resolution == 0 {
        return Err(Corrupt("time increment resolution of zero"));
    }
    let time_increment_bits = (32 - (time_resolution - 1).leading_zeros()).max(1);
    marker(b);
    if b.bit() {
        b.skip(time_increment_bits); // fixed_vop_time_increment
    }
    marker(b);
    let width = b.get(13);
    marker(b);
    let height = b.get(13);
    marker(b);
    if width == 0 || height == 0 {
        return Err(Corrupt("picture of size zero"));
    }
    if width.saturating_mul(height) > MAX_PIXELS {
        return Err(Unsupported("picture larger than 1920x1088"));
    }
    if b.bit() {
        return Err(Unsupported("interlaced coding"));
    }
    b.skip(1); // obmc_disable
    let sprite = if verid == 1 { b.get(1) } else { b.get(2) };
    if sprite != 0 {
        return Err(Unsupported("sprites and global motion compensation (GMC)"));
    }
    let mut quant_precision = 5;
    if b.bit() {
        quant_precision = b.get(4);
        if b.get(4) != 8 {
            return Err(Unsupported("more than 8 bits per sample"));
        }
        if !(3..=9).contains(&quant_precision) {
            quant_precision = 5;
        }
    }
    let mpeg_quant = b.bit();
    let mut intra_matrix = [0u8; 64];
    let mut inter_matrix = [0u8; 64];
    for (i, (a, c)) in intra_matrix.iter_mut().zip(inter_matrix.iter_mut()).enumerate() {
        *a = tables_data::DEFAULT_INTRA_MATRIX.get(i).copied().unwrap_or(8);
        *c = tables_data::DEFAULT_INTER_MATRIX.get(i).copied().unwrap_or(16);
    }
    if mpeg_quant {
        for matrix in [&mut intra_matrix, &mut inter_matrix] {
            if b.bit() {
                let mut last = 0u8;
                let mut i = 0usize;
                while i < 64 {
                    if b.left() < 8 {
                        return Err(Corrupt("quantisation matrix cut short"));
                    }
                    let v = b.get(8) as u8;
                    if v == 0 {
                        break;
                    }
                    last = v;
                    let pos = usize::from(tables_data::ZIGZAG.get(i).copied().unwrap_or(0));
                    if let Some(m) = matrix.get_mut(pos) {
                        *m = v;
                    }
                    i += 1;
                }
                // the last value is repeated for the rest
                while i < 64 {
                    let pos = usize::from(tables_data::ZIGZAG.get(i).copied().unwrap_or(0));
                    if let Some(m) = matrix.get_mut(pos) {
                        *m = last;
                    }
                    i += 1;
                }
            }
        }
    }
    let quarter_sample = if verid != 1 { b.bit() } else { false };
    if b.left() < 4 {
        return Err(Corrupt("VOL header cut short"));
    }
    let (mut cplx_i, mut cplx_p, mut cplx_b) = (0u32, 0u32, 0u32);
    if !b.bit() {
        // complexity_estimation_header: only its length matters (the VOPs carry that many bits)
        let pos = b.pos();
        let method = b.get(2);
        let mut ok = method < 2;
        if ok {
            if !b.bit() {
                for _ in 0..6 {
                    cplx_i += 8 * b.get(1);
                }
            }
            if !b.bit() {
                cplx_i += 8 * b.get(1);
                cplx_p += 8 * b.get(1);
                cplx_p += 8 * b.get(1);
                cplx_i += 8 * b.get(1);
            }
            if !b.bit() {
                ok = false; // the marker must be 1
            }
        }
        if ok {
            if !b.bit() {
                cplx_i += 8 * b.get(1);
                cplx_i += 8 * b.get(1);
                cplx_i += 8 * b.get(1);
                cplx_i += 4 * b.get(1);
            }
            if !b.bit() {
                cplx_p += 8 * b.get(1);
                cplx_p += 8 * b.get(1);
                cplx_b += 8 * b.get(1);
                cplx_p += 8 * b.get(1);
                cplx_p += 8 * b.get(1);
                cplx_p += 8 * b.get(1);
            }
            if !b.bit() {
                ok = false;
            }
        }
        if ok && method == 1 {
            cplx_i += 8 * b.get(1);
            cplx_p += 8 * b.get(1);
        }
        if !ok {
            (cplx_i, cplx_p, cplx_b) = (0, 0, 0);
            b.seek(pos);
            // an unreadable estimation header: assume none follows
        }
    }
    b.skip(1); // resync_marker_disable: video packets are recognised from the data itself
    if b.bit() {
        return Err(Unsupported("data partitioning"));
    }
    if verid != 1 {
        if b.bit() {
            return Err(Unsupported("NEWPRED"));
        }
        if b.bit() {
            return Err(Unsupported("reduced resolution VOP"));
        }
    }
    if b.bit() {
        return Err(Unsupported("scalability"));
    }
    let mb_w = (width as usize).div_ceil(16);
    let mb_h = (height as usize).div_ceil(16);
    Ok(Vol {
        width,
        height,
        mb_w,
        mb_h,
        vo_type,
        vol_control,
        low_delay,
        time_resolution,
        time_increment_bits,
        quant_precision,
        mpeg_quant,
        intra_matrix,
        inter_matrix,
        quarter_sample,
        cplx_i,
        cplx_p,
        cplx_b,
    })
}

enum VopHeader {
    Coded(Vop),
    /// vop_coded = 0 (an N-VOP: a dropped frame) or a B-VOP that cannot be placed in time.
    NotCoded,
}

fn parse_vop(b: &mut Bits, vol: &Vol, tm: &mut Timing, low_delay: &mut bool) -> Result<VopHeader, Mpeg4Error> {
    use Mpeg4Error::{Corrupt, Unsupported};
    let pt = match b.get(2) {
        0 => Pt::I,
        1 => Pt::P,
        2 => Pt::B,
        _ => return Err(Unsupported("S-VOP (sprite / GMC) pictures")),
    };
    if pt == Pt::B && *low_delay && !vol.vol_control {
        // the stream says "no B-frames" but has one: the flag was wrong
        *low_delay = false;
    }
    let mut incr = 0i64;
    while b.bit() {
        incr += 1;
        if incr > MAX_TIME_BASE_STEPS || b.overrun() {
            return Err(Corrupt("time base"));
        }
    }
    marker(b);
    if b.peek(vol.time_increment_bits + 1) & 1 == 0 {
        return Err(Corrupt("time increment does not fit the header"));
    }
    let time_increment = i64::from(b.get(vol.time_increment_bits));
    let res = i64::from(vol.time_resolution);
    if pt != Pt::B {
        tm.last_time_base = tm.time_base;
        tm.time_base += incr;
        let time = tm.time_base * res + time_increment;
        tm.pp_time = time - tm.last_non_b_time;
        tm.last_non_b_time = time;
    } else {
        let time = (tm.last_time_base + incr) * res + time_increment;
        tm.pb_time = tm.pp_time - (tm.last_non_b_time - time);
        if tm.pp_time <= tm.pb_time || tm.pp_time <= tm.pp_time - tm.pb_time || tm.pp_time <= 0 {
            // out of order: a B-picture that cannot be placed between its references
            return Ok(VopHeader::NotCoded);
        }
    }
    marker(b);
    if !b.bit() {
        return Ok(VopHeader::NotCoded);
    }
    let no_rounding = if pt == Pt::P { b.bit() } else { false };
    b.skip(vol.cplx_i);
    if pt != Pt::I {
        b.skip(vol.cplx_p);
    }
    if pt == Pt::B {
        b.skip(vol.cplx_b);
    }
    if b.left() < 3 {
        return Err(Corrupt("VOP header cut short"));
    }
    let intra_dc_threshold = tables_data::DC_THRESHOLD.get(b.get(3) as usize).copied().unwrap_or(99);
    let qscale = b.get(vol.quant_precision) as i32;
    if qscale == 0 {
        return Err(Corrupt("quantiser of zero"));
    }
    let mut f_code = 1;
    if pt != Pt::I {
        f_code = b.get(3);
        if f_code == 0 {
            return Err(Corrupt("forward f_code of zero"));
        }
    }
    let mut b_code = 1;
    if pt == Pt::B {
        b_code = b.get(3);
        if b_code == 0 {
            return Err(Corrupt("backward f_code of zero"));
        }
    }
    if b.overrun() {
        return Err(Corrupt("VOP header cut short"));
    }
    Ok(VopHeader::Coded(Vop { pt, no_rounding, intra_dc_threshold, qscale, f_code, b_code }))
}

/// Reads what DivX, XviD and libavcodec leave in the user data: which encoder, and whether the
/// stream is "packed" (two VOPs in one packet).
fn parse_user_data(data: &[u8], q: &mut Quirks) {
    let text: String = data.iter().take(255).map(|b| char::from(*b)).collect();
    let num = |s: &str| -> (Option<u32>, usize) {
        let digits: String = s.chars().take_while(char::is_ascii_digit).collect();
        (digits.parse().ok(), digits.len())
    };
    if let Some(rest) = text.strip_prefix("DivX") {
        let (ver, n) = num(rest);
        let rest = rest.get(n..).unwrap_or("");
        let after = rest.strip_prefix("Build").or_else(|| rest.strip_prefix('b'));
        if let (Some(ver), Some(after)) = (ver, after) {
            let (build, m) = num(after);
            if build.is_some() {
                q.divx_version = Some(ver);
                q.divx_packed = after.get(m..).is_some_and(|t| t.starts_with('p'));
            }
        }
    }
    if let Some(rest) = text.strip_prefix("XviD")
        && let (Some(build), _) = num(rest)
    {
        q.xvid_build = Some(build);
    }
    if text.starts_with("Lavc") || text.starts_with("FFmpeg") || text.starts_with("FFmpe") {
        q.lavc_build = Some(u32::MAX);
    }
}

/// Finds the next `00 00 01 xx` start code at or after `from`; returns the offset of the `xx` byte.
fn next_start_code(data: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    while i.checked_add(3)? < data.len() {
        if data.get(i) == Some(&0) && data.get(i + 1) == Some(&0) && data.get(i + 2) == Some(&1) {
            return Some(i + 3);
        }
        i += 1;
    }
    None
}

// ---- the decoder -------------------------------------------------------------------------------

impl Mpeg4Decoder {
    pub fn new() -> Self {
        Mpeg4Decoder {
            vol: None,
            timing: Timing::default(),
            quirks: Quirks::default(),
            last: None,
            next: None,
            picture_number: 0,
            packed_seen: false,
            last_shown: None,
        }
    }

    /// Like [`Mpeg4Decoder::new`], reading the codec configuration (the VOL header) first.
    pub fn with_config(config: &[u8]) -> Result<Self, Mpeg4Error> {
        let mut d = Self::new();
        d.scan_headers(config, false)?;
        Ok(d)
    }

    /// Picture size once a VOL header was seen, rounded up to even numbers.
    pub fn size(&self) -> Option<(u32, u32)> {
        self.vol.as_ref().map(|v| (v.width.next_multiple_of(2), v.height.next_multiple_of(2)))
    }

    /// Walks the start codes of `data`: applies VOL and user data, stops at the first VOP (returning
    /// its offset, just after the start code) or at the end.
    fn scan_headers(&mut self, data: &[u8], stop_at_vop: bool) -> Result<Option<usize>, Mpeg4Error> {
        let mut pos = 0usize;
        while let Some(code_at) = next_start_code(data, pos) {
            let code = u32::from(data.get(code_at).copied().unwrap_or(0)) | 0x100;
            let body = code_at + 1;
            pos = body;
            match code {
                0x120..=0x12F => {
                    let Some(slice) = data.get(body..) else { break };
                    let mut b = Bits::new(slice);
                    let mut vol = parse_vol(&mut b, self.picture_number)?;
                    // a repeated VOL header does not say anything new about B-frames unless it carries
                    // the flag; what the first one (or a corrected wrong guess) set stays
                    if let Some(old) = &self.vol
                        && !vol.vol_control
                        && self.picture_number > 0
                    {
                        vol.low_delay = old.low_delay;
                    }
                    // the pictures are converted at one size: a header that changes it (a splice, or damage
                    // in a repeated header) is refused and the picture size stays what it was
                    if let Some(old) = &self.vol
                        && (old.width != vol.width || old.height != vol.height)
                    {
                        return Err(Mpeg4Error::Unsupported("the picture size changes inside the stream"));
                    }
                    self.vol = Some(vol);
                }
                0x1B2 => {
                    let end = next_start_code(data, body).map_or(data.len(), |n| n.saturating_sub(3));
                    if let Some(s) = data.get(body..end) {
                        parse_user_data(s, &mut self.quirks);
                        // DivX 5 says in its user data that B-pictures travel packed
                        self.packed_seen |= self.quirks.divx_packed;
                    }
                }
                0x1B6 if stop_at_vop => return Ok(Some(body)),
                _ => {}
            }
        }
        Ok(None)
    }

    /// One container packet in; the pictures that became ready, in display order (see §17.2).
    pub fn decode(&mut self, packet: &[u8]) -> Result<Vec<Frame>, Mpeg4Error> {
        let mut out = Vec::new();
        let mut data = packet;
        let mut vops = 0usize;
        // A packet can hold the headers and a VOP, or (packed bitstream) a P-VOP then a B-VOP.
        loop {
            let Some(at) = self.scan_headers(data, true)? else {
                if vops == 0 && !data.is_empty() && self.vol.is_none() {
                    return Err(Mpeg4Error::NoConfig);
                }
                break;
            };
            vops += 1;
            let Some(body) = data.get(at..) else { break };
            let consumed = self.decode_vop(body, &mut out)?;
            // another VOP of type I or B right behind this one: packed bitstream
            let rest_from = at + consumed;
            let found = (rest_from..data.len()).find(|&i| {
                data.get(i..i + 4) == Some(&[0, 0, 1, 0xB6]) && data.get(i + 4).is_some_and(|c| c & 0x40 == 0)
            });
            match found {
                Some(i) if vops < 4 => {
                    self.packed_seen = true;
                    data = data.get(i..).unwrap_or_default();
                }
                _ => break,
            }
        }
        Ok(out)
    }

    /// The pictures still held back at the end of the stream.
    pub fn flush(&mut self) -> Vec<Frame> {
        let mut out = Vec::new();
        let low_delay = self.vol.as_ref().is_none_or(|v| v.low_delay);
        if !low_delay && let (Some(next), Some(vol)) = (self.next.take(), self.vol.as_ref()) {
            out.push(frame_of(&next, vol));
        }
        self.last = None;
        self.next = None;
        out
    }

    /// Decodes the VOP whose header starts at `body`; returns how many bytes it covered.
    fn decode_vop(&mut self, body: &[u8], out: &mut Vec<Frame>) -> Result<usize, Mpeg4Error> {
        let Some(vol) = self.vol.clone() else { return Err(Mpeg4Error::NoConfig) };
        let mut b = Bits::new(body);
        let mut low_delay = vol.low_delay;
        if vol.vo_type == 0 && !vol.vol_control && self.quirks.divx_version.is_none() && self.picture_number == 0 {
            low_delay = true; // old DivX 4 / OpenDivX streams do not say
        }
        let header = parse_vop(&mut b, &vol, &mut self.timing, &mut low_delay)?;
        // a flag that was wrong about B-frames stays corrected
        if let Some(v) = self.vol.as_mut() {
            v.low_delay = low_delay;
        }
        let vop = match header {
            VopHeader::Coded(v) => v,
            VopHeader::NotCoded => {
                // a dropped frame: in a stream that is not packed it repeats the previous picture
                if !self.packed_seen
                    && let Some(f) = self.last_shown.clone()
                {
                    out.push(f);
                }
                return Ok(b.pos().div_ceil(8));
            }
        };
        // a picture that cannot even hold one bit for every second macroblock is not one
        if vop.pt != Pt::B && vol.mb_w * vol.mb_h / 2 > b.left() {
            return Err(Mpeg4Error::Corrupt("picture data too short"));
        }
        self.picture_number += 1;
        if vop.pt == Pt::B && self.last.is_none() {
            // a B-picture without references cannot be decoded
            return Ok(b.pos().div_ceil(8));
        }
        // references: a non-B picture pushes the previous newest one back
        if vop.pt != Pt::B {
            self.last = self.next.take();
        }
        let (fwd, bwd) = match vop.pt {
            Pt::B => (self.last.clone(), self.next.clone()),
            _ => (self.last.clone(), None),
        };
        let pp_pb = (self.timing.pp_time, self.timing.pb_time);
        let (pic, end_bit) = mb::decode_picture(&vol, &vop, b, fwd.as_deref(), bwd.as_deref(), pp_pb);
        let pic = Arc::new(pic);
        let shown: Option<Arc<Picture>> =
            if vop.pt == Pt::B || low_delay { Some(pic.clone()) } else { self.last.clone() };
        if vop.pt != Pt::B {
            self.next = Some(pic.clone());
        }
        if let Some(s) = shown {
            let f = frame_of(&s, &vol);
            self.last_shown = Some(f.clone());
            out.push(f);
        }
        Ok(end_bit.div_ceil(8))
    }
}

/// A picture cropped to the display size (rounded up to even numbers).
pub(crate) fn frame_of(pic: &Picture, vol: &Vol) -> Frame {
    let w = vol.width.next_multiple_of(2) as usize;
    let h = vol.height.next_multiple_of(2) as usize;
    let crop = |p: &Plane, w: usize, h: usize| -> Vec<u8> {
        let mut v = Vec::with_capacity(w * h);
        for r in 0..h {
            let start = r * p.w;
            if let Some(row) = p.data.get(start..start + w) {
                v.extend_from_slice(row);
            }
        }
        v
    };
    let [py, pu, pv] = &pic.planes;
    Frame { width: w as u32, height: h as u32, y: crop(py, w, h), u: crop(pu, w / 2, h / 2), v: crop(pv, w / 2, h / 2) }
}
