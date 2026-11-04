//! A small FLAC encoder for decoded film sound (docs/specs/streaming.md §21): 16-bit samples, fixed
//! predictors and partitioned Rice codes, mid/side for stereo. Every frame stands alone, which is
//! what a fragment of fMP4 needs, and FLAC is lossless, so nothing is lost twice.
#![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)] // sample arithmetic on lengths checked at the entry

/// Samples per frame of AC-3: one syncframe.
pub const BLOCK: usize = 1536;
/// Frame lengths this encoder makes: an AC-3 syncframe, an MPEG audio frame of either kind (layer III:
/// 1152 samples for MPEG-1, 576 for MPEG-2 and 2.5), the 1, 2, 3 and 6 blocks of an E-AC-3 syncframe
/// (256, 512, 768 and 1536) and the 512 to 4096 samples of a DTS core frame.
pub const BLOCKS: [usize; 9] = [256, 512, 576, 768, 1024, 1152, BLOCK, 2048, 4096];
const BITS: u32 = 16;
/// Partition orders tried; every length in [`BLOCKS`] divides by 16.
const MAX_PARTITION_ORDER: u32 = 4;
/// The largest Rice parameter of method 0 (15 is the escape code).
const MAX_RICE: u32 = 14;

/// Writes bits most significant first.
#[derive(Default)]
pub(crate) struct BitWriter {
    out: Vec<u8>,
    acc: u64,
    fill: u32,
}

impl BitWriter {
    pub(crate) fn put(&mut self, value: u64, bits: u32) {
        debug_assert!(bits <= 32);
        self.acc = (self.acc << bits) | (value & ((1u64 << bits) - 1));
        self.fill += bits;
        while self.fill >= 8 {
            self.fill -= 8;
            self.out.push((self.acc >> self.fill) as u8);
        }
        self.acc &= (1u64 << self.fill) - 1;
    }

    pub(crate) fn align(&mut self) {
        if self.fill > 0 {
            self.put(0, 8 - self.fill);
        }
    }

    #[cfg(test)]
    pub(crate) fn bit_len(&self) -> usize {
        self.out.len() * 8 + self.fill as usize
    }

    pub(crate) fn into_bytes(mut self) -> Vec<u8> {
        self.align();
        self.out
    }

    fn unary(&mut self, mut zeros: u32) {
        while zeros >= 32 {
            self.put(0, 32);
            zeros -= 32;
        }
        self.put(1, zeros + 1);
    }
}

fn crc8(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in data {
        crc ^= b;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 { (crc << 1) ^ 0x07 } else { crc << 1 };
        }
    }
    crc
}

fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &b in data {
        crc ^= u16::from(b) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x8005 } else { crc << 1 };
        }
    }
    crc
}

/// A number in FLAC's extended UTF-8 coding (up to 36 bits).
fn utf8_number(out: &mut Vec<u8>, v: u64) {
    if v < 0x80 {
        out.push(v as u8);
        return;
    }
    let bits = u64::BITS - v.leading_zeros();
    let extra = [11, 16, 21, 26, 31].iter().position(|&most| bits <= most).map_or(6, |p| p + 1);
    let mark = if extra == 6 { 0xFEu8 } else { !(0xFFu8 >> (extra + 1)) };
    out.push(mark | (v >> (6 * extra)) as u8);
    for i in (0..extra).rev() {
        out.push(0x80 | ((v >> (6 * i)) & 0x3F) as u8);
    }
}

fn residual(s: &[i32], order: usize) -> Vec<i32> {
    let mut r: Vec<i32> = s.to_vec();
    for _ in 0..order {
        for i in (1..r.len()).rev() {
            r[i] -= r[i - 1];
        }
    }
    r.split_off(order)
}

fn zigzag(v: i32) -> u32 {
    ((v << 1) ^ (v >> 31)) as u32
}

