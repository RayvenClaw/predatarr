//! AVI (RIFF) container reader (docs/specs/streaming.md §15.3): the stream headers in `hdrl` and the
//! position, size and keyframe flag of every chunk, from the OpenDML super indexes (`indx`/`ix##`)
//! when the file has them and from `idx1` otherwise. The input is untrusted: every length is
//! checked against the file and capped, and nothing is allocated from a number before it is
//! bounded.

use futures_util::future::join_all;

use super::codec::CodecError;
use crate::vfs::read::{ReadAt, ReadError};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AviError {
    #[error("not an AVI file")]
    NotAvi,
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
    #[error("corrupt AVI: {0}")]
    Corrupt(&'static str),
    #[error("read failed: {0}")]
    Read(#[from] ReadError),
    #[error(transparent)]
    Codec(#[from] CodecError),
}

fn bad(m: &'static str) -> AviError {
    AviError::Corrupt(m)
}

const MAX_HDRL: u64 = 4 << 20;
const MAX_IDX1: u64 = 64 << 20;
const MAX_IX: u64 = 32 << 20;
const MAX_CHUNKS: usize = 8 << 20;
const MAX_SUPER: usize = 1 << 16;
const MAX_HOPS: usize = 64;
const MAX_STREAMS: usize = 100;
/// Index chunks read at the same time.
const IX_PARALLEL: usize = 32;
/// An index chunk this size holds some 100 000 entries, more than a real one.
const IX_SMALL: u32 = 1 << 20;

/// One data chunk of a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chunk {
    /// Absolute offset of the chunk's data (after its 8-byte header).
    pub offset: u64,
    pub size: u32,
    pub key: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Video,
    Audio,
    Other,
}

#[derive(Debug, Clone)]
pub struct AviTrack {
    pub kind: Kind,
    pub handler: [u8; 4],
    pub scale: u32,
    pub rate: u32,
    pub sample_size: u32,
    /// The stream format: BITMAPINFOHEADER (video) or WAVEFORMATEX (audio), extra data included.
    pub format: Vec<u8>,
    pub chunks: Vec<Chunk>,
    /// (offset, size) of each `ix##` index chunk of an OpenDML super index.
    super_index: Vec<(u64, u32)>,
}

#[derive(Debug, Clone, Copy)]
pub struct VideoFormat<'a> {
    pub width: u32,
    pub height: u32,
    pub compression: [u8; 4],
    pub extra: &'a [u8],
}

#[derive(Debug, Clone, Copy)]
pub struct AudioFormat<'a> {
    pub tag: u16,
    pub channels: u16,
    pub rate: u32,
    pub avg_bytes: u32,
    pub block_align: u16,
    pub extra: &'a [u8],
}

fn u16le(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(o..o.checked_add(2)?)?.try_into().ok()?))
}

fn u32le(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o.checked_add(4)?)?.try_into().ok()?))
}

fn u64le(b: &[u8], o: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(o..o.checked_add(8)?)?.try_into().ok()?))
}

fn fourcc(b: &[u8], o: usize) -> Option<[u8; 4]> {
    b.get(o..o.checked_add(4)?)?.try_into().ok()
}

impl AviTrack {
    pub fn video_format(&self) -> Option<VideoFormat<'_>> {
        let size = usize::try_from(u32le(&self.format, 0)?).ok()?;
        if size < 40 {
            return None;
        }
        let width = i32::from_le_bytes(self.format.get(4..8)?.try_into().ok()?).unsigned_abs();
        let height = i32::from_le_bytes(self.format.get(8..12)?.try_into().ok()?).unsigned_abs();
        Some(VideoFormat {
            width,
            height,
            compression: fourcc(&self.format, 16)?,
            extra: self.format.get(size..).unwrap_or_default(),
        })
    }

    pub fn audio_format(&self) -> Option<AudioFormat<'_>> {
        let f = &self.format;
        let mut tag = u16le(f, 0)?;
        let cb = usize::from(u16le(f, 16).unwrap_or(0));
        let end = 18usize.saturating_add(cb).min(f.len());
        let extra = f.get(18..end).unwrap_or_default();
        // WAVE_FORMAT_EXTENSIBLE: the real tag opens the sub-format GUID after 8 more bytes.
        if tag == 0xFFFE {
            tag = u16le(extra, 6)?; // validBits(2), channelMask(4), then the GUID, whose first word is the tag
        }
        Some(AudioFormat {
            tag,
            channels: u16le(f, 2)?,
            rate: u32le(f, 4)?,
            avg_bytes: u32le(f, 8)?,
            block_align: u16le(f, 12)?,
            extra,
        })
    }
}

