//! A QR code encoder (ISO/IEC 18004), only as large as the one place that needs it: the two-factor
//! setup link (`totp::qr_rows`). Byte mode, error correction level M, any version from 1 to 40.
//! The link carries a secret, so it is drawn here and never handed to a service.

/// Error correction codewords per block at level M, by version from 1.
const EC_PER_BLOCK: [u8; 40] = [
    10, 16, 26, 18, 24, 16, 18, 22, 22, 26, 30, 22, 22, 24, 24, 28, 28, 26, 26, 26, 26, 28, 28, 28, 28, 28, 28, 28, 28,
    28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28,
];
/// Error correction blocks at level M, by version from 1.
const BLOCKS: [u8; 40] = [
    1, 1, 1, 2, 2, 4, 4, 4, 5, 5, 5, 8, 9, 9, 10, 10, 11, 13, 14, 16, 17, 17, 18, 20, 21, 23, 25, 26, 28, 29, 31, 33,
    35, 37, 38, 40, 43, 45, 47, 49,
];
/// Versions up to this one count their bytes in 8 bits, later ones in 16.
const LAST_SHORT_COUNT: usize = 9;

/// The symbol of the smallest version that holds `data`, row by row, `true` for a dark module and
/// without the quiet zone. `None` when no version holds it (more than 2,331 bytes).
pub fn encode(data: &[u8]) -> Option<Vec<Vec<bool>>> {
    let layout = (1..=40).map(Layout::of).find(|l| data.len() + l.header_len() <= l.data_len())?;
    let (grid, _) = symbol(&layout, data);
    Some(grid.dark.chunks(grid.size).map(<[bool]>::to_vec).collect())
}

/// The finished symbol and the mask it was given: the one with the lowest penalty.
fn symbol(layout: &Layout, data: &[u8]) -> (Grid, u8) {
    let mut plain = Grid::with_patterns(layout.version);
    plain.place(&layout.interleave(&layout.data_codewords(data)));
    let mut best = plain.masked(0);
    let (mut best_mask, mut lowest) = (0, best.penalty());
    for mask in 1..8 {
        let grid = plain.masked(mask);
        let penalty = grid.penalty();
        if penalty < lowest {
            (best, best_mask, lowest) = (grid, mask, penalty);
        }
    }
    (best, best_mask)
}

/// How a version divides its codewords.
struct Layout {
    version: usize,
    /// All codewords, data and error correction.
    codewords: usize,
    blocks: usize,
    ec_per_block: usize,
}

impl Layout {
    fn of(version: usize) -> Self {
        // The modules left once the fixed patterns, the format and the version information are off.
        let mut modules = (16 * version + 128) * version + 64;
        if version >= 2 {
            let centres = version / 7 + 2;
            modules -= (25 * centres - 10) * centres - 55;
        }
        if version >= 7 {
            modules -= 36;
        }
        Self {
            version,
            codewords: modules / 8,
            blocks: usize::from(BLOCKS[version - 1]),
            ec_per_block: usize::from(EC_PER_BLOCK[version - 1]),
        }
    }

    fn data_len(&self) -> usize {
        self.codewords - self.blocks * self.ec_per_block
    }

    /// The bytes that the mode, the count and the terminator take: 4 + 8 or 16 + 4 bits.
    fn header_len(&self) -> usize {
        if self.version <= LAST_SHORT_COUNT { 2 } else { 3 }
    }

    /// Mode, count, `data`, terminator and padding. The mode is half a byte, so everything after it
    /// lies across two codewords.
    fn data_codewords(&self, data: &[u8]) -> Vec<u8> {
        let count = (data.len() as u16).to_be_bytes();
        let count = if self.header_len() == 2 { &count[1..] } else { &count[..] };
        let mut out = Vec::with_capacity(self.data_len());
        let mut half = 0b0100;
        for byte in count.iter().chain(data) {
            out.push(half << 4 | byte >> 4);
            half = byte & 0x0f;
        }
        out.push(half << 4);
        let padding = self.data_len() - out.len();
        out.extend([0xec, 0x11].iter().cycle().take(padding));
        out
    }

