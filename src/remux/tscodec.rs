//! Elementary-stream details for MPEG-TS (docs/specs/streaming.md §15.2): Annex B NAL units to
//! length-prefixed samples, the H.264/HEVC parameter sets parsed into `avcC`/`hvcC` and picture
//! size, and the frame boundaries of ADTS AAC, AC-3, E-AC-3 and MP3.
//!
//! All of it reads bytes a broadcaster or an uploader controls. Indexing and `unwrap` stay denied;
//! the bit-field arithmetic works on values of at most 32 bits that were just read from the
//! stream, so overflow cannot happen and is allowed here instead of spelling out every shift.
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)] // header reads index a window that a `get(p..p + N)` just proved is N bytes long

// ---- Annex B ----------------------------------------------------------------------------------

/// The NAL units of an Annex B byte stream (start codes removed, trailing zero bytes trimmed).
pub fn annexb_nals(data: &[u8]) -> Vec<&[u8]> {
    let mut starts: Vec<usize> = Vec::new(); // index just after each start code
    let mut i = 0usize;
    while let Some(w) = data.get(i..i + 3) {
        if w == [0, 0, 1] {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::with_capacity(starts.len());
    for (k, &s) in starts.iter().enumerate() {
        // The NAL ends where the next start code begins (three bytes before the next start).
        let mut end = starts.get(k + 1).map_or(data.len(), |n| n.saturating_sub(3));
        while end > s && data.get(end - 1) == Some(&0) {
            end -= 1;
        }
        if let Some(n) = data.get(s..end).filter(|n| !n.is_empty()) {
            out.push(n);
        }
    }
    out
}

/// A sample in MP4 form: each NAL unit preceded by its 4-byte big-endian length, with the NAL types
/// in `drop` left out (parameter sets live in the sample entry, access unit delimiters carry nothing).
pub fn length_prefixed(nals: &[&[u8]], drop: impl Fn(&[u8]) -> bool) -> Vec<u8> {
    let mut out = Vec::new();
    for n in nals {
        if drop(n) {
            continue;
        }
        if let Ok(len) = u32::try_from(n.len()) {
            out.extend_from_slice(&len.to_be_bytes());
            out.extend_from_slice(n);
        }
    }
    out
}

pub fn avc_type(nal: &[u8]) -> u8 {
    nal.first().map_or(0, |b| b & 0x1F)
}

pub fn hevc_type(nal: &[u8]) -> u8 {
    nal.first().map_or(0, |b| (b >> 1) & 0x3F)
}

/// Whether an H.264 access unit can be decoded without earlier pictures (an IDR picture).
pub fn avc_keyframe(nals: &[&[u8]]) -> bool {
    nals.iter().any(|n| avc_type(n) == 5)
}

/// Whether an HEVC access unit starts at a random access point (IDR, CRA or BLA).
pub fn hevc_keyframe(nals: &[&[u8]]) -> bool {
    nals.iter().any(|n| (16..=21).contains(&hevc_type(n)))
}

// ---- bits -------------------------------------------------------------------------------------

/// A NAL unit's payload with the emulation prevention bytes (00 00 03) removed.
fn unescape(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0usize;
    for &b in nal {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

struct Bits<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Bits<'a> {
    fn new(b: &'a [u8]) -> Self {
        Bits { b, pos: 0 }
    }

    fn bit(&mut self) -> Option<u32> {
        let byte = self.b.get(self.pos / 8)?;
        let v = (byte >> (7 - (self.pos % 8))) & 1;
        self.pos += 1;
        Some(u32::from(v))
    }

    fn u(&mut self, n: u32) -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..n.min(32) {
            v = (v << 1) | self.bit()?;
        }
        Some(v)
    }

    fn flag(&mut self) -> Option<bool> {
        Some(self.bit()? == 1)
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        self.pos = self.pos.checked_add(n)?;
        (self.pos <= self.b.len() * 8).then_some(())
    }

    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0u32;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 32 {
                return None;
            }
        }
        let rest = self.u(zeros)?;
        Some(if zeros == 32 { u32::MAX } else { (1u32 << zeros) - 1 + rest })
    }

    fn se(&mut self) -> Option<i32> {
        let k = self.ue()?;
        let v = i64::from(k.div_ceil(2));
        i32::try_from(if k % 2 == 1 { v } else { -v }).ok()
    }
}