#[derive(Debug, Clone)]
pub struct AviFile {
    pub tracks: Vec<AviTrack>,
}

// ---- RIFF walking ------------------------------------------------------------------------------

struct Item<'a> {
    id: [u8; 4],
    /// The list type of a `LIST`.
    list: Option<[u8; 4]>,
    body: &'a [u8],
}

/// The chunks of a RIFF buffer; a chunk that runs past the buffer is cut to it.
struct Walk<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Iterator for Walk<'a> {
    type Item = Item<'a>;

    fn next(&mut self) -> Option<Item<'a>> {
        let id = fourcc(self.buf, self.pos)?;
        let size = usize::try_from(u32le(self.buf, self.pos.checked_add(4)?)?).ok()?;
        let start = self.pos.checked_add(8)?;
        let end = start.checked_add(size)?;
        let body = self.buf.get(start..end.min(self.buf.len()))?;
        self.pos = end.checked_add(size & 1)?;
        if &id == b"LIST" {
            Some(Item { id, list: Some(fourcc(body, 0)?), body: body.get(4..)? })
        } else {
            Some(Item { id, list: None, body })
        }
    }
}

fn walk(buf: &[u8]) -> Walk<'_> {
    Walk { buf, pos: 0 }
}

fn parse_strl(body: &[u8]) -> Option<AviTrack> {
    let mut t = AviTrack {
        kind: Kind::Other,
        handler: [0; 4],
        scale: 0,
        rate: 0,
        sample_size: 0,
        format: Vec::new(),
        chunks: Vec::new(),
        super_index: Vec::new(),
    };
    let mut have_header = false;
    for item in walk(body) {
        match &item.id {
            b"strh" => {
                t.kind = match &fourcc(item.body, 0)? {
                    b"vids" => Kind::Video,
                    b"auds" => Kind::Audio,
                    _ => Kind::Other,
                };
                t.handler = fourcc(item.body, 4)?;
                t.scale = u32le(item.body, 20)?;
                t.rate = u32le(item.body, 24)?;
                t.sample_size = u32le(item.body, 44)?;
                have_header = true;
            }
            b"strf" => t.format = item.body.to_vec(),
            b"indx" => t.super_index = parse_super(item.body),
            _ => {}
        }
    }
    have_header.then_some(t)
}

/// The entries of an OpenDML super index (`AVI_INDEX_OF_INDEXES`); empty for any other kind.
fn parse_super(b: &[u8]) -> Vec<(u64, u32)> {
    let (Some(longs), Some(&kind), Some(n)) = (u16le(b, 0), b.get(3), u32le(b, 4)) else { return Vec::new() };
    if longs != 4 || kind != 0 {
        return Vec::new();
    }
    let n = usize::try_from(n).unwrap_or(usize::MAX).min(b.len().saturating_sub(24).checked_div(16).unwrap_or(0));
    (0..n.min(MAX_SUPER))
        .filter_map(|i| {
            let at = 24usize.checked_add(i.checked_mul(16)?)?;
            Some((u64le(b, at)?, u32le(b, at.checked_add(8)?)?))
        })
        .collect()
}

fn parse_hdrl(body: &[u8]) -> Vec<AviTrack> {
    walk(body)
        .filter(|i| i.list == Some(*b"strl"))
        .take(MAX_STREAMS)
        .map(|i| {
            parse_strl(i.body).unwrap_or(AviTrack {
                kind: Kind::Other,
                handler: [0; 4],
                scale: 0,
                rate: 0,
                sample_size: 0,
                format: Vec::new(),
                chunks: Vec::new(),
                super_index: Vec::new(),
            })
        })
        .collect()
}

// ---- reading -----------------------------------------------------------------------------------

/// Up to `len` bytes at `off`; fewer at the end of the file.
async fn read_up_to(src: &dyn ReadAt, off: u64, len: usize) -> Result<Vec<u8>, AviError> {
    let mut buf = vec![0u8; len];
    let n = src.read_at(off, &mut buf).await?;
    buf.truncate(n);
    Ok(buf)
}

