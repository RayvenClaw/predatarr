//! Decoders for compressed RAR members: RAR5 (LZ with Huffman tables and the E8/E8E9/ARM/delta
//! filters) and RAR 3.x/4.x (LZ, PPMd variant H, and the standard VM filters), written from the
//! published format and checked against libarchive's reader on its own test archives
//! (`tests/fixtures/rar/compressed`).
//!
//! A [`RarStream`] decodes one member front to back from its packed bytes and hands the unpacked
//! bytes out in chunks. Everything it reads is attacker-controlled, so: the window and the output
//! are bounded by the member's stated size, the window itself by 1 GiB, a match may only reach
//! back into bytes that exist, filters are limited in number and size, and a stream that runs dry
//! is an error instead of zeros. All table and window accesses go through `get`; the bit
//! arithmetic works on values bounded by the formats' own limits and wraps in release builds.
#![allow(clippy::arithmetic_side_effects)]

use std::collections::VecDeque;
use std::io::Read;

use super::rarppm::Ppmd;
use crate::usenet::crc32::Crc32;

/// Largest window accepted (RAR 7 allows 4 GiB; nothing a player needs is bigger).
const MAX_WINDOW: u64 = 512 << 20;
/// Smallest window allocated, and the working room kept free when decoding ahead of the output.
const MIN_WINDOW: usize = 1 << 17;
const MARGIN: usize = 1 << 15;
/// A filter block longer than this is refused (RAR itself caps it at 4 MiB).
const MAX_FILTER_BLOCK: u64 = 0x40_0000;
const MAX_FILTERS: usize = 8192;
/// Decoded in one go before the output is looked at again.
const CHUNK: u64 = 1 << 18;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LzError {
    #[error("corrupt compressed data: {0}")]
    Corrupt(&'static str),
    /// A valid archive this decoder does not handle.
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
    #[error("the packed data could not be read")]
    Source,
}

impl LzError {
    /// A fixed text for callers that can only carry a static message.
    pub fn reason(&self) -> &'static str {
        match self {
            LzError::Corrupt(_) => "the compressed data is damaged",
            LzError::Unsupported(_) => "the compressed data uses an unsupported feature",
            LzError::Source => "the packed data could not be read",
        }
    }
}

// ---- bit input -------------------------------------------------------------------------------

/// MSB-first bit reader over a byte source, with a count of the bits taken so far.
pub struct BitReader {
    src: Box<dyn Read + Send>,
    buf: Vec<u8>,
    pos: usize,
    end: usize,
    acc: u64,
    nbits: u32,
    /// Bits taken since the start.
    pub(crate) consumed: u64,
    /// Bits that came from the source (not padding after its end).
    real: u64,
    failed: bool,
}

impl BitReader {
    pub fn new(src: Box<dyn Read + Send>) -> Self {
        BitReader { src, buf: vec![0; 1 << 16], pos: 0, end: 0, acc: 0, nbits: 0, consumed: 0, real: 0, failed: false }
    }

    fn next_byte(&mut self) -> u8 {
        if self.pos >= self.end && !self.failed {
            self.pos = 0;
            self.end = 0;
            loop {
                match self.src.read(&mut self.buf) {
                    Ok(n) => {
                        self.end = n;
                        break;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => {
                        self.failed = true;
                        break;
                    }
                }
            }
        }
        match self.buf.get(self.pos) {
            Some(&b) if self.pos < self.end => {
                self.pos += 1;
                self.real += 8;
                b
            }
            _ => 0,
        }
    }

    fn fill(&mut self) {
        while self.nbits <= 56 {
            let b = self.next_byte();
            self.acc = (self.acc << 8) | u64::from(b);
            self.nbits += 8;
        }
    }

    /// The next `n` (0..=32) bits without taking them.
    #[inline]
    pub fn peek(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        if self.nbits < n {
            self.fill();
        }
        ((self.acc >> (self.nbits - n)) & ((1u64 << n) - 1)) as u32
    }

    #[inline]
    pub fn skip(&mut self, n: u32) {
        self.nbits = self.nbits.saturating_sub(n);
        self.consumed += u64::from(n);
    }

    #[inline]
    pub fn bits(&mut self, n: u32) -> u32 {
        let v = self.peek(n);
        self.skip(n);
        v
    }

    pub fn byte(&mut self) -> u32 {
        self.bits(8)
    }

    /// Up to the next byte boundary.
    pub fn align(&mut self) {
        let r = ((8 - self.consumed % 8) % 8) as u32;
        self.skip(r);
    }

    /// More bits were taken than the source held.
    pub fn truncated(&self) -> bool {
        self.consumed > self.real
    }

    pub fn failed(&self) -> bool {
        self.failed
    }
}

// ---- Huffman ---------------------------------------------------------------------------------

/// A canonical Huffman code (shorter codes first, then by symbol) decoded through one table of
/// `1 << longest` entries.
#[derive(Default)]
struct Huff {
    table: Vec<u16>,
    max_len: u32,
}

impl Huff {
    fn build(lens: &[u8]) -> Result<Huff, LzError> {
        let mut count = [0u32; 16];
        for &l in lens {
            let slot = count.get_mut(usize::from(l)).ok_or(LzError::Corrupt("code length"))?;
            *slot += 1;
        }
        count[0] = 0;
        let mut left: i64 = 1;
        let mut max_len = 0u32;
        for (l, &n) in count.iter().enumerate().skip(1) {
            left = left * 2 - i64::from(n);
            if left < 0 {
                return Err(LzError::Corrupt("over-subscribed Huffman code"));
            }
            if n > 0 {
                max_len = l as u32;
            }
        }
        let mut next = [0u32; 17];
        let mut code = 0u32;
        for l in 1..16 {
            code = (code + count.get(l - 1).copied().unwrap_or(0)) << 1;
            if let Some(slot) = next.get_mut(l) {
                *slot = code;
            }
        }
        let mut table = vec![0u16; 1usize << max_len];
        for (sym, &l) in lens.iter().enumerate() {
            if l == 0 {
                continue;
            }
            let slot = next.get_mut(usize::from(l)).ok_or(LzError::Corrupt("code length"))?;
            let c = *slot;
            *slot += 1;
            let shift = max_len - u32::from(l);
            let first = (c as usize) << shift;
            let entry = ((sym as u16) << 4) | u16::from(l);
            let run = table.get_mut(first..first + (1usize << shift)).ok_or(LzError::Corrupt("Huffman code"))?;
            run.fill(entry);
        }
        Ok(Huff { table, max_len })
    }

    #[inline]
    fn decode(&self, br: &mut BitReader) -> Result<usize, LzError> {
        let v = br.peek(self.max_len) as usize;
        let e = self.table.get(v).copied().unwrap_or(0);
        if e & 15 == 0 {
            return Err(LzError::Corrupt("undefined Huffman code"));
        }
        br.skip(u32::from(e & 15));
        Ok(usize::from(e >> 4))
    }
}

// ---- window and filters ----------------------------------------------------------------------

struct Window {
    buf: Vec<u8>,
    mask: usize,
    /// Bytes decoded so far.
    total: u64,
    /// The member's size: nothing is decoded past it.
    size: u64,
}

impl Window {
    #[inline]
    fn put(&mut self, b: u8) {
        let i = (self.total as usize) & self.mask;
        if let Some(s) = self.buf.get_mut(i) {
            *s = b;
        }
        self.total += 1;
    }