// ---- H.264 -------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvcSps {
    pub profile: u8,
    pub compat: u8,
    pub level: u8,
    pub chroma_format: u8,
    pub bit_depth_luma: u8,
    pub bit_depth_chroma: u8,
    pub width: u32,
    pub height: u32,
}

fn skip_scaling_list(b: &mut Bits<'_>, size: usize) -> Option<()> {
    let (mut last, mut next) = (8i32, 8i32);
    for _ in 0..size {
        if next != 0 {
            next = (last + b.se()? + 256).rem_euclid(256);
        }
        if next != 0 {
            last = next;
        }
    }
    Some(())
}

pub fn parse_avc_sps(nal: &[u8]) -> Option<AvcSps> {
    let rbsp = unescape(nal.get(1..)?);
    let profile = *rbsp.first()?;
    let compat = *rbsp.get(1)?;
    let level = *rbsp.get(2)?;
    let mut b = Bits::new(rbsp.get(3..)?);
    b.ue()?; // sps id
    let (mut chroma, mut dl, mut dc) = (1u32, 8u32, 8u32);
    if matches!(profile, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
        chroma = b.ue()?;
        if chroma == 3 {
            b.flag()?; // separate colour planes
        }
        dl = 8 + b.ue()?;
        dc = 8 + b.ue()?;
        b.flag()?; // qpprime y zero transform bypass
        if b.flag()? {
            for i in 0..(if chroma == 3 { 12 } else { 8 }) {
                if b.flag()? {
                    skip_scaling_list(&mut b, if i < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    b.ue()?; // log2_max_frame_num - 4
    match b.ue()? {
        0 => {
            b.ue()?;
        }
        1 => {
            b.flag()?;
            b.se()?;
            b.se()?;
            for _ in 0..b.ue()?.min(255) {
                b.se()?;
            }
        }
        _ => {}
    }
    b.ue()?; // max_num_ref_frames
    b.flag()?; // gaps
    let w_mbs = b.ue()?;
    let h_map = b.ue()?;
    let frame_mbs_only = b.flag()?;
    if !frame_mbs_only {
        b.flag()?; // mb adaptive
    }
    b.flag()?; // direct 8x8
    let (mut cl, mut cr, mut ct, mut cb) = (0u32, 0u32, 0u32, 0u32);
    if b.flag()? {
        cl = b.ue()?;
        cr = b.ue()?;
        ct = b.ue()?;
        cb = b.ue()?;
    }
    let (sub_w, sub_h): (u32, u32) = match chroma {
        0 => (1, 1),
        1 => (2, 2),
        2 => (2, 1),
        _ => (1, 1),
    };
    let map_h = if frame_mbs_only { 1 } else { 2 };
    let width = (w_mbs.checked_add(1)?.checked_mul(16)?).checked_sub(sub_w.checked_mul(cl.checked_add(cr)?)?)?;
    let height = (h_map.checked_add(1)?.checked_mul(16)?.checked_mul(map_h)?)
        .checked_sub((sub_h * map_h).checked_mul(ct.checked_add(cb)?)?)?;
    if !(16..=16384).contains(&width) || !(16..=16384).contains(&height) {
        return None;
    }
    Some(AvcSps {
        profile,
        compat,
        level,
        chroma_format: u8::try_from(chroma).ok()?,
        bit_depth_luma: u8::try_from(dl).ok()?,
        bit_depth_chroma: u8::try_from(dc).ok()?,
        width,
        height,
    })
}

/// An `avcC` record from one SPS and one PPS (NAL units without start codes).
pub fn build_avcc(sps: &[u8], pps: &[u8], info: &AvcSps) -> Option<Vec<u8>> {
    let mut out = vec![1, info.profile, info.compat, info.level, 0xFF, 0xE1];
    out.extend_from_slice(&u16::try_from(sps.len()).ok()?.to_be_bytes());
    out.extend_from_slice(sps);
    out.push(1);
    out.extend_from_slice(&u16::try_from(pps.len()).ok()?.to_be_bytes());
    out.extend_from_slice(pps);
    if matches!(info.profile, 100 | 110 | 122 | 144) {
        out.extend_from_slice(&[
            0xFC | info.chroma_format,
            0xF8 | (info.bit_depth_luma.saturating_sub(8) & 7),
            0xF8 | (info.bit_depth_chroma.saturating_sub(8) & 7),
            0,
        ]);
    }
    Some(out)
}

// ---- HEVC -------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HevcSps {
    pub profile_byte: u8,
    pub compat: u32,
    pub constraint: [u8; 6],
    pub level: u8,
    pub temporal_layers: u8,
    pub temporal_nesting: bool,
    pub chroma_format: u8,
    pub bit_depth_luma: u8,
    pub bit_depth_chroma: u8,
    pub width: u32,
    pub height: u32,
}

pub fn parse_hevc_sps(nal: &[u8]) -> Option<HevcSps> {
    let rbsp = unescape(nal.get(2..)?);
    let mut b = Bits::new(&rbsp);
    b.u(4)?; // vps id
    let max_sub_layers_minus1 = b.u(3)?;
    let nesting = b.flag()?;
    // profile_tier_level(1, max_sub_layers_minus1)
    let profile_byte = u8::try_from(b.u(8)?).ok()?;
    let compat = b.u(32)?;
    let mut constraint = [0u8; 6];
    for c in &mut constraint {
        *c = u8::try_from(b.u(8)?).ok()?;
    }
    let level = u8::try_from(b.u(8)?).ok()?;
    let mut profile_present = [false; 8];
    let mut level_present = [false; 8];
    for i in 0..max_sub_layers_minus1 as usize {
        *profile_present.get_mut(i)? = b.flag()?;
        *level_present.get_mut(i)? = b.flag()?;
    }
    if max_sub_layers_minus1 > 0 {
        for _ in max_sub_layers_minus1..8 {
            b.skip(2)?;
        }
    }
    for i in 0..max_sub_layers_minus1 as usize {
        if *profile_present.get(i)? {
            b.skip(88)?;
        }
        if *level_present.get(i)? {
            b.skip(8)?;
        }
    }
    b.ue()?; // sps id
    let chroma = b.ue()?;
    if chroma == 3 {
        b.flag()?;
    }
    let w = b.ue()?;
    let h = b.ue()?;
    let (mut cl, mut cr, mut ct, mut cb) = (0u32, 0u32, 0u32, 0u32);
    if b.flag()? {
        cl = b.ue()?;
        cr = b.ue()?;
        ct = b.ue()?;
        cb = b.ue()?;
    }
    let dl = 8 + b.ue()?;
    let dc = 8 + b.ue()?;
    let (sub_w, sub_h): (u32, u32) = match chroma {
        1 => (2, 2),
        2 => (2, 1),
        _ => (1, 1),
    };
    let width = w.checked_sub(sub_w.checked_mul(cl.checked_add(cr)?)?)?;
    let height = h.checked_sub(sub_h.checked_mul(ct.checked_add(cb)?)?)?;
    if !(16..=16384).contains(&width) || !(16..=16384).contains(&height) {
        return None;
    }
    Some(HevcSps {
        profile_byte,
        compat,
        constraint,
        level,
        temporal_layers: u8::try_from(max_sub_layers_minus1 + 1).ok()?,
        temporal_nesting: nesting,
        chroma_format: u8::try_from(chroma).ok()?,
        bit_depth_luma: u8::try_from(dl).ok()?,
        bit_depth_chroma: u8::try_from(dc).ok()?,
        width,
        height,
    })
}

/// An `hvcC` record from the parameter sets (VPS optional).
pub fn build_hvcc(vps: Option<&[u8]>, sps: &[u8], pps: &[u8], info: &HevcSps) -> Option<Vec<u8>> {
    let mut out = vec![1, info.profile_byte];
    out.extend_from_slice(&info.compat.to_be_bytes());
    out.extend_from_slice(&info.constraint);
    out.push(info.level);
    out.extend_from_slice(&[0xF0, 0x00]); // min spatial segmentation
    out.push(0xFC); // parallelism type
    out.push(0xFC | (info.chroma_format & 3));
    out.push(0xF8 | (info.bit_depth_luma.saturating_sub(8) & 7));
    out.push(0xF8 | (info.bit_depth_chroma.saturating_sub(8) & 7));
    out.extend_from_slice(&[0, 0]); // average frame rate
    out.push(((info.temporal_layers & 7) << 3) | (u8::from(info.temporal_nesting) << 2) | 3);
    let arrays: Vec<(u8, &[u8])> =
        [(32u8, vps), (33, Some(sps)), (34, Some(pps))].into_iter().filter_map(|(t, n)| n.map(|n| (t, n))).collect();
    out.push(u8::try_from(arrays.len()).ok()?);
    for (t, n) in arrays {
        out.push(0x80 | t);
        out.extend_from_slice(&1u16.to_be_bytes());
        out.extend_from_slice(&u16::try_from(n.len()).ok()?.to_be_bytes());
        out.extend_from_slice(n);
    }
    Some(out)
}

// ---- audio frames -----------------------------------------------------------------------------

/// One audio frame as a decoder wants it, and how many samples it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub data: Vec<u8>,
    pub samples: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioFormat {
    pub rate: u32,
    pub channels: u32,
    /// AudioSpecificConfig for AAC, empty otherwise.
    pub config: Vec<u8>,
}

const AAC_RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];

/// The ADTS frames in `data` (headers removed) and the stream's format. Parsing stops at a frame
/// that is cut off by the end of `data`; bytes that are not a frame are skipped.
pub fn adts_frames(data: &[u8]) -> (Vec<Frame>, Option<AudioFormat>) {
    let mut frames = Vec::new();
    let mut format = None;
    let mut p = 0usize;
    while let Some(h) = data.get(p..p + 7) {
        let (b1, b2, b3, b4, b5) = (h[1], h[2], h[3], h[4], h[5]);
        if h[0] != 0xFF || b1 & 0xF6 != 0xF0 {
            p += 1;
            continue;
        }
        let rate_idx = usize::from((b2 >> 2) & 0xF);
        let len = (usize::from(b3 & 3) << 11) | (usize::from(b4) << 3) | usize::from(b5 >> 5);
        let head = if b1 & 1 == 1 { 7 } else { 9 };
        let (Some(&rate), true) = (AAC_RATES.get(rate_idx), len >= head) else {
            p += 1;
            continue;
        };
        let Some(frame) = data.get(p..p + len) else { break };
        let profile = b2 >> 6;
        let channels = u32::from(((b2 & 1) << 2) | (b3 >> 6));
        if format.is_none() && channels > 0 {
            let aot = profile + 1;
            let idx = rate_idx as u8;
            format = Some(AudioFormat {
                rate,
                channels,
                config: vec![(aot << 3) | (idx >> 1), ((idx & 1) << 7) | ((channels as u8) << 3)],
            });
        }
        if let Some(raw) = frame.get(head..) {
            frames.push(Frame { data: raw.to_vec(), samples: 1024 });
        }
        p += len;
    }
    (frames, format)
}

const AC3_RATES: [u32; 3] = [48000, 44100, 32000];
const AC3_WORDS_48: [u16; 38] = [
    64, 64, 80, 80, 96, 96, 112, 112, 128, 128, 160, 160, 192, 192, 224, 224, 256, 256, 320, 320, 384, 384, 448, 448,
    512, 512, 640, 640, 768, 768, 896, 896, 1024, 1024, 1152, 1152, 1280, 1280,
];
const AC3_WORDS_441: [u16; 38] = [
    69, 70, 87, 88, 104, 105, 121, 122, 139, 140, 174, 175, 208, 209, 243, 244, 278, 279, 348, 349, 417, 418, 487, 488,
    557, 558, 696, 697, 835, 836, 975, 976, 1114, 1115, 1253, 1254, 1393, 1394,
];
const AC3_WORDS_32: [u16; 38] = [
    96, 96, 120, 120, 144, 144, 168, 168, 192, 192, 240, 240, 288, 288, 336, 336, 384, 384, 480, 480, 576, 576, 672,
    672, 768, 768, 960, 960, 1152, 1152, 1344, 1344, 1536, 1536, 1728, 1728, 1920, 1920,
];
const AC3_CHANNELS: [u32; 8] = [2, 1, 2, 3, 3, 4, 4, 5];

/// The AC-3 syncframes in `data` (whole, headers kept: that is what `dac3`-based players expect).
pub fn ac3_frames(data: &[u8]) -> (Vec<Frame>, Option<AudioFormat>) {
    let mut frames = Vec::new();
    let mut format = None;
    let mut p = 0usize;
    while let Some(h) = data.get(p..p + 8) {
        if h[0] != 0x0B || h[1] != 0x77 {
            p += 1;
            continue;
        }
        let fscod = usize::from(h[4] >> 6);
        let code = usize::from(h[4] & 0x3F);
        let words = match fscod {
            0 => AC3_WORDS_48.get(code),
            1 => AC3_WORDS_441.get(code),
            2 => AC3_WORDS_32.get(code),
            _ => None,
        };
        let (Some(&words), Some(&rate)) = (words, AC3_RATES.get(fscod)) else {
            p += 1;
            continue;
        };
        let len = usize::from(words) * 2;
        let Some(frame) = data.get(p..p + len) else { break };
        if format.is_none() {
            let acmod = usize::from(h[6] >> 5);
            let lfe = u32::from(h.get(7).is_some_and(|_| true) && lfe_on(h));
            format = Some(AudioFormat {
                rate,
                channels: AC3_CHANNELS.get(acmod).copied().unwrap_or(2) + lfe,
                config: Vec::new(),
            });
        }
        frames.push(Frame { data: frame.to_vec(), samples: 1536 });
        p += len;
    }
    (frames, format)
}

/// Whether the low-frequency channel is on (the bit after the optional mix levels).
fn lfe_on(h: &[u8]) -> bool {
    let acmod = h.get(6).map_or(0, |b| b >> 5);
    let mut bits = Bits::new(h.get(6..).unwrap_or_default());
    let _ = bits.u(3);
    if acmod & 1 != 0 && acmod != 1 {
        let _ = bits.u(2);
    }
    if acmod & 4 != 0 {
        let _ = bits.u(2);
    }
    if acmod == 2 {
        let _ = bits.u(2);
    }
    bits.flag().unwrap_or(false)
}

/// E-AC-3 access units: an independent frame together with the dependent ones that follow it.
pub fn eac3_units(data: &[u8]) -> (Vec<Frame>, Option<AudioFormat>) {
    let mut units: Vec<Frame> = Vec::new();
    let mut format = None;
    let mut p = 0usize;
    while let Some(h) = data.get(p..p + 6) {
        if h[0] != 0x0B || h[1] != 0x77 {
            p += 1;
            continue;
        }
        let strmtyp = h[2] >> 6;
        let len = (((usize::from(h[2] & 7) << 8) | usize::from(h[3])) + 1) * 2;
        let fscod = usize::from(h[4] >> 6);
        let (rate, blocks) = if fscod == 3 {
            (AC3_RATES.get(usize::from((h[4] >> 4) & 3)).map_or(0, |r| r / 2), 6)
        } else {
            (AC3_RATES.get(fscod).copied().unwrap_or(0), [1u32, 2, 3, 6][usize::from((h[4] >> 4) & 3)])
        };
        let Some(frame) = data.get(p..p + len) else { break };
        if rate == 0 || len < 8 {
            p += 1;
            continue;
        }
        if strmtyp == 1 {
            // A dependent substream belongs to the unit before it.
            if let Some(last) = units.last_mut() {
                last.data.extend_from_slice(frame);
            }
        } else {
            if format.is_none() {
                let acmod = usize::from((h[4] >> 1) & 7);
                format = Some(AudioFormat {
                    rate,
                    channels: AC3_CHANNELS.get(acmod).copied().unwrap_or(2) + u32::from(h[4] & 1),
                    config: Vec::new(),
                });
            }
            units.push(Frame { data: frame.to_vec(), samples: blocks * 256 });
        }
        p += len;
    }
    (units, format)
}

/// DTS access units: each core frame, with the extension substreams after it (DTS-HD) left out, since only
/// the core is played (docs/specs/streaming.md §26). The format is the first core frame's.
pub fn dts_units(data: &[u8]) -> (Vec<Frame>, Option<AudioFormat>) {
    use crate::codec::dts::{CORE_SYNC, extension_len, parse_header};
    let mut units = Vec::new();
    let mut format = None;
    let mut p = 0usize;
    while let Some(rest) = data.get(p..) {
        if rest.get(..4) != Some(&CORE_SYNC) {
            p += 1;
            continue;
        }
        let Ok(h) = parse_header(rest) else {
            p += 1;
            continue;
        };
        let Some(frame) = rest.get(..h.frame_bytes) else { break };
        if format.is_none() {
            let channels = h.channels();
            format = Some(AudioFormat {
                rate: h.sample_rate,
                channels: u32::try_from(channels).unwrap_or(2),
                config: Vec::new(),
            });
        }
        units.push(Frame { data: frame.to_vec(), samples: u32::try_from(h.samples).unwrap_or(0) });
        p += h.frame_bytes;
        while let Some(n) = data.get(p..).and_then(extension_len) {
            p += n;
        }
    }
    (units, format)
}

const MP3_BITRATE_V1: [u32; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
const MP3_BITRATE_V2: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];

/// MP3 (MPEG audio layer III) frames. `layer` is reported so a layer II stream can be refused.
pub fn mp3_frames(data: &[u8]) -> (Vec<Frame>, Option<AudioFormat>, Option<u8>) {
    let mut frames = Vec::new();
    let mut format = None;
    let mut layer_seen = None;
    let mut p = 0usize;
    while let Some(h) = data.get(p..p + 4) {
        if h[0] != 0xFF || h[1] & 0xE0 != 0xE0 {
            p += 1;
            continue;
        }
        let version = (h[1] >> 3) & 3; // 3 = MPEG1, 2 = MPEG2, 0 = MPEG2.5
        let layer = match (h[1] >> 1) & 3 {
            1 => 3u8,
            2 => 2,
            3 => 1,
            _ => {
                p += 1;
                continue;
            }
        };
        layer_seen = layer_seen.or(Some(layer));
        if layer != 3 || version == 1 {
            p += 1;
            continue;
        }
        let bitrate_idx = usize::from(h[2] >> 4);
        let rate_idx = usize::from((h[2] >> 2) & 3);
        let padding = u32::from((h[2] >> 1) & 1);
        let mpeg1 = version == 3;
        let (Some(&kbps), true) = (
            if mpeg1 { MP3_BITRATE_V1 } else { MP3_BITRATE_V2 }.get(bitrate_idx),
            (1..=14).contains(&bitrate_idx) && rate_idx < 3,
        ) else {
            p += 1;
            continue;
        };
        let base = [44100u32, 48000, 32000][rate_idx];
        let rate = if mpeg1 {
            base
        } else if version == 2 {
            base / 2
        } else {
            base / 4
        };
        let (coef, samples) = if mpeg1 { (144u32, 1152u32) } else { (72, 576) };
        let len = (coef * kbps * 1000 / rate + padding) as usize;
        let Some(frame) = data.get(p..p + len) else { break };
        if format.is_none() {
            format = Some(AudioFormat { rate, channels: if (h[3] >> 6) == 3 { 1 } else { 2 }, config: Vec::new() });
        }
        frames.push(Frame { data: frame.to_vec(), samples });
        p += len;
    }
    (frames, format, layer_seen)
}
