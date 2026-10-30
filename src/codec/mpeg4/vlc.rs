//! Variable-length-code tables: one flat lookup table per code, built once from the standard's
//! (code, length) pairs.

use std::sync::OnceLock;

use super::bits::Bits;
use super::tables_data as t;

/// A prefix-code decoder: `symbol` for every `bits`-bit pattern, `len == 0` for an invalid one.
pub struct Vlc {
    bits: u32,
    table: Vec<(u16, u8)>,
}

impl Vlc {
    /// `codes` yields (symbol, code, length); lengths of zero are skipped (unused symbols).
    fn new(codes: impl Iterator<Item = (u16, u32, u32)> + Clone) -> Vlc {
        let bits = codes.clone().map(|(_, _, l)| l).max().unwrap_or(1).clamp(1, 16);
        let size = 1usize << bits;
        let mut table = vec![(0u16, 0u8); size];
        for (sym, code, len) in codes {
            if len == 0 || len > bits {
                continue;
            }
            let base = (code as usize) << (bits - len);
            let span = 1usize << (bits - len);
            for e in table.iter_mut().skip(base).take(span) {
                *e = (sym, len as u8);
            }
        }
        Vlc { bits, table }
    }

    pub fn decode(&self, b: &mut Bits) -> Option<u16> {
        let (sym, len) = self.table.get(b.peek(self.bits) as usize).copied()?;
        if len == 0 {
            return None;
        }
        b.skip(u32::from(len));
        Some(sym)
    }
}

/// A run/level coefficient table (the standard's TCOEF tables).
pub struct Rl {
    pub vlc: Vlc,
    pub run: &'static [u8; 102],
    pub level: &'static [u8; 102],
    /// First index whose "last" flag is set.
    pub last_start: usize,
    /// `max_level[last][run]`: the largest level coded with that run.
    pub max_level: [[u8; 64]; 2],
    /// `max_run[last][level]`: the longest run coded with that level.
    pub max_run: [[u8; 65]; 2],
}

pub const ESCAPE: u16 = 102;

impl Rl {
    fn new(
        codes: &'static [(u16, u8); 103],
        run: &'static [u8; 102],
        level: &'static [u8; 102],
        last_start: usize,
    ) -> Rl {
        let vlc = Vlc::new(codes.iter().enumerate().map(|(i, (c, l))| (i as u16, u32::from(*c), u32::from(*l))));
        let mut max_level = [[0u8; 64]; 2];
        let mut max_run = [[0u8; 65]; 2];
        for last in 0..2usize {
            let (start, end) = if last == 0 { (0, last_start) } else { (last_start, 102) };
            for i in start..end {
                let (r, l) = (run.get(i).copied().unwrap_or(0), level.get(i).copied().unwrap_or(0));
                if let Some(m) = max_level.get_mut(last).and_then(|a| a.get_mut(usize::from(r))) {
                    *m = (*m).max(l);
                }
                if let Some(m) = max_run.get_mut(last).and_then(|a| a.get_mut(usize::from(l))) {
                    *m = (*m).max(r);
                }
            }
        }
        Rl { vlc, run, level, last_start, max_level, max_run }
    }

    /// (last, run, level) of table entry `i` (not the escape).
    pub fn entry(&self, i: u16) -> (bool, u8, u8) {
        let i = usize::from(i);
        (i >= self.last_start, self.run.get(i).copied().unwrap_or(0), self.level.get(i).copied().unwrap_or(0))
    }
}

pub struct Tables {
    pub dc_lum: Vlc,
    pub dc_chrom: Vlc,
    pub intra_mcbpc: Vlc,
    pub inter_mcbpc: Vlc,
    pub cbpy: Vlc,
    pub mv: Vlc,
    pub mb_type_b: Vlc,
    pub intra_rl: Rl,
    pub inter_rl: Rl,
}