    /// Copies `len` bytes from `dist` bytes back (overlapping copies repeat), clipped to the size.
    fn copy(&mut self, dist: usize, len: usize) -> Result<(), LzError> {
        if dist == 0 || dist as u64 > self.total || dist > self.buf.len() {
            return Err(LzError::Corrupt("match reaches before the data"));
        }
        let len = len.min(usize::try_from(self.size - self.total).unwrap_or(usize::MAX));
        for _ in 0..len {
            let from = ((self.total - dist as u64) as usize) & self.mask;
            let b = self.buf.get(from).copied().unwrap_or(0);
            self.put(b);
        }
        Ok(())
    }

    /// Appends the window bytes `[from, to)` to `out`.
    fn read_range(&self, from: u64, to: u64, out: &mut Vec<u8>) {
        let mut at = from;
        while at < to {
            let i = (at as usize) & self.mask;
            let run = (self.buf.len() - i).min((to - at) as usize);
            if let Some(s) = self.buf.get(i..i + run) {
                out.extend_from_slice(s);
            }
            at += run as u64;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fk {
    Delta { channels: usize },
    E8 { e9: bool, v5: bool },
    Arm,
    Itanium,
    Rgb { width: usize, pos_r: usize },
    Audio { channels: usize },
}

#[derive(Debug, Clone, Copy)]
struct Filter {
    start: u64,
    len: usize,
    kind: Fk,
}

fn le32(d: &[u8], i: usize) -> u32 {
    let g = |k: usize| d.get(i + k).copied().map_or(0, u32::from);
    g(0) | (g(1) << 8) | (g(2) << 16) | (g(3) << 24)
}

fn put32(d: &mut [u8], i: usize, v: u32) {
    for k in 0..4 {
        if let Some(b) = d.get_mut(i + k) {
            *b = (v >> (8 * k)) as u8;
        }
    }
}

/// Every index below is bounded by the loop conditions against `data.len()`.
#[allow(clippy::indexing_slicing)]
fn run_filter(f: &Filter, data: &[u8]) -> Vec<u8> {
    let file_offset = f.start as u32;
    let n = data.len();
    match f.kind {
        Fk::Delta { channels } => {
            let mut out = vec![0u8; n];
            let ch = channels.max(1);
            let mut src = 0usize;
            for c in 0..ch {
                let mut prev = 0u8;
                let mut dst = c;
                while dst < n {
                    prev = prev.wrapping_sub(data[src]);
                    out[dst] = prev;
                    src += 1;
                    dst += ch;
                }
            }
            out
        }
        Fk::E8 { e9, v5 } => {
            let mut d = data.to_vec();
            let cmp2 = if e9 { 0xE9 } else { 0xE8 };
            const FILE_SIZE: u32 = 0x100_0000;
            let mut pos = 0usize;
            while pos + 4 < n {
                let b = d[pos];
                pos += 1;
                if b == 0xE8 || b == cmp2 {
                    let offset = if v5 {
                        (pos as u32).wrapping_add(file_offset) % FILE_SIZE
                    } else {
                        (pos as u32).wrapping_add(file_offset)
                    };
                    let addr = le32(&d, pos);
                    if addr & 0x8000_0000 != 0 {
                        if addr.wrapping_add(offset) & 0x8000_0000 == 0 {
                            put32(&mut d, pos, addr.wrapping_add(FILE_SIZE));
                        }
                    } else if addr.wrapping_sub(FILE_SIZE) & 0x8000_0000 != 0 {
                        put32(&mut d, pos, addr.wrapping_sub(offset));
                    }
                    pos += 4;
                }
            }
            d
        }
        Fk::Arm => {
            let mut d = data.to_vec();
            let mut pos = 0usize;
            while pos + 3 < n {
                if d[pos + 3] == 0xEB {
                    let off = u32::from(d[pos]) | (u32::from(d[pos + 1]) << 8) | (u32::from(d[pos + 2]) << 16);
                    let off = off.wrapping_sub(file_offset.wrapping_add(pos as u32) / 4);
                    d[pos] = off as u8;
                    d[pos + 1] = (off >> 8) as u8;
                    d[pos + 2] = (off >> 16) as u8;
                }
                pos += 4;
            }
            d
        }
        Fk::Itanium => {
            let mut d = data.to_vec();
            const MASKS: [u8; 16] = [4, 4, 6, 6, 0, 0, 7, 7, 4, 4, 0, 0, 4, 4, 0, 0];
            let mut fo = file_offset >> 4;
            let mut pos = 0usize;
            while pos + 21 < n {
                let b = i32::from(d[pos] & 0x1F) - 0x10;
                if b >= 0 {
                    let mask = MASKS[b as usize];
                    if mask != 0 {
                        for i in 0..3usize {
                            if mask & (1 << i) != 0 {
                                let start = i * 41 + 5;
                                let op = get_bits(&d[pos..pos + 16], start + 37, 4);
                                if op == 5 {
                                    let off = get_bits(&d[pos..pos + 16], start + 13, 20);
                                    set_bits(&mut d[pos..pos + 16], off.wrapping_sub(fo) & 0xF_FFFF, start + 13, 20);
                                }
                            }
                        }
                    }
                }
                pos += 16;
                fo = fo.wrapping_add(1);
            }
            d
        }
        Fk::Rgb { width, pos_r } => {
            let mut out = vec![0u8; n];
            let mut src = 0usize;
            for ch in 0..3usize {
                let mut prev: i32 = 0;
                let mut i = ch;
                while i < n {
                    let predicted: i32 = if i >= width {
                        let upper = i32::from(out[i - width]);
                        let upper_left = if i - width >= 3 { i32::from(out[i - width - 3]) } else { 0 };
                        let p = prev + upper - upper_left;
                        let (pa, pb, pc) = ((p - prev).abs(), (p - upper).abs(), (p - upper_left).abs());
                        if pa <= pb && pa <= pc {
                            prev
                        } else if pb <= pc {
                            upper
                        } else {
                            upper_left
                        }
                    } else {
                        prev
                    };
                    let v = (predicted.wrapping_sub(i32::from(data[src]))) as u8;
                    out[i] = v;
                    prev = i32::from(v);
                    src += 1;
                    i += 3;
                }
            }
            let mut i = pos_r;
            while i + 2 < n.saturating_sub(0) && i + 2 < n {
                let g = out[i + 1];
                out[i] = out[i].wrapping_add(g);
                out[i + 2] = out[i + 2].wrapping_add(g);
                i += 3;
            }
            out
        }
        Fk::Audio { channels } => {
            let mut out = vec![0u8; n];
            let ch = channels.max(1);
            let mut src = 0usize;
            for c in 0..ch {
                let (mut prev_byte, mut prev_delta) = (0i32, 0i32);
                let mut dif = [0i32; 7];
                let (mut d1, mut d2) = (0i32, 0i32);
                let mut d3;
                let (mut k1, mut k2, mut k3) = (0i32, 0i32, 0i32);
                let mut i = c;
                let mut count = 0u32;
                while i < n {
                    d3 = d2;
                    d2 = prev_delta - d1;
                    d1 = prev_delta;
                    let mut predicted = 8 * prev_byte + k1 * d1 + k2 * d2 + k3 * d3;
                    predicted = (predicted >> 3) & 0xFF;
                    let cur = i32::from(data[src]);
                    src += 1;
                    predicted -= cur;
                    out[i] = predicted as u8;
                    prev_delta = i32::from((predicted - prev_byte) as i8);
                    prev_byte = predicted & 0xFF;
                    let d = i32::from(cur as u8 as i8) << 3;
                    dif[0] += d.abs();
                    dif[1] += (d - d1).abs();
                    dif[2] += (d + d1).abs();
                    dif[3] += (d - d2).abs();
                    dif[4] += (d + d2).abs();
                    dif[5] += (d - d3).abs();
                    dif[6] += (d + d3).abs();
                    if count & 0x1F == 0 {
                        let mut min = dif[0];
                        let mut which = 0usize;
                        dif[0] = 0;
                        for (j, d) in dif.iter_mut().enumerate().skip(1) {
                            if *d < min {
                                min = *d;
                                which = j;
                            }
                            *d = 0;
                        }
                        match which {
                            1 if k1 >= -16 => k1 -= 1,
                            2 if k1 < 16 => k1 += 1,
                            3 if k2 >= -16 => k2 -= 1,
                            4 if k2 < 16 => k2 += 1,
                            5 if k3 >= -16 => k3 -= 1,
                            6 if k3 < 16 => k3 += 1,
                            _ => {}
                        }
                    }
                    i += ch;
                    count += 1;
                }
            }
            out
        }
    }
}

#[allow(clippy::indexing_slicing)]
fn get_bits(d: &[u8], bit_pos: usize, count: u32) -> u32 {
    let a = bit_pos / 8;
    let b = (bit_pos & 7) as u32;
    let g = |k: usize| d.get(a + k).copied().map_or(0, u32::from);
    let field = g(0) | (g(1) << 8) | (g(2) << 16) | (g(3) << 24);
    (field >> b) & (0xFFFF_FFFFu32 >> (32 - count))
}

fn set_bits(d: &mut [u8], value: u32, bit_pos: usize, count: u32) {
    let a = bit_pos / 8;
    let b = (bit_pos & 7) as u32;
    let mut and_mask = !((0xFFFF_FFFFu32 >> (32 - count)) << b);
    let mut field = value << b;
    for k in 0..4 {
        if let Some(x) = d.get_mut(a + k) {
            *x = (*x & and_mask as u8) | field as u8;
        }
        and_mask = (and_mask >> 8) | 0xFF00_0000;
        field >>= 8;
    }
}

// ---- the common state ------------------------------------------------------------------------

struct Core {
    br: BitReader,
    win: Window,
    /// Bytes handed out so far (the window bytes before `flushed` are done with).
    flushed: u64,
    filters: VecDeque<Filter>,
    crc: Crc32,
}

impl Core {
    fn add_filter(&mut self, rel_start: u64, len: u64, kind: Fk) -> Result<(), LzError> {
        if len == 0 {
            return Ok(());
        }
        if len > MAX_FILTER_BLOCK {
            return Err(LzError::Unsupported("filter block larger than 4 MiB"));
        }
        if self.filters.len() >= MAX_FILTERS {
            return Err(LzError::Corrupt("too many filters"));
        }
        let start = self.win.total.saturating_add(rel_start);
        let floor = self.filters.back().map_or(self.flushed, |f| f.start + f.len as u64);
        if start < floor {
            return Err(LzError::Unsupported("overlapping filters"));
        }
        self.filters.push_back(Filter { start, len: len as usize, kind });
        Ok(())
    }

    fn take_raw(&mut self, out: &mut Vec<u8>, upto: u64, room: usize) {
        let n = (upto.saturating_sub(self.flushed)).min(room as u64);
        if n == 0 {
            return;
        }
        let before = out.len();
        self.win.read_range(self.flushed, self.flushed + n, out);
        self.crc.update(out.get(before..).unwrap_or_default());
        self.flushed += n;
    }

    /// Moves what is ready from the window to `out` until it holds `want` bytes.
    fn emit(&mut self, out: &mut Vec<u8>, want: usize) {
        while out.len() < want {
            let total = self.win.total;
            let Some(f) = self.filters.front().copied() else {
                if total <= self.flushed {
                    return;
                }
                self.take_raw(out, total, want - out.len());
                continue;
            };
            if self.flushed < f.start {
                let upto = f.start.min(total);
                if upto <= self.flushed {
                    return;
                }
                self.take_raw(out, upto, want - out.len());
                continue;
            }
            let end = f.start + f.len as u64;
            if total >= end {
                let mut raw = Vec::with_capacity(f.len);
                self.win.read_range(f.start, end, &mut raw);
                let done = run_filter(&f, &raw);
                self.crc.update(&done);
                out.extend_from_slice(&done);
                self.flushed = end;
                self.filters.pop_front();
            } else if total >= self.win.size {
                // The member ends inside the filter's block: the rest goes out as it is.
                self.filters.pop_front();
                self.take_raw(out, total, want - out.len());
            } else {
                return;
            }
        }
    }
}

/// Takes the `idx`-th of the four most recent distances and moves it to the front.
fn rep_dist(old: &mut [usize; 4], idx: usize) -> usize {
    let idx = idx.min(3);
    let dist = old.get(idx).copied().unwrap_or(0);
    old.copy_within(0..idx, 1);
    old[0] = dist;
    dist
}

// ---- RAR5 ------------------------------------------------------------------------------------

const NC5: usize = 306;
const DC5: usize = 64;
const LDC5: usize = 16;
const RC5: usize = 44;

#[derive(Default)]
struct V5 {
    ld: Huff,
    dd: Huff,
    ldd: Huff,
    rd: Huff,
    have_tables: bool,
    started: bool,
    last_block: bool,
    block_end: u64,
    old_dist: [usize; 4],
    last_len: usize,
}

impl V5 {
    fn read_block(&mut self, c: &mut Core) -> Result<(), LzError> {
        c.br.align();
        let flags = c.br.bits(8);
        let chk = c.br.bits(8);
        let n = ((flags >> 3) & 3) + 1;
        if n == 4 {
            return Err(LzError::Corrupt("block header"));
        }
        let mut size = 0u32;
        let mut x = 0x5A ^ flags;
        for i in 0..n {
            let b = c.br.bits(8);
            size |= b << (8 * i);
            x ^= b;
        }
        if x != chk {
            return Err(LzError::Corrupt("block header checksum"));
        }
        if size == 0 {
            return Err(LzError::Corrupt("empty block"));
        }
        self.block_end = c.br.consumed + u64::from(size - 1) * 8 + u64::from((flags & 7) + 1);
        self.last_block = flags & 0x40 != 0;
        self.started = true;
        if flags & 0x80 != 0 {
            self.read_tables(c)?;
        } else if !self.have_tables {
            return Err(LzError::Corrupt("block without code tables"));
        }
        Ok(())
    }

    fn read_tables(&mut self, c: &mut Core) -> Result<(), LzError> {
        let br = &mut c.br;
        let mut bl = [0u8; 20];
        let mut i = 0usize;
        while i < 20 {
            let l = br.bits(4) as u8;
            if l == 15 {
                let z = br.bits(4) as usize;
                if z == 0 {
                    if let Some(s) = bl.get_mut(i) {
                        *s = 15;
                    }
                    i += 1;
                } else {
                    i += z + 2;
                }
            } else {
                if let Some(s) = bl.get_mut(i) {
                    *s = l;
                }
                i += 1;
            }
        }
        let bc = Huff::build(&bl)?;
        let mut table = [0u8; NC5 + DC5 + LDC5 + RC5];
        let mut i = 0usize;
        while i < table.len() {
            if br.truncated() {
                return Err(LzError::Corrupt("code tables run past the data"));
            }
            let sym = bc.decode(br)?;
            if sym < 16 {
                if let Some(s) = table.get_mut(i) {
                    *s = sym as u8;
                }
                i += 1;
                continue;
            }
            let n = if sym % 2 == 0 { br.bits(3) + 3 } else { br.bits(7) + 11 } as usize;
            let fill = if sym < 18 {
                if i == 0 {
                    return Err(LzError::Corrupt("code table repeats nothing"));
                }
                table.get(i - 1).copied().unwrap_or(0)
            } else {
                0
            };
            for _ in 0..n {
                if let Some(s) = table.get_mut(i) {
                    *s = fill;
                    i += 1;
                } else {
                    break;
                }
            }
        }
        let part = |from: usize, len: usize| table.get(from..from + len).unwrap_or_default();
        self.ld = Huff::build(part(0, NC5))?;
        self.dd = Huff::build(part(NC5, DC5))?;
        self.ldd = Huff::build(part(NC5 + DC5, LDC5))?;
        self.rd = Huff::build(part(NC5 + DC5 + LDC5, RC5))?;
        self.have_tables = true;
        Ok(())
    }

    fn slot_to_len(c: &mut Core, slot: usize) -> usize {
        if slot < 8 {
            2 + slot
        } else {
            let lb = (slot / 4 - 1) as u32;
            let base = 2 + ((4 | (slot & 3)) << lb);
            base + c.br.bits(lb) as usize
        }
    }

    fn read_filter(&mut self, c: &mut Core) -> Result<(), LzError> {
        let field = |c: &mut Core| {
            let n = c.br.bits(2) + 1;
            let mut v = 0u64;
            for i in 0..n {
                v += u64::from(c.br.bits(8)) << (8 * i);
            }
            v
        };
        let start = field(c);
        let len = field(c);
        let kind = match c.br.bits(3) {
            0 => Fk::Delta { channels: c.br.bits(5) as usize + 1 },
            1 => Fk::E8 { e9: false, v5: true },
            2 => Fk::E8 { e9: true, v5: true },
            3 => Fk::Arm,
            _ => return Err(LzError::Unsupported("unknown RAR5 filter")),
        };
        c.add_filter(start, len, kind)
    }

    fn run(&mut self, c: &mut Core, target: u64) -> Result<(), LzError> {
        while c.win.total < target {
            if c.br.consumed >= self.block_end {
                if self.started && self.last_block {
                    return Err(LzError::Corrupt("data ends before the file does"));
                }
                self.read_block(c)?;
                continue;
            }
            if c.br.truncated() {
                return Err(LzError::Corrupt("data ends before the file does"));
            }
            let sym = self.ld.decode(&mut c.br)?;
            if sym < 256 {
                c.win.put(sym as u8);
                continue;
            }
            match sym {
                256 => self.read_filter(c)?,
                257 => {
                    if self.last_len != 0 {
                        c.win.copy(self.old_dist[0], self.last_len)?;
                    }
                }
                258..=261 => {
                    let dist = rep_dist(&mut self.old_dist, sym - 258);
                    let slot = self.rd.decode(&mut c.br)?;
                    let len = Self::slot_to_len(c, slot);
                    self.last_len = len;
                    c.win.copy(dist, len)?;
                }
                _ => {
                    let mut len = Self::slot_to_len(c, sym - 262);
                    let slot = self.dd.decode(&mut c.br)?;
                    let mut dist = 1usize;
                    if slot < 4 {
                        dist += slot;
                    } else {
                        let db = (slot / 2 - 1) as u32;
                        dist += (2 | (slot & 1)) << db;
                        if db >= 4 {
                            if db > 4 {
                                dist += (c.br.bits(db - 4) as usize) << 4;
                            }
                            dist += self.ldd.decode(&mut c.br)?;
                        } else {
                            dist += c.br.bits(db) as usize;
                        }
                    }
                    if dist > 0x100 {
                        len += 1;
                        if dist > 0x2000 {
                            len += 1;
                            if dist > 0x40000 {
                                len += 1;
                            }
                        }
                    }
                    self.old_dist = [dist, self.old_dist[0], self.old_dist[1], self.old_dist[2]];
                    self.last_len = len;
                    c.win.copy(dist, len)?;
                }
            }
        }
        Ok(())
    }
}

// ---- RAR 3.x / 4.x ---------------------------------------------------------------------------

const NC4: usize = 299;
const DC4: usize = 60;
const LDC4: usize = 17;
const RC4: usize = 28;
const LDECODE: [u16; 28] =
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 12, 14, 16, 20, 24, 28, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224];
const LBITS: [u8; 28] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5];
const SDDECODE: [u16; 8] = [0, 4, 8, 16, 32, 64, 128, 192];
const SDBITS: [u8; 8] = [2, 2, 3, 4, 5, 6, 6, 6];

/// Extra bits of each distance slot (14 slots of 16 bits and 12 of 18 bring the reach to 4 MiB).
fn dist_bits(slot: usize) -> u32 {
    match slot {
        0..=3 => 0,
        4..=33 => (slot as u32 - 4) / 2 + 1,
        34..=47 => 16,
        _ => 18,
    }
}

fn dist_base(slot: usize) -> usize {
    (0..slot).map(|s| 1usize << dist_bits(s)).sum()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Std {
    E8,
    E8E9,
    Itanium,
    Delta,
    Rgb,
    Audio,
}

struct Prog {
    kind: Std,
    old_len: u64,
}

struct V4 {
    ld: Huff,
    dd: Huff,
    ldd: Huff,
    rd: Huff,
    old_table: [u8; NC4 + DC4 + LDC4 + RC4],
    ppm: Option<Box<Ppmd>>,
    ppm_mode: bool,
    esc: u32,
    tables_read: bool,
    old_dist: [usize; 4],
    last_len: usize,
    prev_low_dist: usize,
    low_dist_rep: u32,
    progs: Vec<Prog>,
    last_filter: usize,
    dist_base: Vec<usize>,
}

/// A bit reader over the bytes of a filter's VM code.
struct MemBits<'a> {
    d: &'a [u8],
    pos: usize,
}

impl MemBits<'_> {
    fn peek(&self, n: usize) -> u32 {
        let mut v = 0u32;
        for i in 0..n {
            let p = self.pos + i;
            let bit = self.d.get(p / 8).map_or(0, |b| (b >> (7 - p % 8)) & 1);
            v = (v << 1) | u32::from(bit);
        }
        v
    }

