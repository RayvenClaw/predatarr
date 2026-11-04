//! A decoder of the DTS Coherent Acoustics core after ETSI TS 102 114 V1.6.1 §5 and Annexes C and D
//! (docs/specs/streaming.md §26). Extensions after the core (XCh, X96, XXCH, the extension substream with
//! XLL, XBR and LBR) are skipped, so a DTS-HD stream sounds as its core. Frames come from files nobody
//! vetted and the core has no CRC a decoder may use, so every field is range-checked where it is read, the
//! DSYNC words are checked, and a frame that fails gives an error, not noise. Indexing stays inside fixed
//! arrays whose indices are validated here or masked by their bit width, so the two lints below are allowed
//! for this module, and `tests::random_frames_never_panic` drives it with damaged input.
#![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
#![allow(clippy::needless_range_loop)] // the loops read like the standard's pseudo code

mod huffman;
mod large_tables;
mod qmf;
mod tables;
#[cfg(test)]
pub(crate) mod testgen;
#[cfg(test)]
mod tests;

use qmf::{Lfe, Qmf};
use tables::{JOINT_SCALE, RMS6, RMS7, STEP_LOSSLESS, STEP_LOSSY};

/// The most samples of one channel in a frame: 128 blocks of 32 (NBLKS = 127).
pub const MAX_SAMPLES: usize = 4096;
/// Primary channels the core can hold, and planes with the LFE.
const PRIMARY: usize = 5;
const PLANES: usize = 6;
const BANDS: usize = 32;
/// Subband samples of one channel in a subframe: 4 subsubframes of 8.
const SUBFRAME: usize = 32;
/// A plane at 1.0 is a full-scale 24-bit sample.
const OUTPUT_SCALE: f32 = 1.0 / 8_388_608.0;
/// The standard leaves the synthesis filter bank's output scale (`rScale` in C.3.6) open. The subband
/// samples of D.1 and D.2 come out 128 x sqrt(2) too small through the printed filter and cosine tables;
/// the fit against ffmpeg's decode of its own streams gives 181.0193 on every channel (128 sqrt 2 =
/// 181.01934), with the LFE, which has no filter bank, exact at 1.
const SYNTH_GAIN: f32 = 128.0 * std::f32::consts::SQRT_2;

/// Why a frame gives no sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DtsError {
    #[error("not a DTS core frame")]
    NotAFrame,
    #[error("the frame is cut short")]
    Short,
    #[error("a DTS form this decoder does not read: {0}")]
    Unsupported(&'static str),
    /// The frame needs a code book the standard does not print (`large_tables`).
    #[error("the frame needs the {0} table, which this decoder lacks")]
    NeedsTable(Table),
    #[error("the frame is damaged: {0}")]
    Bad(&'static str),
}

/// The two code books of Annex D.10 that the standard leaves out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Table {
    /// D.10.1, ADPCM prediction coefficients (a subband with PMODE 1).
    Adpcm,
    /// D.10.2, high frequency VQ (subbands from VQSUB up to SUBS).
    HighFrequencyVq,
}

impl std::fmt::Display for Table {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Table::Adpcm => "ADPCM prediction",
            Table::HighFrequencyVq => "high frequency VQ",
        })
    }
}

/// Where a plane is heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speaker {
    Mono,
    Left,
    Right,
    Centre,
    Lfe,
    /// The one surround channel of AMODE 6 and 7.
    Surround,
    LeftSurround,
    RightSurround,
}

/// What the bit stream header (table 5-1) says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub sample_rate: u32,
    /// The whole frame, core and extensions (FSIZE + 1).
    pub frame_bytes: usize,
    /// Samples per channel ((NBLKS + 1) x 32).
    pub samples: usize,
    pub amode: u8,
    /// LFF: 0 without LFE, 1 for interpolation by 128, 2 by 64.
    pub lff: u8,
    pub(crate) normal: bool,
    pub(crate) cpf: bool,
    pub(crate) rate: u8,
    pub(crate) dynf: bool,
    pub(crate) aspf: bool,
    pub(crate) hflag: bool,
    pub(crate) perfect: bool,
    pub(crate) sumf: bool,
    pub(crate) sums: bool,
}

