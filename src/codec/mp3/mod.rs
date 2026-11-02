//! An MPEG audio layer III ("MP3") decoder after ISO/IEC 11172-3 and 13818-3 (MPEG-1, MPEG-2 and
//! MPEG-2.5 sample rates), for browsers that cannot decode MP3 in a fragmented MP4: the frames of a
//! fragment are decoded here and written as FLAC (docs/specs/streaming.md §23).
//!
//! The bit stream is untrusted. Every length and index that comes from it is checked before it is
//! used; a frame that cannot be decoded is an error, and the caller makes silence of it.
//!
//! The decoder is the textbook one, written for clarity: the transforms are the defining sums
//! (a few hundred thousand multiplications per frame), not fast algorithms. Intermediate values
//! are `f32`, as in every other decoder.
#![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects, clippy::needless_range_loop)] // sample arithmetic on fixed sizes; stream-driven indices are checked where they are read

mod tables;

use std::f64::consts::PI;
use std::sync::LazyLock;

use tables::{HUFFMAN_TABLES, SCALE_FACTOR_BAND_INDICES, SYNTH_DTBL};

/// Samples per channel in an MPEG-1 frame; MPEG-2 and 2.5 have half.
pub const FRAME_SAMPLES: usize = 1152;
/// The bit reservoir: how far back a frame's main data can start (ISO 11172-3, 9 bits).
const RESERVOIR: usize = 511;
/// Largest value a Huffman code can give: 15 plus 13 bits of escape.
const MAX_QUANT: usize = 15 + 8191;
const GRANULE: usize = 576;
const SHORT: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Mp3Error {
    #[error("no MPEG audio frame header here")]
    Header,
    #[error("not layer III")]
    Layer,
    #[error("free-format frames are not supported")]
    FreeFormat,
    #[error("the frame is cut short")]
    Truncated,
    #[error("the side information is invalid")]
    SideInfo,
    #[error("the bit reservoir lacks the bytes this frame refers back to")]
    Reservoir,
    #[error("the main data is invalid")]
    Corrupt,
    #[error("a mixed block at 8 kHz is not supported")]
    Unsupported,
}

/// What a frame header says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// MPEG-1 (two granules per frame); otherwise MPEG-2 or 2.5 (one).
    pub mpeg1: bool,
    pub sample_rate: u32,
    /// 1 or 2.
    pub channels: usize,
    /// Bytes of the frame, header included.
    pub frame_bytes: usize,
    /// Samples per channel: 1152, or 576.
    pub samples: usize,
    crc: bool,
    joint: bool,
    ms: bool,
    intensity: bool,
    /// Row of the band tables: rate index, plus 3 for MPEG-2 and 6 for MPEG-2.5.
    band_row: usize,
}

impl Header {
    fn granules(&self) -> usize {
        if self.mpeg1 { 2 } else { 1 }
    }

    /// Bytes of side information after the header (and the CRC).
    fn side_bytes(&self) -> usize {
        match (self.mpeg1, self.channels) {
            (true, 1) => 17,
            (true, _) => 32,
            (false, 1) => 9,
            (false, _) => 17,
        }
    }
}

/// The header at the start of `b`.
pub fn parse_header(b: &[u8]) -> Result<Header, Mp3Error> {
    let w = b.get(..4).ok_or(Mp3Error::Truncated)?;
    let h = u32::from_be_bytes([w[0], w[1], w[2], w[3]]);
    if h >> 21 != 0x7FF {
        return Err(Mp3Error::Header);
    }
    let (mpeg1, version_row, divisor) = match (h >> 19) & 3 {
        3 => (true, 0usize, 1u32),
        2 => (false, 3, 2),
        0 => (false, 6, 4),
        _ => return Err(Mp3Error::Header),
    };
    match (h >> 17) & 3 {
        1 => {}
        0 => return Err(Mp3Error::Header),
        _ => return Err(Mp3Error::Layer),
    }
    let crc = (h >> 16) & 1 == 0;
    let bitrate_index = ((h >> 12) & 15) as usize;
    let rate_index = ((h >> 10) & 3) as usize;
    if bitrate_index == 0 {
        return Err(Mp3Error::FreeFormat);
    }
    if bitrate_index == 15 || rate_index == 3 {
        return Err(Mp3Error::Header);
    }
    const KBPS1: [u32; 14] = [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
    const KBPS2: [u32; 14] = [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let kbps = if mpeg1 { KBPS1[bitrate_index - 1] } else { KBPS2[bitrate_index - 1] };
    let sample_rate = [44_100u32, 48_000, 32_000][rate_index] / divisor;
    let padding = (h >> 9) & 1;
    let coefficient = if mpeg1 { 144 } else { 72 };
    let frame_bytes = (coefficient * kbps * 1000 / sample_rate + padding) as usize;
    let mode = (h >> 6) & 3;
    let joint = mode == 1;
    Ok(Header {
        mpeg1,
        sample_rate,
        channels: if mode == 3 { 1 } else { 2 },
        frame_bytes,
        samples: if mpeg1 { FRAME_SAMPLES } else { FRAME_SAMPLES / 2 },
        crc,
        joint,
        ms: joint && (h >> 5) & 1 == 1,
        intensity: joint && (h >> 4) & 1 == 1,
        band_row: rate_index + version_row,
    })
}

/// What one decoded frame holds.
#[derive(Debug, Clone)]
pub struct Decoded {
    pub header: Header,
    /// Samples per channel in -1..1, `header.samples` of them.
    pub pcm: Vec<Vec<f32>>,
}

// ---- the bit stream ----------------------------------------------------------------------------

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Bits { data, pos: 0 }
    }

    fn bit(&mut self) -> Result<u32, Mp3Error> {
        let byte = *self.data.get(self.pos >> 3).ok_or(Mp3Error::Corrupt)?;
        let bit = (byte >> (7 - (self.pos & 7))) & 1;
        self.pos += 1;
        Ok(u32::from(bit))
    }

    fn read(&mut self, n: u32) -> Result<u32, Mp3Error> {
        let mut v = 0u32;
        for _ in 0..n {
            v = (v << 1) | self.bit()?;
        }
        Ok(v)
    }

    fn flag(&mut self) -> Result<bool, Mp3Error> {
        Ok(self.bit()? == 1)
    }
}

