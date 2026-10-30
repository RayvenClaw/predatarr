//! FLV reader (docs/specs/streaming.md §15.3): the header, the tags that configure the decoders,
//! the `onMetaData` script (duration, size, keyframe index) and, for files without a keyframe
//! index, a scan of the tag headers. The input is untrusted: every length is checked against the
//! data in hand and capped.

use super::codec::CodecError;
use crate::vfs::read::{ReadAt, ReadError};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FlvError {
    #[error("not an FLV file")]
    NotFlv,
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
    #[error("corrupt FLV: {0}")]
    Corrupt(&'static str),
    #[error("read failed: {0}")]
    Read(#[from] ReadError),
    #[error(transparent)]
    Codec(#[from] CodecError),
}

fn bad(m: &'static str) -> FlvError {
    FlvError::Corrupt(m)
}

/// Where to look for the decoder configuration and the metadata.
const HEAD_WINDOW: usize = 1 << 20;
const HEAD_TAGS: usize = 1024;
/// Without a keyframe index the tag headers are scanned, which reads the whole file.
pub const MAX_SCAN: u64 = 256 << 20;
const SCAN_BLOCK: usize = 1 << 20;
const MAX_KEYFRAMES: usize = 1 << 20;

pub const TAG_AUDIO: u8 = 8;
pub const TAG_VIDEO: u8 = 9;
pub const TAG_SCRIPT: u8 = 18;
/// A tag header is 11 bytes, a tag's data is followed by its 4-byte size.
pub const TAG_HEAD: usize = 11;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TagHead {
    pub kind: u8,
    pub size: u32,
    /// Milliseconds, extension byte included.
    pub ts: u32,
}

pub fn tag_head(b: &[u8]) -> Option<TagHead> {
    let h = b.get(..TAG_HEAD)?;
    let kind = *h.first()? & 0x1F;
    let size = u32::from_be_bytes([0, *h.get(1)?, *h.get(2)?, *h.get(3)?]);
    let ts = u32::from_be_bytes([*h.get(7)?, *h.get(4)?, *h.get(5)?, *h.get(6)?]);
    Some(TagHead { kind, size, ts })
}

/// The complete tags of `buf` (which starts at a tag): header and body. A tag cut off by the end of
/// the buffer ends the walk.
pub struct Tags<'a> {
    buf: &'a [u8],
    pos: usize,
}

pub fn tags(buf: &[u8]) -> Tags<'_> {
    Tags { buf, pos: 0 }
}

impl<'a> Tags<'a> {
    /// Offset in the buffer of the next tag.
    pub fn offset(&self) -> usize {
        self.pos
    }
}

impl<'a> Iterator for Tags<'a> {
    type Item = (TagHead, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let rest = self.buf.get(self.pos..)?;
        let head = tag_head(rest)?;
        let body_end = TAG_HEAD.checked_add(usize::try_from(head.size).ok()?)?;
        let body = rest.get(TAG_HEAD..body_end)?;
        // The 4-byte size after the data is skipped; a buffer that ends before it ends the walk next time.
        self.pos = self.pos.checked_add(body_end)?.checked_add(4)?;
        Some((head, body))
    }
}

// ---- video and audio tag bodies -----------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoKind {
    Avc,
    Hevc,
    Av1,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VideoPacket<'a> {
    /// The decoder configuration record (`avcC`, `hvcC`, `av1C`).
    Config(VideoKind, &'a [u8]),
    Frame {
        kind: VideoKind,
        key: bool,
        cto: i32,
        data: &'a [u8],
    },
    /// A tag that carries no sample (end of sequence, command frames, metadata).
    Skip,
    /// A codec the player cannot use.
    Refused(String),
}

fn si24(b: &[u8]) -> Option<i32> {
    // The three bytes become the top of an i32; the arithmetic shift back sign-extends them.
    Some(i32::from_be_bytes([*b.first()?, *b.get(1)?, *b.get(2)?, 0]) >> 8)
}

fn video_codec_name(id: u8) -> String {
    match id {
        2 => "Sorenson H.263".to_owned(),
        3 => "Screen Video".to_owned(),
        4 => "VP6".to_owned(),
        5 => "VP6 with alpha".to_owned(),
        6 => "Screen Video 2".to_owned(),
        n => format!("FLV video codec {n}"),
    }
}

pub fn video_packet(body: &[u8]) -> Option<VideoPacket<'_>> {
    let b0 = *body.first()?;
    if b0 & 0x80 != 0 {
        // Enhanced FLV: packet type in the low nibble, a FourCC after the first byte.
        let (frame_type, packet_type) = ((b0 >> 4) & 7, b0 & 0x0F);
        let kind = match body.get(1..5)? {
            b"hvc1" => VideoKind::Hevc,
            b"av01" => VideoKind::Av1,
            other => {
                let name: String =
                    other.iter().map(|b| if b.is_ascii_graphic() { char::from(*b) } else { '?' }).collect();
                return Some(VideoPacket::Refused(name));
            }
        };
        return Some(match packet_type {
            0 => VideoPacket::Config(kind, body.get(5..)?),
            1 if frame_type != 5 => {
                VideoPacket::Frame { kind, key: frame_type == 1, cto: si24(body.get(5..8)?)?, data: body.get(8..)? }
            }
            3 if frame_type != 5 => VideoPacket::Frame { kind, key: frame_type == 1, cto: 0, data: body.get(5..)? },
            _ => VideoPacket::Skip,
        });
    }
    let (frame_type, codec) = (b0 >> 4, b0 & 0x0F);
    let kind = match codec {
        7 => VideoKind::Avc,
        12 => VideoKind::Hevc,
        other => return Some(VideoPacket::Refused(video_codec_name(other))),
    };
    if frame_type == 5 {
        return Some(VideoPacket::Skip);
    }
    let cto = si24(body.get(2..5)?)?;
    let data = body.get(5..)?;
    Some(match *body.get(1)? {
        0 => VideoPacket::Config(kind, data),
        1 => VideoPacket::Frame { kind, key: frame_type == 1, cto, data },
        _ => VideoPacket::Skip,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioPacket<'a> {
    /// The AudioSpecificConfig of AAC.
    AacConfig(&'a [u8]),
    Aac(&'a [u8]),
    Mp3(&'a [u8]),
    Refused(String),
}

fn audio_codec_name(id: u8) -> String {
    match id {
        0 | 3 => "uncompressed audio".to_owned(),
        1 => "ADPCM".to_owned(),
        4..=6 => "Nellymoser".to_owned(),
        7 | 8 => "G.711".to_owned(),
        11 => "Speex".to_owned(),
        n => format!("FLV audio codec {n}"),
    }
}

pub fn audio_packet(body: &[u8]) -> Option<AudioPacket<'_>> {
    let format = *body.first()? >> 4;
    Some(match format {
        2 | 14 => AudioPacket::Mp3(body.get(1..)?),
        10 => match *body.get(1)? {
            0 => AudioPacket::AacConfig(body.get(2..)?),
            _ => AudioPacket::Aac(body.get(2..)?),
        },
        other => AudioPacket::Refused(audio_codec_name(other)),
    })
}

// ---- MP3 frame headers ----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mp3Header {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: u32,
    /// Bytes of the frame, header included.
    pub frame_len: usize,
}

/// A Layer III frame header at the start of `b`.
pub fn mp3_header(b: &[u8]) -> Option<Mp3Header> {
    let h = u32::from_be_bytes(b.get(..4)?.try_into().ok()?);
    if h >> 21 != 0x7FF {
        return None;
    }
    let version = (h >> 19) & 3; // 3 = MPEG1, 2 = MPEG2, 0 = MPEG2.5
    let layer = (h >> 17) & 3;
    if version == 1 || layer != 1 {
        return None;
    }
    let bitrate_index = usize::try_from((h >> 12) & 15).ok()?;
    let rate_index = usize::try_from((h >> 10) & 3).ok()?;
    if bitrate_index == 0 || bitrate_index == 15 || rate_index == 3 {
        return None;
    }
    let mpeg1 = version == 3;
    const BR1: [u32; 14] = [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
    const BR2: [u32; 14] = [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let table = if mpeg1 { &BR1 } else { &BR2 };
    let bitrate = table.get(bitrate_index.checked_sub(1)?).copied()?.checked_mul(1000)?;
    let base: [u32; 3] = [44_100, 48_000, 32_000];
    let divisor = match version {
        3 => 1,
        2 => 2,
        _ => 4,
    };
    let sample_rate = base.get(rate_index)?.checked_div(divisor)?;
    let samples = if mpeg1 { 1152 } else { 576 };
    let padding = (h >> 9) & 1;
    let coefficient: u32 = if mpeg1 { 144 } else { 72 };
    let frame_len =
        usize::try_from(coefficient.checked_mul(bitrate)?.checked_div(sample_rate)?.checked_add(padding)?).ok()?;
    let channels = if (h >> 6) & 3 == 3 { 1 } else { 2 };
    Some(Mp3Header { sample_rate, channels, samples, frame_len })
}

/// The samples one MP3 tag holds, by walking its frames; `None` when it does not start with a frame.
pub fn mp3_samples(mut b: &[u8]) -> Option<u32> {
    let mut total = 0u32;
    for _ in 0..64 {
        let Some(h) = mp3_header(b) else { break };
        total = total.checked_add(h.samples)?;
        match b.get(h.frame_len..) {
            Some(rest) if !rest.is_empty() => b = rest,
            _ => break,
        }
    }
    (total > 0).then_some(total)
}

// ---- onMetaData (AMF0) -----------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Meta {
    pub duration: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    /// `(times in seconds, byte positions)` of the keyframes.
    pub keyframes: Option<(Vec<f64>, Vec<f64>)>,
}

struct Amf<'a> {
    b: &'a [u8],
    pos: usize,
}

enum Value {
    Number(f64),
    Array(Vec<f64>),
    Object(Meta),
    Other,
}

impl<'a> Amf<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.pos..self.pos.checked_add(n)?)?;
        self.pos = self.pos.checked_add(n)?;
        Some(s)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    fn u16(&mut self) -> Option<usize> {
        Some(usize::from(u16::from_be_bytes(self.take(2)?.try_into().ok()?)))
    }

    fn u32(&mut self) -> Option<usize> {
        usize::try_from(u32::from_be_bytes(self.take(4)?.try_into().ok()?)).ok()
    }

    fn f64(&mut self) -> Option<f64> {
        Some(f64::from_be_bytes(self.take(8)?.try_into().ok()?))
    }

    fn string(&mut self) -> Option<&'a [u8]> {
        let n = self.u16()?;
        self.take(n)
    }

    /// Reads one value; `None` ends the parse (a type this reader cannot size).
    fn value(&mut self, depth: u32) -> Option<Value> {
        if depth > 6 {
            return None;
        }
        Some(match self.u8()? {
            0 => Value::Number(self.f64()?),
            1 => {
                self.take(1)?;
                Value::Other
            }
            2 => {
                self.string()?;
                Value::Other
            }
            3 => Value::Object(self.properties(depth)?),
            5 | 6 => Value::Other,
            8 => {
                self.take(4)?; // the count is only a hint
                Value::Object(self.properties(depth)?)
            }
            10 => {
                let n = self.u32()?;
                // Every element takes at least a type byte: refuse a count the data cannot hold.
                if n > self.b.len().saturating_sub(self.pos) || n > MAX_KEYFRAMES {
                    return None;
                }
                let mut numbers = Vec::new();
                let mut all_numbers = true;
                for _ in 0..n {
                    match self.value(depth.saturating_add(1))? {
                        Value::Number(x) => numbers.push(x),
                        _ => all_numbers = false,
                    }
                }
                if all_numbers { Value::Array(numbers) } else { Value::Other }
            }
            11 => {
                self.take(10)?;
                Value::Other
            }
            12 => {
                let n = self.u32()?;
                self.take(n)?;
                Value::Other
            }
            _ => return None,
        })
    }

    /// Properties up to the object end marker (`00 00 09`).
    fn properties(&mut self, depth: u32) -> Option<Meta> {
        let mut meta = Meta::default();
        let (mut times, mut positions): (Option<Vec<f64>>, Option<Vec<f64>>) = (None, None);
        for _ in 0..4096 {
            let name = self.string()?;
            if name.is_empty() {
                self.u8()?; // the end marker's 09
                break;
            }
            let value = self.value(depth.saturating_add(1))?;
            match (name, value) {
                (b"duration", Value::Number(x)) => meta.duration = Some(x),
                (b"width", Value::Number(x)) => meta.width = Some(x),
                (b"height", Value::Number(x)) => meta.height = Some(x),
                (b"times", Value::Array(a)) => times = Some(a),
                (b"filepositions", Value::Array(a)) => positions = Some(a),
                (b"keyframes", Value::Object(k)) => meta.keyframes = k.keyframes,
                _ => {}
            }
        }
        if let (Some(t), Some(p)) = (times, positions) {
            meta.keyframes = Some((t, p));
        }
        Some(meta)
    }
}

/// The metadata of an `onMetaData` script tag body; fields it does not hold stay empty.
pub fn parse_script(body: &[u8]) -> Option<Meta> {
    let mut r = Amf { b: body, pos: 0 };
    if r.u8()? != 2 || r.string()? != b"onMetaData" {
        return None;
    }
    match r.value(0)? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

// ---- opening ------------------------------------------------------------------------------------------

/// A keyframe: its time in milliseconds and the position of its tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keyframe {
    pub ms: u64,
    pub pos: u64,
}

#[derive(Debug, Clone)]
pub struct FlvVideo {
    pub kind: VideoKind,
    pub config: Vec<u8>,
}

#[derive(Debug, Clone)]
pub enum FlvAudioKind {
    Aac(Vec<u8>),
    Mp3 { multi_frame: bool },
}

#[derive(Debug, Clone)]
pub struct FlvAudio {
    pub kind: FlvAudioKind,
    pub sample_rate: u32,
    pub channels: u16,
    /// Timestamp of the first audio frame.
    pub first_ts: u64,
}

#[derive(Debug, Clone)]
pub struct FlvFile {
    pub video: FlvVideo,
    /// Audio the player can use; `None` for none, or for one it cannot (named in `audio_refused`).
    pub audio: Option<FlvAudio>,
    pub audio_refused: Option<String>,
    pub meta: Meta,
    pub keyframes: Vec<Keyframe>,
    pub duration_ms: u64,
    /// Where the tags start (after the file header).
    pub body_start: u64,
    pub len: u64,
}

async fn read_up_to(src: &dyn ReadAt, off: u64, len: usize) -> Result<Vec<u8>, FlvError> {
    let mut buf = vec![0u8; len];
    let n = src.read_at(off, &mut buf).await?;
    buf.truncate(n);
    Ok(buf)
}

fn ms_of(seconds: f64) -> Option<u64> {
    (seconds.is_finite() && (0.0..=4.0e9).contains(&seconds)).then(|| (seconds * 1000.0).round() as u64)
}

/// The keyframe index of the metadata when it is usable: equal-length, ordered, inside the file.
fn meta_keyframes(m: &Meta, len: u64, body_start: u64) -> Option<Vec<Keyframe>> {
    let (times, positions) = m.keyframes.as_ref()?;
    if times.len() != positions.len() || times.is_empty() || times.len() > MAX_KEYFRAMES {
        return None;
    }
    let mut out: Vec<Keyframe> = Vec::with_capacity(times.len());
    for (t, p) in times.iter().zip(positions) {
        if !p.is_finite() || *p < body_start as f64 || *p >= len as f64 {
            return None;
        }
        let k = Keyframe { ms: ms_of(*t)?, pos: *p as u64 };
        if out.last().is_some_and(|l| k.ms < l.ms || k.pos <= l.pos) {
            return None;
        }
        out.push(k);
    }
    Some(out)
}

/// Every keyframe tag by walking the tag headers, and the largest timestamp seen. Reads the file.
pub(crate) async fn scan(src: &dyn ReadAt, from: u64, len: u64) -> Result<(Vec<Keyframe>, u64), FlvError> {
    if len.saturating_sub(from) > MAX_SCAN {
        return Err(FlvError::Unsupported("an FLV without a keyframe index"));
    }
    let (mut out, mut last_ts, mut pos) = (Vec::new(), 0u64, from);
    while pos < len {
        let block = read_up_to(src, pos, SCAN_BLOCK).await?;
        let last_block = block.len() < SCAN_BLOCK;
        let mut at = 0usize;
        let mut next = pos;
        // A tag is looked at when its header and the first bytes of its body are in the block (or the
        // block is the end of the file); otherwise the next block starts at that tag.
        while block.len().saturating_sub(at) >= TAG_HEAD.saturating_add(8) || (last_block && at < block.len()) {
            let Some(head) = block.get(at..).and_then(tag_head) else { break };
            let end = at
                .saturating_add(TAG_HEAD)
                .saturating_add(usize::try_from(head.size).unwrap_or(usize::MAX))
                .saturating_add(4);
            let tag_pos = pos.saturating_add(u64::try_from(at).unwrap_or(u64::MAX));
            if head.kind == TAG_VIDEO {
                let first = block.get(at.saturating_add(TAG_HEAD)..).unwrap_or_default();
                let key = match first.first() {
                    Some(b0) if b0 & 0x80 != 0 => (b0 >> 4) & 7 == 1 && matches!(b0 & 0x0F, 1 | 3),
                    Some(b0) => b0 >> 4 == 1 && first.get(1) == Some(&1),
                    None => false,
                };
                if key {
                    out.push(Keyframe { ms: u64::from(head.ts), pos: tag_pos });
                }
            }
            last_ts = last_ts.max(u64::from(head.ts));
            next = pos.saturating_add(u64::try_from(end).unwrap_or(u64::MAX));
            if end > block.len() {
                break;
            }
            at = end;
        }
        if last_block && at >= block.len() {
            break;
        }
        if next <= pos {
            return Err(bad("tag chain"));
        }
        pos = next;
    }
    Ok((out, last_ts))
}

pub async fn open(src: &dyn ReadAt) -> Result<FlvFile, FlvError> {
    let len = src.len();
    let head = read_up_to(src, 0, HEAD_WINDOW).await?;
    if head.get(..4) != Some(b"FLV\x01") {
        return Err(FlvError::NotFlv);
    }
    let data_offset =
        u32::from_be_bytes(head.get(5..9).ok_or_else(|| bad("header"))?.try_into().map_err(|_| bad("header"))?);
    // PreviousTagSize0 follows the header.
    let body_start =
        u64::from(data_offset).checked_add(4).filter(|b| *b >= 13 && *b < len).ok_or_else(|| bad("header size"))?;
    let tags_buf =
        head.get(usize::try_from(body_start).map_err(|_| bad("header size"))?..).ok_or_else(|| bad("header size"))?;

    let (mut meta, mut video) = (Meta::default(), None);
    let mut audio_cfg: Option<(FlvAudioKind, u32, u16)> = None;
    let (mut audio_refused, mut audio_first_ts) = (None, None::<u64>);
    let mut first_video_seen = false;
    for (n, (h, body)) in tags(tags_buf).enumerate() {
        if n >= HEAD_TAGS {
            break;
        }
        match h.kind {
            TAG_SCRIPT => {
                if let Some(m) = parse_script(body) {
                    meta = m;
                }
            }
            TAG_VIDEO => match video_packet(body) {
                Some(VideoPacket::Refused(name)) => return Err(FlvError::Codec(CodecError::Unsupported(name))),
                Some(VideoPacket::Config(kind, cfg)) if video.is_none() => {
                    video = Some(FlvVideo { kind, config: cfg.to_vec() });
                }
                Some(VideoPacket::Frame { .. }) => first_video_seen = true,
                _ => {}
            },
            TAG_AUDIO if audio_refused.is_none() => match audio_packet(body) {
                Some(AudioPacket::Refused(name)) => audio_refused = Some(name),
                Some(AudioPacket::AacConfig(asc)) if audio_cfg.is_none() => {
                    let (rate, channels) = aac_params(asc).ok_or_else(|| bad("AudioSpecificConfig"))?;
                    audio_cfg = Some((FlvAudioKind::Aac(asc.to_vec()), rate, channels));
                }
                Some(AudioPacket::Aac(_)) if audio_first_ts.is_none() => audio_first_ts = Some(u64::from(h.ts)),
                Some(AudioPacket::Mp3(data)) if audio_cfg.is_none() => {
                    if let Some(m) = mp3_header(data) {
                        let multi_frame = mp3_samples(data).is_some_and(|s| s > m.samples);
                        audio_cfg = Some((FlvAudioKind::Mp3 { multi_frame }, m.sample_rate, m.channels));
                        audio_first_ts = Some(u64::from(h.ts));
                    }
                }
                _ => {}
            },
            _ => {}
        }
        if video.is_some()
            && first_video_seen
            && (audio_refused.is_some() || (audio_cfg.is_some() && audio_first_ts.is_some()) || n > 256)
        {
            break;
        }
    }
    let video = video.ok_or(FlvError::Unsupported("an FLV without video"))?;
    let audio = audio_cfg.map(|(kind, sample_rate, channels)| FlvAudio {
        kind,
        sample_rate,
        channels,
        first_ts: audio_first_ts.unwrap_or(0),
    });

    // The keyframe index: the metadata's when it holds up, else a scan of the tags.
    let mut keyframes = meta_keyframes(&meta, len, body_start);
    if let Some(k) = keyframes.as_ref().and_then(|k| k.first()) {
        // The first listed position must really be a video tag, or the index is not trusted.
        let at = read_up_to(src, k.pos, TAG_HEAD).await?;
        if tag_head(&at).is_none_or(|t| t.kind != TAG_VIDEO) {
            keyframes = None;
        }
    }
    let mut last_ts = 0u64;
    let keyframes = match keyframes {
        Some(k) => k,
        None => {
            let (k, last) = scan(src, body_start, len).await?;
            last_ts = last;
            k
        }
    };
    if keyframes.is_empty() {
        return Err(FlvError::Unsupported("an FLV without keyframes"));
    }
    let duration_ms = meta.duration.and_then(ms_of).filter(|d| *d > 0).unwrap_or(last_ts);
    let duration_ms = duration_ms.max(keyframes.last().map_or(0, |k| k.ms));
    Ok(FlvFile { video, audio, audio_refused, meta, keyframes, duration_ms, body_start, len })
}

/// Sample rate and channel count from an AudioSpecificConfig.
pub fn aac_params(asc: &[u8]) -> Option<(u32, u16)> {
    const RATES: [u32; 13] =
        [96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000, 7_350];
    let b0 = *asc.first()?;
    let b1 = *asc.get(1)?;
    if b0 >> 3 == 31 {
        return None;
    }
    let index = usize::from(((b0 & 7) << 1) | (b1 >> 7));
    let rate = *RATES.get(index)?;
    let channels = u16::from((b1 >> 3) & 15);
    Some((rate, if channels == 7 { 8 } else { channels.max(1) }))
}