impl Header {
    /// The targeted bit rate in bit/s (table 5-7); `None` for the open mode.
    pub fn bit_rate(&self) -> Option<u32> {
        const KBPS: [u32; 25] = [
            32_000, 56_000, 64_000, 96_000, 112_000, 128_000, 192_000, 224_000, 256_000, 320_000, 384_000, 448_000,
            512_000, 576_000, 640_000, 768_000, 960_000, 1_024_000, 1_152_000, 1_280_000, 1_344_000, 1_408_000,
            1_411_200, 1_472_000, 1_536_000,
        ];
        KBPS.get(usize::from(self.rate)).copied()
    }

    /// Channels in the frame: the full ones and the LFE.
    pub fn channels(&self) -> usize {
        self.full_channels().saturating_add(usize::from(self.lfe()))
    }

    /// Whether there is an LFE channel.
    pub fn lfe(&self) -> bool {
        self.lff != 0
    }

    /// Full channels of the arrangement (table 5-4).
    pub fn full_channels(&self) -> usize {
        [1, 2, 2, 2, 2, 3, 3, 4, 4, 5][usize::from(self.amode.min(9))]
    }

    /// The speakers of the planes, in the stream's order with the LFE last.
    pub fn speakers(&self) -> &'static [Speaker] {
        use Speaker::*;
        const LAYOUTS: [[&[Speaker]; 2]; 10] = [
            [&[Mono], &[Mono, Lfe]],
            [&[Left, Right], &[Left, Right, Lfe]],
            [&[Left, Right], &[Left, Right, Lfe]],
            [&[Left, Right], &[Left, Right, Lfe]],
            [&[Left, Right], &[Left, Right, Lfe]],
            [&[Centre, Left, Right], &[Centre, Left, Right, Lfe]],
            [&[Left, Right, Surround], &[Left, Right, Surround, Lfe]],
            [&[Centre, Left, Right, Surround], &[Centre, Left, Right, Surround, Lfe]],
            [&[Left, Right, LeftSurround, RightSurround], &[Left, Right, LeftSurround, RightSurround, Lfe]],
            [
                &[Centre, Left, Right, LeftSurround, RightSurround],
                &[Centre, Left, Right, LeftSurround, RightSurround, Lfe],
            ],
        ];
        LAYOUTS[usize::from(self.amode.min(9))][usize::from(self.lff != 0)]
    }
}

/// Core sampling frequencies (table 5-5); 0 is invalid.
const RATES: [u32; 16] = [0, 8000, 16000, 32000, 0, 0, 11025, 22050, 44100, 0, 0, 12000, 24000, 48000, 0, 0];

/// What the first bytes of a frame are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Big,
    Little,
}

fn form(b: &[u8]) -> Result<Form, DtsError> {
    match b.get(..4).ok_or(DtsError::Short)? {
        [0x7F, 0xFE, 0x80, 0x01] => Ok(Form::Big),
        [0xFE, 0x7F, 0x01, 0x80] => Ok(Form::Little),
        [0x1F, 0xFF, 0xE8, 0x00] | [0xFF, 0x1F, 0x00, 0xE8] => Err(DtsError::Unsupported("the 14-bit form")),
        [0x64, 0x58, 0x20, 0x25] => Err(DtsError::Unsupported("an extension substream without a core")),
        _ => Err(DtsError::NotAFrame),
    }
}

/// The sync word of an extension substream (DTS-HD), which follows the core in a stream's access unit.
pub const EXTENSION_SYNC: [u8; 4] = [0x64, 0x58, 0x20, 0x25];

/// The sync word of a core frame in the 16-bit big-endian form.
pub const CORE_SYNC: [u8; 4] = [0x7F, 0xFE, 0x80, 0x01];