/// The cheapest parameter for a partition, and its bits.
fn rice_of(values: &[u32]) -> (u32, u64) {
    let sum: u64 = values.iter().map(|&v| u64::from(v)).sum();
    let n = values.len().max(1) as u64;
    let guess = (sum / n).checked_ilog2().unwrap_or(0).min(MAX_RICE);
    let cost = |k: u32| sum_of_shifted(values, k) + n * u64::from(k + 1);
    (guess.saturating_sub(1)..=(guess + 1).min(MAX_RICE))
        .map(|k| (k, cost(k)))
        .min_by_key(|&(_, c)| c)
        .unwrap_or((guess, cost(guess)))
}

fn sum_of_shifted(values: &[u32], k: u32) -> u64 {
    values.iter().map(|&v| u64::from(v >> k)).sum()
}

/// One way to write a channel.
enum Coded {
    Constant(i32),
    Fixed { order: usize, partition_order: u32, params: Vec<u32>, values: Vec<u32> },
}

struct Subframe {
    coded: Coded,
    bits: u64,
    bps: u32,
    warmup: Vec<i32>,
    /// Samples in the frame.
    block: usize,
}

/// The partitions of `values` in a frame of `block` samples: the first is shorter by the
/// predictor's order.
fn partitions(values: &[u32], block: usize, order: usize, po: u32) -> impl Iterator<Item = &[u32]> {
    let size = block >> po;
    let first = size - order;
    std::iter::once(&values[..first]).chain(values[first..].chunks(size))
}

fn subframe(s: &[i32], bps: u32) -> Subframe {
    if s.iter().all(|&v| v == s[0]) {
        return Subframe {
            coded: Coded::Constant(s[0]),
            bits: 8 + u64::from(bps),
            bps,
            warmup: Vec::new(),
            block: s.len(),
        };
    }
    // The predictor with the smallest residual; the Rice partitions then only refine.
    let (order, r) = (0..=4usize)
        .map(|o| (o, residual(s, o)))
        .min_by_key(|(_, r)| r.iter().map(|v| u64::from(v.unsigned_abs())).sum::<u64>())
        .unwrap_or_else(|| (0, s.to_vec()));
    let values: Vec<u32> = r.iter().map(|&v| zigzag(v)).collect();
    let mut best: Option<(u64, u32, Vec<u32>)> = None;
    for po in 0..=MAX_PARTITION_ORDER {
        let mut bits = 6u64;
        let mut params = Vec::with_capacity(1 << po);
        for part in partitions(&values, s.len(), order, po) {
            let (k, cost) = rice_of(part);
            bits += 4 + cost;
            params.push(k);
        }
        if best.as_ref().is_none_or(|b| bits < b.0) {
            best = Some((bits, po, params));
        }
    }
    let (rice_bits, partition_order, params) = best.unwrap_or((0, 0, vec![0]));
    Subframe {
        coded: Coded::Fixed { order, partition_order, params, values },
        bits: 8 + order as u64 * u64::from(bps) + rice_bits,
        bps,
        warmup: s[..order].to_vec(),
        block: s.len(),
    }
}

fn write_subframe(w: &mut BitWriter, f: &Subframe) {
    w.put(0, 1);
    match &f.coded {
        Coded::Constant(v) => {
            w.put(0, 7);
            w.put(u64::from(*v as u32), f.bps);
        }
        Coded::Fixed { order, partition_order, params, values } => {
            w.put(0b001000 | *order as u64, 6);
            w.put(0, 1);
            for &v in &f.warmup {
                w.put(u64::from(v as u32), f.bps);
            }
            w.put(0, 2); // method 0: 4-bit parameters
            w.put(u64::from(*partition_order), 4);
            for (part, &k) in partitions(values, f.block, *order, *partition_order).zip(params) {
                w.put(u64::from(k), 4);
                for &v in part {
                    w.unary(v >> k);
                    if k > 0 {
                        w.put(u64::from(v), k);
                    }
                }
            }
        }
    }
}