// ---- side information ----------------------------------------------------------------------------

/// One granule of one channel, as the side information describes it.
#[derive(Debug, Clone, Copy, Default)]
struct Granule {
    part23: usize,
    big_values: usize,
    global_gain: i32,
    scalefac_compress: usize,
    block_type: u8,
    mixed: bool,
    table_select: [usize; 3],
    subblock_gain: [i32; 3],
    region0: usize,
    region1: usize,
    preflag: bool,
    scalefac_scale: bool,
    count1_table: bool,
}

struct SideInfo {
    main_data_begin: usize,
    /// Scale factor sharing between the granules of a channel (MPEG-1), per group of bands.
    scfsi: [[bool; 4]; 2],
    granules: [[Granule; 2]; 2],
}

fn parse_side(b: &[u8], h: &Header) -> Result<SideInfo, Mp3Error> {
    let mut r = Bits::new(b);
    let mut info = SideInfo { main_data_begin: 0, scfsi: [[false; 4]; 2], granules: [[Granule::default(); 2]; 2] };
    let mono = h.channels == 1;
    if h.mpeg1 {
        info.main_data_begin = r.read(9)? as usize;
        r.read(if mono { 5 } else { 3 })?;
        for ch in 0..h.channels {
            for g in 0..4 {
                info.scfsi[ch][g] = r.flag()?;
            }
        }
    } else {
        info.main_data_begin = r.read(8)? as usize;
        r.read(if mono { 1 } else { 2 })?;
    }
    for gr in 0..h.granules() {
        for ch in 0..h.channels {
            let mut g = Granule { part23: r.read(12)? as usize, big_values: r.read(9)? as usize, ..Granule::default() };
            if g.big_values > 288 {
                return Err(Mp3Error::SideInfo);
            }
            g.global_gain = r.read(8)? as i32;
            g.scalefac_compress = r.read(if h.mpeg1 { 4 } else { 9 })? as usize;
            if r.flag()? {
                g.block_type = r.read(2)? as u8;
                if g.block_type == 0 {
                    return Err(Mp3Error::SideInfo);
                }
                g.mixed = r.flag()?;
                g.table_select[0] = r.read(5)? as usize;
                g.table_select[1] = r.read(5)? as usize;
                for w in 0..3 {
                    g.subblock_gain[w] = r.read(3)? as i32;
                }
                if g.block_type != SHORT {
                    g.mixed = false; // a mixed block is a short one
                    g.region0 = 7;
                    g.region1 = 13;
                } else {
                    g.region0 = if g.mixed { 7 } else { 8 };
                    g.region1 = 20 - g.region0;
                }
            } else {
                for t in 0..3 {
                    g.table_select[t] = r.read(5)? as usize;
                }
                g.region0 = r.read(4)? as usize;
                g.region1 = r.read(3)? as usize;
            }
            g.preflag = if h.mpeg1 { r.flag()? } else { false };
            g.scalefac_scale = r.flag()?;
            g.count1_table = r.flag()?;
            info.granules[gr][ch] = g;
        }
    }
    Ok(info)
}

// ---- scale factors -----------------------------------------------------------------------------

/// Bits of the two groups of scale factors, by `scalefac_compress` (MPEG-1).
const SLEN: [(u32, u32); 16] = [
    (0, 0),
    (0, 1),
    (0, 2),
    (0, 3),
    (3, 0),
    (1, 1),
    (1, 2),
    (1, 3),
    (2, 1),
    (2, 2),
    (2, 3),
    (3, 1),
    (3, 2),
    (3, 3),
    (4, 2),
    (4, 3),
];
/// How many scale factors each of the four MPEG-2 groups holds: by block type (long, short, mixed),
/// then by the range `scalefac_compress` falls in.
const LSF_COUNTS: [[[usize; 4]; 3]; 3] = [
    [[6, 5, 5, 5], [6, 5, 7, 3], [11, 10, 0, 0]],
    [[9, 9, 9, 9], [9, 9, 12, 6], [18, 18, 0, 0]],
    [[6, 9, 9, 9], [6, 9, 12, 6], [15, 18, 0, 0]],
];
/// The same for the right channel of an intensity stereo frame.
const LSF_COUNTS_INTENSITY: [[[usize; 4]; 3]; 3] = [
    [[7, 7, 7, 0], [6, 6, 6, 3], [8, 8, 5, 0]],
    [[12, 12, 12, 0], [12, 9, 9, 6], [15, 12, 9, 0]],
    [[6, 15, 12, 0], [6, 12, 9, 6], [6, 18, 9, 0]],
];
/// What `preflag` adds to the scale factors of the long bands.
const PRETAB: [u8; 22] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 3, 2, 0];