    fn take(&mut self, n: usize) -> u32 {
        let v = self.peek(n);
        self.pos += n;
        v
    }

    fn overflow(&self) -> bool {
        self.pos > self.d.len() * 8
    }

    /// RAR's variable-size number.
    fn data(&mut self) -> u32 {
        let first = self.peek(16);
        match first & 0xC000 {
            0 => {
                self.pos += 6;
                (first >> 10) & 0xF
            }
            0x4000 => {
                if first & 0x3C00 == 0 {
                    self.pos += 14;
                    0xFFFF_FF00 | ((first >> 2) & 0xFF)
                } else {
                    self.pos += 10;
                    (first >> 6) & 0xFF
                }
            }
            0x8000 => {
                self.pos += 2;
                self.take(16)
            }
            _ => {
                self.pos += 2;
                let hi = self.take(16);
                (hi << 16) | self.take(16)
            }
        }
    }
}

fn std_kind(code: &[u8]) -> Option<Std> {
    let x = code.iter().fold(0u8, |a, &b| a ^ b);
    if x != 0 {
        return None;
    }
    match (code.len(), crate::usenet::crc32::crc32(code)) {
        (53, 0xAD57_6887) => Some(Std::E8),
        (57, 0x3CD7_E57E) => Some(Std::E8E9),
        (120, 0x3769_893F) => Some(Std::Itanium),
        (29, 0x0E06_077D) => Some(Std::Delta),
        (149, 0x1C2C_5DC8) => Some(Std::Rgb),
        (216, 0xBC85_E701) => Some(Std::Audio),
        _ => None,
    }
}

impl V4 {
    fn new() -> Self {
        V4 {
            ld: Huff::default(),
            dd: Huff::default(),
            ldd: Huff::default(),
            rd: Huff::default(),
            old_table: [0; NC4 + DC4 + LDC4 + RC4],
            ppm: None,
            ppm_mode: false,
            esc: 2,
            tables_read: false,
            old_dist: [0; 4],
            last_len: 0,
            prev_low_dist: 0,
            low_dist_rep: 0,
            progs: Vec::new(),
            last_filter: 0,
            dist_base: (0..DC4).map(dist_base).collect(),
        }
    }