/// The length in bytes of the extension substream that starts `b` (ETSI TS 102 114 §7.5.2: the frame size
/// field of its header), if one does.
pub fn extension_len(b: &[u8]) -> Option<usize> {
    if b.get(..4)? != EXTENSION_SYNC {
        return None;
    }
    let mut bits = Bits { data: b.get(4..12)?, pos: 0 };
    bits.skip(8 + 2); // UserDefinedBits, nExtSSIndex
    let wide = bits.flag().ok()?;
    let (header_bits, size_bits) = if wide { (12, 20) } else { (8, 16) };
    bits.skip(header_bits as usize);
    let size = bits.get(size_bits).ok()? as usize + 1;
    (size >= 16).then_some(size)
}

/// Reads the bit stream header of a 16-bit big-endian frame at the start of `b` (the little-endian form is
/// swapped by the decoder first).
pub fn parse_header(b: &[u8]) -> Result<Header, DtsError> {
    if form(b)? != Form::Big {
        return Err(DtsError::NotAFrame);
    }
    let head = b.get(..16).ok_or(DtsError::Short)?;
    read_header(&mut Bits { data: head, pos: 32 })
}

fn read_header(b: &mut Bits<'_>) -> Result<Header, DtsError> {
    let normal = b.flag()?;
    let short = b.get(5)?;
    let cpf = b.flag()?;
    let nblks = b.get(7)? as usize;
    let fsize = b.get(14)? as usize;
    let amode = b.get(6)? as u8;
    let sample_rate = RATES[b.get(4)? as usize];
    let rate = b.get(5)? as u8;
    b.skip(1); // FixedBit
    let dynf = b.flag()?;
    b.skip(2); // TIMEF, AUXF
    b.skip(1 + 3 + 1); // HDCD, EXT_AUDIO_ID, EXT_AUDIO
    let aspf = b.flag()?;
    let lff = b.get(2)? as u8;
    let hflag = b.flag()?;
    if cpf {
        b.skip(16); // HCRC: "the CRC value test shall not be applied"
    }
    let perfect = b.flag()?;
    let vernum = b.get(4)?;
    b.skip(2 + 3); // CHIST, PCMR
    let sumf = b.flag()?;
    let sums = b.flag()?;
    b.skip(4); // DIALNORM or UNSPEC
    // The extended sync word: a normal frame carries SHORT = 31 (§5.3).
    if (normal && short != 31) || nblks < 5 || fsize < 95 || sample_rate == 0 || lff == 3 {
        return Err(DtsError::NotAFrame);
    }
    if amode > 9 {
        return Err(DtsError::Unsupported("more than five full channels or a user defined layout"));
    }
    if vernum > 7 {
        return Err(DtsError::Unsupported("an encoder revision the standard says to mute"));
    }
    if !(nblks + 1).is_multiple_of(8) {
        return Err(DtsError::Unsupported("a frame with a partial subsubframe"));
    }
    Ok(Header {
        sample_rate,
        frame_bytes: fsize + 1,
        samples: (nblks + 1) * 32,
        amode,
        lff,
        normal,
        cpf,
        rate,
        dynf,
        aspf,
        hflag,
        perfect,
        sumf,
        sums,
    })
}

pub(crate) struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    pub(crate) fn get(&mut self, n: u32) -> Result<u32, DtsError> {
        let mut v = 0u32;
        for _ in 0..n {
            let byte = *self.data.get(self.pos / 8).ok_or(DtsError::Bad("more bits than the frame holds"))?;
            v = (v << 1) | u32::from(byte >> (7 - self.pos % 8) & 1);
            self.pos += 1;
        }
        Ok(v)
    }

    fn signed(&mut self, n: u32) -> Result<i32, DtsError> {
        let v = self.get(n)? as i32;
        Ok((v << (32 - n)) >> (32 - n))
    }

    fn flag(&mut self) -> Result<bool, DtsError> {
        Ok(self.get(1)? == 1)
    }

    fn skip(&mut self, n: usize) {
        self.pos += n;
    }
}

