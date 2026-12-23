//! Image subtitles to pictures with times (docs/specs/streaming.md §25): Blu-ray PGS (`S_HDMV/PGS`)
//! and DVD VobSub (`S_VOBSUB`) from Matroska, decoded on the server into small indexed PNGs. The
//! browser lays them over the film itself; HLS has no image subtitles, and OCR would be heavy and
//! wrong often enough to matter.
//!
//! Everything here reads uploader bytes, so every size is bounded and every read is checked.

use std::collections::HashMap;
use std::io::Write;

use bytes::Bytes;
use flate2::Compression;
use flate2::write::ZlibEncoder;

use super::blocks::Frame;
use super::mkv::{Track, TrackKind};

/// The widest or tallest picture taken (4K is 3840 × 2160).
const MAX_SIDE: u32 = 4096;
/// Pixels of one picture.
const MAX_PIXELS: usize = 8 << 20;
/// Cues of one segment.
const MAX_CUES: usize = 2000;
/// PNG bytes of one segment's answer.
pub const MAX_OUTPUT: usize = 8 << 20;
/// Objects one PGS epoch may define (the format allows 64).
const MAX_OBJECTS: usize = 64;
/// Pixels decoded for one segment, about 60 full 4K frames; the pictures after that are left out. A few
/// kilobytes can ask for a large object thousands of times, cropped so that the output stays small.
const MAX_DRAWN: usize = 512 << 20;
/// What a picture costs besides its pixels (its palette and compressor), counted in pixels.
const PICTURE_COST: usize = 64 << 10;

/// The pixels a segment may still decode.
struct Budget(usize);

impl Budget {
    /// Takes a `w` × `h` picture off the budget; `false` when it no longer fits.
    fn take(&mut self, w: u32, h: u32) -> bool {
        let pixels = (w as usize).saturating_mul(h as usize).saturating_add(PICTURE_COST);
        let left = self.0.checked_sub(pixels);
        self.0 = left.unwrap_or(0);
        left.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Pgs,
    VobSub,
}

fn format_of(codec_id: &str) -> Option<Format> {
    match codec_id {
        "S_HDMV/PGS" => Some(Format::Pgs),
        "S_VOBSUB" => Some(Format::VobSub),
        _ => None,
    }
}

/// Whether the track is an image subtitle track this module decodes.
pub fn is_supported(t: &Track) -> bool {
    t.kind == TrackKind::Text && t.unsupported.is_none() && format_of(&t.codec_id).is_some()
}

/// One picture of a cue, placed on a frame of `Cue::frame_width` × `Cue::frame_height`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub png: Vec<u8>,
}

/// What shows from `start_ms`: its pictures (none = the screen clears) until `end_ms`, or until the
/// next cue when the file does not say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cue {
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    pub frame_width: u32,
    pub frame_height: u32,
    pub pictures: Vec<Picture>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImageSubError {
    #[error("codec {0} is not an image subtitle format")]
    NotImage(String),
    #[error("image subtitles are larger than the limit")]
    TooLarge,
}

fn units_to_ms(units: u64, scale: u64) -> u64 {
    let ns = u128::from(units).saturating_mul(u128::from(scale));
    u64::try_from(ns.checked_div(1_000_000).unwrap_or(0)).unwrap_or(u64::MAX)
}

/// The cues of `frames` (one track's blocks over one segment, in file order), on the fMP4 timeline.
pub fn to_cues(
    frames: &[Frame],
    track: &Track,
    timecode_scale: u64,
    offset_ms: u64,
) -> Result<Vec<Cue>, ImageSubError> {
    let format = format_of(&track.codec_id).ok_or_else(|| ImageSubError::NotImage(track.codec_id.clone()))?;
    let mut cues = Vec::new();
    let mut pgs = PgsState::default();
    let idx = (format == Format::VobSub).then(|| Idx::parse(&track.codec_private));
    let mut bytes = 0usize;
    let mut budget = Budget(MAX_DRAWN);
    for f in frames {
        let Ok(start_units) = u64::try_from(f.time) else { continue };
        let at = units_to_ms(start_units, timecode_scale).saturating_add(offset_ms);
        let end = f
            .duration
            .filter(|d| *d > 0)
            .map(|d| units_to_ms(start_units.saturating_add(d), timecode_scale).saturating_add(offset_ms));
        let data = with_header(track, &f.data);
        let found = match &idx {
            None => pgs.display_set(&data, &mut budget).map(|c| Cue { start_ms: at, end_ms: end, ..c }),
            Some(idx) => vobsub(&data, idx, at, end, &mut budget),
        };
        let Some(cue) = found else { continue };
        bytes = cue.pictures.iter().map(|p| p.png.len()).fold(bytes, usize::saturating_add);
        if cues.len() >= MAX_CUES || bytes > MAX_OUTPUT {
            return Err(ImageSubError::TooLarge);
        }
        cues.push(cue);
    }
    cues.sort_by_key(|c| c.start_ms);
    Ok(cues)
}