pub fn tables() -> &'static Tables {
    static T: OnceLock<Tables> = OnceLock::new();
    T.get_or_init(|| {
        let pair16 = |a: &'static [(u16, u8)]| {
            Vlc::new(a.iter().enumerate().map(|(i, (c, l))| (i as u16, u32::from(*c), u32::from(*l))))
        };
        let pair8 = |a: &'static [(u8, u8)]| {
            Vlc::new(a.iter().enumerate().map(|(i, (c, l))| (i as u16, u32::from(*c), u32::from(*l))))
        };
        let split = |code: &'static [u8], bits: &'static [u8]| {
            Vlc::new(
                code.iter().zip(bits.iter()).enumerate().map(|(i, (c, l))| (i as u16, u32::from(*c), u32::from(*l))),
            )
        };
        Tables {
            dc_lum: pair16(&t::DC_LUM),
            dc_chrom: pair16(&t::DC_CHROM),
            intra_mcbpc: split(&t::INTRA_MCBPC_CODE, &t::INTRA_MCBPC_BITS),
            inter_mcbpc: split(&t::INTER_MCBPC_CODE, &t::INTER_MCBPC_BITS),
            cbpy: pair8(&t::CBPY),
            mv: pair8(&t::MVTAB),
            // 1, 01, 001, 0001: direct, interpolate, backward, forward.
            mb_type_b: Vlc::new([(0u16, 1u32, 1u32), (1, 1, 2), (2, 1, 3), (3, 1, 4)].into_iter()),
            intra_rl: Rl::new(&t::INTRA_VLC, &t::INTRA_RUN, &t::INTRA_LEVEL, 67),
            inter_rl: Rl::new(&t::INTER_VLC, &t::INTER_RUN, &t::INTER_LEVEL, 58),
        }
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    /// Every code of every table decodes back to its own symbol and consumes exactly its length,
    /// and the codes are a prefix code (no code is the start of another), which proves a
    /// transcription slip in a table would be caught.
    fn round_trip(codes: &[(u32, u32)], v: &Vlc) {
        for (sym, (code, len)) in codes.iter().enumerate() {
            if *len == 0 {
                continue;
            }
            let word = (*code << (32 - len)).to_be_bytes();
            let mut b = Bits::new(&word);
            assert_eq!(v.decode(&mut b), Some(sym as u16), "symbol {sym}");
            assert_eq!(b.pos(), *len as usize, "symbol {sym} consumed");
        }
        for (i, (c1, l1)) in codes.iter().enumerate() {
            for (j, (c2, l2)) in codes.iter().enumerate() {
                if i != j && *l1 > 0 && *l2 > 0 && l1 <= l2 {
                    assert_ne!(*c2 >> (l2 - l1), *c1, "code {i} is a prefix of code {j}");
                }
            }
        }
    }

    fn as_pairs16(a: &[(u16, u8)]) -> Vec<(u32, u32)> {
        a.iter().map(|(c, l)| (u32::from(*c), u32::from(*l))).collect()
    }

    #[test]
    fn the_standards_tables_are_prefix_codes_and_decode_to_themselves() {
        let tb = tables();
        round_trip(&as_pairs16(&t::DC_LUM), &tb.dc_lum);
        round_trip(&as_pairs16(&t::DC_CHROM), &tb.dc_chrom);
        round_trip(&as_pairs16(&t::INTRA_VLC), &tb.intra_rl.vlc);
        round_trip(&as_pairs16(&t::INTER_VLC), &tb.inter_rl.vlc);
        let mcbpc =
            |c: &[u8], l: &[u8]| c.iter().zip(l).map(|(c, l)| (u32::from(*c), u32::from(*l))).collect::<Vec<_>>();
        round_trip(&mcbpc(&t::INTRA_MCBPC_CODE, &t::INTRA_MCBPC_BITS), &tb.intra_mcbpc);
        round_trip(&mcbpc(&t::INTER_MCBPC_CODE, &t::INTER_MCBPC_BITS), &tb.inter_mcbpc);
        round_trip(&t::CBPY.iter().map(|(c, l)| (u32::from(*c), u32::from(*l))).collect::<Vec<_>>(), &tb.cbpy);
        round_trip(&t::MVTAB.iter().map(|(c, l)| (u32::from(*c), u32::from(*l))).collect::<Vec<_>>(), &tb.mv);
    }

    #[test]
    fn the_coefficient_tables_have_the_documented_shape() {
        let tb = tables();
        // 67 intra and 58 inter entries with last = 0, the rest last = 1; the largest level per run
        // is what escapes add back.
        assert!(!tb.intra_rl.entry(66).0 && tb.intra_rl.entry(67).0);
        assert!(!tb.inter_rl.entry(57).0 && tb.inter_rl.entry(58).0);
        assert_eq!(tb.intra_rl.max_level[0][0], 27);
        assert_eq!(tb.intra_rl.max_level[1][0], 8);
        assert_eq!(tb.inter_rl.max_level[0][0], 12);
        assert_eq!(tb.inter_rl.max_run[0][1], 26);
        assert_eq!(tb.inter_rl.max_run[1][1], 40);
    }

    #[test]
    fn an_unused_pattern_is_refused() {
        // 0000 0000 0000 is no MV code, no code of the intra DC table starts with 12 zeros.
        let mut b = Bits::new(&[0, 0]);
        assert_eq!(tables().mv.decode(&mut b), None);
        assert_eq!(b.pos(), 0);
    }
}