/// The primary audio coding header (table 5-21).
#[derive(Debug)]
struct Coding {
    subframes: usize,
    channels: usize,
    subs: [usize; PRIMARY],
    vqsub: [usize; PRIMARY],
    joinx: [usize; PRIMARY],
    thuff: [usize; PRIMARY],
    shuff: [usize; PRIMARY],
    bhuff: [usize; PRIMARY],
    sel: [[usize; 10]; PRIMARY],
    adj: [[f32; 10]; PRIMARY],
}

/// Table 5-27.
const ADJ: [f32; 4] = [1.0, 1.125, 1.25, 1.4375];

fn read_coding(b: &mut Bits<'_>, h: &Header) -> Result<Coding, DtsError> {
    let subframes = b.get(4)? as usize + 1;
    let channels = b.get(3)? as usize + 1;
    if channels != h.full_channels() {
        return Err(DtsError::Bad("channel count"));
    }
    let mut c = Coding {
        subframes,
        channels,
        subs: [0; PRIMARY],
        vqsub: [0; PRIMARY],
        joinx: [0; PRIMARY],
        thuff: [0; PRIMARY],
        shuff: [0; PRIMARY],
        bhuff: [0; PRIMARY],
        sel: [[0; 10]; PRIMARY],
        adj: [[1.0; 10]; PRIMARY],
    };
    for ch in 0..channels {
        c.subs[ch] = b.get(5)? as usize + 2;
        if c.subs[ch] > BANDS {
            return Err(DtsError::Bad("subband count"));
        }
    }
    for ch in 0..channels {
        c.vqsub[ch] = b.get(5)? as usize + 1;
    }
    for ch in 0..channels {
        c.joinx[ch] = b.get(3)? as usize;
        if c.joinx[ch] > ch {
            return Err(DtsError::Bad("joint intensity source"));
        }
    }
    for ch in 0..channels {
        c.thuff[ch] = b.get(2)? as usize;
    }
    for ch in 0..channels {
        c.shuff[ch] = b.get(3)? as usize;
        if c.shuff[ch] == 7 {
            return Err(DtsError::Bad("scale factor code book"));
        }
    }
    for ch in 0..channels {
        c.bhuff[ch] = b.get(3)? as usize;
        if c.bhuff[ch] == 7 {
            return Err(DtsError::Bad("bit allocation code book"));
        }
    }
    for n in 0..10 {
        let bits = match n {
            0 => 1,
            1..=4 => 2,
            _ => 3,
        };
        for ch in 0..channels {
            c.sel[ch][n] = b.get(bits)? as usize;
        }
    }
    for n in 0..10 {
        for ch in 0..channels {
            // An adjustment comes with every SEL that names a Huffman book.
            if c.sel[ch][n] < huffman::books().audio[n].len() {
                c.adj[ch][n] = ADJ[b.get(2)? as usize];
            }
        }
    }
    if h.cpf {
        b.skip(16); // AHCRC
    }
    Ok(c)
}

/// One subframe's side information (table 5-28).
#[derive(Debug)]
struct Side {
    ssc: usize,
    pmode: [[bool; BANDS]; PRIMARY],
    pvq: [[u16; BANDS]; PRIMARY],
    abits: [[usize; BANDS]; PRIMARY],
    tmode: [[usize; BANDS]; PRIMARY],
    scale: [[[f32; 2]; BANDS]; PRIMARY],
    joint: [[f32; BANDS]; PRIMARY],
}

/// Subbands with bit allocation (the rest up to SUBS are high frequency VQ).
fn coded(c: &Coding, ch: usize) -> usize {
    c.vqsub[ch].min(c.subs[ch])
}