#[derive(Clone, Copy, Default)]
struct ScaleFactors {
    long: [u8; 22],
    short: [[u8; 3]; 13],
    /// A scale factor that is the largest its width allows marks "no intensity" in MPEG-2.
    illegal_long: [bool; 22],
    illegal_short: [[bool; 3]; 13],
    preflag: bool,
}

/// Bands of the long part of a mixed block: those inside the first 36 lines.
fn mixed_long_bands(row: usize) -> usize {
    SCALE_FACTOR_BAND_INDICES[row].0.iter().skip(1).take_while(|&&e| e <= 36).count()
}

fn read_scale_factors_mpeg1(
    r: &mut Bits,
    g: &Granule,
    share: [bool; 4],
    first_granule: bool,
    earlier: &ScaleFactors,
    row: usize,
) -> Result<ScaleFactors, Mp3Error> {
    let (len1, len2) = SLEN[g.scalefac_compress & 15];
    let mut sf = ScaleFactors { preflag: g.preflag, ..ScaleFactors::default() };
    if g.block_type == SHORT {
        let first_short = if g.mixed {
            for i in 0..mixed_long_bands(row) {
                sf.long[i] = r.read(len1)? as u8;
            }
            3
        } else {
            0
        };
        for sfb in first_short..6 {
            for w in 0..3 {
                sf.short[sfb][w] = r.read(len1)? as u8;
            }
        }
        for sfb in 6..12 {
            for w in 0..3 {
                sf.short[sfb][w] = r.read(len2)? as u8;
            }
        }
    } else {
        for (group, (from, to)) in [(0usize, 6usize), (6, 11), (11, 16), (16, 21)].into_iter().enumerate() {
            let len = if group < 2 { len1 } else { len2 };
            if !first_granule && share[group] {
                sf.long[from..to].copy_from_slice(&earlier.long[from..to]);
            } else {
                for i in from..to {
                    sf.long[i] = r.read(len)? as u8;
                }
            }
        }
    }
    Ok(sf)
}

fn read_scale_factors_lsf(
    r: &mut Bits,
    g: &Granule,
    intensity_channel: bool,
    row: usize,
) -> Result<ScaleFactors, Mp3Error> {
    let kind = if g.block_type == SHORT { if g.mixed { 2 } else { 1 } } else { 0 };
    let mut preflag = false;
    let (lens, range) = if intensity_channel {
        let s = g.scalefac_compress / 2;
        match s {
            0..=179 => ([s / 36, s % 36 / 6, s % 6, 0], 0),
            180..=243 => ([(s - 180) % 64 / 16, (s - 180) % 16 / 4, (s - 180) % 4, 0], 1),
            _ => ([(s - 244) / 3, (s - 244) % 3, 0, 0], 2),
        }
    } else {
        let s = g.scalefac_compress;
        match s {
            0..=399 => ([s / 80, s / 16 % 5, s % 16 / 4, s & 3], 0),
            400..=499 => ([(s - 400) / 20, (s - 400) / 4 % 5, (s - 400) % 4, 0], 1),
            _ => {
                preflag = true;
                ([(s - 500) / 3, (s - 500) % 3, 0, 0], 2)
            }
        }
    };
    let counts = if intensity_channel { LSF_COUNTS_INTENSITY[kind][range] } else { LSF_COUNTS[kind][range] };
    let mut values = [0u8; 54];
    let mut illegal = [false; 54];
    let mut at = 0usize;
    for (len, count) in lens.iter().zip(counts) {
        for _ in 0..count {
            let len = *len as u32;
            if len > 0 {
                let v = r.read(len)?;
                // The largest value of an intensity channel means "this band is not intensity coded".
                illegal[at] = intensity_channel && v == (1 << len) - 1;
                values[at] = v as u8;
            }
            at += 1;
        }
    }
    let mut sf = ScaleFactors { preflag, ..ScaleFactors::default() };
    let mut i = 0usize;
    match kind {
        0 => {
            for sfb in 0..21 {
                sf.long[sfb] = values[i];
                sf.illegal_long[sfb] = illegal[i];
                i += 1;
            }
        }
        _ => {
            let first_short = if kind == 2 {
                for sfb in 0..mixed_long_bands(row).min(8) {
                    sf.long[sfb] = values[i];
                    sf.illegal_long[sfb] = illegal[i];
                    i += 1;
                }
                3
            } else {
                0
            };
            for sfb in first_short..12 {
                for w in 0..3 {
                    sf.short[sfb][w] = values[i];
                    sf.illegal_short[sfb][w] = illegal[i];
                    i += 1;
                }
            }
        }
    }
    Ok(sf)
}

// ---- Huffman data ------------------------------------------------------------------------------

/// One code of a table: the pair (or quadruple) it stands for.
fn huffman_code(table: &tables::HuffmanTable, r: &mut Bits) -> Result<u16, Mp3Error> {
    let data = table.data;
    let mut point = 0usize;
    for _ in 0..32 {
        let entry = *data.get(point).ok_or(Mp3Error::Corrupt)?;
        if entry & 0xFF00 == 0 {
            return Ok(entry);
        }
        let step = |byte: u16| -> usize { usize::from(byte) };
        if r.flag()? {
            while data.get(point).is_some_and(|e| e & 0xFF >= 250) {
                point += step(data[point] & 0xFF);
            }
            point += step(data.get(point).ok_or(Mp3Error::Corrupt)? & 0xFF);
        } else {
            while data.get(point).is_some_and(|e| e >> 8 >= 250) {
                point += step(data[point] >> 8);
            }
            point += step(data.get(point).ok_or(Mp3Error::Corrupt)? >> 8);
        }
    }
    Err(Mp3Error::Corrupt)
}