    /// The start of a block: Huffman tables or the parameters of a PPMd block.
    fn read_tables(&mut self, c: &mut Core) -> Result<(), LzError> {
        c.br.align();
        if c.br.peek(1) == 1 {
            self.ppm_mode = true;
            return self.ppm_start(c);
        }
        self.ppm_mode = false;
        self.prev_low_dist = 0;
        self.low_dist_rep = 0;
        let keep = c.br.peek(2) & 1 == 1;
        if !keep {
            self.old_table = [0; NC4 + DC4 + LDC4 + RC4];
        }
        c.br.skip(2);
        let mut bl = [0u8; 20];
        let mut i = 0usize;
        while i < 20 {
            let l = c.br.bits(4) as u8;
            if l == 15 {
                let z = c.br.bits(4) as usize;
                if z == 0 {
                    if let Some(s) = bl.get_mut(i) {
                        *s = 15;
                    }
                    i += 1;
                } else {
                    i += z + 2;
                }
            } else {
                if let Some(s) = bl.get_mut(i) {
                    *s = l;
                }
                i += 1;
            }
        }
        let bc = Huff::build(&bl)?;
        let mut table = [0u8; NC4 + DC4 + LDC4 + RC4];
        let mut i = 0usize;
        while i < table.len() {
            if c.br.truncated() {
                return Err(LzError::Corrupt("code tables run past the data"));
            }
            let sym = bc.decode(&mut c.br)?;
            if sym < 16 {
                let old = self.old_table.get(i).copied().unwrap_or(0);
                if let Some(s) = table.get_mut(i) {
                    *s = (sym as u8).wrapping_add(old) & 0xF;
                }
                i += 1;
                continue;
            }
            let n = if sym % 2 == 0 { c.br.bits(3) + 3 } else { c.br.bits(7) + 11 } as usize;
            let fill = if sym < 18 {
                if i == 0 {
                    return Err(LzError::Corrupt("code table repeats nothing"));
                }
                table.get(i - 1).copied().unwrap_or(0)
            } else {
                0
            };
            for _ in 0..n {
                if let Some(s) = table.get_mut(i) {
                    *s = fill;
                    i += 1;
                } else {
                    break;
                }
            }
        }
        self.tables_read = true;
        self.old_table = table;
        let part = |from: usize, len: usize| table.get(from..from + len).unwrap_or_default();
        self.ld = Huff::build(part(0, NC4))?;
        self.dd = Huff::build(part(NC4, DC4))?;
        self.ldd = Huff::build(part(NC4 + DC4, LDC4))?;
        self.rd = Huff::build(part(NC4 + DC4 + LDC4, RC4))?;
        Ok(())
    }