/// A block's bytes as the codec wrote them. A zlib-compressed block (VobSub often is) was inflated
/// when the segment was read (`vtt::block_text`); header stripping is put back here.
fn with_header(track: &Track, data: &Bytes) -> Vec<u8> {
    let mut raw = track.header_strip.clone().unwrap_or_default();
    raw.extend_from_slice(data);
    raw
}

// ---- reading -------------------------------------------------------------------------------------

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { b, at: 0 }
    }
    fn u8(&mut self) -> Option<u8> {
        let v = *self.b.get(self.at)?;
        self.at = self.at.checked_add(1)?;
        Some(v)
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes([self.u8()?, self.u8()?]))
    }
    fn u24(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes([0, self.u8()?, self.u8()?, self.u8()?]))
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let s = self.b.get(self.at..end)?;
        self.at = end;
        Some(s)
    }
    fn done(&self) -> bool {
        self.at >= self.b.len()
    }
}

// ---- colours -------------------------------------------------------------------------------------

fn clamp(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

/// Limited-range Y'CbCr to RGB: BT.709 for HD pictures, BT.601 for SD, as players do.
fn rgb(y: u8, cr: u8, cb: u8, hd: bool) -> [u8; 3] {
    let y = 1.164 * (f32::from(y) - 16.0);
    let (cr, cb) = (f32::from(cr) - 128.0, f32::from(cb) - 128.0);
    if hd {
        [clamp(y + 1.793 * cr), clamp(y - 0.534 * cr - 0.213 * cb), clamp(y + 2.115 * cb)]
    } else {
        [clamp(y + 1.596 * cr), clamp(y - 0.813 * cr - 0.391 * cb), clamp(y + 2.018 * cb)]
    }
}

// ---- PNG -----------------------------------------------------------------------------------------

fn crc32(chunks: &[&[u8]]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for bytes in chunks {
        for &b in *bytes {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 == 1 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
    }
    !c
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&u32::try_from(data.len()).unwrap_or(0).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32(&[kind, data]).to_be_bytes());
}

/// An 8-bit indexed PNG of `w` × `h` pixels with its palette (RGBA per index).
pub fn png(w: u32, h: u32, pixels: &[u8], palette: &[[u8; 4]]) -> Option<Vec<u8>> {
    let (wu, hu) = (usize::try_from(w).ok()?, usize::try_from(h).ok()?);
    if w == 0 || h == 0 || pixels.len() != wu.checked_mul(hu)? || palette.is_empty() || palette.len() > 256 {
        return None;
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 3, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    let plte: Vec<u8> = palette.iter().flat_map(|c| [c[0], c[1], c[2]]).collect();
    chunk(&mut out, b"PLTE", &plte);
    let trns: Vec<u8> = palette.iter().map(|c| c[3]).collect();
    chunk(&mut out, b"tRNS", &trns);
    let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
    for row in pixels.chunks(wu) {
        z.write_all(&[0]).ok()?;
        z.write_all(row).ok()?;
    }
    chunk(&mut out, b"IDAT", &z.finish().ok()?);
    chunk(&mut out, b"IEND", &[]);
    Some(out)
}

/// Pixels whose index is past the palette would make an invalid PNG: they become transparent.
fn bounded(pixels: &mut [u8], palette_len: usize) {
    for p in pixels {
        if usize::from(*p) >= palette_len {
            *p = 0;
        }
    }
}

fn size_ok(w: u32, h: u32) -> bool {
    w > 0
        && h > 0
        && w <= MAX_SIDE
        && h <= MAX_SIDE
        && u64::from(w).checked_mul(u64::from(h)).is_some_and(|n| n <= MAX_PIXELS as u64)
}

// ---- PGS -----------------------------------------------------------------------------------------

#[derive(Default)]
struct PgsObject {
    width: u16,
    height: u16,
    rle: Vec<u8>,
}

struct Placed {
    object: u16,
    x: u16,
    y: u16,
    crop: Option<(u16, u16, u16, u16)>,
}

#[derive(Default)]
struct Composition {
    width: u16,
    height: u16,
    palette: u8,
    placed: Vec<Placed>,
}

/// What a PGS stream has defined so far in its epoch.
#[derive(Default)]
struct PgsState {
    palettes: HashMap<u8, Vec<[u8; 4]>>,
    objects: HashMap<u16, PgsObject>,
    /// The composition of the display set being read, shown at its end segment.
    pending: Option<Composition>,
}

impl PgsState {
    /// Reads one display set (one Matroska block); the cue it shows, if it ends in this block.
    fn display_set(&mut self, data: &[u8], budget: &mut Budget) -> Option<Cue> {
        let mut r = Reader::new(data);
        let mut shown = None;
        while !r.done() {
            let kind = r.u8()?;
            let len = usize::from(r.u16()?);
            let body = r.take(len)?;
            match kind {
                0x16 => self.composition(body),
                0x14 => self.palette(body),
                0x15 => self.object(body),
                0x80 => shown = self.pending.take().map(|c| self.render(&c, budget)),
                // 0x17 (windows) only bound where objects may go; the objects carry their place.
                _ => {}
            }
        }
        shown
    }

    fn composition(&mut self, body: &[u8]) {
        let mut r = Reader::new(body);
        let parsed = (|| {
            let (width, height) = (r.u16()?, r.u16()?);
            let _rate = r.u8()?;
            let _number = r.u16()?;
            let state = r.u8()?;
            let _palette_update = r.u8()?;
            let palette = r.u8()?;
            let count = r.u8()?;
            // An epoch start begins anew: nothing defined before it may be shown again.
            if state & 0x80 != 0 {
                self.objects.clear();
                self.palettes.clear();
            }
            let mut placed = Vec::new();
            for _ in 0..count {
                let object = r.u16()?;
                let _window = r.u8()?;
                let flags = r.u8()?;
                let (x, y) = (r.u16()?, r.u16()?);
                let crop = if flags & 0x80 != 0 { Some((r.u16()?, r.u16()?, r.u16()?, r.u16()?)) } else { None };
                placed.push(Placed { object, x, y, crop });
            }
            Some(Composition { width, height, palette, placed })
        })();
        self.pending = parsed;
    }

    fn palette(&mut self, body: &[u8]) {
        let mut r = Reader::new(body);
        let Some(id) = r.u8() else { return };
        let _version = r.u8();
        let hd = self.pending.as_ref().is_none_or(|c| c.height > 576);
        let entries = self.palettes.entry(id).or_insert_with(|| vec![[0, 0, 0, 0]; 256]);
        while let (Some(i), Some(y), Some(cr), Some(cb), Some(a)) = (r.u8(), r.u8(), r.u8(), r.u8(), r.u8()) {
            let [red, g, b] = rgb(y, cr, cb, hd);
            if let Some(e) = entries.get_mut(usize::from(i)) {
                *e = [red, g, b, a];
            }
        }
    }

    fn object(&mut self, body: &[u8]) {
        let mut r = Reader::new(body);
        let (Some(id), Some(_version), Some(seq)) = (r.u16(), r.u8(), r.u8()) else { return };
        if seq & 0x80 != 0 {
            // First fragment: the length (which counts the size too), then the size, then data.
            let (Some(_len), Some(w), Some(h)) = (r.u24(), r.u16(), r.u16()) else { return };
            if self.objects.len() >= MAX_OBJECTS && !self.objects.contains_key(&id) {
                return;
            }
            let rest = body.get(r.at..).unwrap_or_default();
            self.objects.insert(id, PgsObject { width: w, height: h, rle: rest.to_vec() });
        } else if let Some(o) = self.objects.get_mut(&id) {
            let rest = body.get(r.at..).unwrap_or_default();
            if o.rle.len().saturating_add(rest.len()) <= MAX_PIXELS {
                o.rle.extend_from_slice(rest);
            }
        }
    }

    fn render(&self, c: &Composition, budget: &mut Budget) -> Cue {
        let mut pictures = Vec::new();
        let palette = self.palettes.get(&c.palette);
        for p in &c.placed {
            let (Some(o), Some(palette)) = (self.objects.get(&p.object), palette) else { continue };
            let (w, h) = (u32::from(o.width), u32::from(o.height));
            let crop_to = p.crop.map(|(x, y, cw, ch)| (u32::from(x), u32::from(y), u32::from(cw), u32::from(ch)));
            let outside = |(x, y, cw, ch): (u32, u32, u32, u32)| {
                cw == 0 || ch == 0 || x.saturating_add(cw) > w || y.saturating_add(ch) > h
            };
            if !size_ok(w, h) || crop_to.is_some_and(outside) || !budget.take(w, h) {
                continue;
            }
            let Some(mut pixels) = pgs_rle(&o.rle, w, h) else { continue };
            bounded(&mut pixels, palette.len());
            let (x, y, mut cw, mut ch) = (u32::from(p.x), u32::from(p.y), w, h);
            if let Some((cx, cy, cwid, chei)) = crop_to {
                pixels = crop(&pixels, w, cx, cy, cwid, chei);
                (cw, ch) = (cwid, chei);
            }
            if let Some(png) = png(cw, ch, &pixels, palette) {
                pictures.push(Picture { x, y, width: cw, height: ch, png });
            }
        }
        Cue { start_ms: 0, end_ms: None, frame_width: u32::from(c.width), frame_height: u32::from(c.height), pictures }
    }
}

fn crop(pixels: &[u8], w: u32, x: u32, y: u32, cw: u32, ch: u32) -> Vec<u8> {
    let (w, x, y, cw, ch) = (w as usize, x as usize, y as usize, cw as usize, ch as usize);
    let mut out = Vec::with_capacity(cw.saturating_mul(ch));
    for row in pixels.chunks(w).skip(y).take(ch) {
        out.extend_from_slice(row.get(x..x.saturating_add(cw)).unwrap_or_default());
    }
    out
}

/// PGS run-length data to one palette index per pixel, `w` × `h`. Short or long data is padded with
/// or cut to transparent pixels: a damaged line must not shift every line after it.
fn pgs_rle(data: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    let (w, h) = (usize::try_from(w).ok()?, usize::try_from(h).ok()?);
    let total = w.checked_mul(h)?;
    let mut out = Vec::with_capacity(total);
    let mut line = 0usize;
    let mut r = Reader::new(data);
    while out.len() < total {
        let Some(b) = r.u8() else { break };
        let (len, colour) = if b != 0 {
            (1, b)
        } else {
            let Some(flag) = r.u8() else { break };
            if flag == 0 {
                // End of line: pad it to its width.
                line = line.saturating_add(1);
                out.resize(line.saturating_mul(w).min(total), 0);
                continue;
            }
            let short = usize::from(flag & 0x3f);
            let len = if flag & 0x40 != 0 { (short << 8) | usize::from(r.u8()?) } else { short };
            let colour = if flag & 0x80 != 0 { r.u8()? } else { 0 };
            (len, colour)
        };
        let room = line.saturating_add(1).saturating_mul(w).min(total).saturating_sub(out.len());
        out.extend(std::iter::repeat_n(colour, len.min(room)));
    }
    out.resize(total, 0);
    Some(out)
}

// ---- VobSub --------------------------------------------------------------------------------------

/// What the `.idx` part (Matroska's codec private) says: the frame size and the 16 colours.
struct Idx {
    width: u32,
    height: u32,
    palette: [[u8; 3]; 16],
}

impl Idx {
    fn parse(private: &[u8]) -> Self {
        let text = String::from_utf8_lossy(private.get(..private.len().min(64 << 10)).unwrap_or_default()).into_owned();
        let mut idx = Idx { width: 720, height: 576, palette: [[0; 3]; 16] };
        for (i, c) in idx.palette.iter_mut().enumerate() {
            // A grey ramp until the file says otherwise.
            let v = u8::try_from(i.saturating_mul(17)).unwrap_or(255);
            *c = [v, v, v];
        }
        for line in text.lines() {
            let Some((key, value)) = line.split_once(':') else { continue };
            match key.trim().to_ascii_lowercase().as_str() {
                "size" => {
                    if let Some((w, h)) = value.trim().split_once('x')
                        && let (Ok(w), Ok(h)) = (w.trim().parse::<u32>(), h.trim().parse::<u32>())
                        && size_ok(w, h)
                    {
                        (idx.width, idx.height) = (w, h);
                    }
                }
                "palette" => {
                    for (slot, hex) in idx.palette.iter_mut().zip(value.split(',')) {
                        let hex = hex.trim();
                        if hex.len() == 6
                            && let Ok(v) = u32::from_str_radix(hex, 16)
                        {
                            let [_, r, g, b] = v.to_be_bytes();
                            *slot = [r, g, b];
                        }
                    }
                }
                _ => {}
            }
        }
        idx
    }
}

/// Reads 4-bit units, for VobSub's run lengths.
struct Nibbles<'a> {
    b: &'a [u8],
    /// Position in nibbles.
    at: usize,
}

impl Nibbles<'_> {
    fn next(&mut self) -> Option<u8> {
        let byte = *self.b.get(self.at.checked_div(2)?)?;
        let high = self.at.checked_rem(2)? == 0;
        self.at = self.at.checked_add(1)?;
        Some(if high { byte >> 4 } else { byte & 0x0f })
    }
    fn align(&mut self) {
        if self.at.checked_rem(2) == Some(1) {
            self.at = self.at.saturating_add(1);
        }
    }
}