/// The quantised lines of one granule of one channel: `end` is the bit position where its part 2/3
/// ends. Returns the lines, with their signs.
fn read_huffman(r: &mut Bits, g: &Granule, row: usize, end: usize) -> Result<[i32; GRANULE], Mp3Error> {
    let mut lines = [0i32; GRANULE];
    let bands = &SCALE_FACTOR_BAND_INDICES[row].0;
    let (region1, region2) = if g.block_type == SHORT {
        // The first region is the first three short bands of all three windows: 36 lines, except
        // at 8 kHz where those bands are wider.
        (SCALE_FACTOR_BAND_INDICES[row].1[3] as usize * 3, GRANULE)
    } else {
        let at = |i: usize| bands.get(i).map_or(GRANULE, |&b| b as usize);
        (at(g.region0 + 1), at(g.region0 + g.region1 + 2))
    };
    let big = g.big_values * 2;
    let mut at = 0usize;
    while at < big {
        let table_number = g.table_select[if at < region1 {
            0
        } else if at < region2 {
            1
        } else {
            2
        }];
        let table = HUFFMAN_TABLES.get(table_number).ok_or(Mp3Error::Corrupt)?;
        let (mut x, mut y) = (0i32, 0i32);
        if !table.data.is_empty() {
            let code = huffman_code(table, r)?;
            x = i32::from((code >> 4) & 15);
            y = i32::from(code & 15);
            for v in [&mut x, &mut y] {
                if *v == 15 && table.linbits > 0 {
                    *v += r.read(table.linbits as u32)? as i32;
                }
                if *v != 0 && r.flag()? {
                    *v = -*v;
                }
            }
        }
        lines[at] = x;
        lines[at + 1] = y;
        at += 2;
    }
    let quads = HUFFMAN_TABLES.get(if g.count1_table { 33 } else { 32 }).ok_or(Mp3Error::Corrupt)?;
    while at + 4 <= GRANULE && r.pos < end {
        let code = huffman_code(quads, r)?;
        let mut four = [0i32; 4];
        for (k, v) in four.iter_mut().enumerate() {
            if code >> (3 - k) & 1 == 1 {
                *v = if r.flag()? { -1 } else { 1 };
            }
        }
        if r.pos > end {
            break; // the last quadruple ran past the part: it is padding
        }
        lines[at..at + 4].copy_from_slice(&four);
        at += 4;
    }
    Ok(lines)
}

// ---- constants worked out once ---------------------------------------------------------------------

struct Dsp {
    pow43: Vec<f32>,
    /// `cos(π/72 · (2i + 1 + 18)(2k + 1))`
    cos36: [[f32; 18]; 36],
    /// `cos(π/24 · (2i + 1 + 6)(2k + 1))`
    cos12: [[f32; 6]; 12],
    /// The long windows by block type (0 normal, 1 start, 3 stop; 2 is unused).
    window: [[f32; 36]; 4],
    short_window: [f32; 12],
    /// `cos((16 + i)(2k + 1)π/64)`
    matrix: [[f32; 32]; 64],
    cs: [f32; 8],
    ca: [f32; 8],
}

static DSP: LazyLock<Dsp> = LazyLock::new(|| {
    let mut d = Dsp {
        pow43: (0..=MAX_QUANT).map(|i| (i as f64).powf(4.0 / 3.0) as f32).collect(),
        cos36: [[0.0; 18]; 36],
        cos12: [[0.0; 6]; 12],
        window: [[0.0; 36]; 4],
        short_window: [0.0; 12],
        matrix: [[0.0; 32]; 64],
        cs: [0.0; 8],
        ca: [0.0; 8],
    };
    for i in 0..36 {
        for k in 0..18 {
            d.cos36[i][k] = (PI / 72.0 * (2 * i + 1 + 18) as f64 * (2 * k + 1) as f64).cos() as f32;
        }
    }
    for i in 0..12 {
        for k in 0..6 {
            d.cos12[i][k] = (PI / 24.0 * (2 * i + 1 + 6) as f64 * (2 * k + 1) as f64).cos() as f32;
        }
        d.short_window[i] = (PI / 12.0 * (i as f64 + 0.5)).sin() as f32;
    }
    let long = |i: usize| (PI / 36.0 * (i as f64 + 0.5)).sin() as f32;
    for i in 0..36 {
        d.window[0][i] = long(i);
        d.window[1][i] = match i {
            0..=17 => long(i),
            18..=23 => 1.0,
            24..=29 => (PI / 12.0 * ((i - 18) as f64 + 0.5)).sin() as f32,
            _ => 0.0,
        };
        d.window[3][i] = match i {
            0..=5 => 0.0,
            6..=11 => (PI / 12.0 * ((i - 6) as f64 + 0.5)).sin() as f32,
            12..=17 => 1.0,
            _ => long(i),
        };
    }
    for i in 0..64 {
        for k in 0..32 {
            d.matrix[i][k] = ((16 + i) as f64 * (2 * k + 1) as f64 * PI / 64.0).cos() as f32;
        }
    }
    for (i, c) in [-0.6f64, -0.535, -0.33, -0.185, -0.095, -0.041, -0.0142, -0.0037].into_iter().enumerate() {
        let n = (1.0 + c * c).sqrt();
        d.cs[i] = (1.0 / n) as f32;
        d.ca[i] = (c / n) as f32;
    }
    d
});