    fn ppm_start(&mut self, c: &mut Core) -> Result<(), LzError> {
        let max_order = c.br.byte();
        let reset = max_order & 0x20 != 0;
        let mut mb = 0u32;
        if reset {
            mb = c.br.byte();
        } else if self.ppm.is_none() {
            return Err(LzError::Corrupt("PPMd block without a model"));
        }
        if max_order & 0x40 != 0 {
            self.esc = c.br.byte();
        }
        let ppm_ref = &mut self.ppm;
        if reset {
            let mut order = (max_order & 0x1F) + 1;
            if order > 16 {
                order = 16 + (order - 16) * 3;
            }
            if order == 1 {
                return Err(LzError::Corrupt("PPMd order"));
            }
            let size = (mb + 1) << 20;
            if ppm_ref.as_ref().is_none_or(|p| p.mem_size() != size) {
                *ppm_ref = Some(Box::new(Ppmd::new(size)));
            }
            if let Some(p) = ppm_ref.as_mut() {
                p.init_decoder(&mut c.br);
                p.init(order);
            }
        } else if let Some(p) = ppm_ref.as_mut() {
            p.init_decoder(&mut c.br);
        }
        if c.br.truncated() {
            return Err(LzError::Corrupt("data ends before the file does"));
        }
        Ok(())
    }

    fn vm_code(&mut self, c: &mut Core, first: u32, code: &[u8]) -> Result<(), LzError> {
        let mut mb = MemBits { d: code, pos: 0 };
        let filt_pos = if first & 0x80 != 0 {
            let v = mb.data() as usize;
            if v == 0 {
                self.progs.clear();
                self.last_filter = 0;
                0
            } else {
                v - 1
            }
        } else {
            self.last_filter
        };
        if filt_pos > self.progs.len() {
            return Err(LzError::Corrupt("filter number"));
        }
        self.last_filter = filt_pos;
        let new = filt_pos == self.progs.len();
        let mut start = u64::from(mb.data());
        if first & 0x40 != 0 {
            start += 258;
        }
        let len =
            if first & 0x20 != 0 { u64::from(mb.data()) } else { self.progs.get(filt_pos).map_or(0, |p| p.old_len) };
        let mut r = [0u32; 7];
        if first & 0x10 != 0 {
            let mask = mb.take(7);
            for (i, slot) in r.iter_mut().enumerate() {
                if mask & (1 << i) != 0 {
                    *slot = mb.data();
                }
            }
        }
        if new {
            if self.progs.len() >= MAX_FILTERS {
                return Err(LzError::Corrupt("too many filters"));
            }
            let size = mb.data() as usize;
            if size == 0 || size >= 0x10000 {
                return Err(LzError::Corrupt("filter program size"));
            }
            let mut bytes = Vec::with_capacity(size);
            for _ in 0..size {
                if mb.overflow() {
                    return Err(LzError::Corrupt("filter program is cut short"));
                }
                bytes.push(mb.take(8) as u8);
            }
            let kind = std_kind(&bytes).ok_or(LzError::Unsupported("custom RAR filter program"))?;
            self.progs.push(Prog { kind, old_len: len });
        }
        let prog = self.progs.get_mut(filt_pos).ok_or(LzError::Corrupt("filter number"))?;
        prog.old_len = len;
        let kind = prog.kind;
        if mb.overflow() {
            return Err(LzError::Corrupt("filter parameters are cut short"));
        }
        // The VM runs the standard programs on at most 128 KiB; longer blocks pass through.
        let (limit, fk) = match kind {
            Std::E8 => (0x20000, Fk::E8 { e9: false, v5: false }),
            Std::E8E9 => (0x20000, Fk::E8 { e9: true, v5: false }),
            Std::Itanium => (0x20000, Fk::Itanium),
            Std::Delta => (0x1E000, Fk::Delta { channels: r[0] as usize }),
            Std::Rgb => (0x1E000, Fk::Rgb { width: (r[0] as usize).wrapping_sub(3), pos_r: r[1] as usize }),
            Std::Audio => (0x1E000, Fk::Audio { channels: r[0] as usize }),
        };
        if len >= limit {
            return Ok(());
        }
        if matches!(fk, Fk::Delta { channels } | Fk::Audio { channels } if channels == 0 || channels > 1024)
            || matches!(fk, Fk::Rgb { width, .. } if width > 0x1E000)
        {
            return Err(LzError::Corrupt("filter parameters"));
        }
        c.add_filter(start, len, fk)
    }