/// The sample rate code of a frame header, for the rates of AC-3 and of MPEG audio (11.025 and
/// 12 kHz have no short code and are not made).
fn rate_code(rate: u32) -> Option<u8> {
    match rate {
        8_000 => Some(0b0100),
        16_000 => Some(0b0101),
        22_050 => Some(0b0110),
        24_000 => Some(0b0111),
        32_000 => Some(0b1000),
        44_100 => Some(0b1001),
        48_000 => Some(0b1010),
        _ => None,
    }
}

/// Whether frames at this rate can be made.
pub fn supports_rate(rate: u32) -> bool {
    rate_code(rate).is_some()
}

/// `STREAMINFO` for frames of `block` samples (one of [`BLOCKS`]); sizes and the MD5 stay
/// "unknown", as for a live stream.
pub fn stream_info(rate: u32, channels: u32, block: usize) -> [u8; 34] {
    let mut w = BitWriter::default();
    w.put(block as u64, 16);
    w.put(block as u64, 16);
    w.put(0, 24);
    w.put(0, 24);
    w.put(u64::from(rate), 20);
    w.put(u64::from(channels.saturating_sub(1)), 3);
    w.put(u64::from(BITS - 1), 5);
    w.put(0, 32); // the top of the 36-bit sample count
    w.put(0, 4);
    let mut out = [0u8; 34];
    out[..18].copy_from_slice(&w.into_bytes());
    out
}