// ---- one granule of one channel -----------------------------------------------------------------

/// A run of lines that share a scale: a long band, or one window of a short band.
#[derive(Clone, Copy)]
struct Segment {
    len: usize,
    gain: f32,
    /// The intensity position of the band: -1 when the band must not be intensity coded.
    position: i32,
}

/// The lines of a granule in the order they were coded, as segments, with their gains. The lines of
/// short blocks run band by band, window by window inside a band.
fn segments(g: &Granule, sf: &ScaleFactors, row: usize) -> Vec<Segment> {
    let (long, short) = &SCALE_FACTOR_BAND_INDICES[row];
    let multiplier = if g.scalefac_scale { 1.0 } else { 0.5 };
    let base = 0.25 * f64::from(g.global_gain - 210);
    let mut out = Vec::with_capacity(40);
    let position = |value: u8, illegal: bool| if illegal { -1 } else { i32::from(value) };
    let push_long = |from: usize, to: usize, out: &mut Vec<Segment>| {
        for sfb in from..to {
            let value = f64::from(sf.long[sfb]) + if sf.preflag { f64::from(PRETAB[sfb]) } else { 0.0 };
            out.push(Segment {
                len: (long[sfb + 1] - long[sfb]) as usize,
                gain: (base - multiplier * value).exp2() as f32,
                position: position(sf.long[sfb], sf.illegal_long[sfb]),
            });
        }
    };
    if g.block_type == SHORT {
        let first_short = if g.mixed {
            let n = mixed_long_bands(row);
            push_long(0, n, &mut out);
            3
        } else {
            0
        };
        for sfb in first_short..13 {
            let len = (short[sfb + 1] - short[sfb]) as usize;
            for w in 0..3 {
                let value = if sfb < 12 { f64::from(sf.short[sfb][w]) } else { 0.0 };
                let exponent = base - 2.0 * f64::from(g.subblock_gain[w]) - multiplier * value;
                out.push(Segment {
                    len,
                    gain: exponent.exp2() as f32,
                    position: if sfb < 12 { position(sf.short[sfb][w], sf.illegal_short[sfb][w]) } else { 0 },
                });
            }
        }
    } else {
        push_long(0, 22, &mut out);
    }
    out
}

fn dequantize(lines: &[i32; GRANULE], segs: &[Segment]) -> [f32; GRANULE] {
    let dsp = &*DSP;
    let mut xr = [0f32; GRANULE];
    let mut at = 0usize;
    for s in segs {
        for i in at..(at + s.len).min(GRANULE) {
            let q = lines[i];
            if q != 0 {
                let magnitude = dsp.pow43.get(q.unsigned_abs() as usize).copied().unwrap_or(0.0);
                xr[i] = if q < 0 { -magnitude } else { magnitude } * s.gain;
            }
        }
        at += s.len;
    }
    xr
}

/// Stereo processing of a joint stereo granule: mid/side and intensity, before the lines are put
/// in order. `segs` are the right channel's.
fn joint_stereo(
    l: &mut [f32; GRANULE],
    r: &mut [f32; GRANULE],
    segs: &[Segment],
    h: &Header,
    short: bool,
    intensity_scale: usize,
) {
    let root = std::f32::consts::FRAC_1_SQRT_2;
    let mid_side = |l: &mut [f32], r: &mut [f32]| {
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let (m, s) = (*a, *b);
            *a = (m + s) * root;
            *b = (m - s) * root;
        }
    };
    if !h.intensity {
        if h.ms {
            mid_side(l, r);
        }
        return;
    }
    // The bands above the last one with anything in the right channel are intensity coded.
    let n = segs.len();
    let mut top = [-1i64; 3];
    let mut at = 0usize;
    for (i, s) in segs.iter().enumerate() {
        if r[at..(at + s.len).min(GRANULE)].iter().any(|&v| v != 0.0) {
            top[i % 3] = i as i64;
        }
        at += s.len;
    }
    let blocks = if short { 3 } else { 1 };
    if !short {
        let t = top.iter().copied().max().unwrap_or(-1);
        top = [t; 3];
    }
    let mut positions: Vec<i32> = segs.iter().map(|s| s.position).collect();
    // The last band has no scale factor of its own: it takes its predecessor's position (the same
    // window's, in short blocks), as ISO 11172-3 and ffmpeg do.
    for i in 0..blocks {
        if n < blocks * 2 {
            break;
        }
        let itop = n - blocks + i;
        positions[itop] = positions[itop - blocks];
    }
    let max_position = if h.mpeg1 { 7 } else { 64 };
    let mut at = 0usize;
    for (i, s) in segs.iter().enumerate() {
        let range = at..(at + s.len).min(GRANULE);
        let p = positions[i];
        if (i as i64) > top[i % 3] && p >= 0 && p < max_position {
            let (kl, kr) = if h.mpeg1 {
                if p == 6 {
                    (1.0f32, 0.0f32)
                } else {
                    let t = (f64::from(p) * PI / 12.0).tan();
                    ((t / (1.0 + t)) as f32, (1.0 / (1.0 + t)) as f32)
                }
            } else {
                let exponent = (((p + 1) >> 1) << intensity_scale) as f64;
                let k = (-exponent / 4.0).exp2() as f32;
                if p & 1 == 1 { (k, 1.0) } else { (1.0, k) }
            };
            for j in range {
                let v = l[j];
                l[j] = v * kl;
                r[j] = v * kr;
            }
        } else if h.ms {
            mid_side(&mut l[range.clone()], &mut r[range]);
        }
        at += s.len;
    }
}