    /// Splits the data into blocks, adds each block's error correction and deals them out in turn.
    /// The last blocks hold one data codeword more than the first ones.
    fn interleave(&self, data: &[u8]) -> Vec<u8> {
        let divisor = rs_divisor(self.ec_per_block);
        let short = data.len() / self.blocks;
        let long_blocks = data.len() % self.blocks;
        let (head, tail) = data.split_at((self.blocks - long_blocks) * short);
        let blocks: Vec<&[u8]> = head.chunks(short).chain(tail.chunks(short + 1)).collect();
        let ec: Vec<Vec<u8>> = blocks.iter().map(|b| rs_remainder(b, &divisor)).collect();
        let mut out = Vec::with_capacity(self.codewords);
        for i in 0..=short {
            out.extend(blocks.iter().filter_map(|b| b.get(i)));
        }
        for i in 0..self.ec_per_block {
            out.extend(ec.iter().map(|e| e[i]));
        }
        out
    }
}

/// Multiplication in GF(2^8) modulo x^8 + x^4 + x^3 + x^2 + 1.
fn gf_mul(a: u8, b: u8) -> u8 {
    (0..8).rev().fold(0, |z: u8, bit| (z << 1) ^ ((z >> 7) * 0x1d) ^ ((b >> bit & 1) * a))
}

/// The Reed-Solomon generator polynomial of `degree`, highest power first, without its leading 1.
fn rs_divisor(degree: usize) -> Vec<u8> {
    let mut out = vec![0; degree];
    out[degree - 1] = 1;
    let mut root = 1;
    for _ in 0..degree {
        for i in 0..degree {
            out[i] = gf_mul(out[i], root) ^ out.get(i + 1).copied().unwrap_or(0);
        }
        root = gf_mul(root, 2);
    }
    out
}

fn rs_remainder(data: &[u8], divisor: &[u8]) -> Vec<u8> {
    let mut out = vec![0; divisor.len()];
    for byte in data {
        let factor = byte ^ out[0];
        out.rotate_left(1);
        out[divisor.len() - 1] = 0;
        for (o, d) in out.iter_mut().zip(divisor) {
            *o ^= gf_mul(*d, factor);
        }
    }
    out
}

/// `value` followed by the remainder of its division by `generator`: the BCH codes of the format
/// (10 check bits) and version (12) information.
fn with_check_bits(value: u32, generator: u32, bits: u32) -> u32 {
    let rest = (0..bits).fold(value, |r, _| (r << 1) ^ ((r >> (bits - 1)) * generator));
    value << bits | rest
}

#[derive(Clone)]
struct Grid {
    size: usize,
    dark: Vec<bool>,
    /// Modules of the fixed patterns: they take no data and no mask.
    fixed: Vec<bool>,
}

impl Grid {
    /// The symbol without data. The format information is only reserved: it names the mask.
    fn with_patterns(version: usize) -> Self {
        let size = 4 * version + 17;
        let mut grid = Self { size, dark: vec![false; size * size], fixed: vec![false; size * size] };
        for i in 0..size {
            grid.fix(6, i, i % 2 == 0);
            grid.fix(i, 6, i % 2 == 0);
        }
        // Finder patterns with their separators, which end at the symbol's edge.
        for (cx, cy) in [(3, 3), (size - 4, 3), (3, size - 4)] {
            for y in cy.saturating_sub(4)..=(cy + 4).min(size - 1) {
                for x in cx.saturating_sub(4)..=(cx + 4).min(size - 1) {
                    let ring = x.abs_diff(cx).max(y.abs_diff(cy));
                    grid.fix(x, y, ring != 2 && ring != 4);
                }
            }
        }
        let centres = alignment_centres(version);
        let last = centres.len().saturating_sub(1);
        for (i, &cx) in centres.iter().enumerate() {
            for (j, &cy) in centres.iter().enumerate() {
                if [(0, 0), (0, last), (last, 0)].contains(&(i, j)) {
                    continue; // a finder pattern is there
                }
                for y in cy - 2..=cy + 2 {
                    for x in cx - 2..=cx + 2 {
                        grid.fix(x, y, x.abs_diff(cx).max(y.abs_diff(cy)) != 1);
                    }
                }
            }
        }
        if version >= 7 {
            let bits = with_check_bits(version as u32, 0x1f25, 12);
            for i in 0..18 {
                let (far, near) = (size - 11 + i % 3, i / 3);
                grid.fix(far, near, bits >> i & 1 == 1);
                grid.fix(near, far, bits >> i & 1 == 1);
            }
        }
        grid.format(0);
        grid
    }