/// One scale factor index: a difference to the last for the Huffman books, the index itself otherwise.
fn read_scale(b: &mut Bits<'_>, shuff: usize, sum: &mut i32) -> Result<f32, DtsError> {
    let books = huffman::books();
    match shuff {
        0..=4 => *sum += books.scale[shuff].read(b)?,
        5 => *sum = b.get(6)? as i32,
        _ => *sum = b.get(7)? as i32,
    }
    let table: &[u32] = if shuff == 6 { &RMS7 } else { &RMS6 };
    usize::try_from(*sum).ok().and_then(|i| table.get(i)).map(|&v| v as f32).ok_or(DtsError::Bad("scale factor"))
}

fn read_side(b: &mut Bits<'_>, h: &Header, c: &Coding) -> Result<Side, DtsError> {
    let books = huffman::books();
    let ssc = b.get(2)? as usize + 1;
    if b.get(3)? != 0 {
        return Err(DtsError::Unsupported("a frame with a partial subsubframe"));
    }
    let mut s = Side {
        ssc,
        pmode: [[false; BANDS]; PRIMARY],
        pvq: [[0; BANDS]; PRIMARY],
        abits: [[0; BANDS]; PRIMARY],
        tmode: [[0; BANDS]; PRIMARY],
        scale: [[[0.0; 2]; BANDS]; PRIMARY],
        joint: [[0.0; BANDS]; PRIMARY],
    };
    for ch in 0..c.channels {
        for n in 0..c.subs[ch] {
            s.pmode[ch][n] = b.flag()?;
        }
    }
    for ch in 0..c.channels {
        for n in 0..c.subs[ch] {
            if s.pmode[ch][n] {
                s.pvq[ch][n] = b.get(12)? as u16;
            }
        }
    }
    for ch in 0..c.channels {
        let sel = c.bhuff[ch];
        for n in 0..coded(c, ch) {
            let v = match sel {
                0..=4 => books.abits[sel].read(b)?,
                5 => b.get(4)? as i32,
                _ => b.get(5)? as i32,
            };
            if !(0..=26).contains(&v) {
                return Err(DtsError::Bad("bit allocation"));
            }
            s.abits[ch][n] = v as usize;
        }
    }
    if ssc > 1 {
        for ch in 0..c.channels {
            for n in 0..coded(c, ch) {
                if s.abits[ch][n] > 0 {
                    s.tmode[ch][n] = books.tmode[c.thuff[ch]].read(b)? as usize;
                }
            }
        }
    }
    for ch in 0..c.channels {
        let mut sum = 0;
        for n in 0..coded(c, ch) {
            if s.abits[ch][n] > 0 {
                s.scale[ch][n][0] = read_scale(b, c.shuff[ch], &mut sum)?;
                if s.tmode[ch][n] > 0 {
                    s.scale[ch][n][1] = read_scale(b, c.shuff[ch], &mut sum)?;
                }
            }
        }
        for n in coded(c, ch)..c.subs[ch] {
            s.scale[ch][n][0] = read_scale(b, c.shuff[ch], &mut sum)?;
        }
    }
    let mut join_shuff = [0usize; PRIMARY];
    for ch in 0..c.channels {
        if c.joinx[ch] > 0 {
            join_shuff[ch] = b.get(3)? as usize;
            if join_shuff[ch] == 7 {
                return Err(DtsError::Bad("joint scale code book"));
            }
        }
    }
    for ch in 0..c.channels {
        if c.joinx[ch] > 0 {
            let src = c.joinx[ch] - 1;
            for n in c.subs[ch]..c.subs[src] {
                let v = match join_shuff[ch] {
                    sel @ 0..=4 => books.scale[sel].read(b)?,
                    5 => b.get(6)? as i32,
                    _ => b.get(7)? as i32,
                } + 64;
                s.joint[ch][n] =
                    *usize::try_from(v).ok().and_then(|i| JOINT_SCALE.get(i)).ok_or(DtsError::Bad("joint scale"))?;
            }
        }
    }
    if h.dynf {
        b.skip(8); // RANGE, not applied (§26.1)
    }
    if h.cpf {
        b.skip(16); // SICRC
    }
    Ok(s)
}