/// Short block lines from coding order (band, window, line) to transform order (band, line, window).
fn reorder(xr: &mut [f32; GRANULE], g: &Granule, row: usize) {
    let short = &SCALE_FACTOR_BAND_INDICES[row].1;
    let (first, mut at) = if g.mixed { (3usize, 36usize) } else { (0, 0) };
    let src = *xr;
    for sfb in first..13 {
        let len = (short[sfb + 1] - short[sfb]) as usize;
        for f in 0..len {
            for w in 0..3 {
                xr[at + f * 3 + w] = src[at + w * len + f];
            }
        }
        at += 3 * len;
    }
}

fn antialias(xr: &mut [f32; GRANULE], g: &Granule) {
    let dsp = &*DSP;
    let boundaries = match (g.block_type == SHORT, g.mixed) {
        (false, _) => 31,
        (true, true) => 1,
        (true, false) => 0,
    };
    for sb in 1..=boundaries {
        for i in 0..8 {
            let (up, down) = (sb * 18 - 1 - i, sb * 18 + i);
            let (bu, bd) = (xr[up], xr[down]);
            xr[up] = bu * dsp.cs[i] - bd * dsp.ca[i];
            xr[down] = bd * dsp.cs[i] + bu * dsp.ca[i];
        }
    }
}

/// Inverse MDCT with windowing and overlap-add, then the frequency inversion: 18 time samples for
/// each of the 32 subbands, `[subband][time]`.
fn hybrid(xr: &[f32; GRANULE], g: &Granule, overlap: &mut [[f32; 18]; 32]) -> [[f32; 18]; 32] {
    let dsp = &*DSP;
    let mut out = [[0f32; 18]; 32];
    for sb in 0..32 {
        let input = &xr[sb * 18..sb * 18 + 18];
        let mut block = [0f32; 36];
        if input.iter().any(|&v| v != 0.0) {
            if g.block_type == SHORT && (!g.mixed || sb >= 2) {
                for w in 0..3 {
                    for i in 0..12 {
                        let mut sum = 0f32;
                        for k in 0..6 {
                            sum += input[3 * k + w] * dsp.cos12[i][k];
                        }
                        block[6 + 6 * w + i] += sum * dsp.short_window[i];
                    }
                }
            } else {
                let kind = if g.mixed && sb < 2 { 0 } else { usize::from(g.block_type) };
                for i in 0..36 {
                    let mut sum = 0f32;
                    for k in 0..18 {
                        sum += input[k] * dsp.cos36[i][k];
                    }
                    block[i] = sum * dsp.window[kind][i];
                }
            }
        }
        for i in 0..18 {
            out[sb][i] = block[i] + overlap[sb][i];
            overlap[sb][i] = block[i + 18];
            if sb % 2 == 1 && i % 2 == 1 {
                out[sb][i] = -out[sb][i];
            }
        }
    }
    out
}

/// The polyphase filterbank: 18 slots of 32 subband samples become 576 samples.
fn synthesize(subbands: &[[f32; 18]; 32], v: &mut [f32; 1024], out: &mut [f32]) {
    let dsp = &*DSP;
    for t in 0..18 {
        v.copy_within(0..960, 64);
        for i in 0..64 {
            let mut sum = 0f32;
            for k in 0..32 {
                sum += dsp.matrix[i][k] * subbands[k][t];
            }
            v[i] = sum;
        }
        for j in 0..32 {
            let mut sum = 0f32;
            for i in 0..8 {
                sum += SYNTH_DTBL[64 * i + j] * v[128 * i + j];
                sum += SYNTH_DTBL[64 * i + 32 + j] * v[128 * i + 96 + j];
            }
            out[t * 32 + j] = sum;
        }
    }
}

// ---- the decoder -------------------------------------------------------------------------------

/// Decodes frames in order. It keeps what later frames build on: the bit reservoir, the overlap
/// of the transform and the filterbank's history, so the first frames after a jump are not exact.
pub struct Mp3Decoder {
    reservoir: Vec<u8>,
    overlap: [[[f32; 18]; 32]; 2],
    history: [[f32; 1024]; 2],
}

impl Default for Mp3Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Mp3Decoder {
    pub fn new() -> Self {
        Mp3Decoder { reservoir: Vec::new(), overlap: [[[0.0; 18]; 32]; 2], history: [[0.0; 1024]; 2] }
    }

    /// Keeps the last [`RESERVOIR`] bytes of the main data seen so far.
    fn keep(&mut self, main: &[u8]) {
        self.reservoir.extend_from_slice(main);
        let extra = self.reservoir.len().saturating_sub(RESERVOIR);
        self.reservoir.drain(..extra);
    }