    fn fix(&mut self, x: usize, y: usize, dark: bool) {
        self.dark[y * self.size + x] = dark;
        self.fixed[y * self.size + x] = true;
    }

    /// Both copies of the format information: level M (`00`) and the mask.
    fn format(&mut self, mask: u8) {
        let bits = with_check_bits(u32::from(mask), 0x537, 10) ^ 0x5412;
        let end = self.size - 1;
        for i in 0..15 {
            let dark = bits >> i & 1 == 1;
            match i {
                0..=5 => self.fix(8, i, dark),
                6 | 7 => self.fix(8, i + 1, dark),
                8 => self.fix(7, 8, dark),
                _ => self.fix(14 - i, 8, dark),
            }
            if i < 8 { self.fix(end - i, 8, dark) } else { self.fix(8, end - 14 + i, dark) }
        }
        self.fix(8, end - 7, true);
    }

    /// Fills in the codewords, two columns at a time from the right, up and down in turn. Modules
    /// left over at the end stay light.
    fn place(&mut self, codewords: &[u8]) {
        let mut bits = codewords.iter().flat_map(|c| (0..8).rev().map(move |i| c >> i & 1 == 1));
        // Column 6 is the timing pattern: the pairs left of it start at an odd column.
        let pairs = (7..self.size).rev().step_by(2).chain([5, 3, 1]);
        for (n, right) in pairs.enumerate() {
            for step in 0..self.size {
                let y = if n % 2 == 0 { self.size - 1 - step } else { step };
                for x in [right, right - 1] {
                    let at = y * self.size + x;
                    if !self.fixed[at] {
                        self.dark[at] = bits.next().unwrap_or(false);
                    }
                }
            }
        }
    }

    fn masked(&self, mask: u8) -> Self {
        let mut out = self.clone();
        for y in 0..self.size {
            for x in 0..self.size {
                let at = y * self.size + x;
                let flip = match mask {
                    0 => (x + y) % 2,
                    1 => y % 2,
                    2 => x % 3,
                    3 => (x + y) % 3,
                    4 => (x / 3 + y / 2) % 2,
                    5 => x * y % 2 + x * y % 3,
                    6 => (x * y % 2 + x * y % 3) % 2,
                    _ => ((x + y) % 2 + x * y % 3) % 2,
                } == 0;
                out.dark[at] ^= flip && !self.fixed[at];
            }
        }
        out.format(mask);
        out
    }

    /// How hard the symbol is to scan, by the standard's four rules.
    fn penalty(&self) -> usize {
        let size = self.size;
        let rows = (0..size).map(|y| self.line_penalty(y * size, 1)).sum::<usize>();
        let columns = (0..size).map(|x| self.line_penalty(x, size)).sum::<usize>();
        let mut squares = 0;
        for y in 1..size {
            for x in 1..size {
                let at = y * size + x;
                let one = self.dark[at];
                if self.dark[at - 1] == one && self.dark[at - size] == one && self.dark[at - size - 1] == one {
                    squares += 3;
                }
            }
        }
        // Ten for every full 5 % away from half dark.
        let dark = self.dark.iter().filter(|d| **d).count();
        let balance = (dark * 2).abs_diff(size * size) * 10 / (size * size) * 10;
        rows + columns + squares + balance
    }

    /// Runs of five or more alike, and anything that looks like a finder pattern beside a gap.
    fn line_penalty(&self, start: usize, step: usize) -> usize {
        let (mut penalty, mut run, mut window) = (0, 0, 0u16);
        let mut previous = None;
        for i in 0..self.size {
            let dark = self.dark[start + i * step];
            run = if previous == Some(dark) { run + 1 } else { 1 };
            previous = Some(dark);
            penalty += match run {
                5 => 3,
                6.. => 1,
                _ => 0,
            };
            window = (window << 1 | u16::from(dark)) & 0x7ff;
            if i >= 10 && matches!(window, 0b101_1101_0000 | 0b000_0101_1101) {
                penalty += 40;
            }
        }
        penalty
    }
}

