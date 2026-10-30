//! MSB-first bit reader over untrusted bytes. Reading past the end yields zero bits and moves the
//! position past `total()`, which callers test with `overrun()`; nothing here can panic.

pub struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Bits { data, pos: 0 }
    }

    /// Bits consumed so far (may exceed `total()` after an overrun).
    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn total(&self) -> usize {
        self.data.len().saturating_mul(8)
    }

    pub fn left(&self) -> usize {
        self.total().saturating_sub(self.pos)
    }

    pub fn overrun(&self) -> bool {
        self.pos > self.total()
    }

    pub fn seek(&mut self, pos: usize) {
        self.pos = pos;
    }

    /// The next `n` (at most 32) bits without consuming them; bits past the end read as zero.
    pub fn peek(&self, n: u32) -> u32 {
        debug_assert!(n <= 32);
        if n == 0 {
            return 0;
        }
        let byte = self.pos >> 3;
        let shift = (self.pos & 7) as u32;
        let mut buf = [0u8; 8];
        if let Some(src) = self.data.get(byte..) {
            let take = src.len().min(8);
            if let (Some(d), Some(s)) = (buf.get_mut(..take), src.get(..take)) {
                d.copy_from_slice(s);
            }
        }
        let v = u64::from_be_bytes(buf) << shift;
        (v >> (64 - n)) as u32
    }

    pub fn skip(&mut self, n: u32) {
        self.pos = self.pos.saturating_add(n as usize);
    }

    pub fn get(&mut self, n: u32) -> u32 {
        let v = self.peek(n);
        self.skip(n);
        v
    }

    pub fn bit(&mut self) -> bool {
        self.get(1) != 0
    }

    /// Skips to the next byte boundary.
    pub fn align(&mut self) {
        self.pos = (self.pos.saturating_add(7)) & !7;
    }

    /// The signed value of an `n`-bit "xbits" field: the top bit set means positive.
    pub fn xbits(&mut self, n: u32) -> i32 {
        if n == 0 {
            return 0;
        }
        let v = self.get(n) as i32;
        if v >> (n - 1) == 0 { v - (1 << n) + 1 } else { v }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    #[test]
    fn reads_across_bytes_and_past_the_end_as_zeros() {
        let mut b = Bits::new(&[0b1010_1100, 0b0101_0011]);
        assert_eq!(b.get(3), 0b101);
        assert_eq!(b.get(7), 0b0110001);
        assert_eq!(b.peek(32), 0b01_0011 << 26);
        assert_eq!(b.left(), 6);
        b.skip(10);
        assert!(b.overrun());
        assert_eq!(b.get(8), 0);
    }

    #[test]
    fn xbits_is_sign_extended_the_way_dc_levels_are() {
        // size 3: 100..111 positive, 000..011 negative (-7..-4)
        assert_eq!(Bits::new(&[0b1000_0000]).xbits(3), 4);
        assert_eq!(Bits::new(&[0b1110_0000]).xbits(3), 7);
        assert_eq!(Bits::new(&[0b0000_0000]).xbits(3), -7);
        assert_eq!(Bits::new(&[0b0110_0000]).xbits(3), -4);
        assert_eq!(Bits::new(&[0]).xbits(0), 0);
    }

    #[test]
    fn align_moves_to_the_next_byte() {
        let mut b = Bits::new(&[0xFF, 0x0F]);
        b.skip(3);
        b.align();
        assert_eq!(b.pos(), 8);
        b.align();
        assert_eq!(b.pos(), 8);
        assert_eq!(b.get(8), 0x0F);
    }
}