    /// Decodes one whole frame (`frame` starts with its header; bytes after it are ignored).
    pub fn decode(&mut self, frame: &[u8]) -> Result<Decoded, Mp3Error> {
        let h = parse_header(frame)?;
        let frame = frame.get(..h.frame_bytes).ok_or(Mp3Error::Truncated)?;
        let side_at = 4 + if h.crc { 2 } else { 0 };
        let main_at = side_at + h.side_bytes();
        let side_bytes = frame.get(side_at..main_at).ok_or(Mp3Error::Truncated)?;
        let main = frame.get(main_at..).ok_or(Mp3Error::Truncated)?;
        let side = match parse_side(side_bytes, &h) {
            Ok(s) => s,
            Err(e) => {
                self.keep(main);
                return Err(e);
            }
        };
        // This frame's main data starts `main_data_begin` bytes before its own bytes.
        let begin = side.main_data_begin;
        let have = self.reservoir.len();
        if begin > have {
            self.keep(main);
            return Err(Mp3Error::Reservoir);
        }
        let mut data = Vec::with_capacity(begin + main.len());
        data.extend_from_slice(&self.reservoir[have - begin..]);
        data.extend_from_slice(main);
        self.keep(main);
        self.decode_granules(&h, &side, &data)
    }

    fn decode_granules(&mut self, h: &Header, side: &SideInfo, data: &[u8]) -> Result<Decoded, Mp3Error> {
        let mut r = Bits::new(data);
        let mut pcm = vec![vec![0f32; h.samples]; h.channels];
        let mut earlier = [ScaleFactors::default(); 2];
        for gr in 0..h.granules() {
            let mut xr = [[0f32; GRANULE]; 2];
            let mut segs: [Vec<Segment>; 2] = [Vec::new(), Vec::new()];
            for ch in 0..h.channels {
                let g = &side.granules[gr][ch];
                let start = r.pos;
                let end = start + g.part23;
                if end > data.len() * 8 {
                    return Err(Mp3Error::Corrupt);
                }
                if g.block_type == SHORT && g.mixed && h.band_row == 8 {
                    return Err(Mp3Error::Unsupported);
                }
                let sf = if h.mpeg1 {
                    read_scale_factors_mpeg1(&mut r, g, side.scfsi[ch], gr == 0, &earlier[ch], h.band_row)?
                } else {
                    read_scale_factors_lsf(&mut r, g, ch == 1 && h.intensity, h.band_row)?
                };
                earlier[ch] = sf;
                let lines = read_huffman(&mut r, g, h.band_row, end)?;
                r.pos = end;
                segs[ch] = segments(g, &sf, h.band_row);
                xr[ch] = dequantize(&lines, &segs[ch]);
            }
            if h.channels == 2 && h.joint {
                let (left, right) = xr.split_at_mut(1);
                let short = side.granules[gr][1].block_type == SHORT;
                let scale = side.granules[gr][1].scalefac_compress & 1;
                joint_stereo(&mut left[0], &mut right[0], &segs[1], h, short, scale);
            }
            for ch in 0..h.channels {
                let g = &side.granules[gr][ch];
                if g.block_type == SHORT {
                    reorder(&mut xr[ch], g, h.band_row);
                }
                antialias(&mut xr[ch], g);
                let subbands = hybrid(&xr[ch], g, &mut self.overlap[ch]);
                let at = gr * GRANULE;
                synthesize(&subbands, &mut self.history[ch], &mut pcm[ch][at..at + GRANULE]);
            }
        }
        Ok(Decoded { header: *h, pcm })
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::chunks_exact_to_as_chunks
)]
mod tests {
    use super::*;

    #[test]
    fn headers_say_rate_channels_and_length() {
        // MPEG-1 layer III 128 kbit/s 44.1 kHz stereo: 417 bytes with padding, 418.
        let h = parse_header(&[0xFF, 0xFB, 0x90, 0x00]).unwrap();
        assert_eq!((h.sample_rate, h.channels, h.frame_bytes, h.samples, h.mpeg1), (44_100, 2, 417, 1152, true));
        assert_eq!(parse_header(&[0xFF, 0xFB, 0x92, 0x00]).unwrap().frame_bytes, 418);
        // MPEG-2 64 kbit/s 22.05 kHz mono (mode 3): 576 samples.
        let h = parse_header(&[0xFF, 0xF3, 0x80, 0xC4]).unwrap();
        assert_eq!((h.sample_rate, h.channels, h.samples, h.mpeg1), (22_050, 1, 576, false));
        // MPEG-2.5 at 8 kHz.
        assert_eq!(parse_header(&[0xFF, 0xE3, 0x28, 0x00]).unwrap().sample_rate, 8_000);
        assert_eq!(parse_header(&[0xFF, 0xFD, 0x90, 0x00]), Err(Mp3Error::Layer));
        assert_eq!(parse_header(&[0xFF, 0xFB, 0x00, 0x00]), Err(Mp3Error::FreeFormat));
        assert_eq!(parse_header(&[0xFF, 0xFB, 0xF0, 0x00]), Err(Mp3Error::Header));
        assert_eq!(parse_header(&[0xFF, 0xFB, 0x9C, 0x00]), Err(Mp3Error::Header));
        assert_eq!(parse_header(&[0xFF, 0xEB, 0x90, 0x00]), Err(Mp3Error::Header), "reserved version");
        assert_eq!(parse_header(&[0, 0, 0, 0]), Err(Mp3Error::Header));
        assert_eq!(parse_header(&[0xFF]), Err(Mp3Error::Truncated));
    }