    fn read_vm(&mut self, c: &mut Core) -> Result<(), LzError> {
        let first = c.br.bits(8);
        let mut len = ((first & 7) + 1) as usize;
        if len == 7 {
            len = c.br.bits(8) as usize + 7;
        } else if len == 8 {
            len = c.br.bits(16) as usize;
        }
        if len == 0 {
            return Err(LzError::Corrupt("filter code length"));
        }
        let mut code = Vec::with_capacity(len);
        for _ in 0..len {
            code.push(c.br.bits(8) as u8);
        }
        if c.br.truncated() {
            return Err(LzError::Corrupt("data ends before the file does"));
        }
        self.vm_code(c, first, &code)
    }

    fn read_vm_ppm(&mut self, c: &mut Core) -> Result<(), LzError> {
        let ppm = self.ppm.as_mut().ok_or(LzError::Corrupt("no PPMd model"))?;
        let mut next = |c: &mut Core| -> Result<u32, LzError> {
            let v = ppm.decode_symbol(&mut c.br)?;
            u32::try_from(v).map_err(|_| LzError::Corrupt("PPMd data ends early"))
        };
        let first = next(c)?;
        let mut len = ((first & 7) + 1) as usize;
        if len == 7 {
            len = next(c)? as usize + 7;
        } else if len == 8 {
            let hi = next(c)? as usize;
            len = hi * 256 + next(c)? as usize;
        }
        if len == 0 {
            return Err(LzError::Corrupt("filter code length"));
        }
        let mut code = Vec::with_capacity(len);
        for _ in 0..len {
            code.push(next(c)? as u8);
        }
        self.vm_code(c, first, &code)
    }

    fn copy(&mut self, c: &mut Core, len: usize, dist: usize) -> Result<(), LzError> {
        c.win.copy(dist, len)
    }

    fn run(&mut self, c: &mut Core, target: u64) -> Result<(), LzError> {
        if !self.tables_read && !self.ppm_mode {
            self.read_tables(c)?;
        }
        while c.win.total < target {
            if c.br.truncated() {
                return Err(LzError::Corrupt("data ends before the file does"));
            }
            if self.ppm_mode {
                self.ppm_step(c)?;
            } else {
                self.lz_step(c)?;
            }
        }
        Ok(())
    }

    fn ppm_step(&mut self, c: &mut Core) -> Result<(), LzError> {
        let ppm = self.ppm.as_mut().ok_or(LzError::Corrupt("no PPMd model"))?;
        let ch = ppm.decode_symbol(&mut c.br)?;
        if ch < 0 {
            return Err(LzError::Corrupt("PPMd data ends early"));
        }
        if ch as u32 != self.esc {
            c.win.put(ch as u8);
            return Ok(());
        }
        let next = ppm.decode_symbol(&mut c.br)?;
        match next {
            0 => self.read_tables(c)?,
            2 | -1 => return Err(LzError::Corrupt("data ends before the file does")),
            3 => self.read_vm_ppm(c)?,
            4 => {
                let mut dist = 0usize;
                let mut len = 0usize;
                for i in 0..4 {
                    let v = ppm.decode_symbol(&mut c.br)?;
                    if v < 0 {
                        return Err(LzError::Corrupt("PPMd data ends early"));
                    }
                    if i == 3 {
                        len = v as usize;
                    } else {
                        dist = (dist << 8) + v as usize;
                    }
                }
                self.copy(c, len + 32, dist + 2)?;
            }
            5 => {
                let len = ppm.decode_symbol(&mut c.br)?;
                if len < 0 {
                    return Err(LzError::Corrupt("PPMd data ends early"));
                }
                self.copy(c, len as usize + 4, 1)?;
            }
            _ => c.win.put(ch as u8),
        }
        Ok(())
    }