/// Block codes of 4 samples for ABITS 1 to 7: levels and code bits (tables V.3 to V.25 in D.6).
const BLOCK: [(i32, u32); 7] = [(3, 7), (5, 10), (7, 12), (9, 13), (13, 15), (17, 17), (25, 19)];

/// Eight quantization indices of one subband in one subsubframe (table 5-29, `nQType`).
fn read_indices(b: &mut Bits<'_>, abits: usize, sel: usize, out: &mut [i32; 8]) -> Result<(), DtsError> {
    let books = huffman::books();
    if abits == 0 {
        *out = [0; 8];
    } else if abits <= 10 && sel < books.audio[abits - 1].len() {
        let book = &books.audio[abits - 1][sel];
        for v in out.iter_mut() {
            *v = book.read(b)?;
        }
    } else if abits <= 7 {
        // C.3.2: the first element is the lowest digit.
        let (levels, bits) = BLOCK[abits - 1];
        for half in out.as_chunks_mut::<4>().0.iter_mut() {
            let mut code = b.get(bits)? as i32;
            for v in half.iter_mut() {
                *v = code % levels - (levels - 1) / 2;
                code /= levels;
            }
            if code != 0 {
                return Err(DtsError::Bad("block code"));
            }
        }
    } else {
        let bits = abits as u32 - 3;
        for v in out.iter_mut() {
            *v = b.signed(bits)?;
        }
    }
    Ok(())
}

/// One decoded frame: `channels` planes of `header.samples` samples, in the stream's order with the LFE
/// last (`Header::speakers`), at nominal level 1.0.
pub struct Decoded {
    pub header: Header,
    pub channels: usize,
    pub pcm: Box<[[f32; MAX_SAMPLES]; PLANES]>,
}

/// The filter banks, the LFE interpolation and the prediction history, which run across frames.
pub struct DtsDecoder {
    qmf: [Qmf; PRIMARY],
    lfe: Lfe,
    /// The last 4 subband samples of each subband, for ADPCM.
    history: [[[f32; 4]; BANDS]; PRIMARY],
    /// Subband samples of the subframe being decoded, after 4 of history.
    sub: Box<[[[f32; 4 + SUBFRAME]; BANDS]; PRIMARY]>,
    /// The frame swapped into big-endian order, for the little-endian form.
    swapped: Vec<u8>,
}

impl Default for DtsDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl DtsDecoder {
    pub fn new() -> Self {
        DtsDecoder {
            qmf: std::array::from_fn(|_| Qmf::new()),
            lfe: Lfe::new(),
            history: [[[0.0; 4]; BANDS]; PRIMARY],
            sub: Box::new([[[0.0; 4 + SUBFRAME]; BANDS]; PRIMARY]),
            swapped: Vec::new(),
        }
    }

    fn reset(&mut self) {
        self.qmf = std::array::from_fn(|_| Qmf::new());
        self.lfe = Lfe::new();
        self.history = [[[0.0; 4]; BANDS]; PRIMARY];
    }

    /// Decodes the core frame at the start of `frame`; what follows the core within the frame (extensions)
    /// and after it is ignored. After an error the next frame starts without history.
    pub fn decode(&mut self, frame: &[u8]) -> Result<Decoded, DtsError> {
        let result = self.decode_checked(frame);
        if result.is_err() {
            self.reset();
        }
        result
    }

