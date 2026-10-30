//! Bit-level writer for H.264 syntax: fixed-length fields, Exp-Golomb codes and NAL unit wrapping
//! with emulation prevention (ITU-T H.264 §7.3, §9.1).
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]

/// Accumulates bits MSB first.
#[derive(Default)]
pub struct BitWriter {
    bytes: Vec<u8>,
    /// Bits not yet in `bytes`, right-aligned.
    acc: u64,
    nacc: u32,
}

impl BitWriter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Writes the low `n` bits of `value` (`n <= 32`).
    #[inline]
    pub fn put(&mut self, value: u32, n: u32) {
        debug_assert!(n <= 32);
        if n == 0 {
            return;
        }
        let mask = if n == 32 { u64::from(u32::MAX) } else { (1u64 << n) - 1 };
        self.acc = (self.acc << n) | (u64::from(value) & mask);
        self.nacc += n;
        while self.nacc >= 8 {
            self.nacc -= 8;
            self.bytes.push((self.acc >> self.nacc) as u8);
        }
        self.acc &= (1u64 << self.nacc) - 1;
    }

    /// Unsigned Exp-Golomb, ue(v).
    #[inline]
    pub fn ue(&mut self, v: u32) {
        let x = u64::from(v) + 1;
        let len = 64 - x.leading_zeros(); // bits in x
        let zeros = len - 1;
        // zeros leading zero bits, then x in `len` bits
        self.put(0, zeros.min(32));
        if len > 32 {
            self.put((x >> 32) as u32, len - 32);
            self.put(x as u32, 32);
        } else {
            self.put(x as u32, len);
        }
    }

    /// Signed Exp-Golomb, se(v).
    #[inline]
    pub fn se(&mut self, v: i32) {
        let k = if v > 0 { (v as u32) * 2 - 1 } else { v.unsigned_abs() * 2 };
        self.ue(k);
    }

    /// Number of bits written so far.
    #[cfg(test)]
    pub fn bit_len(&self) -> usize {
        self.bytes.len() * 8 + self.nacc as usize
    }

    /// rbsp_trailing_bits(): a one bit, then zeros to the byte boundary.
    pub fn trailing(&mut self) {
        self.put(1, 1);
        if self.nacc > 0 {
            let pad = 8 - self.nacc;
            self.put(0, pad);
        }
    }

    /// The bytes written; the writer must be byte aligned (call `trailing` first).
    pub fn into_bytes(self) -> Vec<u8> {
        debug_assert_eq!(self.nacc, 0);
        self.bytes
    }
}

/// Number of bits `ue(v)` takes.
pub fn ue_len(v: u32) -> u32 {
    let x = u64::from(v) + 1;
    2 * (63 - x.leading_zeros()) + 1
}

/// Number of bits `se(v)` takes.
pub fn se_len(v: i32) -> u32 {
    let k = if v > 0 { (v as u32) * 2 - 1 } else { v.unsigned_abs() * 2 };
    ue_len(k)
}

/// A NAL unit: header byte plus the RBSP with emulation prevention bytes inserted (no start code,
/// no length prefix).
pub fn nal(ref_idc: u8, unit_type: u8, rbsp: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rbsp.len() + rbsp.len() / 64 + 2);
    out.push(((ref_idc & 3) << 5) | (unit_type & 31));
    let mut zeros = 0u32;
    for &b in rbsp {
        if zeros >= 2 && b <= 3 {
            out.push(3);
            zeros = 0;
        }
        out.push(b);
        zeros = if b == 0 { zeros + 1 } else { 0 };
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn exp_golomb_codes_match_the_standard_table() {
        let mut w = BitWriter::new();
        for v in 0..8 {
            w.ue(v);
        }
        w.trailing();
        // 1 010 011 00100 00101 00110 00111 0001000 ... (ue 0..7), then the stop bit
        let bits: String = w.into_bytes().iter().map(|b| format!("{b:08b}")).collect();
        assert!(bits.starts_with("1010011001000010100110001110001000"), "{bits}");
    }

    #[test]
    fn signed_codes_alternate_positive_first() {
        let mut w = BitWriter::new();
        for v in [0, 1, -1, 2, -2] {
            w.se(v);
        }
        w.trailing();
        let bits: String = w.into_bytes().iter().map(|b| format!("{b:08b}")).collect();
        // se: 0->1, 1->010, -1->011, 2->00100, -2->00101
        assert!(bits.starts_with("10100110010000101"), "{bits}");
        assert_eq!(se_len(-2), 5);
        assert_eq!(ue_len(0), 1);
        assert_eq!(ue_len(7), 7);
    }

    #[test]
    fn lengths_agree_with_what_is_written() {
        for v in [0u32, 1, 2, 3, 100, 65_535, 1_000_000] {
            let mut w = BitWriter::new();
            w.ue(v);
            assert_eq!(w.bit_len() as u32, ue_len(v), "{v}");
        }
    }

    #[test]
    fn emulation_prevention_escapes_zero_runs() {
        let n = nal(3, 5, &[0, 0, 1, 0, 0, 0, 0, 3, 0, 0]);
        assert_eq!(n, vec![0x65, 0, 0, 3, 1, 0, 0, 3, 0, 0, 3, 3, 0, 0]);
    }
}