    #[test]
    fn a_frame_without_data_to_refer_back_to_is_an_error_not_a_panic() {
        let mut d = Mp3Decoder::new();
        // A header and a side information that wants 300 bytes of reservoir.
        let mut f = vec![0xFF, 0xFB, 0x90, 0x00];
        let mut side = vec![0u8; 32];
        side[0] = 150; // main_data_begin = 300 (9 bits: 1 0010 1100)
        side[1] = 0;
        f.extend(side);
        f.resize(417, 0);
        assert!(d.decode(&f).is_err());
        assert!(d.decode(&f[..100]).is_err());
    }

    macro_rules! fixture {
        ($name:literal) => {
            (
                $name,
                include_bytes!(concat!("../../../tests/fixtures/mp3/", $name, ".mp3")),
                include_bytes!(concat!("../../../tests/fixtures/mp3/", $name, ".s16")),
            )
        };
    }

    /// Streams made by LAME (tests/fixtures/mp3/gen.sh) and what ffmpeg 8 decodes from each.
    const FIXTURES: [(&str, &[u8], &[u8]); 13] = [
        fixture!("m1_44k_joint"),
        fixture!("m1_44k_stereo"),
        fixture!("m1_44k_mono"),
        fixture!("m1_48k_joint"),
        fixture!("m1_32k_joint"),
        fixture!("m1_44k_vbr"),
        fixture!("m1_44k_320"),
        fixture!("m2_22k_stereo"),
        fixture!("m2_24k_mono"),
        fixture!("m2_16k_mono"),
        fixture!("m25_8k_mono"),
        fixture!("m1_44k_intensity"),
        fixture!("m1_48k_intensity"),
    ];

    /// The frames of a stream.
    fn frames(mut b: &[u8]) -> Vec<&[u8]> {
        let mut out = Vec::new();
        while let Ok(h) = parse_header(b) {
            let Some((frame, rest)) = b.split_at_checked(h.frame_bytes) else { break };
            out.push(frame);
            b = rest;
        }
        out
    }

    /// Interleaved 16-bit samples, rounded as a player would.
    fn s16(d: &Decoded) -> Vec<i16> {
        (0..d.header.samples)
            .flat_map(|i| d.pcm.iter().map(move |c| (c[i] * 32768.0).round().clamp(-32768.0, 32767.0) as i16))
            .collect()
    }

    #[test]
    fn it_decodes_like_ffmpeg() {
        let mut failures = Vec::new();
        for (name, mp3, reference) in FIXTURES {
            let reference: Vec<i16> = reference.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
            let mut decoder = Mp3Decoder::new();
            let mut ours: Vec<i16> = Vec::new();
            for (n, frame) in frames(mp3).into_iter().enumerate() {
                match decoder.decode(frame) {
                    Ok(d) => ours.extend(s16(&d)),
                    Err(e) => {
                        failures.push(format!("{name}: frame {n}: {e}"));
                        break;
                    }
                }
            }
            if ours.len() != reference.len() {
                failures.push(format!("{name}: {} samples, ffmpeg has {}", ours.len(), reference.len()));
                continue;
            }
            let worst = ours.iter().zip(&reference).map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs()).max().unwrap();
            let off: usize = ours.iter().zip(&reference).filter(|(a, b)| a != b).count();
            let rms = |v: &[i16]| (v.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / v.len() as f64).sqrt();
            // ffmpeg's float decoder and this one round differently in the last bit.
            if worst > 2 {
                failures.push(format!(
                    "{name}: largest difference {worst}, {off} of {} samples differ; rms {:.0} against {:.0}; first {:?} against {:?}",
                    ours.len(),
                    rms(&ours),
                    rms(&reference),
                    &ours[..8],
                    &reference[..8]
                ));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// What the streams above make the decoder do, so that "matches ffmpeg" says something.
    #[test]
    fn the_fixtures_reach_every_block_type_both_stereo_modes_and_the_big_tables() {
        let (mut blocks, mut ms, mut plain_stereo, mut big_tables, mut reservoir) = ([0usize; 4], 0, 0, 0, 0);
        for (_, mp3, _) in FIXTURES {
            for f in frames(mp3) {
                let h = parse_header(f).unwrap();
                let at = 4 + if h.crc { 2 } else { 0 };
                let side = parse_side(&f[at..at + h.side_bytes()], &h).unwrap();
                reservoir += usize::from(side.main_data_begin > 0);
                ms += usize::from(h.ms);
                plain_stereo += usize::from(h.channels == 2 && !h.ms);
                for g in side.granules.iter().take(h.granules()).flat_map(|g| g.iter().take(h.channels)) {
                    blocks[usize::from(g.block_type)] += 1;
                    big_tables += usize::from(g.table_select.iter().any(|&t| t >= 16));
                }
            }
        }
        assert!(blocks.iter().all(|&n| n > 0), "long, start, short and stop blocks: {blocks:?}");
        assert!(
            ms > 0 && plain_stereo > 0 && big_tables > 0 && reservoir > 0,
            "{ms} {plain_stereo} {big_tables} {reservoir}"
        );
    }

    #[test]
    fn garbage_never_panics() {
        let mut d = Mp3Decoder::new();
        let mut x = 12345u32;
        for n in 0..300 {
            let mut f = vec![0xFF, 0xFB, 0x90 | (n as u8 & 0x0C), (n as u8) & 0xFC];
            for _ in 0..600 {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                f.push((x >> 8) as u8);
            }
            let _ = d.decode(&f);
        }
    }
}