    fn decode_checked(&mut self, frame: &[u8]) -> Result<Decoded, DtsError> {
        if form(frame)? == Form::Little {
            let mut swapped = std::mem::take(&mut self.swapped);
            swapped.clear();
            let header = frame.get(..16).ok_or(DtsError::Short)?;
            swapped.extend(header.as_chunks::<2>().0.iter().flat_map(|p| [p[1], p[0]]));
            let h = parse_header(&swapped)?;
            let body = frame.get(..h.frame_bytes.next_multiple_of(2)).ok_or(DtsError::Short)?;
            swapped.clear();
            swapped.extend(body.as_chunks::<2>().0.iter().flat_map(|p| [p[1], p[0]]));
            let result = self.decode_body(&h, &swapped[..h.frame_bytes]);
            self.swapped = swapped;
            return result;
        }
        let h = parse_header(frame)?;
        let body = frame.get(..h.frame_bytes).ok_or(DtsError::Short)?;
        self.decode_body(&h, body)
    }

    fn decode_body(&mut self, h: &Header, body: &[u8]) -> Result<Decoded, DtsError> {
        let mut b = Bits { data: body, pos: 32 };
        read_header(&mut b)?;
        let c = read_coding(&mut b, h)?;
        if !h.hflag {
            self.history = [[[0.0; 4]; BANDS]; PRIMARY];
        }
        let mut pcm = Box::new([[0f32; MAX_SAMPLES]; PLANES]);
        let mut at = 0usize; // subband samples so far
        let blocks = h.samples / 32;
        for _ in 0..c.subframes {
            let s = read_side(&mut b, h, &c)?;
            let len = s.ssc * 8;
            if at + len > blocks {
                return Err(DtsError::Bad("more subframes than the frame holds"));
            }
            self.read_subframe(&mut b, h, &c, &s, &mut pcm, at)?;
            at += len;
        }
        if at != blocks {
            return Err(DtsError::Bad("fewer subframes than the frame holds"));
        }
        Ok(Decoded { header: *h, channels: c.channels + usize::from(h.lff != 0), pcm })
    }