    fn lz_step(&mut self, c: &mut Core) -> Result<(), LzError> {
        let num = self.ld.decode(&mut c.br)?;
        if num < 256 {
            c.win.put(num as u8);
            return Ok(());
        }
        if num >= 271 {
            let n = num - 271;
            let mut len = usize::from(LDECODE.get(n).copied().unwrap_or(0)) + 3;
            len += c.br.bits(u32::from(LBITS.get(n).copied().unwrap_or(0))) as usize;
            let slot = self.dd.decode(&mut c.br)?;
            let bits = dist_bits(slot);
            let mut dist = self.dist_base.get(slot).copied().unwrap_or(0) + 1;
            if bits > 0 {
                if slot > 9 {
                    if bits > 4 {
                        dist += (c.br.bits(bits - 4) as usize) << 4;
                    }
                    if self.low_dist_rep > 0 {
                        self.low_dist_rep -= 1;
                        dist += self.prev_low_dist;
                    } else {
                        let low = self.ldd.decode(&mut c.br)?;
                        if low == 16 {
                            self.low_dist_rep = 15;
                            dist += self.prev_low_dist;
                        } else {
                            dist += low;
                            self.prev_low_dist = low;
                        }
                    }
                } else {
                    dist += c.br.bits(bits) as usize;
                }
            }
            if dist >= 0x2000 {
                len += 1;
                if dist >= 0x40000 {
                    len += 1;
                }
            }
            self.old_dist = [dist, self.old_dist[0], self.old_dist[1], self.old_dist[2]];
            self.last_len = len;
            return self.copy(c, len, dist);
        }
        match num {
            256 => {
                // End of block: another block follows, or the file ends.
                let bf = c.br.peek(2);
                if bf & 2 != 0 {
                    c.br.skip(1);
                    self.read_tables(c)
                } else {
                    Err(LzError::Corrupt("data ends before the file does"))
                }
            }
            257 => self.read_vm(c),
            258 => {
                if self.last_len != 0 {
                    return self.copy(c, self.last_len, self.old_dist[0]);
                }
                Ok(())
            }
            259..=262 => {
                let dist = rep_dist(&mut self.old_dist, num - 259);
                let n = self.rd.decode(&mut c.br)?;
                let mut len = usize::from(LDECODE.get(n).copied().unwrap_or(0)) + 2;
                len += c.br.bits(u32::from(LBITS.get(n).copied().unwrap_or(0))) as usize;
                self.last_len = len;
                self.copy(c, len, dist)
            }
            _ => {
                let n = num - 263;
                let mut dist = usize::from(SDDECODE.get(n).copied().unwrap_or(0)) + 1;
                dist += c.br.bits(u32::from(SDBITS.get(n).copied().unwrap_or(0))) as usize;
                self.old_dist = [dist, self.old_dist[0], self.old_dist[1], self.old_dist[2]];
                self.last_len = 2;
                self.copy(c, 2, dist)
            }
        }
    }
}

// ---- the stream ------------------------------------------------------------------------------

/// What the decoder needs to know about the member.
#[derive(Debug, Clone, Copy)]
pub struct Params {
    /// RAR5 (otherwise RAR 3.x/4.x).
    pub v5: bool,
    /// The unpack version from the header.
    pub unp_ver: u8,
    /// The dictionary size the header states.
    pub dict: u64,
    /// The unpacked size.
    pub size: u64,
    /// The CRC32 to verify when the whole member has been produced.
    pub crc: Option<u32>,
}

enum Algo {
    V5(V5),
    V4(Box<V4>),
}

/// One compressed member, decoded from the front.
pub struct RarStream {
    core: Core,
    algo: Algo,
    size: u64,
    expect: Option<u32>,
    emitted: u64,
}

impl RarStream {
    pub fn new(src: Box<dyn Read + Send>, p: &Params) -> Result<Self, LzError> {
        if p.dict > MAX_WINDOW {
            return Err(LzError::Unsupported("dictionary larger than 1 GiB"));
        }
        let algo = if p.v5 {
            if p.unp_ver > 1 {
                return Err(LzError::Unsupported("unknown RAR5 compression version"));
            }
            Algo::V5(V5::default())
        } else {
            match p.unp_ver {
                29 | 36 => Algo::V4(Box::new(V4::new())),
                _ => return Err(LzError::Unsupported("RAR before 3.0 compression")),
            }
        };
        let want = p.size.min(p.dict.max(8 << 20)).min(MAX_WINDOW);
        let wsize =
            usize::try_from(want).map_err(|_| LzError::Unsupported("window"))?.max(MIN_WINDOW).next_power_of_two();
        let core = Core {
            br: BitReader::new(src),
            win: Window { buf: vec![0; wsize], mask: wsize - 1, total: 0, size: p.size },
            flushed: 0,
            filters: VecDeque::new(),
            crc: Crc32::new(),
        };
        Ok(RarStream { core, algo, size: p.size, expect: p.crc, emitted: 0 })
    }

    /// What was decoded so far, including bytes still held back (debugging aid for tests).
    #[cfg(test)]
    pub(crate) fn decoded_so_far(&self) -> Vec<u8> {
        let mut v = Vec::new();
        let w = &self.core.win;
        w.read_range(w.total.saturating_sub(w.buf.len() as u64), w.total, &mut v);
        v
    }