/// One field (every other line) of a VobSub picture into `out`.
fn vobsub_field(data: &[u8], start: usize, w: usize, rows: impl Iterator<Item = usize>, out: &mut [u8]) {
    let mut n = Nibbles { b: data, at: start.saturating_mul(2) };
    for row in rows {
        let mut x = 0usize;
        while x < w {
            let Some(mut v) = n.next().map(u16::from) else { return };
            // A small value is only the start of a longer code: 1 to 4 nibbles.
            for limit in [0x4u16, 0x10, 0x40] {
                if v >= limit {
                    break;
                }
                let Some(more) = n.next() else { return };
                v = (v << 4) | u16::from(more);
            }
            let colour = u8::try_from(v & 3).unwrap_or(0);
            let len = usize::from(v >> 2);
            let run = if len == 0 { w.saturating_sub(x) } else { len.min(w.saturating_sub(x)) };
            let at = row.saturating_mul(w).saturating_add(x);
            if let Some(slice) = out.get_mut(at..at.saturating_add(run)) {
                slice.fill(colour);
            }
            x = x.saturating_add(run);
        }
        n.align();
    }
}

/// One SPU packet: its picture and when it shows, relative to the block at `at` ms.
fn vobsub(data: &[u8], idx: &Idx, at: u64, block_end: Option<u64>, budget: &mut Budget) -> Option<Cue> {
    let mut head = Reader::new(data);
    let (_size, mut pos) = (usize::from(head.u16()?), usize::from(head.u16()?));
    let (mut start, mut stop) = (None, None);
    let (mut colours, mut alpha) = ([0u8; 4], [0u8; 4]);
    let mut area = None;
    let mut offsets = None;
    for _ in 0..32 {
        let mut r = Reader::new(data);
        r.take(pos)?;
        let date = u64::from(r.u16()?);
        let next = usize::from(r.u16()?);
        // A date counts 1024 / 90000 s.
        let ms = date.saturating_mul(1024).checked_div(90)?;
        loop {
            match r.u8()? {
                0x00 | 0x01 => start = Some(ms),
                0x02 => stop = Some(ms),
                0x03 => {
                    let (a, b) = (r.u8()?, r.u8()?);
                    colours = [b & 0x0f, b >> 4, a & 0x0f, a >> 4];
                }
                0x04 => {
                    let (a, b) = (r.u8()?, r.u8()?);
                    alpha = [b & 0x0f, b >> 4, a & 0x0f, a >> 4];
                }
                0x05 => {
                    let c = r.take(6)?;
                    let get = |i: usize| u32::from(c.get(i).copied().unwrap_or(0));
                    let x1 = (get(0) << 4) | (get(1) >> 4);
                    let x2 = ((get(1) & 0x0f) << 8) | get(2);
                    let y1 = (get(3) << 4) | (get(4) >> 4);
                    let y2 = ((get(4) & 0x0f) << 8) | get(5);
                    area = Some((x1, y1, x2, y2));
                }
                0x06 => offsets = Some((usize::from(r.u16()?), usize::from(r.u16()?))),
                0xff => break,
                _ => return None,
            }
        }
        if next == pos || next >= data.len() {
            break;
        }
        pos = next;
    }
    let (x1, y1, x2, y2) = area?;
    let (top, bottom) = offsets?;
    let (w, h) = (x2.checked_sub(x1)?.checked_add(1)?, y2.checked_sub(y1)?.checked_add(1)?);
    if !size_ok(w, h) || !budget.take(w, h) {
        return None;
    }
    let (wu, hu) = (usize::try_from(w).ok()?, usize::try_from(h).ok()?);
    let mut pixels = vec![0u8; wu.checked_mul(hu)?];
    vobsub_field(data, top, wu, (0..hu).step_by(2), &mut pixels);
    vobsub_field(data, bottom, wu, (1..hu).step_by(2), &mut pixels);
    let palette: Vec<[u8; 4]> = (0..4)
        .map(|v: usize| {
            let rgb = idx.palette.get(usize::from(colours.get(v).copied().unwrap_or(0))).copied().unwrap_or([0; 3]);
            let a = alpha.get(v).copied().unwrap_or(0).saturating_mul(17);
            [rgb[0], rgb[1], rgb[2], a]
        })
        .collect();
    let png = png(w, h, &pixels, &palette)?;
    let start_ms = at.saturating_add(start.unwrap_or(0));
    Some(Cue {
        start_ms,
        end_ms: stop.map(|s| at.saturating_add(s)).or(block_end).filter(|e| *e > start_ms),
        frame_width: idx.width,
        frame_height: idx.height,
        pictures: vec![Picture { x: x1, y: y1, width: w, height: h, png }],
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use std::io::Read;

    use flate2::read::ZlibDecoder;

    use super::*;

    fn track(codec: &str, private: &[u8]) -> Track {
        Track {
            number: 5,
            uid: 0,
            kind: TrackKind::Text,
            codec_id: codec.into(),
            codec_private: private.to_vec(),
            language: "eng".into(),
            name: String::new(),
            default: false,
            forced: false,
            default_duration_ns: None,
            video: None,
            audio: None,
            header_strip: None,
            zlib: false,
            unsupported: None,
        }
    }

    /// Reads a PNG back: its size and the palette index of every pixel, checking every CRC.
    pub(crate) fn unpng(p: &[u8]) -> (u32, u32, Vec<[u8; 4]>, Vec<u8>) {
        assert_eq!(&p[..8], b"\x89PNG\r\n\x1a\n");
        let (mut at, mut w, mut h, mut plte, mut trns, mut idat) = (8, 0, 0, vec![], vec![], vec![]);
        while at < p.len() {
            let len = u32::from_be_bytes(p[at..at + 4].try_into().unwrap()) as usize;
            let kind = &p[at + 4..at + 8];
            let data = &p[at + 8..at + 8 + len];
            let crc = u32::from_be_bytes(p[at + 8 + len..at + 12 + len].try_into().unwrap());
            assert_eq!(crc, crc32(&[kind, data]), "CRC of {:?}", std::str::from_utf8(kind));
            match kind {
                b"IHDR" => {
                    w = u32::from_be_bytes(data[..4].try_into().unwrap());
                    h = u32::from_be_bytes(data[4..8].try_into().unwrap());
                    assert_eq!(&data[8..], &[8, 3, 0, 0, 0]);
                }
                b"PLTE" => plte = data.to_vec(),
                b"tRNS" => trns = data.to_vec(),
                b"IDAT" => idat.extend_from_slice(data),
                _ => {}
            }
            at += 12 + len;
        }
        let mut raw = Vec::new();
        ZlibDecoder::new(&idat[..]).read_to_end(&mut raw).unwrap();
        let rows: Vec<u8> = raw
            .chunks(w as usize + 1)
            .flat_map(|r| {
                assert_eq!(r[0], 0);
                r[1..].to_vec()
            })
            .collect();
        let pal = plte.chunks(3).zip(&trns).map(|(c, a)| [c[0], c[1], c[2], *a]).collect();
        (w, h, pal, rows)
    }

    #[test]
    fn the_crc_is_the_png_one() {
        // The CRC of "IEND" with no data, as in every PNG file.
        assert_eq!(crc32(&[b"IEND"]), 0xae42_6082);
    }

    fn plenty() -> Budget {
        Budget(MAX_DRAWN)
    }

    fn segment(kind: u8, body: &[u8]) -> Vec<u8> {
        let mut v = vec![kind];
        v.extend_from_slice(&(body.len() as u16).to_be_bytes());
        v.extend_from_slice(body);
        v
    }

    /// A display set: a 1920 × 1080 composition placing object 1 at (100, 900), palette entries 1
    /// (white) and 2 (a half transparent black), and object 1, 4 × 2 pixels.
    fn composition(state: u8) -> Vec<u8> {
        let mut pcs = vec![];
        pcs.extend_from_slice(&1920u16.to_be_bytes());
        pcs.extend_from_slice(&1080u16.to_be_bytes());
        pcs.extend_from_slice(&[0x10, 0, 1, state, 0, 0, 1]);
        pcs.extend_from_slice(&[0, 1, 0, 0]);
        pcs.extend_from_slice(&100u16.to_be_bytes());
        pcs.extend_from_slice(&900u16.to_be_bytes());
        segment(0x16, &pcs)
    }

    fn display_set(state: u8) -> Vec<u8> {
        let pds = [0u8, 0, 1, 235, 128, 128, 255, 2, 16, 128, 128, 128];
        // Line 1: colour 1 twice (literal bytes), then two of colour 2 (00 80|02 02); line 2: four
        // transparent pixels (00 04), then the end-of-line marks.
        let rle = [1u8, 1, 0, 0x82, 2, 0, 0, 0, 0x04, 0, 0];
        let mut ods = vec![0, 1, 0, 0xc0];
        ods.extend_from_slice(&((rle.len() + 4) as u32).to_be_bytes()[1..]);
        ods.extend_from_slice(&4u16.to_be_bytes());
        ods.extend_from_slice(&2u16.to_be_bytes());
        ods.extend_from_slice(&rle);
        [composition(state), segment(0x14, &pds), segment(0x15, &ods), segment(0x80, &[])].concat()
    }

    fn clear() -> Vec<u8> {
        let mut pcs = vec![];
        pcs.extend_from_slice(&1920u16.to_be_bytes());
        pcs.extend_from_slice(&1080u16.to_be_bytes());
        pcs.extend_from_slice(&[0x10, 0, 2, 0, 0, 0, 0]);
        [segment(0x16, &pcs), segment(0x80, &[])].concat()
    }

    #[test]
    fn a_pgs_display_set_becomes_a_placed_picture_and_an_empty_one_clears() {
        let t = track("S_HDMV/PGS", &[]);
        let frames = vec![
            Frame { track: 5, time: 1000, keyframe: true, duration: None, data: Bytes::from(display_set(0x80)) },
            Frame { track: 5, time: 3500, keyframe: true, duration: None, data: Bytes::from(clear()) },
        ];
        let cues = to_cues(&frames, &t, 1_000_000, 40).unwrap();
        assert_eq!(cues.len(), 2);
        let c = &cues[0];
        assert_eq!((c.start_ms, c.end_ms, c.frame_width, c.frame_height), (1040, None, 1920, 1080));
        let p = &c.pictures[0];
        assert_eq!((p.x, p.y, p.width, p.height), (100, 900, 4, 2));
        let (w, h, pal, px) = unpng(&p.png);
        assert_eq!((w, h), (4, 2));
        assert_eq!(px, vec![1, 1, 2, 2, 0, 0, 0, 0]);
        assert_eq!(pal[1], [255, 255, 255, 255], "Y 235 is white");
        assert_eq!(pal[2], [0, 0, 0, 128]);
        assert_eq!(pal[0][3], 0, "an index never defined is transparent");
        assert_eq!((cues[1].start_ms, cues[1].pictures.len()), (3540, 0));
    }

    /// A block of a few kilobytes that draws one 8-megapixel object hundreds of times, cropped to
    /// next to nothing, stops being drawn once the segment's pixels are spent.
    #[test]
    fn a_segment_draws_only_so_many_pixels() {
        let mut ods = vec![0, 1, 0, 0xc0, 0, 0, 4];
        ods.extend_from_slice(&4096u16.to_be_bytes());
        ods.extend_from_slice(&2048u16.to_be_bytes());
        let pds = [0u8, 0, 1, 235, 128, 128, 255];
        let composition = |state: u8, crop: [u16; 4]| {
            let mut pcs = vec![];
            pcs.extend_from_slice(&1920u16.to_be_bytes());
            pcs.extend_from_slice(&1080u16.to_be_bytes());
            pcs.extend_from_slice(&[0x10, 0, 1, state, 0, 0, 200]);
            for _ in 0..200 {
                pcs.extend_from_slice(&[0, 1, 0, 0x80, 0, 0, 0, 0]);
                crop.iter().for_each(|v| pcs.extend_from_slice(&v.to_be_bytes()));
            }
            segment(0x16, &pcs)
        };
        let show = segment(0x80, &[]);
        let first = [composition(0x80, [0, 0, 1, 1]), segment(0x14, &pds), segment(0x15, &ods), show.clone()].concat();
        let again = [composition(0, [0, 0, 1, 1]), show].concat();
        let frame = |time: i64, data: Vec<u8>| Frame {
            track: 5,
            time,
            keyframe: true,
            duration: None,
            data: Bytes::from(data),
        };
        let frames = [frame(0, first), frame(1000, again)];
        let cues = to_cues(&frames, &track("S_HDMV/PGS", &[]), 1_000_000, 0).unwrap();
        let drawn: usize = cues.iter().map(|c| c.pictures.len()).sum();
        assert_eq!(cues.len(), 2, "the times stay");
        assert!((1..=64).contains(&drawn), "{drawn} pictures of 8 megapixels were decoded");
    }

    #[test]
    fn an_object_from_before_an_epoch_start_is_not_shown_again() {
        let mut s = PgsState::default();
        assert_eq!(s.display_set(&display_set(0x80), &mut plenty()).unwrap().pictures.len(), 1);
        // A normal composition that defines nothing new still finds object 1 and the palette…
        let reuse = [composition(0x00), segment(0x80, &[])].concat();
        assert_eq!(s.display_set(&reuse, &mut plenty()).unwrap().pictures.len(), 1);
        // …but an epoch start wipes them, so it shows nothing.
        let epoch = [composition(0x80), segment(0x80, &[])].concat();
        assert!(s.display_set(&epoch, &mut plenty()).unwrap().pictures.is_empty());
        assert!(s.display_set(&reuse, &mut plenty()).unwrap().pictures.is_empty());
    }

    #[test]
    fn damaged_pgs_runs_cannot_overflow_or_shift_lines() {
        // A run far longer than the picture, then garbage: cut to size, padded with transparency.
        let px = pgs_rle(&[0, 0xff, 0xff, 7, 3], 4, 2).unwrap();
        assert_eq!(px, vec![7, 7, 7, 7, 0, 0, 0, 0]);
        assert_eq!(pgs_rle(&[], 3, 1).unwrap(), vec![0, 0, 0]);
        // A truncated display set yields nothing rather than a panic.
        let ds = display_set(0x80);
        for cut in 0..ds.len() {
            let _ = PgsState::default().display_set(&ds[..cut], &mut plenty());
        }
        assert!(!size_ok(5000, 10) && !size_ok(0, 10) && size_ok(1920, 1080));
    }

    /// An SPU packet: a 4 × 2 picture at (10, 20), shown 0 ms after the block and stopped 2 s on.
    fn spu() -> Vec<u8> {
        // Field rows: top = line 0, bottom = line 1. Codes are nibbles: `n` with len << 2 | colour.
        // Line 0: 2 × colour 1 (0x9), 2 × colour 2 (0xa). Line 1: whole line colour 3 (0x0003 = 16 bits).
        let top = [0x9a];
        let bottom = [0x00, 0x03];
        let mut data = vec![0, 0, 0, 0];
        let top_at = data.len();
        data.extend_from_slice(&top);
        let bottom_at = data.len();
        data.extend_from_slice(&bottom);
        let ctrl = data.len();
        // First control sequence at date 0: colours, alpha, area, offsets, start.
        data.extend_from_slice(&[0, 0]);
        let next_at = ctrl + 2;
        data.extend_from_slice(&[0, 0]);
        data.extend_from_slice(&[0x03, 0x32, 0x10]);
        data.extend_from_slice(&[0x04, 0xff, 0xf0]);
        // x1 = 10, x2 = 13, y1 = 20, y2 = 21.
        data.extend_from_slice(&[0x05, 0x00, 0xa0, 0x0d, 0x01, 0x40, 0x15]);
        data.extend_from_slice(&[0x06, 0, top_at as u8, 0, bottom_at as u8]);
        data.extend_from_slice(&[0x01, 0xff]);
        // Second sequence: stop after 2 s (date 176 ≈ 2003 ms).
        let second = data.len();
        data.extend_from_slice(&[0, 176]);
        data.extend_from_slice(&(second as u16).to_be_bytes());
        data.extend_from_slice(&[0x02, 0xff]);
        let n = (second as u16).to_be_bytes();
        data[next_at] = n[0];
        data[next_at + 1] = n[1];
        let total = data.len() as u16;
        data[..2].copy_from_slice(&total.to_be_bytes());
        data[2..4].copy_from_slice(&(ctrl as u16).to_be_bytes());
        data
    }

    #[test]
    fn a_vobsub_packet_becomes_a_picture_with_its_own_stop() {
        let idx = b"size: 720x480\npalette: 000000, ff0000, 00ff00, 0000ff, 101010, 202020, 303030, 404040, 505050, 606060, 707070, 808080, 909090, a0a0a0, b0b0b0, c0c0c0\n";
        let t = track("S_VOBSUB", idx);
        let frames = vec![Frame { track: 5, time: 5000, keyframe: true, duration: None, data: Bytes::from(spu()) }];
        let cues = to_cues(&frames, &t, 1_000_000, 0).unwrap();
        let c = &cues[0];
        assert_eq!((c.start_ms, c.end_ms, c.frame_width, c.frame_height), (5000, Some(7002), 720, 480));
        let p = &c.pictures[0];
        assert_eq!((p.x, p.y, p.width, p.height), (10, 20, 4, 2));
        let (_, _, pal, px) = unpng(&p.png);
        assert_eq!(px, vec![1, 1, 2, 2, 3, 3, 3, 3]);
        // Value 1 → colour index 1 (red), value 2 → 2 (green), value 3 → 3 (blue); value 0 is clear.
        assert_eq!(&pal[..4], &[[0, 0, 0, 0], [255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]]);
    }

    #[test]
    fn damaged_vobsub_packets_yield_nothing_and_never_panic() {
        let idx = Idx::parse(b"size: 99999x2\n");
        assert_eq!((idx.width, idx.height), (720, 576), "an absurd size keeps the default");
        let p = spu();
        for cut in 0..p.len() {
            let _ = vobsub(&p[..cut], &idx, 0, None, &mut plenty());
        }
        let mut loops = p.clone();
        // A control sequence pointing at itself ends the walk.
        let second = loops.len() - 6;
        loops[second + 2..second + 4].copy_from_slice(&(second as u16).to_be_bytes());
        assert!(vobsub(&loops, &idx, 0, None, &mut plenty()).is_some());
    }

    #[test]
    fn text_tracks_are_not_image_tracks() {
        assert!(is_supported(&track("S_HDMV/PGS", &[])) && is_supported(&track("S_VOBSUB", &[])));
        assert!(!is_supported(&track("S_TEXT/UTF8", &[])));
        assert!(to_cues(&[], &track("S_TEXT/UTF8", &[]), 1, 0).is_err());
    }
}