    /// Table 5-29 for one subframe, then joint intensity, sum/difference and the filter banks for its
    /// `s.ssc * 256` samples from sample `at * 32`.
    fn read_subframe(
        &mut self,
        b: &mut Bits<'_>,
        h: &Header,
        c: &Coding,
        s: &Side,
        pcm: &mut [[f32; MAX_SAMPLES]; PLANES],
        at: usize,
    ) -> Result<(), DtsError> {
        let len = s.ssc * 8;
        for ch in 0..c.channels {
            for n in 0..BANDS {
                let row = &mut self.sub[ch][n];
                *row = [0.0; 4 + SUBFRAME];
                row[..4].copy_from_slice(&self.history[ch][n]);
            }
        }
        // High frequency VQ.
        for ch in 0..c.channels {
            for n in coded(c, ch)..c.subs[ch] {
                let index = b.get(10)? as usize;
                let book = large_tables::HIGH_FREQUENCY.ok_or(DtsError::NeedsTable(Table::HighFrequencyVq))?;
                let scale = s.scale[ch][n][0] / 16.0;
                for m in 0..len {
                    self.sub[ch][n][4 + m] = scale * f32::from(book[index][m]);
                }
            }
        }
        // ADPCM needs its coefficients wherever samples are coded.
        let mut coefficients = [[[0f32; 4]; BANDS]; PRIMARY];
        for ch in 0..c.channels {
            for n in 0..coded(c, ch) {
                if s.pmode[ch][n] {
                    let book = large_tables::ADPCM.ok_or(DtsError::NeedsTable(Table::Adpcm))?;
                    let v = book[usize::from(s.pvq[ch][n] & 0xFFF)];
                    coefficients[ch][n] = v.map(|x| f32::from(x) / 8192.0);
                }
            }
        }
        // LFE: 2 x LFF x nSSC decimated samples and their scale.
        let mut lfe = [0f32; 16];
        let decimated = 2 * usize::from(h.lff) * s.ssc;
        if h.lff != 0 {
            for v in &mut lfe[..decimated] {
                *v = b.signed(8)? as f32;
            }
            let index = b.get(8)? as usize; // RMS7
            let scale = *RMS7.get(index).ok_or(DtsError::Bad("LFE scale"))? as f32 * 0.035;
            lfe[..decimated].iter_mut().for_each(|v| *v *= scale);
        }
        let steps: &[u32; 27] = if h.rate == 0x1F { &STEP_LOSSLESS } else { &STEP_LOSSY };
        for sss in 0..s.ssc {
            for ch in 0..c.channels {
                for n in 0..coded(c, ch) {
                    let abits = s.abits[ch][n];
                    let sel = if abits <= 10 && abits > 0 { c.sel[ch][abits - 1] } else { 0 };
                    let mut q = [0i32; 8];
                    read_indices(b, abits, sel, &mut q)?;
                    let tmode = if s.tmode[ch][n] == 0 { s.ssc } else { s.tmode[ch][n] };
                    let scale = s.scale[ch][n][usize::from(sss >= tmode)];
                    let adj = if abits > 0 && abits <= 10 { c.adj[ch][abits - 1] } else { 1.0 };
                    let gain = steps[abits] as f32 / 4_194_304.0 * scale * adj;
                    let row = &mut self.sub[ch][n];
                    for m in 0..8 {
                        row[4 + sss * 8 + m] = q[m] as f32 * gain;
                    }
                    if s.pmode[ch][n] {
                        let k = &coefficients[ch][n];
                        for m in 4 + sss * 8..4 + sss * 8 + 8 {
                            row[m] += k[0] * row[m - 1] + k[1] * row[m - 2] + k[2] * row[m - 3] + k[3] * row[m - 4];
                        }
                    }
                }
            }
            if (sss == s.ssc - 1 || h.aspf) && b.get(16)? != 0xFFFF {
                return Err(DtsError::Bad("DSYNC"));
            }
        }
        for ch in 0..c.channels {
            for n in 0..BANDS {
                self.history[ch][n].copy_from_slice(&self.sub[ch][n][len..len + 4]);
            }
        }
        // C.3.4: joint intensity copies the source's subbands above this channel's.
        for ch in 0..c.channels {
            if c.joinx[ch] > 0 {
                let src = c.joinx[ch] - 1;
                for n in c.subs[ch]..c.subs[src] {
                    let g = s.joint[ch][n];
                    for m in 4..4 + len {
                        self.sub[ch][n][m] = g * self.sub[src][n][m];
                    }
                }
            }
        }
        // C.3.5: sum/difference of the front and the surround pairs.
        let front = match h.amode {
            2..=4 if h.sumf || h.amode == 3 => Some((0, 1)),
            5 | 7 | 9 if h.sumf => Some((1, 2)),
            6 | 8 if h.sumf => Some((0, 1)),
            _ => None,
        };
        let surround = match h.amode {
            8 if h.sums => Some((2, 3)),
            9 if h.sums => Some((3, 4)),
            _ => None,
        };
        for (l, r) in [front, surround].into_iter().flatten() {
            for n in 0..BANDS {
                for m in 4..4 + len {
                    let (a, d) = (self.sub[l][n][m], self.sub[r][n][m]);
                    self.sub[l][n][m] = a + d;
                    self.sub[r][n][m] = a - d;
                }
            }
        }
        let start = at * 32;
        for ch in 0..c.channels {
            for m in 0..len {
                let mut x = [0f32; BANDS];
                for n in 0..BANDS {
                    x[n] = self.sub[ch][n][4 + m];
                }
                let mut out = [0f32; 32];
                self.qmf[ch].synth(&x, h.perfect, &mut out);
                for (o, v) in pcm[ch][start + m * 32..start + m * 32 + 32].iter_mut().zip(out) {
                    *o = v * (OUTPUT_SCALE * SYNTH_GAIN);
                }
            }
        }
        if h.lff != 0 {
            let factor = if h.lff == 1 { 128 } else { 64 };
            let plane = &mut pcm[c.channels][start..start + len * 32];
            self.lfe.interpolate(&lfe[..decimated], factor, plane);
            plane.iter_mut().for_each(|v| *v *= OUTPUT_SCALE);
        }
        Ok(())
    }
}