/// The stream number and kind letters of a chunk id such as `00dc`.
fn stream_of(id: [u8; 4]) -> Option<(usize, [u8; 2])> {
    let digit = |c: u8| c.is_ascii_digit().then(|| usize::from(c.wrapping_sub(b'0')));
    let n = digit(id[0])?.checked_mul(10)?.checked_add(digit(id[1])?)?;
    Some((n, [id[2], id[3]]))
}

/// A chunk index (`ix##`): entries relative to its base offset; the top size bit means "not a keyframe".
fn parse_ix(b: &[u8], file_len: u64, out: &mut Vec<Chunk>) -> Option<()> {
    let body = b.get(8..)?;
    if u16le(body, 0)? != 2 || *body.get(3)? != 1 {
        return None;
    }
    let n = usize::try_from(u32le(body, 4)?).ok()?;
    let base = u64le(body, 12)?;
    let avail = body.len().saturating_sub(24).checked_div(8)?;
    for i in 0..n.min(avail) {
        let at = 24usize.checked_add(i.checked_mul(8)?)?;
        let off = base.checked_add(u64::from(u32le(body, at)?))?;
        let raw = u32le(body, at.checked_add(4)?)?;
        let size = raw & 0x7FFF_FFFF;
        if off.checked_add(u64::from(size))? <= file_len {
            out.push(Chunk { offset: off, size, key: raw & 0x8000_0000 == 0 });
        }
    }
    Some(())
}

async fn read_ix(src: &dyn ReadAt, off: u64, size: u32) -> Result<Vec<Chunk>, AviError> {
    // Look at the first bytes before committing to the whole read: most targets of a hostile super
    // index are not index chunks, and each claimed size could be 32 MiB.
    let head = read_up_to(src, off, 8).await?;
    if head.get(..2) != Some(b"ix") {
        return Ok(Vec::new());
    }
    let want = u64::from(size).saturating_add(8).min(MAX_IX);
    let buf = read_up_to(src, off, usize::try_from(want).map_err(|_| bad("index size"))?).await?;
    let mut out = Vec::new();
    if buf.get(..2) == Some(b"ix") {
        parse_ix(&buf, src.len(), &mut out).ok_or_else(|| bad("index chunk"))?;
    }
    Ok(out)
}

/// Where `idx1` offsets are counted from: the `movi` list type (the usual) or the file start.
async fn idx1_base(src: &dyn ReadAt, idx: &[u8], movi_type_pos: u64) -> Result<Option<u64>, AviError> {
    // The first entries of the stream chunks must all be found where the base says.
    let probes: Vec<([u8; 4], u32)> = idx
        .as_chunks::<16>()
        .0
        .iter()
        .filter_map(|e| Some((fourcc(e, 0)?, u32le(e, 8)?)))
        .filter(|(id, _)| stream_of(*id).is_some())
        .take(8)
        .collect();
    if probes.is_empty() {
        return Ok(None);
    }
    for base in [movi_type_pos, 0] {
        let mut all = true;
        for (id, off) in &probes {
            let at = base.saturating_add(u64::from(*off));
            if read_up_to(src, at, 4).await?.as_slice() != id {
                all = false;
                break;
            }
        }
        if all {
            return Ok(Some(base));
        }
    }
    Ok(None)
}

fn parse_idx1(idx: &[u8], base: u64, file_len: u64, tracks: &mut [AviTrack], total: &mut usize) {
    for e in idx.as_chunks::<16>().0 {
        let (Some(id), Some(flags), Some(off), Some(size)) = (fourcc(e, 0), u32le(e, 4), u32le(e, 8), u32le(e, 12))
        else {
            continue;
        };
        let Some((n, [a, b])) = stream_of(id) else { continue };
        if !matches!(&[a, b], b"dc" | b"db" | b"wb") {
            continue;
        }
        let Some(track) = tracks.get_mut(n) else { continue };
        // Streams with an OpenDML index are already complete.
        if !track.super_index.is_empty() {
            continue;
        }
        let data = base.saturating_add(u64::from(off)).saturating_add(8);
        if data.saturating_add(u64::from(size)) > file_len || *total >= MAX_CHUNKS {
            continue;
        }
        *total = total.saturating_add(1);
        track.chunks.push(Chunk { offset: data, size, key: track.kind != Kind::Video || flags & 0x10 != 0 });
    }
}