/// The rows and columns alignment patterns are centred on.
fn alignment_centres(version: usize) -> Vec<usize> {
    if version == 1 {
        return Vec::new();
    }
    let count = version / 7 + 2;
    let step = (version * 8 + count * 3 + 5) / (count * 4 - 4) * 2;
    let last = 4 * version + 10;
    let mut out: Vec<usize> = (0..count - 1).map(|i| last - i * step).collect();
    out.push(6);
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use qrcode::bits::Bits;
    use qrcode::canvas::{Canvas, MaskPattern};
    use qrcode::types::{Color, EcLevel, Version};

    /// The same symbol by the `qrcode` crate, an independent implementation, under the given mask.
    fn oracle(version: usize, data: &[u8], mask: u8) -> Vec<bool> {
        let (version, level) = (Version::Normal(version as i16), EcLevel::M);
        let mut bits = Bits::new(version);
        bits.push_byte_data(data).unwrap();
        bits.push_terminator(level).unwrap();
        let (data, ec) = qrcode::ec::construct_codewords(&bits.into_bytes(), version, level).unwrap();
        let mut canvas = Canvas::new(version, level);
        canvas.draw_all_functional_patterns();
        canvas.draw_data(&data, &ec);
        canvas.apply_mask(match mask {
            0 => MaskPattern::Checkerboard,
            1 => MaskPattern::HorizontalLines,
            2 => MaskPattern::VerticalLines,
            3 => MaskPattern::DiagonalLines,
            4 => MaskPattern::LargeCheckerboard,
            5 => MaskPattern::Fields,
            6 => MaskPattern::Diamonds,
            _ => MaskPattern::Meadow,
        });
        canvas.into_colors().into_iter().map(|c| c == Color::Dark).collect()
    }

    fn noise(len: usize) -> Vec<u8> {
        (0..len as u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect()
    }

    #[test]
    fn every_version_and_mask_matches_an_independent_encoder() {
        for version in 1..=40 {
            let layout = Layout::of(version);
            let most = layout.data_len() - layout.header_len();
            for len in [0, 1, most / 2, most - 1, most] {
                let data = noise(len);
                let mut plain = Grid::with_patterns(version);
                plain.place(&layout.interleave(&layout.data_codewords(&data)));
                for mask in 0..8 {
                    assert!(plain.masked(mask).dark == oracle(version, &data, mask), "v{version}, {len}, mask {mask}");
                }
            }
        }
    }

    #[test]
    fn the_smallest_version_that_holds_the_data_is_used() {
        // Byte capacities at level M from the standard's table 7.
        for (len, version) in [(0, 1), (14, 1), (15, 2), (180, 9), (181, 10), (213, 10), (214, 11), (2331, 40)] {
            assert_eq!(encode(&noise(len)).unwrap().len(), 4 * version + 17, "{len} bytes");
        }
        assert!(encode(&noise(2332)).is_none());
    }

    #[test]
    fn the_mask_with_the_lowest_penalty_wins() {
        let layout = Layout::of(5);
        let data = noise(60);
        let (grid, mask) = symbol(&layout, &data);
        let mut plain = Grid::with_patterns(5);
        plain.place(&layout.interleave(&layout.data_codewords(&data)));
        let penalties: Vec<usize> = (0..8).map(|m| plain.masked(m).penalty()).collect();
        assert_eq!(Some(&grid.penalty()), penalties.iter().min());
        assert_eq!(penalties[usize::from(mask)], grid.penalty());
    }

    #[test]
    fn each_penalty_rule_counts_what_the_standard_says() {
        let grid = |size: usize, dark: fn(usize, usize) -> bool| Grid {
            size,
            dark: (0..size * size).map(|i| dark(i % size, i / size)).collect(),
            fixed: vec![false; size * size],
        };
        // A checkerboard has no runs, no squares, no finder lookalike and is half dark.
        assert_eq!(grid(22, |x, y| (x + y) % 2 == 0).penalty(), 0);
        // All light: 2 × 6 lines of 6 (3 + 1), 25 squares of 3, and 50 % off balance.
        assert_eq!(grid(6, |_, _| false).penalty(), 12 * 4 + 25 * 3 + 100);
        // Finder lookalikes, with the gap on either side of them.
        for line in ["10111010000", "00001011101"] {
            let dark: Vec<bool> = line.bytes().map(|b| b == b'1').collect();
            assert_eq!(Grid { size: 11, fixed: vec![false; 11], dark }.line_penalty(0, 1), 40, "{line}");
        }
    }
}
