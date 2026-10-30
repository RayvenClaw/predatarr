//! The 7z pre-filters that run after the decompressor: Delta and the x86 branch converter (BCJ),
//! written from the LZMA SDK's description. Both work in place on a growing stream: a filter keeps
//! its state between calls and may hold back a few trailing bytes it cannot convert yet.
//!
//! Positions and addresses wrap modulo 2^32 by definition, so the arithmetic lint is relaxed here.
#![allow(clippy::arithmetic_side_effects)]

/// A stateful in-place converter.
pub trait Filter: Send {
    /// Converts a prefix of `buf` in place and returns its length; the rest is offered again with
    /// more data appended. At the end of the stream the held-back tail is passed through as is.
    fn convert(&mut self, buf: &mut [u8]) -> usize;
}

/// Delta: each byte is stored as the difference to the byte `distance` back.
pub struct Delta {
    distance: usize,
    history: [u8; 256],
    pos: usize,
}

impl Delta {
    /// `prop` is the 7z property byte: distance - 1.
    pub fn new(prop: u8) -> Self {
        Delta { distance: usize::from(prop) + 1, history: [0; 256], pos: 0 }
    }
}

impl Filter for Delta {
    fn convert(&mut self, buf: &mut [u8]) -> usize {
        for b in buf.iter_mut() {
            // history[(pos - distance) mod 256] is the output `distance` bytes ago (zero at first)
            let back = self.pos.wrapping_sub(self.distance) & 0xFF;
            let v = b.wrapping_add(self.history.get(back).copied().unwrap_or(0));
            *b = v;
            if let Some(h) = self.history.get_mut(self.pos & 0xFF) {
                *h = v;
            }
            self.pos = self.pos.wrapping_add(1);
        }
        buf.len()
    }
}

const MASK_TO_ALLOWED: [bool; 8] = [true, true, true, false, true, false, false, false];
const MASK_TO_BIT: [u32; 8] = [0, 1, 2, 2, 3, 3, 3, 3];

fn allowed(mask: u32) -> bool {
    MASK_TO_ALLOWED.get(mask as usize).copied().unwrap_or(false)
}

fn bit_number(mask: u32) -> u32 {
    MASK_TO_BIT.get(mask as usize).copied().unwrap_or(0)
}

fn ms_byte(b: u8) -> bool {
    b == 0 || b == 0xFF
}

/// x86 BCJ: converts the absolute addresses of CALL/JMP (E8/E9) back to relative ones.
pub struct BcjX86 {
    ip: u32,
    mask: u32,
    encode: bool,
}

impl BcjX86 {
    pub fn new() -> Self {
        BcjX86 { ip: 0, mask: 0, encode: false }
    }

    #[cfg(test)]
    fn encoder() -> Self {
        BcjX86 { ip: 0, mask: 0, encode: true }
    }
}

impl Default for BcjX86 {
    fn default() -> Self {
        Self::new()
    }
}

impl Filter for BcjX86 {
    fn convert(&mut self, data: &mut [u8]) -> usize {
        if data.len() < 5 {
            return 0;
        }
        let size = data.len();
        let ip = self.ip.wrapping_add(5);
        let mut mask = self.mask & 7;
        let mut pos = 0usize;
        let mut prev: i64 = -1;
        loop {
            let limit = size - 4;
            while pos < limit && data.get(pos).is_some_and(|b| b & 0xFE != 0xE8) {
                pos += 1;
            }
            if pos >= limit {
                break;
            }
            let gap = pos as i64 - prev;
            if gap > 3 {
                mask = 0;
            } else {
                mask = (mask << (gap - 1)) & 7;
                if mask != 0 {
                    let b = data.get(pos + 4 - bit_number(mask) as usize).copied().unwrap_or(0);
                    if !allowed(mask) || ms_byte(b) {
                        prev = pos as i64;
                        mask = ((mask << 1) & 7) | 1;
                        pos += 1;
                        continue;
                    }
                }
            }
            prev = pos as i64;
            let at = |i: usize| u32::from(data.get(pos + i).copied().unwrap_or(0));
            if ms_byte(data.get(pos + 4).copied().unwrap_or(1)) {
                let mut src = (at(4) << 24) | (at(3) << 16) | (at(2) << 8) | at(1);
                let mut dest;
                loop {
                    let here = ip.wrapping_add(pos as u32);
                    dest = if self.encode { here.wrapping_add(src) } else { src.wrapping_sub(here) };
                    if mask == 0 {
                        break;
                    }
                    let index = bit_number(mask) * 8;
                    if !ms_byte((dest >> (24 - index)) as u8) {
                        break;
                    }
                    src = dest ^ ((1u32 << (32 - index)) - 1);
                }
                let out =
                    [dest as u8, (dest >> 8) as u8, (dest >> 16) as u8, !((((dest >> 24) & 1) as u8).wrapping_sub(1))];
                if let Some(w) = data.get_mut(pos + 1..pos + 5) {
                    w.copy_from_slice(&out);
                }
                pos += 5;
            } else {
                mask = ((mask << 1) & 7) | 1;
                pos += 1;
            }
        }
        let gap = pos as i64 - prev;
        self.mask = if gap > 3 { 0 } else { (mask << (gap - 1)) & 7 };
        self.ip = self.ip.wrapping_add(pos as u32);
        pos
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    /// A code-like buffer: random bytes with many E8/E9 followed by plausible 32-bit operands.
    fn code(n: usize) -> Vec<u8> {
        let mut s = 99u32;
        let mut next = move || {
            s = s.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (s >> 16) as u8
        };
        let mut v = Vec::new();
        while v.len() < n {
            let r = next();
            if r % 5 == 0 {
                v.push(0xE8 + (r >> 7));
                v.extend([next(), next(), next() & 3, if r & 8 == 0 { 0 } else { 0xFF }]);
            } else {
                v.push(r);
            }
        }
        v.truncate(n);
        v
    }

    /// Runs a filter over `data` in pieces of `step`, the way a stream feeds it.
    fn run(f: &mut dyn Filter, data: &[u8], step: usize) -> Vec<u8> {
        let mut out = Vec::new();
        let mut pending: Vec<u8> = Vec::new();
        for piece in data.chunks(step) {
            pending.extend_from_slice(piece);
            let n = f.convert(&mut pending);
            out.extend_from_slice(&pending[..n]);
            pending.drain(..n);
        }
        out.extend_from_slice(&pending);
        out
    }

    #[test]
    fn bcj_x86_round_trips_for_any_piece_size() {
        let data = code(50_000);
        let encoded = run(&mut BcjX86::encoder(), &data, 50_000);
        assert_ne!(encoded, data, "the encoder changes something");
        for step in [50_000, 4096, 1000, 7, 1] {
            assert_eq!(run(&mut BcjX86::new(), &encoded, step), data, "step {step}");
        }
    }

    #[test]
    fn delta_matches_its_definition() {
        let plain: Vec<u8> = (0..1000u32).map(|i| (i * i % 251) as u8).collect();
        for dist in [1usize, 2, 4, 255, 256] {
            let mut enc = plain.clone();
            for i in (dist..plain.len()).rev() {
                enc[i] = plain[i].wrapping_sub(plain[i - dist]);
            }
            for step in [1000, 13, 1] {
                assert_eq!(run(&mut Delta::new((dist - 1) as u8), &enc, step), plain, "dist {dist} step {step}");
            }
        }
    }
}