pub async fn open(src: &dyn ReadAt) -> Result<AviFile, AviError> {
    let len = src.len();
    let head = read_up_to(src, 0, 12).await?;
    if head.get(..4) != Some(b"RIFF") || head.get(8..12) != Some(b"AVI ") {
        return Err(AviError::NotAvi);
    }
    let riff_end = match u32le(&head, 4) {
        Some(s) if s >= 4 => len.min(u64::from(s).saturating_add(8)),
        _ => len,
    };

    let mut tracks: Option<Vec<AviTrack>> = None;
    let mut movi_type_pos = None;
    let mut idx1_at = None;
    let mut pos = 12u64;
    for _ in 0..MAX_HOPS {
        if pos.saturating_add(12) > riff_end {
            break;
        }
        let h = read_up_to(src, pos, 12).await?;
        let (Some(id), Some(size)) = (fourcc(&h, 0), u32le(&h, 4)) else { break };
        let size = u64::from(size);
        match (&id, fourcc(&h, 8)) {
            (b"LIST", Some(t)) if &t == b"hdrl" => {
                if size > MAX_HDRL {
                    return Err(bad("header list is too large"));
                }
                let body = read_up_to(
                    src,
                    pos.saturating_add(12),
                    usize::try_from(size.saturating_sub(4)).map_err(|_| bad("hdrl"))?,
                )
                .await?;
                tracks = Some(parse_hdrl(&body));
            }
            (b"LIST", Some(t)) if &t == b"movi" => movi_type_pos = Some(pos.saturating_add(8)),
            (b"idx1", _) => idx1_at = Some((pos.saturating_add(8), size)),
            _ => {}
        }
        pos = pos.saturating_add(8).saturating_add(size).saturating_add(size & 1);
    }
    let mut tracks = tracks.ok_or_else(|| bad("no stream header list"))?;
    let movi_type_pos = movi_type_pos.ok_or_else(|| bad("no movie data"))?;
    if tracks.is_empty() {
        return Err(bad("no streams"));
    }

    // OpenDML indexes, read in parallel.
    let mut total = 0usize;
    for ti in 0..tracks.len() {
        let entries = tracks.get(ti).map(|t| t.super_index.clone()).unwrap_or_default();
        let mut chunks: Vec<Chunk> = Vec::new();
        // Large ones one at a time, so the chunk limit stops the reads before they all add up.
        let parallel = if entries.iter().any(|(_, size)| *size > IX_SMALL) { 1 } else { IX_PARALLEL };
        for group in entries.chunks(parallel) {
            let parts = join_all(group.iter().map(|(off, size)| read_ix(src, *off, *size))).await;
            for part in parts {
                chunks.extend(part?);
                if chunks.len().saturating_add(total) > MAX_CHUNKS {
                    return Err(AviError::Unsupported("an AVI with this many chunks"));
                }
            }
        }
        total = total.saturating_add(chunks.len());
        if let Some(t) = tracks.get_mut(ti) {
            if chunks.is_empty() {
                t.super_index.clear();
            }
            t.chunks = chunks;
        }
    }

    if let Some((at, size)) = idx1_at {
        let want = size.min(MAX_IDX1);
        let idx = read_up_to(src, at, usize::try_from(want).map_err(|_| bad("idx1"))?).await?;
        if let Some(base) = idx1_base(src, &idx, movi_type_pos).await? {
            parse_idx1(&idx, base, len, &mut tracks, &mut total);
        }
    }
    if tracks.iter().all(|t| t.chunks.is_empty()) {
        return Err(AviError::Unsupported("an AVI without an index"));
    }
    Ok(AviFile { tracks })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use crate::remux::fixtures::{AVI_H264_AAC_AC3, AVI_H264_MP3, AVI_XVID_MP3};
    use crate::vfs::read::MemFile;

    /// `pts,dts,duration,size,pos,flags` rows of an ffprobe packet list.
    pub(crate) fn rows(csv: &str) -> Vec<(u32, u64, bool)> {
        csv.lines()
            .map(|l| {
                let c: Vec<&str> = l.split(',').collect();
                (c[3].parse().unwrap(), c[4].parse().unwrap(), c[5].starts_with('K'))
            })
            .collect()
    }

    async fn check(bytes: &'static [u8], video: &str, audio: &str) {
        let f = open(&MemFile(bytes.to_vec())).await.unwrap();
        for (t, csv) in [(0usize, video), (1, audio)] {
            let want = rows(csv);
            // ffprobe leaves out the empty chunks (padding the muxer wrote between audio frames).
            let got: Vec<(u32, u64, bool)> =
                f.tracks[t].chunks.iter().filter(|c| c.size > 0).map(|c| (c.size, c.offset, c.key)).collect();
            assert_eq!(got, want, "stream {t}");
        }
    }

    #[tokio::test]
    async fn chunks_equal_ffprobe_packets() {
        check(
            AVI_H264_MP3,
            include_str!("../../tests/fixtures/avi/h264_mp3.avi.video-packets.csv"),
            include_str!("../../tests/fixtures/avi/h264_mp3.avi.audio0-packets.csv"),
        )
        .await;
        check(
            AVI_H264_AAC_AC3,
            include_str!("../../tests/fixtures/avi/h264_aac_ac3.avi.video-packets.csv"),
            include_str!("../../tests/fixtures/avi/h264_aac_ac3.avi.audio0-packets.csv"),
        )
        .await;
        check(
            AVI_XVID_MP3,
            include_str!("../../tests/fixtures/avi/xvid_mp3.avi.video-packets.csv"),
            include_str!("../../tests/fixtures/avi/xvid_mp3.avi.audio0-packets.csv"),
        )
        .await;
    }

    #[tokio::test]
    async fn stream_formats_are_read() {
        let f = open(&MemFile(AVI_H264_AAC_AC3.to_vec())).await.unwrap();
        let v = f.tracks[0].video_format().unwrap();
        assert_eq!((v.width, v.height, &v.compression), (320, 180, b"H264"));
        assert_eq!((f.tracks[0].scale, f.tracks[0].rate), (1, 24));
        let a = f.tracks[1].audio_format().unwrap();
        assert_eq!((a.tag, a.channels, a.rate), (0xFF, 1, 48000));
        assert!(!a.extra.is_empty(), "the AudioSpecificConfig");
        let c = f.tracks[2].audio_format().unwrap();
        assert_eq!(c.tag, 0x2000);
        assert_eq!(f.tracks[1].kind, Kind::Audio);
    }

    // ---- synthetic files: OpenDML indexes and the idx1 offset bases ----

    fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut o = id.to_vec();
        o.extend((body.len() as u32).to_le_bytes());
        o.extend(body);
        if body.len() % 2 == 1 {
            o.push(0);
        }
        o
    }

    fn list(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut b = kind.to_vec();
        b.extend(body);
        chunk(b"LIST", &b)
    }

    fn strh(kind: &[u8; 4], scale: u32, rate: u32) -> Vec<u8> {
        let mut b = kind.to_vec();
        b.extend(b"H264");
        b.extend([0u8; 12]);
        b.extend(scale.to_le_bytes());
        b.extend(rate.to_le_bytes());
        b.extend([0u8; 24]);
        b.extend([0u8; 8]);
        chunk(b"strh", &b)
    }

    fn bitmapinfo() -> Vec<u8> {
        let mut b = 40u32.to_le_bytes().to_vec();
        b.extend(64i32.to_le_bytes());
        b.extend((-48i32).to_le_bytes());
        b.extend([1, 0, 24, 0]);
        b.extend(b"H264");
        b.extend([0u8; 20]);
        b
    }

    /// A one-stream AVI with `frames` chunks of `size` bytes. `how`: 0 = idx1 relative to `movi`,
    /// 1 = idx1 with absolute offsets, 2 = OpenDML super index with one `ix00`.
    fn synthetic(frames: usize, size: usize, how: u8) -> (Vec<u8>, Vec<Chunk>) {
        let mut movi_body = b"movi".to_vec();
        let mut rel = Vec::new();
        for i in 0..frames {
            rel.push(movi_body.len() as u32);
            movi_body.extend(chunk(b"00dc", &vec![i as u8; size]));
        }
        let strl_for = |indx: Option<Vec<u8>>| {
            let mut s = strh(b"vids", 1, 25);
            s.extend(chunk(b"strf", &bitmapinfo()));
            if let Some(i) = indx {
                s.extend(chunk(b"indx", &i));
            }
            list(b"strl", &s)
        };
        // Sizes of everything before `movi` do not depend on the index contents, so lay it out once with
        // a placeholder super index and once for real.
        let super_index = |ix_at: u64, ix_len: u32| {
            let mut b = vec![4, 0, 0, 0];
            b.extend(1u32.to_le_bytes());
            b.extend(b"00dc");
            b.extend([0u8; 12]);
            b.extend(ix_at.to_le_bytes());
            b.extend(ix_len.to_le_bytes());
            b.extend((frames as u32).to_le_bytes());
            b
        };
        let hdrl = |indx: Option<Vec<u8>>| list(b"hdrl", &strl_for(indx));
        let head_len = 12 + hdrl(if how == 2 { Some(super_index(0, 0)) } else { None }).len();
        let movi_pos = head_len; // the `LIST` header of movi
        let mut file = b"RIFF\0\0\0\0AVI ".to_vec();
        let mut want = Vec::new();
        let mut index_chunks = Vec::new();
        let movi_list = chunk(b"LIST", &movi_body);
        let after_movi = movi_pos + movi_list.len();
        for (i, r) in rel.iter().enumerate() {
            let off = (movi_pos + 8) as u64 + u64::from(*r) + 8;
            want.push(Chunk { offset: off, size: size as u32, key: i % 5 == 0 });
        }
        if how == 2 {
            let mut ix = vec![2, 0, 0, 1];
            ix.extend((frames as u32).to_le_bytes());
            ix.extend(b"00dc");
            ix.extend(0u64.to_le_bytes()); // base: absolute offsets
            ix.extend(0u32.to_le_bytes());
            for (i, c) in want.iter().enumerate() {
                ix.extend((c.offset as u32).to_le_bytes());
                ix.extend((c.size | if i % 5 == 0 { 0 } else { 0x8000_0000 }).to_le_bytes());
            }
            let ix_chunk = chunk(b"ix00", &ix);
            file.extend(hdrl(Some(super_index(after_movi as u64, ix_chunk.len() as u32))));
            file.extend(&movi_list);
            file.extend(ix_chunk);
        } else {
            file.extend(hdrl(None));
            file.extend(&movi_list);
            let mut idx = Vec::new();
            for (i, r) in rel.iter().enumerate() {
                idx.extend(b"00dc");
                idx.extend((if i % 5 == 0 { 0x10u32 } else { 0 }).to_le_bytes());
                let off = if how == 1 { (movi_pos + 8) as u32 + r } else { *r };
                idx.extend(off.to_le_bytes());
                idx.extend((size as u32).to_le_bytes());
            }
            index_chunks.extend(chunk(b"idx1", &idx));
            file.extend(&index_chunks);
        }
        let riff = (file.len() - 8) as u32;
        file[4..8].copy_from_slice(&riff.to_le_bytes());
        (file, want)
    }

    #[tokio::test]
    async fn idx1_offsets_relative_to_movi_or_absolute() {
        for how in [0u8, 1] {
            let (file, want) = synthetic(12, 7, how);
            let f = open(&MemFile(file)).await.unwrap();
            assert_eq!(f.tracks[0].chunks, want, "how {how}");
        }
    }

    #[tokio::test]
    async fn opendml_super_index() {
        let (file, want) = synthetic(30, 9, 2);
        let f = open(&MemFile(file)).await.unwrap();
        assert_eq!(f.tracks[0].chunks, want);
        assert!(f.tracks[0].chunks.iter().any(|c| !c.key));
    }

    #[tokio::test]
    async fn damaged_files_error_and_never_panic() {
        let (synth, _) = synthetic(20, 5, 2);
        for src in [AVI_H264_MP3.to_vec(), synth] {
            // Every prefix.
            for n in (0..src.len().min(4000)).chain((4000..src.len()).step_by(997)) {
                let _ = open(&MemFile(src[..n].to_vec())).await;
            }
            // Single-byte damage across the headers and indexes.
            for at in (0..src.len()).step_by(if src.len() > 100_000 { 61 } else { 1 }) {
                for v in [0x00u8, 0xFF, 0x80] {
                    let mut d = src.clone();
                    d[at] = v;
                    let _ = open(&MemFile(d)).await;
                }
            }
        }
        assert_eq!(open(&MemFile(b"RIFF\0\0\0\0WAVEfmt ".to_vec())).await.unwrap_err(), AviError::NotAvi);
        assert!(open(&MemFile(Vec::new())).await.is_err());
    }
}