/// One FLAC frame with one of [`BLOCKS`] samples per channel (the same for every channel).
/// `number` counts frames from the start of the stream. `None` for a shape this encoder does not
/// make.
pub fn encode_frame(number: u64, rate: u32, channels: &[Vec<i32>]) -> Option<Vec<u8>> {
    let rate_bits = rate_code(rate)?;
    let block = channels.first()?.len();
    if !(1..=8).contains(&channels.len()) || !BLOCKS.contains(&block) || channels.iter().any(|c| c.len() != block) {
        return None;
    }
    let (assignment, subframes): (u8, Vec<Subframe>) = if let [l, r] = channels {
        let side: Vec<i32> = l.iter().zip(r).map(|(a, b)| a - b).collect();
        let mid: Vec<i32> = l.iter().zip(r).map(|(a, b)| (a + b) >> 1).collect();
        let (left, right) = (subframe(l, BITS), subframe(r, BITS));
        let (s, m) = (subframe(&side, BITS + 1), subframe(&mid, BITS));
        let best = [left.bits + right.bits, left.bits + s.bits, s.bits + right.bits, m.bits + s.bits]
            .iter()
            .enumerate()
            .min_by_key(|&(_, b)| *b)
            .map_or(0, |(i, _)| i);
        match best {
            0 => (1, vec![left, right]),
            1 => (8, vec![left, s]),
            2 => (9, vec![s, right]),
            _ => (10, vec![m, s]),
        }
    } else {
        ((channels.len() - 1) as u8, channels.iter().map(|c| subframe(c, BITS)).collect())
    };

    // Sync, fixed block size; block size from the end of the header (16 bits), 16 bits per sample.
    let mut head = vec![0xFF, 0xF8, 0b0111_0000 | rate_bits, (assignment << 4) | (0b100 << 1)];
    utf8_number(&mut head, number);
    head.extend_from_slice(&(block as u16 - 1).to_be_bytes());
    head.push(crc8(&head));

    let mut w = BitWriter::default();
    for s in &subframes {
        write_subframe(&mut w, s);
    }
    let mut out = head;
    out.extend(w.into_bytes());
    let crc = crc16(&out);
    out.extend_from_slice(&crc.to_be_bytes());
    Some(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    struct Reader<'a>(&'a [u8], usize);

    impl Reader<'_> {
        fn bit(&mut self) -> u64 {
            let b = (self.0[self.1 / 8] >> (7 - self.1 % 8)) & 1;
            self.1 += 1;
            u64::from(b)
        }
        fn get(&mut self, n: u32) -> u64 {
            (0..n).fold(0, |a, _| (a << 1) | self.bit())
        }
        fn signed(&mut self, n: u32) -> i32 {
            let v = self.get(n) as i64;
            (if v >= 1 << (n - 1) { v - (1 << n) } else { v }) as i32
        }
    }

    /// A reader for what the encoder writes, kept apart from it: the channels of one frame.
    fn decode(frame: &[u8], block: usize) -> Vec<Vec<i32>> {
        assert_eq!(&frame[..2], &[0xFF, 0xF8]);
        assert_eq!(crc16(frame), 0, "the frame's CRC-16");
        let assignment = frame[3] >> 4;
        let mut at = 4;
        while frame[at] & 0xC0 == 0x80 || at == 4 {
            at += 1;
        }
        assert_eq!(usize::from(u16::from_be_bytes([frame[at], frame[at + 1]])) + 1, block);
        at += 2;
        assert_eq!(crc8(&frame[..at]), frame[at], "the header's CRC-8");
        let mut r = Reader(frame, (at + 1) * 8);
        let count = if assignment >= 8 { 2 } else { usize::from(assignment) + 1 };
        let mut out: Vec<Vec<i32>> = Vec::new();
        for c in 0..count {
            let side = (assignment == 8 && c == 1) || (assignment == 9 && c == 0) || (assignment == 10 && c == 1);
            let bps = if side { 17 } else { 16 };
            assert_eq!(r.get(1), 0);
            let kind = r.get(6);
            assert_eq!(r.get(1), 0);
            if kind == 0 {
                out.push(vec![r.signed(bps); block]);
                continue;
            }
            assert_eq!(kind & 0b111000, 0b001000);
            let order = (kind & 7) as usize;
            let mut s: Vec<i64> = (0..order).map(|_| i64::from(r.signed(bps))).collect();
            assert_eq!(r.get(2), 0);
            let po = r.get(4) as u32;
            let mut res = Vec::new();
            for p in 0..1usize << po {
                let k = r.get(4) as u32;
                let n = (block >> po) - if p == 0 { order } else { 0 };
                for _ in 0..n {
                    let mut q = 0u64;
                    while r.bit() == 0 {
                        q += 1;
                    }
                    let u = (q << k) | r.get(k);
                    res.push(((u >> 1) as i64) ^ -((u & 1) as i64));
                }
            }
            for e in res {
                let i = s.len();
                let at = |d: usize| s[i - d];
                let p = match order {
                    0 => 0,
                    1 => at(1),
                    2 => 2 * at(1) - at(2),
                    3 => 3 * at(1) - 3 * at(2) + at(3),
                    _ => 4 * at(1) - 6 * at(2) + 4 * at(3) - at(4),
                };
                s.push(p + e);
            }
            out.push(s.into_iter().map(|v| v as i32).collect());
        }
        match assignment {
            8 => out[1] = out[0].iter().zip(&out[1]).map(|(l, s)| l - s).collect(),
            9 => out[0] = out[0].iter().zip(&out[1]).map(|(s, r)| s + r).collect(),
            10 => {
                let pairs: Vec<(i32, i32)> = out[0]
                    .iter()
                    .zip(&out[1])
                    .map(|(&m, &s)| {
                        let m2 = (m << 1) | (s & 1);
                        ((m2 + s) >> 1, (m2 - s) >> 1)
                    })
                    .collect();
                out[0] = pairs.iter().map(|p| p.0).collect();
                out[1] = pairs.iter().map(|p| p.1).collect();
            }
            _ => {}
        }
        out
    }

    fn noise(seed: u32, amp: i32) -> Vec<i32> {
        let mut x = seed.max(1);
        (0..BLOCK as i32)
            .map(|i| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                let tone = (f64::from(i) * 0.03).sin() * f64::from(amp);
                (tone as i32 + (x % 41) as i32 - 20).clamp(-32768, 32767)
            })
            .collect()
    }

    #[test]
    fn frames_read_back_exactly() {
        let extreme: Vec<i32> = (0..BLOCK).map(|i| if i % 2 == 0 { 32767 } else { -32768 }).collect();
        let cases: Vec<Vec<Vec<i32>>> = vec![
            vec![noise(1, 9000)],
            vec![noise(2, 20000), noise(3, 19000)],
            vec![noise(4, 8000), noise(4, 8000)],
            vec![vec![0; BLOCK], vec![0; BLOCK]],
            vec![extreme.clone(), extreme.iter().map(|v| -v - 1).collect()],
            vec![noise(5, 100), vec![7; BLOCK], noise(6, 30000)],
            (0..6).map(|c| noise(c + 10, 12000)).collect(),
        ];
        for (i, channels) in cases.iter().enumerate() {
            let frame = encode_frame(i as u64 * 70_000, 48_000, channels).unwrap();
            assert_eq!(&decode(&frame, BLOCK), channels, "case {i}");
        }
    }

    #[test]
    fn prediction_saves_space_on_a_tone() {
        let tone = noise(7, 15000);
        let frame = encode_frame(0, 48_000, std::slice::from_ref(&tone)).unwrap();
        assert!(frame.len() < BLOCK, "{} bytes", frame.len());
    }

    #[test]
    fn shapes_it_does_not_make_are_refused() {
        assert!(encode_frame(0, 96_000, &[vec![0; BLOCK]]).is_none());
        assert!(encode_frame(0, 48_000, &[vec![0; 10]]).is_none());
        assert!(encode_frame(0, 48_000, &[]).is_none());
    }

    #[test]
    fn mpeg_audio_lengths_and_rates_read_back_exactly() {
        for (block, rate) in
            [(1152usize, 44_100u32), (1152, 32_000), (576, 22_050), (576, 24_000), (576, 16_000), (576, 8_000)]
        {
            let tone = |seed: u32, amp: i32| noise(seed, amp).into_iter().cycle().take(block).collect::<Vec<i32>>();
            for channels in [vec![tone(1, 9000)], vec![tone(2, 20000), tone(3, 19000)]] {
                let frame = encode_frame(7, rate, &channels).unwrap();
                assert_eq!(decode(&frame, block), channels, "{block} samples at {rate}");
                assert_eq!(stream_info(rate, channels.len() as u32, block)[..2], (block as u16).to_be_bytes());
            }
        }
        for (block, rate) in
            [(256usize, 48_000u32), (512, 44_100), (768, 32_000), (1536, 24_000), (256, 16_000), (768, 22_050)]
        {
            let channels = vec![noise(9, 12000).into_iter().cycle().take(block).collect::<Vec<i32>>(); 2];
            let frame = encode_frame(3, rate, &channels).unwrap();
            assert_eq!(decode(&frame, block), channels, "{block} samples at {rate}");
        }
        assert!(supports_rate(22_050) && !supports_rate(11_025) && !supports_rate(12_000));
        assert!(encode_frame(0, 44_100, &[vec![0; 1000]]).is_none(), "only the lengths in BLOCKS");
    }

    #[test]
    fn stream_info_says_rate_and_channels() {
        let i = stream_info(48_000, 6, BLOCK);
        assert_eq!(&i[..4], &[0x06, 0x00, 0x06, 0x00]);
        let packed = u32::from_be_bytes([i[10], i[11], i[12], i[13]]);
        assert_eq!(packed >> 12, 48_000);
        assert_eq!((packed >> 9) & 7, 5, "channels - 1");
        assert_eq!((packed >> 4) & 31, 15, "bits - 1");
    }

    #[test]
    fn numbers_use_the_long_utf8_forms() {
        let mut out = Vec::new();
        utf8_number(&mut out, 0x7F);
        utf8_number(&mut out, 0x80);
        utf8_number(&mut out, 0xFFFF_FFFF);
        assert_eq!(&out[..3], &[0x7F, 0xC2, 0x80]);
        assert_eq!(out[3], 0xFE);
    }
}
