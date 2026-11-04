//! Sample entries and RFC 6381 codec strings for the codecs that can be copied into fragmented
//! MP4 (docs/specs/streaming.md §8.4). The configuration records come from Matroska's
//! `CodecPrivate` and are validated before they are trusted.

use super::fmp4::{Mp4Error, put_box, simple_box};
use super::mkv::{Colour, Track, TrackKind};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CodecError {
    #[error("codec {0} is not supported")]
    Unsupported(String),
    #[error("bad codec configuration: {0}")]
    BadConfig(&'static str),
    #[error(transparent)]
    Mp4(#[from] Mp4Error),
}

/// What a playable track needs to be put in a segment.
#[derive(Debug, Clone)]
pub struct Entry {
    /// The finished sample entry box.
    pub sample_entry: Vec<u8>,
    /// For the player's `isTypeSupported` check, e.g. `avc1.640028`.
    pub codec_string: String,
    pub timescale: u32,
}

/// Video timescale: divisible by the usual frame rates (24, 25, 30, 50, 60, 23.976 …).
pub const VIDEO_TIMESCALE: u32 = 90_000;

fn u16be(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn u32be(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn bad(m: &'static str) -> CodecError {
    CodecError::BadConfig(m)
}

fn at(b: &[u8], i: usize) -> Result<u8, CodecError> {
    b.get(i).copied().ok_or_else(|| bad("configuration is too short"))
}

// ---- video -----------------------------------------------------------------------------------

pub fn video_entry(t: &Track) -> Result<Entry, CodecError> {
    let v = t.video.as_ref().ok_or_else(|| bad("video track without video settings"))?;
    let cp = &t.codec_private;
    let mut config = cp.clone();
    let (fourcc, config_box, codec_string): (&[u8; 4], &[u8; 4], String) = match t.codec_id.as_str() {
        "V_MPEG4/ISO/AVC" => {
            if at(cp, 0)? != 1 || cp.len() < 7 {
                return Err(bad("avcC"));
            }
            (b"avc1", b"avcC", format!("avc1.{:02x}{:02x}{:02x}", at(cp, 1)?, at(cp, 2)?, at(cp, 3)?))
        }
        "V_MPEGH/ISO/HEVC" => {
            if at(cp, 0)? != 1 || cp.len() < 23 {
                return Err(bad("hvcC"));
            }
            (b"hvc1", b"hvcC", hevc_string(cp)?)
        }
        "V_AV1" => {
            if cp.len() < 4 || at(cp, 0)? != 0x81 {
                return Err(bad("av1C"));
            }
            (b"av01", b"av1C", av1_string(cp)?)
        }
        "V_VP9" => {
            // Matroska keeps no configuration for VP9: the `vpcC` box is built from what the file says
            // (docs/specs/streaming.md §40).
            let (body, string) = vp9_config(v);
            config = body;
            (b"vp09", b"vpcC", string)
        }
        other => return Err(CodecError::Unsupported(other.to_owned())),
    };
    let width = u16::try_from(v.width).map_err(|_| bad("video width"))?;
    let height = u16::try_from(v.height).map_err(|_| bad("video height"))?;
    if width == 0 || height == 0 {
        return Err(bad("video size"));
    }
    let mut out = Vec::new();
    put_box(&mut out, fourcc, |o| {
        o.extend_from_slice(&[0; 6]);
        u16be(o, 1); // data reference index
        o.extend_from_slice(&[0; 16]);
        u16be(o, width);
        u16be(o, height);
        u32be(o, 0x0048_0000);
        u32be(o, 0x0048_0000);
        u32be(o, 0);
        u16be(o, 1); // frame count
        o.extend_from_slice(&[0; 32]); // compressor name
        u16be(o, 0x0018);
        o.extend_from_slice(&(-1i16).to_be_bytes());
        o.extend(simple_box(config_box, &config)?);
        if let Some(colr) = colr_box(&v.colour)? {
            o.extend(colr);
        }
        Ok(())
    })?;
    Ok(Entry { sample_entry: out, codec_string, timescale: VIDEO_TIMESCALE })
}

/// Largest picture (luma samples) each VP9 level allows, with the level number times ten.
const VP9_LEVELS: [(u64, u8); 9] = [
    (36_864, 10),
    (73_728, 11),
    (122_880, 20),
    (245_760, 21),
    (552_960, 30),
    (983_040, 31),
    (2_228_224, 40),
    (8_912_896, 50),
    (35_651_584, 60),
];

/// The `vpcC` box body and the `vp09.PP.LL.DD` string for a VP9 track the file gives no
/// configuration for. Without reading the bitstream the profile is a guess: 8-bit 4:2:0 (profile 0),
/// or 10-bit (profile 2) when the file says HDR (PQ or HLG transfer). The level is the smallest that
/// holds the picture size.
pub(crate) fn vp9_config(v: &super::mkv::VideoInfo) -> (Vec<u8>, String) {
    let hdr = matches!(v.colour.transfer, Some(16 | 18));
    let (profile, depth) = if hdr { (2u8, 10u8) } else { (0, 8) };
    let pixels = u64::from(v.width).saturating_mul(u64::from(v.height));
    let level = VP9_LEVELS.iter().find(|(max, _)| pixels <= *max).map_or(62, |(_, l)| *l);
    let full = u8::from(v.colour.range == Some(2));
    let (cp, tc, mc) = (v.colour.primaries.unwrap_or(2), v.colour.transfer.unwrap_or(2), v.colour.matrix.unwrap_or(2));
    // version 1, flags 0; profile, level, depth/chroma (4:2:0 co-located)/range; colour; no init data
    let body = vec![1, 0, 0, 0, profile, level, (depth << 4) | (1 << 1) | full, cp, tc, mc, 0, 0];
    (body, format!("vp09.{profile:02}.{level:02}.{depth:02}"))
}

/// `vp09.PP.LL.DD` from a `vpcC` box body (a full box: four bytes of version and flags first).
pub(crate) fn vp9_string(c: &[u8]) -> Result<String, CodecError> {
    let (profile, level, packed) = (at(c, 4)?, at(c, 5)?, at(c, 6)?);
    Ok(format!("vp09.{profile:02}.{level:02}.{:02}", packed >> 4))
}

/// `colr` (nclx) when the file states primaries, transfer and matrix.
fn colr_box(c: &Colour) -> Result<Option<Vec<u8>>, Mp4Error> {
    let (Some(p), Some(t), Some(m)) = (c.primaries, c.transfer, c.matrix) else { return Ok(None) };
    // 0 is reserved and 2 is "unspecified": nothing to signal.
    if [p, t, m].iter().any(|&x| x == 0 || x == 2) {
        return Ok(None);
    }
    let mut body = b"nclx".to_vec();
    u16be(&mut body, u16::from(p));
    u16be(&mut body, u16::from(t));
    u16be(&mut body, u16::from(m));
    body.push(if c.range == Some(2) { 0x80 } else { 0 });
    Ok(Some(simple_box(b"colr", &body)?))
}

/// `hvc1.<profile>.<compat reversed>.<tier+level>[.constraint bytes]` from an hvcC record.
pub(crate) fn hevc_string(cp: &[u8]) -> Result<String, CodecError> {
    let b1 = at(cp, 1)?;
    let space = match b1 >> 6 {
        1 => "A",
        2 => "B",
        3 => "C",
        _ => "",
    };
    let profile = b1 & 0x1F;
    let tier = if b1 & 0x20 != 0 { 'H' } else { 'L' };
    let compat = u32::from_be_bytes([at(cp, 2)?, at(cp, 3)?, at(cp, 4)?, at(cp, 5)?]).reverse_bits();
    let level = at(cp, 12)?;
    let mut constraints: Vec<u8> = cp.get(6..12).ok_or_else(|| bad("hvcC"))?.to_vec();
    while constraints.last() == Some(&0) {
        constraints.pop();
    }
    let mut s = format!("hvc1.{space}{profile}.{compat:X}.{tier}{level}");
    for c in constraints {
        s.push_str(&format!(".{c:X}"));
    }
    Ok(s)
}

/// `av01.<profile>.<level><tier>.<bit depth>` from an av1C record.
pub(crate) fn av1_string(cp: &[u8]) -> Result<String, CodecError> {
    let b1 = at(cp, 1)?;
    let b2 = at(cp, 2)?;
    let profile = b1 >> 5;
    let level = b1 & 0x1F;
    let tier = if b2 & 0x80 != 0 { 'H' } else { 'M' };
    let depth = if b2 & 0x20 != 0 {
        12
    } else if b2 & 0x40 != 0 {
        10
    } else {
        8
    };
    Ok(format!("av01.{profile}.{level:02}{tier}.{depth:02}"))
}

// ---- audio -----------------------------------------------------------------------------------

/// `first_frame` is the first frame of the track, needed for AC-3 and E-AC-3, whose configuration
/// is read from the bitstream.
pub fn audio_entry(t: &Track, first_frame: Option<&[u8]>) -> Result<Entry, CodecError> {
    let a = t.audio.as_ref().ok_or_else(|| bad("audio track without audio settings"))?;
    let cp = &t.codec_private;
    let mut channels = u16::try_from(a.channels).map_err(|_| bad("channel count"))?;
    let rate = a.sample_rate.round();
    if !(8_000.0..=384_000.0).contains(&rate) {
        return Err(bad("sample rate"));
    }
    let mut rate = rate as u32;
    if t.codec_id == "A_EAC3" {
        // The first access unit says what the track is (docs/specs/streaming.md §34): the half rates of fscod2
        // that a container may not name, and the 7.1 that a dependent substream adds to a 5.1 one.
        if let Some(unit) = first_frame {
            let h = crate::codec::eac3::parse_header(unit).map_err(|_| bad("E-AC-3 header"))?;
            let from_frame = crate::codec::eac3::unit_channels(unit).and_then(|c| u16::try_from(c).ok());
            channels = match (from_frame, channels) {
                (Some(8), _) | (_, 8) => 8,
                (Some(c), _) => c,
                (None, c) => c,
            };
            rate = h.sample_rate;
        }
    }
    let (fourcc, child, codec_string): (&[u8; 4], Vec<u8>, String) = match t.codec_id.as_str() {
        "A_AAC" => {
            let aot = aac_object_type(cp)?;
            (b"mp4a", esds(0x40, Some(cp))?, format!("mp4a.40.{aot}"))
        }
        "A_MPEG/L3" => (b"mp4a", esds(0x6B, None)?, "mp4a.6B".to_owned()),
        "A_OPUS" => (b"Opus", dops(cp, channels)?, "opus".to_owned()),
        "A_FLAC" => {
            let blocks = cp.strip_prefix(b"fLaC").ok_or_else(|| bad("FLAC private data"))?;
            if blocks.len() < 4 + 34 {
                return Err(bad("FLAC private data"));
            }
            let mut body = vec![0, 0, 0, 0]; // version and flags
            body.extend_from_slice(blocks);
            (b"fLaC", simple_box(b"dfLa", &body)?, "flac".to_owned())
        }
        "A_AC3" => (
            b"ac-3",
            dac3(first_frame.ok_or_else(|| bad("no frame to read the AC-3 header from"))?)?,
            "ac-3".to_owned(),
        ),
        "A_EAC3" => (
            b"ec-3",
            dec3(first_frame.ok_or_else(|| bad("no frame to read the E-AC-3 header from"))?)?,
            "ec-3".to_owned(),
        ),
        "A_DTS" | "A_DTS/LOSSLESS" => {
            let first = first_frame.ok_or_else(|| bad("no frame to read the DTS header from"))?;
            let lossless = t.codec_id == "A_DTS/LOSSLESS";
            let h = crate::codec::dts::parse_header(first).map_err(|_| bad("DTS header"))?;
            (if lossless { b"dtsl" } else { b"dtsc" }, ddts(&h)?, if lossless { "dtsl" } else { "dtsc" }.to_owned())
        }
        other => return Err(CodecError::Unsupported(other.to_owned())),
    };
    Ok(Entry { sample_entry: audio_sample_entry(fourcc, channels, rate, &child)?, codec_string, timescale: rate })
}

fn audio_sample_entry(fourcc: &[u8; 4], channels: u16, rate: u32, child: &[u8]) -> Result<Vec<u8>, CodecError> {
    let mut out = Vec::new();
    put_box(&mut out, fourcc, |o| {
        o.extend_from_slice(&[0; 6]);
        u16be(o, 1);
        o.extend_from_slice(&[0; 8]);
        u16be(o, channels);
        u16be(o, 16); // sample size
        u16be(o, 0);
        u16be(o, 0);
        // 16.16 fixed point; rates above 65535 do not fit and the mdhd timescale is authoritative.
        u32be(o, rate.min(65_535) << 16);
        o.extend_from_slice(child);
        Ok(())
    })?;
    Ok(out)
}

/// The entry of a FLAC track written by `crate::codec::flac` in frames of `block` samples, on the
/// timescale of the track it replaces.
pub fn flac_entry(channels: usize, rate: u32, block: usize, timescale: u32) -> Result<Entry, CodecError> {
    let count = u16::try_from(channels).map_err(|_| bad("channel count"))?;
    let mut body = vec![0, 0, 0, 0]; // version and flags
    body.extend_from_slice(&[0x80, 0, 0, 34]); // the last metadata block, STREAMINFO
    body.extend_from_slice(&crate::codec::flac::stream_info(rate, u32::from(count), block));
    let sample_entry = audio_sample_entry(b"fLaC", count, rate, &simple_box(b"dfLa", &body)?)?;
    Ok(Entry { sample_entry, codec_string: "flac".to_owned(), timescale })
}

/// The audio object type of an AudioSpecificConfig (5 bits; 31 escapes to 32 + 6 more bits).
pub(crate) fn aac_object_type(asc: &[u8]) -> Result<u32, CodecError> {
    let b0 = at(asc, 0)?;
    let b1 = at(asc, 1)?;
    let aot = u32::from(b0 >> 3);
    let aot = if aot == 31 { 32u32.saturating_add((u32::from(b0 & 0x07) << 3) | u32::from(b1 >> 5)) } else { aot };
    // Object types a browser can be asked about: AAC Main/LC/SSR/LTP, SBR, scalable, ER variants,
    // PS and USAC.
    if matches!(aot, 1..=6 | 17 | 19..=23 | 29 | 39 | 42) { Ok(aot) } else { Err(bad("AAC object type")) }
}

/// `esds` with an MPEG-4 audio decoder config; `asc` is the AudioSpecificConfig (None for MP3).
fn esds(object_type: u8, asc: Option<&[u8]>) -> Result<Vec<u8>, CodecError> {
    // Descriptor lengths use the 4-byte expandable form so the sizes never need re-encoding.
    #[allow(clippy::arithmetic_side_effects)] // shifts and masks of a length checked to be below 2^28
    fn desc(tag: u8, body: &[u8]) -> Result<Vec<u8>, CodecError> {
        let len = u32::try_from(body.len()).map_err(|_| bad("descriptor"))?;
        if len >= 1 << 28 {
            return Err(bad("descriptor"));
        }
        let mut out = vec![
            tag,
            0x80 | ((len >> 21) & 0x7F) as u8,
            0x80 | ((len >> 14) & 0x7F) as u8,
            0x80 | ((len >> 7) & 0x7F) as u8,
            (len & 0x7F) as u8,
        ];
        out.extend_from_slice(body);
        Ok(out)
    }
    let mut dcd = vec![object_type, 0x15, 0, 0, 0];
    dcd.extend_from_slice(&0u32.to_be_bytes()); // max bitrate: unknown
    dcd.extend_from_slice(&0u32.to_be_bytes()); // average bitrate: unknown
    if let Some(asc) = asc {
        dcd.extend(desc(0x05, asc)?);
    }
    let mut es = vec![0, 0, 0]; // ES id and flags
    es.extend(desc(0x04, &dcd)?);
    es.extend(desc(0x06, &[0x02])?);
    let mut body = vec![0, 0, 0, 0];
    body.extend(desc(0x03, &es)?);
    Ok(simple_box(b"esds", &body)?)
}

/// `dOps` from Matroska's OpusHead (little-endian) to the MP4 form (big-endian).
fn dops(head: &[u8], channels: u16) -> Result<Vec<u8>, CodecError> {
    let h = head.strip_prefix(b"OpusHead").ok_or_else(|| bad("OpusHead"))?;
    if h.len() < 11 || at(h, 0)? != 1 {
        return Err(bad("OpusHead"));
    }
    let count = at(h, 1)?;
    if u16::from(count) != channels {
        return Err(bad("Opus channel count"));
    }
    let pre_skip = u16::from_le_bytes([at(h, 2)?, at(h, 3)?]);
    let rate = u32::from_le_bytes([at(h, 4)?, at(h, 5)?, at(h, 6)?, at(h, 7)?]);
    let gain = i16::from_le_bytes([at(h, 8)?, at(h, 9)?]);
    let family = at(h, 10)?;
    let mut body = vec![0, count];
    body.extend_from_slice(&pre_skip.to_be_bytes());
    body.extend_from_slice(&rate.to_be_bytes());
    body.extend_from_slice(&gain.to_be_bytes());
    body.push(family);
    if family != 0 {
        let map = h.get(11..).ok_or_else(|| bad("OpusHead"))?;
        if map.len() < 2usize.saturating_add(usize::from(count)) {
            return Err(bad("Opus channel mapping"));
        }
        body.extend_from_slice(map.get(..2usize.saturating_add(usize::from(count))).unwrap_or_default());
    }
    Ok(simple_box(b"dOps", &body)?)
}

/// `dac3` from the first AC-3 syncframe.
#[allow(clippy::arithmetic_side_effects)] // bit fields of u8 values, shifted within a u32
fn dac3(frame: &[u8]) -> Result<Vec<u8>, CodecError> {
    if frame.get(..2) != Some(&[0x0B, 0x77]) {
        return Err(bad("AC-3 sync word"));
    }
    // syncword(16) crc1(16) fscod(2) frmsizecod(6) bsid(5) bsmod(3) acmod(3) …
    let b4 = at(frame, 4)?;
    let b5 = at(frame, 5)?;
    let b6 = at(frame, 6)?;
    let fscod = b4 >> 6;
    let frmsizecod = b4 & 0x3F;
    let bsid = b5 >> 3;
    let bsmod = b5 & 0x07;
    let acmod = b6 >> 5;
    let mut bits = b6 << 3; // the bits after acmod, left aligned
    if acmod & 1 != 0 && acmod != 1 {
        bits <<= 2; // cmixlev
    }
    if acmod & 4 != 0 {
        bits <<= 2; // surmixlev
    }
    if acmod == 2 {
        bits <<= 2; // dsurmod
    }
    let lfeon = bits >> 7;
    if fscod == 3 || frmsizecod > 37 {
        return Err(bad("AC-3 header"));
    }
    let rate_code = frmsizecod >> 1;
    // fscod(2) bsid(5) bsmod(3) acmod(3) lfeon(1) bit_rate_code(5) reserved(5) = 24 bits
    let v: u32 = (u32::from(fscod) << 22)
        | (u32::from(bsid) << 17)
        | (u32::from(bsmod) << 14)
        | (u32::from(acmod) << 11)
        | (u32::from(lfeon) << 10)
        | (u32::from(rate_code) << 5);
    Ok(simple_box(b"dac3", &v.to_be_bytes()[1..])?)
}

/// `dec3` for a single independent substream, from the first E-AC-3 syncframe.
#[allow(clippy::arithmetic_side_effects)] // bit fields of small values; the data rate arithmetic stays below 2^25
fn dec3(frame: &[u8]) -> Result<Vec<u8>, CodecError> {
    if frame.get(..2) != Some(&[0x0B, 0x77]) {
        return Err(bad("E-AC-3 sync word"));
    }
    // strmtyp(2) substreamid(3) frmsiz(11) | fscod(2) numblkscod(2) acmod(3) lfeon(1) | bsid(5) …
    let b2 = at(frame, 2)?;
    let b3 = at(frame, 3)?;
    let b4 = at(frame, 4)?;
    let b5 = at(frame, 5)?;
    let frmsiz = (u16::from(b2 & 0x07) << 8) | u16::from(b3);
    let fscod = b4 >> 6;
    // fscod 3 says a half rate (fscod2 follows, six blocks). The box has only the two bits and no name for the
    // half rates, so it holds the reserved code 3; the sample entry's own rate field says which rate it is.
    let blocks = match (fscod, (b4 >> 4) & 3) {
        (3, _) | (_, 3) => 6u32,
        (_, 0) => 1,
        (_, 1) => 2,
        _ => 3,
    };
    let acmod = (b4 >> 1) & 7;
    let lfeon = b4 & 1;
    let bsid = b5 >> 3;
    // Data rate in kbit/s: frame bytes * 8 * sample rate / (blocks * 256 samples) / 1000.
    let rate_hz = crate::codec::eac3::parse_header(frame).map_or(48_000, |h| h.sample_rate);
    let bytes = (u32::from(frmsiz) + 1) * 2;
    let data_rate = (bytes * 8 * (rate_hz / 100)).checked_div(blocks * 256 * 10).unwrap_or(0);
    let mut bits: u32 = 0;
    bits = (bits << 13) | (data_rate & 0x1FFF);
    bits <<= 3; // num_ind_sub - 1 = 0
    // Second part: fscod(2) bsid(5) reserved(1) asvc(1) bsmod(3) acmod(3) lfeon(1) reserved(3) num_dep_sub(4) reserved(1)
    let mut tail: u32 = 0;
    tail = (tail << 2) | u32::from(fscod);
    tail = (tail << 5) | u32::from(bsid);
    tail <<= 1; // reserved
    tail <<= 1; // asvc
    tail <<= 3; // bsmod: not read from the first frame, 0 = main audio
    tail = (tail << 3) | u32::from(acmod);
    tail = (tail << 1) | u32::from(lfeon);
    tail <<= 3; // reserved
    tail <<= 4; // num_dep_sub
    tail <<= 1; // reserved
    let mut body = Vec::new();
    body.extend_from_slice(&u16::try_from(bits).map_err(|_| bad("E-AC-3 data rate"))?.to_be_bytes());
    body.extend_from_slice(&tail.to_be_bytes()[1..]);
    Ok(simple_box(b"dec3", &body)?)
}

/// `ddts` (ETSI TS 102 114 Annex E.2.2.3) for a stream whose core frames look like `h`.
fn ddts(h: &crate::codec::dts::Header) -> Result<Vec<u8>, CodecError> {
    use crate::codec::dts::Speaker;
    let layout = h.speakers().iter().fold(0u16, |m, s| {
        m | match s {
            Speaker::Mono | Speaker::Centre => 0x1,
            Speaker::Left | Speaker::Right => 0x2,
            Speaker::LeftSurround | Speaker::RightSurround => 0x4,
            Speaker::Lfe => 0x8,
            Speaker::Surround => 0x10,
        }
    });
    let duration = match h.samples {
        4096.. => 3u32,
        2048.. => 2,
        1024.. => 1,
        _ => 0,
    };
    let bit_rate = h.bit_rate().unwrap_or(0);
    let mut body = Vec::new();
    body.extend_from_slice(&h.sample_rate.to_be_bytes());
    body.extend_from_slice(&bit_rate.to_be_bytes()); // maxBitrate
    body.extend_from_slice(&bit_rate.to_be_bytes()); // avgBitrate
    body.push(16); // pcmSampleDepth
    // FrameDuration(2) StreamConstruction(5) CoreLFEPresent(1) CoreLayout(6) CoreSize(14) StereoDownmix(1)
    // RepresentationType(3) ChannelLayout(16) MultiAssetFlag(1) LBRDurationMod(1) ReservedBoxPresent(1) Reserved(5)
    let core_layout = if matches!(h.amode, 1 | 3) { 31 } else { u32::from(h.amode) };
    let word: u32 = (duration << 30)
        | (1 << 25) // StreamConstruction 1: the core alone
        | (u32::from(h.lfe()) << 24)
        | (core_layout << 18)
        | (u32::try_from(h.frame_bytes).unwrap_or(0).min(0x3FFF) << 4); // CoreSize; no downmix, representation 0
    body.extend_from_slice(&word.to_be_bytes());
    body.extend_from_slice(&layout.to_be_bytes());
    body.push(0);
    Ok(simple_box(b"ddts", &body)?)
}

/// Whether the track is one this module can describe.
pub fn is_supported(t: &Track) -> bool {
    t.unsupported.is_none()
        && match t.kind {
            TrackKind::Video => {
                matches!(t.codec_id.as_str(), "V_MPEG4/ISO/AVC" | "V_MPEGH/ISO/HEVC" | "V_AV1" | "V_VP9")
            }
            TrackKind::Audio => {
                matches!(
                    t.codec_id.as_str(),
                    "A_AAC" | "A_MPEG/L3" | "A_OPUS" | "A_FLAC" | "A_AC3" | "A_EAC3" | "A_DTS" | "A_DTS/LOSSLESS"
                )
            }
            _ => false,
        }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use bytes::Bytes;

    use super::*;
    use crate::remux::blocks::{TrackRule, parse_cluster};
    use crate::remux::fixtures::{AV1, H264, HEVC};
    use crate::remux::fmp4::tests::{boxes, find};
    use crate::remux::mkv::{self, MkvIndex};
    use crate::vfs::read::MemFile;

    async fn tracks(bytes: &[u8]) -> (MemFile, MkvIndex) {
        let src = MemFile(bytes.to_vec());
        let index = mkv::open(&src).await.unwrap();
        (src, index)
    }

    /// The first frame of track `n`.
    async fn first_frame(src: &MemFile, index: &MkvIndex, n: u64) -> Bytes {
        let (cluster, _) = mkv::read_cluster(src, index.cues[0].cluster_pos).await.unwrap();
        let rules = [TrackRule { number: n, strip: None, frame_units: None }];
        parse_cluster(&cluster, &rules).unwrap().remove(0).data
    }

    #[tokio::test]
    async fn codec_strings_match_what_ffprobe_reports() {
        // ffprobe: H.264 High level 12; HEVC Main level 60 (2.0); AV1 Main level 0, 8 bit.
        let (_, i) = tracks(H264).await;
        assert_eq!(video_entry(&i.tracks[0]).unwrap().codec_string, "avc1.64000c");
        let (_, i) = tracks(HEVC).await;
        assert_eq!(video_entry(&i.tracks[0]).unwrap().codec_string, "hvc1.1.6.L60.90");
        let (_, i) = tracks(AV1).await;
        assert_eq!(video_entry(&i.tracks[0]).unwrap().codec_string, "av01.0.00M.08");
    }

    #[tokio::test]
    async fn the_video_sample_entry_carries_size_and_the_unchanged_config() {
        for (bytes, fourcc, cfg) in [(H264, b"avc1", b"avcC"), (HEVC, b"hvc1", b"hvcC"), (AV1, b"av01", b"av1C")] {
            let (_, i) = tracks(bytes).await;
            let t = &i.tracks[0];
            let e = video_entry(t).unwrap();
            assert_eq!(e.timescale, 90_000);
            let top = boxes(&e.sample_entry);
            assert_eq!(&top[0].0, fourcc);
            let body = top[0].1;
            assert_eq!(u16::from_be_bytes(body[24..26].try_into().unwrap()), t.video.as_ref().unwrap().width as u16);
            assert_eq!(u16::from_be_bytes(body[26..28].try_into().unwrap()), t.video.as_ref().unwrap().height as u16);
            assert_eq!(find(&body[78..], &[cfg]), &t.codec_private[..], "config copied unchanged");
        }
    }

    #[tokio::test]
    async fn audio_entries_for_aac_opus_flac() {
        let (_, i) = tracks(H264).await;
        let e = audio_entry(&i.tracks[1], None).unwrap();
        assert_eq!((e.codec_string.as_str(), e.timescale), ("mp4a.40.2", 48_000));
        let body = boxes(&e.sample_entry)[0].1;
        let esds = find(&body[28..], &[b"esds"]);
        // The AudioSpecificConfig sits in the DecoderSpecificInfo (tag 5) and is copied unchanged.
        let asc = &i.tracks[1].codec_private;
        assert!(esds.windows(asc.len()).any(|w| w == asc.as_slice()));
        assert_eq!(u16::from_be_bytes(body[16..18].try_into().unwrap()), 1, "channels");

        let (_, i) = tracks(HEVC).await;
        let e = audio_entry(&i.tracks[1], None).unwrap();
        assert_eq!(e.codec_string, "opus");
        let body = boxes(&e.sample_entry)[0].1;
        let dops = find(&body[28..], &[b"dOps"]);
        let head = &i.tracks[1].codec_private;
        assert_eq!(dops[0], 0, "version");
        assert_eq!(dops[1], head[9], "channel count");
        assert_eq!(
            u16::from_be_bytes([dops[2], dops[3]]),
            u16::from_le_bytes([head[10], head[11]]),
            "pre-skip, endianness swapped"
        );
        assert_eq!(
            u32::from_be_bytes(dops[4..8].try_into().unwrap()),
            u32::from_le_bytes(head[12..16].try_into().unwrap())
        );

        let (_, i) = tracks(AV1).await;
        let e = audio_entry(&i.tracks[1], None).unwrap();
        assert_eq!(e.codec_string, "flac");
        let body = boxes(&e.sample_entry)[0].1;
        let dfla = find(&body[28..], &[b"dfLa"]);
        assert_eq!(&dfla[..4], &[0, 0, 0, 0]);
        assert_eq!(dfla[4], 0x80, "STREAMINFO, flagged as the last metadata block");
        assert_eq!(&dfla[5..8], &[0, 0, 34]);
    }

    #[tokio::test]
    async fn ac3_is_described_from_its_first_frame() {
        let (src, i) = tracks(H264).await;
        let ac3 = &i.tracks[2];
        assert_eq!(ac3.codec_id, "A_AC3");
        assert!(matches!(audio_entry(ac3, None), Err(CodecError::BadConfig(_))));
        let frame = first_frame(&src, &i, ac3.number).await;
        let e = audio_entry(ac3, Some(&frame)).unwrap();
        assert_eq!(e.codec_string, "ac-3");
        let body = boxes(&e.sample_entry)[0].1;
        let dac3 = find(&body[28..], &[b"dac3"]);
        let v = u32::from_be_bytes([0, dac3[0], dac3[1], dac3[2]]);
        // ffprobe: 48 kHz, mono, 96 kbit/s.
        assert_eq!(v >> 22, 0, "fscod: 48 kHz");
        assert_eq!((v >> 11) & 7, 1, "acmod: 1/0 (mono)");
        assert_eq!((v >> 10) & 1, 0, "no LFE");
        assert_eq!((v >> 5) & 0x1F, 6, "bit rate code 6 = 96 kbit/s");
    }

    #[test]
    fn a_half_rate_frame_gets_a_dec3_with_the_reserved_rate_code_and_six_blocks() {
        // fscod 3, fscod2 0 (24 kHz), acmod 7, lfe 1, bsid 16; 1536 bytes per frame of 1536 samples at 24 kHz is 192 kbit/s.
        let frame = [0x0B, 0x77, 0x02, 0xFF, 0xCF, 0x80, 0, 0];
        let e = dec3(&frame).unwrap();
        let body = boxes(&e)[0].1;
        assert_eq!(u16::from_be_bytes([body[0], body[1]]) >> 3, 192);
        assert_eq!(body[2] >> 6, 3, "fscod");
        let sample_entry = audio_sample_entry(b"ec-3", 6, 24_000, &e).unwrap();
        assert_eq!(crate::remux::audioconv::entry_format(&sample_entry), Some((6, 24_000)));
    }

    #[test]
    fn eac3_header_to_dec3() {
        // sync, strmtyp 0 / substream 0 / frmsiz 767 (1536 bytes), fscod 0, 6 blocks, acmod 7, lfe 1, bsid 16.
        let frame = [0x0B, 0x77, 0x02, 0xFF, 0x3F, 0x80, 0, 0];
        let e = dec3(&frame).unwrap();
        let body = boxes(&e)[0].1;
        let rate = u16::from_be_bytes([body[0], body[1]]) >> 3;
        assert_eq!(rate, 384, "1536 bytes per 1536 samples at 48 kHz is 384 kbit/s");
        assert_eq!(body.len(), 5);
        assert!(dec3(&[0, 0, 0, 0, 0, 0]).is_err());
    }

    #[test]
    fn unsupported_and_broken_configs_are_errors() {
        use crate::remux::mkv::{AudioInfo, Colour, VideoInfo};
        let base = |codec: &str, private: Vec<u8>, kind| Track {
            number: 1,
            uid: 0,
            kind,
            codec_id: codec.into(),
            codec_private: private,
            language: "eng".into(),
            name: String::new(),
            default: true,
            forced: false,
            default_duration_ns: None,
            video: Some(VideoInfo { width: 640, height: 360, colour: Colour::default() }),
            audio: Some(AudioInfo { sample_rate: 48_000.0, channels: 2, bit_depth: None }),
            header_strip: None,
            zlib: false,
            unsupported: None,
        };
        assert!(matches!(video_entry(&base("V_VP8", vec![], TrackKind::Video)), Err(CodecError::Unsupported(_))));
        assert!(matches!(
            audio_entry(&base("A_TRUEHD", vec![], TrackKind::Audio), None),
            Err(CodecError::Unsupported(_))
        ));
        for private in [vec![], vec![1, 2], vec![0; 30]] {
            for codec in ["V_MPEG4/ISO/AVC", "V_MPEGH/ISO/HEVC", "V_AV1"] {
                assert!(video_entry(&base(codec, private.clone(), TrackKind::Video)).is_err(), "{codec} {private:?}");
            }
        }
        for private in [vec![], vec![0x12], b"OpusHead".to_vec(), b"fLaC".to_vec(), b"OpusHeadxxxxxxxxxxxxxxx".to_vec()]
        {
            for codec in ["A_AAC", "A_OPUS", "A_FLAC"] {
                let r = audio_entry(&base(codec, private.clone(), TrackKind::Audio), None);
                assert!(r.is_err(), "{codec} {private:?}");
            }
        }
        assert!(audio_entry(&base("A_AAC", vec![0x12, 0x10], TrackKind::Audio), None).is_ok());
        let mut zero = base("V_MPEG4/ISO/AVC", vec![1, 100, 0, 40, 0xFF, 0xE1, 0], TrackKind::Video);
        zero.video = Some(VideoInfo { width: 0, height: 360, colour: Colour::default() });
        assert!(video_entry(&zero).is_err());
        let mut odd_rate = base("A_AAC", vec![0x12, 0x10], TrackKind::Audio);
        odd_rate.audio = Some(AudioInfo { sample_rate: 5.0, channels: 2, bit_depth: None });
        assert!(audio_entry(&odd_rate, None).is_err());
    }

    #[test]
    fn colour_is_signalled_only_when_specified() {
        let hdr = Colour { primaries: Some(9), transfer: Some(16), matrix: Some(9), range: Some(1) };
        let b = colr_box(&hdr).unwrap().unwrap();
        assert_eq!(&b[8..12], b"nclx");
        assert_eq!(u16::from_be_bytes([b[12], b[13]]), 9);
        assert_eq!(u16::from_be_bytes([b[14], b[15]]), 16);
        assert_eq!(b[18], 0, "limited range");
        assert_eq!(colr_box(&Colour { range: Some(2), ..hdr.clone() }).unwrap().unwrap()[18], 0x80);
        assert!(colr_box(&Colour::default()).unwrap().is_none());
        assert!(
            colr_box(&Colour { primaries: Some(2), transfer: Some(2), matrix: Some(2), range: None })
                .unwrap()
                .is_none()
        );
    }
}

/// Samples per frame (at the track's own rate) when the codec fixes it and the frame says so; `None`
/// otherwise, and the caller falls back to the container's timestamps.
pub fn frame_samples(t: &Track, frame: &[u8]) -> Option<u32> {
    match t.codec_id.as_str() {
        // AAC-LC: 1024 samples, or 960 when the AudioSpecificConfig's frameLengthFlag is set.
        "A_AAC" => {
            let b0 = *t.codec_private.first()?;
            let b1 = *t.codec_private.get(1)?;
            let freq_index = ((b0 & 0x07) << 1) | (b1 >> 7);
            if b0 >> 3 != 2 || freq_index == 15 {
                return None;
            }
            // aot(5) freq index(4) channels(4) frameLengthFlag(1): the flag is bit 13.
            Some(if b1 & 0x04 != 0 { 960 } else { 1024 })
        }
        "A_AC3" => (frame.get(..2) == Some(&[0x0B, 0x77])).then_some(1536),
        "A_EAC3" => {
            if frame.get(..2) != Some(&[0x0B, 0x77]) {
                return None;
            }
            let b4 = *frame.get(4)?;
            if b4 >> 6 == 3 {
                return None; // reduced sample rate: the block count is coded differently
            }
            Some(match (b4 >> 4) & 3 {
                0 => 256,
                1 => 512,
                2 => 768,
                _ => 1536,
            })
        }
        "A_DTS" | "A_DTS/LOSSLESS" => {
            crate::codec::dts::parse_header(frame).ok().and_then(|h| u32::try_from(h.samples).ok())
        }
        "A_OPUS" => opus_samples(frame),
        _ => None,
    }
}

/// Samples (at 48 kHz) in one Opus packet, from its TOC byte (RFC 6716 §3.1).
fn opus_samples(packet: &[u8]) -> Option<u32> {
    let toc = *packet.first()?;
    let config = toc >> 3;
    // Frame length in 2.5 ms units ×2 (so 2.5 ms is 1 and 60 ms is 24).
    let half_ms: u32 = match config {
        0..=11 => [20, 40, 80, 120].get(usize::from(config % 4)).copied()?,
        12..=15 => [20, 40].get(usize::from(config % 2)).copied()?,
        _ => [5, 10, 20, 40].get(usize::from(config % 4)).copied()?,
    };
    let frames = match toc & 3 {
        0 => 1u32,
        1 | 2 => 2,
        _ => u32::from(*packet.get(1)? & 0x3F),
    };
    if frames == 0 {
        return None;
    }
    let samples = frames.checked_mul(half_ms)?.checked_mul(24)?; // half-ms × 24 = samples at 48 kHz
    (samples <= 5760).then_some(samples)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod frame_size_tests {
    use super::*;
    use crate::remux::mkv::{AudioInfo, Track};

    fn track(codec: &str, private: &[u8]) -> Track {
        Track {
            number: 1,
            uid: 0,
            kind: TrackKind::Audio,
            codec_id: codec.into(),
            codec_private: private.to_vec(),
            language: "und".into(),
            name: String::new(),
            default: true,
            forced: false,
            default_duration_ns: None,
            video: None,
            audio: Some(AudioInfo { sample_rate: 48_000.0, channels: 2, bit_depth: None }),
            header_strip: None,
            zlib: false,
            unsupported: None,
        }
    }

    #[test]
    fn a_dts_track_is_described_from_its_first_core_frame() {
        let stream = include_bytes!("../../tests/fixtures/dts/s51_48.dts");
        let mut t = track("A_DTS", &[]);
        t.audio = Some(AudioInfo { sample_rate: 48_000.0, channels: 6, bit_depth: None });
        let e = audio_entry(&t, Some(stream)).unwrap();
        assert_eq!((e.codec_string.as_str(), e.timescale), ("dtsc", 48_000));
        assert_eq!(&e.sample_entry[4..8], b"dtsc");
        let ddts = e.sample_entry.windows(4).position(|w| w == b"ddts").unwrap();
        let body = &e.sample_entry[ddts + 4..];
        // 48 kHz, the 1411.2 kbit/s of the stream, 16 bits, then FrameDuration 0 (512), StreamConstruction 1,
        // an LFE, layout 9 (3/2) and the core size (1884 bytes).
        assert_eq!(u32::from_be_bytes(body[..4].try_into().unwrap()), 48_000);
        assert_eq!(u32::from_be_bytes(body[4..8].try_into().unwrap()), 1_411_200);
        assert_eq!(body[12], 16);
        let word = u32::from_be_bytes(body[13..17].try_into().unwrap());
        assert_eq!((word >> 30, (word >> 25) & 31, (word >> 24) & 1, (word >> 18) & 63), (0, 1, 1, 9));
        assert_eq!((word >> 4) & 0x3FFF, 1884);
        assert_eq!(u16::from_be_bytes(body[17..19].try_into().unwrap()), 0x1 | 0x4 | 0x2 | 0x8, "C, L R, Ls Rs, LFE");
        assert_eq!(crate::remux::audioconv::ddts_samples(&e.sample_entry), Some(512));
        let lossless = Track { codec_id: "A_DTS/LOSSLESS".into(), ..t.clone() };
        assert_eq!(audio_entry(&lossless, Some(stream)).unwrap().codec_string, "dtsl");
        assert!(audio_entry(&t, None).is_err(), "no frame, no header");
        assert!(audio_entry(&t, Some(&stream[..8])).is_err());
        assert!(is_supported(&t) && is_supported(&lossless));
        assert_eq!(frame_samples(&t, stream), Some(512));
        assert_eq!(frame_samples(&t, &[0; 20]), None);
    }

    #[test]
    fn opus_packet_durations() {
        // TOC = config << 3 | stereo << 2 | code.
        let toc = |config: u8, code: u8| (config << 3) | code;
        assert_eq!(opus_samples(&[toc(19, 0)]), Some(960), "CELT 20 ms, one frame");
        assert_eq!(opus_samples(&[toc(19, 1), 0]), Some(1920), "two frames");
        assert_eq!(opus_samples(&[toc(19, 3), 3]), Some(2880), "code 3 with 3 frames");
        assert_eq!(opus_samples(&[toc(16, 0)]), Some(120), "CELT 2.5 ms");
        assert_eq!(opus_samples(&[toc(3, 0)]), Some(2880), "SILK 60 ms");
        assert_eq!(opus_samples(&[toc(13, 0)]), Some(960), "hybrid 20 ms");
        assert_eq!(opus_samples(&[toc(3, 3), 3]), None, "3 x 60 ms exceeds the 120 ms limit");
        assert_eq!(opus_samples(&[toc(19, 3), 0]), None, "zero frames");
        assert_eq!(opus_samples(&[]), None);
    }

    #[test]
    fn aac_ac3_and_eac3_frame_sizes() {
        // AAC-LC, 48 kHz (index 3), stereo: 00010 0011 0010 0 ...
        assert_eq!(frame_samples(&track("A_AAC", &[0x11, 0x90]), &[]), Some(1024));
        assert_eq!(frame_samples(&track("A_AAC", &[0x11, 0x94]), &[]), Some(960), "frameLengthFlag");
        assert_eq!(
            frame_samples(&track("A_AAC", &[0x2B, 0x11, 0x88]), &[]),
            None,
            "HE-AAC: the duration depends on SBR"
        );
        assert_eq!(frame_samples(&track("A_AC3", &[]), &[0x0B, 0x77, 0, 0]), Some(1536));
        assert_eq!(frame_samples(&track("A_AC3", &[]), &[0, 0]), None);
        assert_eq!(frame_samples(&track("A_EAC3", &[]), &[0x0B, 0x77, 0x02, 0xFF, 0x3F, 0x80]), Some(1536));
        assert_eq!(frame_samples(&track("A_EAC3", &[]), &[0x0B, 0x77, 0x02, 0xFF, 0x0F, 0x80]), Some(256));
        assert_eq!(frame_samples(&track("A_FLAC", &[]), &[1, 2, 3]), None);
    }
}