    /// Appends unpacked bytes to `out` until it holds at least `want` of them or the member is
    /// complete. Returns whether more remains. At the end the member's CRC32 is checked.
    pub fn read(&mut self, out: &mut Vec<u8>, want: usize) -> Result<bool, LzError> {
        let start = out.len();
        let goal = start.saturating_add(want);
        loop {
            let before = out.len();
            self.core.emit(out, goal);
            self.emitted += (out.len() - before) as u64;
            if out.len() >= goal || self.emitted >= self.size {
                break;
            }
            let total = self.core.win.total;
            if total >= self.size {
                if out.len() == before {
                    return Err(LzError::Corrupt("decoder stalled"));
                }
                continue;
            }
            let room = self.core.flushed + (self.core.win.buf.len() - MARGIN) as u64;
            let target = self.size.min(total + CHUNK).min(room);
            if target <= total {
                return Err(LzError::Corrupt("a filter block does not fit the window"));
            }
            match &mut self.algo {
                Algo::V5(s) => s.run(&mut self.core, target)?,
                Algo::V4(s) => s.run(&mut self.core, target)?,
            }
            if self.core.br.failed() {
                return Err(LzError::Source);
            }
        }
        if self.emitted >= self.size {
            if let Some(expect) = self.expect {
                if self.core.crc.finish() != expect {
                    return Err(LzError::Corrupt("checksum mismatch"));
                }
                self.expect = None;
            }
            return Ok(false);
        }
        Ok(true)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use std::collections::HashMap;
    use std::io::Cursor;

    use sha2::{Digest, Sha256};

    use super::*;
    use crate::vfs::rar::{Format, read_volume};
    use crate::vfs::read::MemFile;

    const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/rar/compressed");

    fn expected() -> HashMap<(String, String), (u64, String)> {
        let text = std::fs::read_to_string(format!("{DIR}/expected.tsv")).unwrap();
        text.lines()
            .map(|l| {
                let f: Vec<&str> = l.split('\t').collect();
                ((f[0].to_string(), f[1].to_string()), (f[2].parse().unwrap(), f[3].to_string()))
            })
            .collect()
    }

    fn sha(b: &[u8]) -> String {
        Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
    }

    /// Decodes every non-dependent compressed member of `name`, returning (member, result).
    async fn decode_all(name: &str, max_size: u64) -> Vec<(String, Result<(u64, String), String>)> {
        let bytes = std::fs::read(format!("{DIR}/{name}")).unwrap();
        let vol = read_volume(&MemFile(bytes.clone())).await.unwrap();
        let mut out = Vec::new();
        for f in &vol.files {
            if f.solid || f.stored || f.unpacked > max_size {
                continue;
            }
            let data = bytes[f.data_off as usize..(f.data_off + f.data_len) as usize].to_vec();
            let p =
                Params { v5: vol.format == Format::V5, unp_ver: f.unp_ver, dict: f.dict, size: f.unpacked, crc: f.crc };
            let r = (|| {
                let mut s = RarStream::new(Box::new(Cursor::new(data)), &p).map_err(|e| e.to_string())?;
                let mut all = Vec::new();
                loop {
                    match s.read(&mut all, 100_000) {
                        Ok(true) => {}
                        Ok(false) => break,
                        Err(e) => {
                            if let Ok(dir) = std::env::var("RAR_DUMP") {
                                std::fs::write(format!("{dir}/{}", f.name.replace('/', "_")), s.decoded_so_far())
                                    .unwrap();
                            }
                            return Err(e.to_string());
                        }
                    }
                }
                Ok((all.len() as u64, sha(&all)))
            })();
            out.push((f.name.clone(), r));
        }
        out
    }

    async fn check(name: &str, max_size: u64) -> usize {
        let want = expected();
        let mut n = 0;
        for (member, got) in decode_all(name, max_size).await {
            let (size, hash) = want
                .get(&(name.to_string(), member.clone()))
                .unwrap_or_else(|| panic!("{name}: no expectation for {member}"));
            match got {
                Ok((gs, gh)) => {
                    assert_eq!((gs, &gh), (*size, hash), "{name}: {member}");
                    n += 1;
                }
                Err(e) => panic!("{name}: {member}: {e}"),
            }
        }
        n
    }

    #[tokio::test]
    async fn rar5_compressed_member_matches_libarchive() {
        assert_eq!(check("test_read_format_rar5_compressed.rar", u64::MAX).await, 1);
    }

    #[tokio::test]
    async fn rar5_blake2_member_matches_libarchive() {
        assert_eq!(check("test_read_format_rar5_blake2.rar", u64::MAX).await, 1);
    }

    #[tokio::test]
    async fn rar5_arm_filter_matches_libarchive() {
        assert_eq!(check("test_read_format_rar5_arm.rar", u64::MAX).await, 1);
    }

    #[tokio::test]
    async fn rar5_multiple_files_match_libarchive() {
        assert_eq!(check("test_read_format_rar5_multiple_files.rar", u64::MAX).await, 4);
    }

    #[tokio::test]
    async fn rar5_x86_data_matches_libarchive() {
        assert!(check("test_read_format_rar5_win32.rar", u64::MAX).await >= 1);
    }

    #[tokio::test]
    async fn rar4_normal_and_best_match_libarchive() {
        assert_eq!(check("test_read_format_rar_compress_normal.rar", u64::MAX).await, 3);
        assert_eq!(check("test_read_format_rar_compress_best.rar", u64::MAX).await, 3);
    }

    #[tokio::test]
    async fn rar4_vm_filter_matches_libarchive() {
        assert_eq!(check("test_read_format_rar_filter.rar", u64::MAX).await, 1);
    }

    #[tokio::test]
    async fn rar4_low_distance_reset_matches_libarchive() {
        assert_eq!(check("test_read_format_rar3_lowdist_reset.rar", u64::MAX).await, 1);
    }

    #[tokio::test]
    #[ignore = "heavy: run with --release -- --ignored"]
    async fn rar4_many_lz_blocks_and_ppmd_switches_match_libarchive() {
        assert_eq!(check("test_read_format_rar_multi_lzss_blocks.rar", u64::MAX).await, 1);
        assert_eq!(check("test_read_format_rar_ppmd_lzss_conversion.rar", u64::MAX).await, 1);
    }
    /// Packed bytes and parameters of every small compressed member of the fixtures.
    async fn small_members() -> Vec<(String, Vec<u8>, Params)> {
        let mut out = Vec::new();
        for name in [
            "test_read_format_rar5_compressed.rar",
            "test_read_format_rar5_blake2.rar",
            "test_read_format_rar5_arm.rar",
            "test_read_format_rar5_multiple_files.rar",
            "test_read_format_rar5_win32.rar",
            "test_read_format_rar_compress_best.rar",
            "test_read_format_rar_compress_normal.rar",
            "test_read_format_rar_filter.rar",
            "test_read_format_rar3_lowdist_reset.rar",
        ] {
            let bytes = std::fs::read(format!("{DIR}/{name}")).unwrap();
            let vol = read_volume(&MemFile(bytes.clone())).await.unwrap();
            for f in &vol.files {
                if f.solid || f.stored || f.unpacked > 400_000 {
                    continue;
                }
                let data = bytes[f.data_off as usize..(f.data_off + f.data_len) as usize].to_vec();
                let p = Params {
                    v5: vol.format == Format::V5,
                    unp_ver: f.unp_ver,
                    dict: f.dict,
                    size: f.unpacked,
                    crc: f.crc,
                };
                out.push((format!("{name}:{}", f.name), data, p));
            }
        }
        out
    }

    fn run_all(data: Vec<u8>, p: &Params) -> Result<Vec<u8>, LzError> {
        let mut s = RarStream::new(Box::new(Cursor::new(data)), p)?;
        let mut all = Vec::new();
        while s.read(&mut all, 50_000)? {}
        Ok(all)
    }

    #[tokio::test]
    async fn damaged_or_cut_streams_end_in_an_error_or_in_bytes_never_a_panic_or_a_hang() {
        let members = small_members().await;
        assert!(members.len() >= 8);
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let started = std::time::Instant::now();
        for (name, data, p) in &members {
            // Undamaged, it decodes and the checksum agrees.
            let whole = run_all(data.clone(), p).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(whole.len() as u64, p.size);
            // Cut anywhere: an error, unless the member was already complete before the cut.
            for _ in 0..25 {
                let cut = (next() as usize) % data.len().max(1);
                if let Ok(out) = run_all(data[..cut].to_vec(), p) {
                    assert_eq!(out, whole, "{name}: cut at {cut} decoded something else");
                }
            }
            // Damaged: any outcome but a panic; with the checksum, a changed byte is caught.
            for _ in 0..60 {
                let mut d = data.clone();
                let n = 1 + (next() % 3) as usize;
                for _ in 0..n {
                    let at = (next() as usize) % d.len();
                    d[at] ^= 1 << (next() % 8);
                }
                if let Ok(out) = run_all(d, p) {
                    assert_eq!(out.len() as u64, p.size);
                }
            }
            // The same with a made-up size: nothing may be produced past it.
            for size in [0, 1, p.size / 2, p.size.saturating_mul(3)] {
                let q = Params { size, crc: None, ..*p };
                if let Ok(out) = run_all(data.clone(), &q) {
                    assert_eq!(out.len() as u64, size);
                }
            }
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(120), "hostile input took too long");
    }

    #[tokio::test]
    async fn random_bytes_are_never_a_valid_member() {
        let mut x = 7u64;
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for round in 0..300 {
            let n = 1 + (next() % 3000) as usize;
            let data: Vec<u8> = (0..n).map(|_| next() as u8).collect();
            for (v5, unp_ver) in [(true, 0u8), (true, 1), (false, 29), (false, 36)] {
                let p = Params { v5, unp_ver, dict: 1 << 20, size: 1 + next() % 100_000, crc: Some(next() as u32) };
                assert!(run_all(data.clone(), &p).is_err(), "round {round} v5={v5} decoded noise");
            }
        }
    }

    #[tokio::test]
    async fn a_stream_that_runs_dry_early_is_refused() {
        // libarchive pads this archive's missing data with zeros; we call it damaged.
        let bytes = std::fs::read(format!("{DIR}/test_read_format_rar5_loop_bug.rar")).unwrap();
        let vol = read_volume(&MemFile(bytes.clone())).await.unwrap();
        let f = &vol.files[0];
        let data = bytes[f.data_off as usize..(f.data_off + f.data_len) as usize].to_vec();
        let p = Params { v5: true, unp_ver: f.unp_ver, dict: f.dict, size: f.unpacked, crc: f.crc };
        assert!(matches!(run_all(data, &p), Err(LzError::Corrupt(_))));
    }

    #[test]
    fn unsupported_variants_are_named() {
        let src = || Box::new(Cursor::new(Vec::new())) as Box<dyn Read + Send>;
        let p = Params { v5: false, unp_ver: 20, dict: 0, size: 10, crc: None };
        assert!(matches!(RarStream::new(src(), &p), Err(LzError::Unsupported(m)) if m.contains("before 3.0")));
        let p = Params { v5: true, unp_ver: 9, dict: 0, size: 10, crc: None };
        assert!(matches!(RarStream::new(src(), &p), Err(LzError::Unsupported(_))));
        let p = Params { v5: true, unp_ver: 0, dict: 1 << 31, size: 10, crc: None };
        assert!(matches!(RarStream::new(src(), &p), Err(LzError::Unsupported(m)) if m.contains("1 GiB")));
    }
}
