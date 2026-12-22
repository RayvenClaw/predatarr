//! The index of a Matroska file: segment, tracks, timing and the Cues (docs/specs/streaming.md
//! §8.1). A few small reads at the start and through the SeekHead; clusters are not scanned.

use super::ebml::{self, EbmlError, children, float, read_head, text, uint};
use crate::vfs::read::{ReadAt, ReadError};

const MAX_INFO: u64 = 64 << 10;
const MAX_SEEK_HEAD: u64 = 64 << 10;
const MAX_TRACKS: u64 = 4 << 20;
const MAX_CUES: u64 = 64 << 20;
const MAX_CHAPTERS: u64 = 2 << 20;
const MAX_EBML_HEADER: u64 = 1 << 10;
/// Top-level elements walked before the first cluster.
const MAX_TOP_LEVEL: usize = 1000;
const MAX_TRACKS_COUNT: usize = 256;
/// The longest language tag: RFC 5646's own bound.
const MAX_LANGUAGE: usize = 35;
/// A stripped header is a few bytes the codec repeats in every frame.
const MAX_HEADER_STRIP: usize = 4 << 10;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MkvError {
    #[error("not a Matroska file")]
    NotMatroska,
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
    #[error("corrupt file: {0}")]
    Corrupt(&'static str),
    #[error("the file has no Cues index, so it cannot be seeked")]
    NoCues,
    #[error("read failed: {0}")]
    Read(#[from] ReadError),
    #[error("malformed element: {0}")]
    Ebml(#[from] EbmlError),
}

impl MkvError {
    /// The bytes are there but are not what belongs in their place: a gap of missing articles, which
    /// reads as zeros. Not a failed read, and not something the file does that is unsupported.
    pub fn is_damage(&self) -> bool {
        matches!(self, Self::Ebml(_) | Self::Corrupt(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackKind {
    Video,
    Audio,
    Text,
    Other,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Colour {
    pub primaries: Option<u8>,
    pub transfer: Option<u8>,
    pub matrix: Option<u8>,
    pub range: Option<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    pub colour: Colour,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioInfo {
    pub sample_rate: f64,
    pub channels: u32,
    pub bit_depth: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub number: u64,
    pub uid: u64,
    pub kind: TrackKind,
    pub codec_id: String,
    pub codec_private: Vec<u8>,
    pub language: String,
    pub name: String,
    pub default: bool,
    pub forced: bool,
    pub default_duration_ns: Option<u64>,
    pub video: Option<VideoInfo>,
    pub audio: Option<AudioInfo>,
    /// Bytes to put back in front of every frame (header stripping).
    pub header_strip: Option<Vec<u8>>,
    /// Blocks are zlib-compressed. Only text tracks get here; see [`parse_track`].
    pub zlib: bool,
    /// Why this track cannot be used (compression, encryption).
    pub unsupported: Option<&'static str>,
}

/// A seek point: the time of a keyframe and where its cluster starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CuePoint {
    /// In timecode-scale units.
    pub time: u64,
    pub track: u64,
    /// Absolute file offset of the cluster.
    pub cluster_pos: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MkvIndex {
    pub is_webm: bool,
    pub segment_start: u64,
    pub segment_end: u64,
    /// Nanoseconds per timecode unit.
    pub timecode_scale: u64,
    /// Duration in timecode units.
    pub duration: Option<f64>,
    pub tracks: Vec<Track>,
    /// Sorted by time.
    pub cues: Vec<CuePoint>,
    /// The default edition's chapters, in milliseconds of the file's own time (docs/specs/streaming.md §39).
    pub chapters: Vec<super::chapters::Raw>,
}

impl MkvIndex {
    pub fn track(&self, number: u64) -> Option<&Track> {
        self.tracks.iter().find(|t| t.number == number)
    }

    /// Timecode units to milliseconds.
    pub fn to_ms(&self, units: u64) -> u64 {
        let ns = u128::from(units).saturating_mul(u128::from(self.timecode_scale));
        u64::try_from(ns.checked_div(1_000_000).unwrap_or(0)).unwrap_or(u64::MAX)
    }

    pub fn duration_ms(&self) -> Option<u64> {
        self.duration.filter(|d| d.is_finite() && *d >= 0.0).map(|d| self.to_ms(d as u64))
    }
}

async fn read_vec(src: &dyn ReadAt, off: u64, len: u64, max: u64) -> Result<Vec<u8>, MkvError> {
    if len > max {
        return Err(MkvError::Corrupt("element is too large"));
    }
    let n = usize::try_from(len).map_err(|_| MkvError::Corrupt("element is too large"))?;
    let mut buf = vec![0u8; n];
    if src.read_at(off, &mut buf).await? != n {
        return Err(MkvError::Corrupt("element reaches past the end of the file"));
    }
    Ok(buf)
}

/// The element header at `off`.
async fn head_at(src: &dyn ReadAt, off: u64) -> Result<ebml::Head, MkvError> {
    let left = src.len().saturating_sub(off);
    let n = usize::try_from(left.min(16)).unwrap_or(16);
    if n == 0 {
        return Err(MkvError::Corrupt("file ends where an element should start"));
    }
    let buf = read_vec(src, off, n as u64, 16).await?;
    Ok(read_head(&buf)?)
}

/// Whether the file is WebM, and where its Segment's content starts and ends.
async fn segment_of(src: &dyn ReadAt) -> Result<(bool, u64, u64), MkvError> {
    let len = src.len();
    // EBML header, then the Segment.
    let head = head_at(src, 0).await.map_err(|_| MkvError::NotMatroska)?;
    if head.id != ebml::EBML {
        return Err(MkvError::NotMatroska);
    }
    let hdr_size = head.size.ok_or(MkvError::NotMatroska)?;
    let hdr = read_vec(src, head.head_len as u64, hdr_size, MAX_EBML_HEADER).await?;
    let doc_type = children(&hdr).filter_map(Result::ok).find(|e| e.id == ebml::DOC_TYPE).map(|e| text(e.body));
    let is_webm = match doc_type.as_deref() {
        Some("matroska") => false,
        Some("webm") => true,
        _ => return Err(MkvError::NotMatroska),
    };
    let seg_off = (head.head_len as u64).checked_add(hdr_size).ok_or(MkvError::Corrupt("offset"))?;
    let seg = head_at(src, seg_off).await?;
    if seg.id != ebml::SEGMENT {
        return Err(MkvError::Corrupt("no Segment"));
    }
    let segment_start = seg_off.checked_add(seg.head_len as u64).ok_or(MkvError::Corrupt("offset"))?;
    let segment_end = match seg.size {
        Some(s) => segment_start.saturating_add(s).min(len),
        None => len,
    };
    Ok((is_webm, segment_start, segment_end))
}

/// The language tag and the name of every audio track, read from the start of the file: it needs no
/// index, so the first part of a file is enough. A tag the file leaves out is `None`: the format
/// then says English ([`parse_track`]), but files of any language leave it out.
pub async fn audio_languages(src: &dyn ReadAt) -> Result<Vec<(Option<String>, String)>, MkvError> {
    let (_, segment_start, segment_end) = segment_of(src).await?;
    let mut seek = None;
    let mut body = None;
    let mut pos = segment_start;
    for _ in 0..MAX_TOP_LEVEL {
        if pos >= segment_end {
            break;
        }
        let h = head_at(src, pos).await?;
        // Past the first cluster only the seek head knows where the tracks are.
        let (at, h) = if h.id == ebml::CLUSTER {
            let at = seek.ok_or(MkvError::Corrupt("no Tracks"))?;
            (at, head_at(src, at).await?)
        } else {
            (pos, h)
        };
        let size = h.size.ok_or(MkvError::Unsupported("top-level element of unknown size"))?;
        let body_off = at.checked_add(h.head_len as u64).ok_or(MkvError::Corrupt("offset"))?;
        if h.id == ebml::TRACKS {
            body = Some(read_vec(src, body_off, size, MAX_TRACKS).await?);
            break;
        }
        if at != pos {
            break;
        }
        if h.id == ebml::SEEK_HEAD {
            let seeks = parse_seek_head(&read_vec(src, body_off, size, MAX_SEEK_HEAD).await?);
            let tracks = seeks.iter().find(|(id, _)| *id == ebml::TRACKS);
            seek = seek.or(tracks.and_then(|(_, rel)| segment_start.checked_add(*rel)));
        }
        pos = body_off.checked_add(size).ok_or(MkvError::Corrupt("offset"))?;
    }
    let body = body.ok_or(MkvError::Corrupt("no Tracks"))?;
    let mut out = Vec::new();
    for e in children(&body) {
        let e = e?;
        if e.id != ebml::TRACK_ENTRY {
            continue;
        }
        if out.len() >= MAX_TRACKS_COUNT {
            return Err(MkvError::Corrupt("too many tracks"));
        }
        let t = parse_track(e.body)?;
        if t.kind != TrackKind::Audio {
            continue;
        }
        let mut declared = false;
        for f in children(e.body) {
            let f = f?;
            declared |= matches!(f.id, ebml::LANGUAGE | ebml::LANGUAGE_BCP47)
                && language_tag(f.body).is_some_and(|l| !l.is_empty());
        }
        out.push((declared.then_some(t.language), t.name));
    }
    Ok(out)
}

pub async fn open(src: &dyn ReadAt) -> Result<MkvIndex, MkvError> {
    let (is_webm, segment_start, segment_end) = segment_of(src).await?;

    // Walk the top-level elements until the first cluster.
    let mut info = None;
    let mut tracks = None;
    let mut cues = None;
    let mut chapters = None;
    let mut seeks: Vec<(u32, u64)> = Vec::new();
    let mut pos = segment_start;
    for _ in 0..MAX_TOP_LEVEL {
        if pos >= segment_end {
            break;
        }
        let h = head_at(src, pos).await?;
        if h.id == ebml::CLUSTER {
            break;
        }
        let size = h.size.ok_or(MkvError::Unsupported("top-level element of unknown size"))?;
        let body_off = pos.checked_add(h.head_len as u64).ok_or(MkvError::Corrupt("offset"))?;
        match h.id {
            ebml::SEEK_HEAD => seeks.extend(parse_seek_head(&read_vec(src, body_off, size, MAX_SEEK_HEAD).await?)),
            ebml::INFO => info = Some(read_vec(src, body_off, size, MAX_INFO).await?),
            ebml::TRACKS => tracks = Some(read_vec(src, body_off, size, MAX_TRACKS).await?),
            ebml::CUES => cues = Some(read_vec(src, body_off, size, MAX_CUES).await?),
            // Chapters are a nicety: too big or unreadable, the film still plays.
            ebml::CHAPTERS => chapters = read_vec(src, body_off, size, MAX_CHAPTERS).await.ok(),
            _ => {}
        }
        pos = body_off.checked_add(size).ok_or(MkvError::Corrupt("offset"))?;
    }
    // Anything not found before the first cluster is looked up through the SeekHead.
    for (slot, id, max) in
        [(&mut info, ebml::INFO, MAX_INFO), (&mut tracks, ebml::TRACKS, MAX_TRACKS), (&mut cues, ebml::CUES, MAX_CUES)]
    {
        if slot.is_none()
            && let Some(&(_, rel)) = seeks.iter().find(|(sid, _)| *sid == id)
        {
            let at = segment_start.checked_add(rel).ok_or(MkvError::Corrupt("offset"))?;
            let h = head_at(src, at).await?;
            if h.id == id {
                let size = h.size.ok_or(MkvError::Unsupported("element of unknown size"))?;
                let body_off = at.checked_add(h.head_len as u64).ok_or(MkvError::Corrupt("offset"))?;
                *slot = Some(read_vec(src, body_off, size, max).await?);
            }
        }
    }

    if chapters.is_none()
        && let Some(&(_, rel)) = seeks.iter().find(|(sid, _)| *sid == ebml::CHAPTERS)
        && let Some(at) = segment_start.checked_add(rel)
        && let Ok(h) = head_at(src, at).await
        && h.id == ebml::CHAPTERS
        && let Some(size) = h.size
    {
        chapters = read_vec(src, at.saturating_add(h.head_len as u64), size, MAX_CHAPTERS).await.ok();
    }
    let chapters = chapters.map(|b| parse_chapters(&b)).unwrap_or_default();
    let (timecode_scale, duration) = parse_info(&info.ok_or(MkvError::Corrupt("no Info"))?)?;
    let tracks = parse_tracks(&tracks.ok_or(MkvError::Corrupt("no Tracks"))?)?;
    let mut cues = parse_cues(&cues.ok_or(MkvError::NoCues)?, segment_start, segment_end)?;
    cues.sort_by_key(|c| (c.time, c.cluster_pos));
    if cues.is_empty() {
        return Err(MkvError::NoCues);
    }
    Ok(MkvIndex { is_webm, segment_start, segment_end, timecode_scale, duration, tracks, cues, chapters })
}

/// Largest cluster read in one piece (a 4K remux cluster of a few seconds is tens of MB).
pub const MAX_CLUSTER: u64 = 256 << 20;

/// The cluster element at `pos` (header included) and the offset just after it.
pub async fn read_cluster(src: &dyn ReadAt, pos: u64) -> Result<(bytes::Bytes, u64), MkvError> {
    let h = head_at(src, pos).await?;
    if h.id != ebml::CLUSTER {
        return Err(MkvError::Corrupt("no cluster at the cue position"));
    }
    let size = h.size.ok_or(MkvError::Unsupported("cluster of unknown size"))?;
    let total = size.checked_add(h.head_len as u64).ok_or(MkvError::Corrupt("cluster size"))?;
    let buf = read_vec(src, pos, total, MAX_CLUSTER).await?;
    let next = pos.checked_add(total).ok_or(MkvError::Corrupt("offset"))?;
    Ok((bytes::Bytes::from(buf), next))
}

/// The first `want` bytes of the cluster element at `pos` (header included), the offset just after the
/// whole element, and whether they are all of it.
pub async fn read_cluster_start(src: &dyn ReadAt, pos: u64, want: u64) -> Result<(bytes::Bytes, u64, bool), MkvError> {
    let h = head_at(src, pos).await?;
    if h.id != ebml::CLUSTER {
        return Err(MkvError::Corrupt("no cluster at the cue position"));
    }
    let size = h.size.ok_or(MkvError::Unsupported("cluster of unknown size"))?;
    let total = size.checked_add(h.head_len as u64).ok_or(MkvError::Corrupt("cluster size"))?;
    let next = pos.checked_add(total).ok_or(MkvError::Corrupt("offset"))?;
    let buf = read_vec(src, pos, total.min(want), MAX_CLUSTER).await?;
    Ok((bytes::Bytes::from(buf), next, total <= want))
}

/// The timecode of the cluster at `pos`, from its first bytes only.
pub async fn peek_cluster_time(src: &dyn ReadAt, pos: u64) -> Result<u64, MkvError> {
    let h = head_at(src, pos).await?;
    if h.id != ebml::CLUSTER {
        return Err(MkvError::Corrupt("no cluster at that position"));
    }
    let body_at = pos.checked_add(h.head_len as u64).ok_or(MkvError::Corrupt("offset"))?;
    let n = usize::try_from(src.len().saturating_sub(body_at).min(32)).unwrap_or(32);
    let buf = read_vec(src, body_at, n as u64, 32).await?;
    // The Timecode is the first child in practice; the iterator yields it before it can trip over the
    // truncated element that follows.
    for e in children(&buf) {
        let e = e?;
        if e.id == ebml::TIMECODE {
            return uint(e.body).ok_or(MkvError::Corrupt("cluster timecode"));
        }
    }
    Err(MkvError::Corrupt("cluster without a timecode up front"))
}

/// The first cluster at or after `from`, skipping elements between clusters (Cues, Tags, Void);
/// `None` at the end of the segment.
pub async fn next_cluster_pos(src: &dyn ReadAt, index: &MkvIndex, from: u64) -> Result<Option<u64>, MkvError> {
    let mut pos = from;
    for _ in 0..MAX_TOP_LEVEL {
        if pos >= index.segment_end {
            return Ok(None);
        }
        let h = match head_at(src, pos).await {
            Ok(h) => h,
            // Zeros where an article was missing, or a size that led astray: look for the next cluster.
            Err(MkvError::Ebml(_) | MkvError::Corrupt(_)) => return find_cluster(src, index, pos).await,
            Err(e) => return Err(e),
        };
        if h.id == ebml::CLUSTER {
            return Ok(Some(pos));
        }
        let size = h.size.ok_or(MkvError::Unsupported("element of unknown size"))?;
        pos =
            pos.checked_add(h.head_len as u64).and_then(|p| p.checked_add(size)).ok_or(MkvError::Corrupt("offset"))?;
    }
    Err(MkvError::Corrupt("too many elements between clusters"))
}

/// The first cluster after the one at `at`, which cannot be read: past its end when its header still
/// gives one, else the next Cluster header there is.
pub async fn cluster_past_damage(src: &dyn ReadAt, index: &MkvIndex, at: u64) -> Result<Option<u64>, MkvError> {
    if let Ok(h) = head_at(src, at).await
        && h.id == ebml::CLUSTER
        && let Some(size) = h.size.filter(|s| *s <= MAX_CLUSTER)
        && let Some(end) = at.checked_add(h.head_len as u64).and_then(|p| p.checked_add(size))
        && end <= index.segment_end
    {
        return next_cluster_pos(src, index, end).await;
    }
    find_cluster(src, index, at.saturating_add(1)).await
}

/// How far past damage the next cluster is looked for, and in what pieces.
const RESYNC_SCAN: u64 = 16 << 20;
const RESYNC_CHUNK: u64 = 1 << 20;

/// The first position at or after `from` where a Cluster header with a plausible size starts: the
/// way on past a stretch that is not elements (a gap of missing articles reads as zeros). `None` at
/// the end of the segment; an error when nothing is found within [`RESYNC_SCAN`].
async fn find_cluster(src: &dyn ReadAt, index: &MkvIndex, from: u64) -> Result<Option<u64>, MkvError> {
    let id = ebml::CLUSTER.to_be_bytes();
    let limit = from.saturating_add(RESYNC_SCAN).min(index.segment_end).min(src.len());
    let mut at = from;
    while at < limit {
        let want = RESYNC_CHUNK.min(limit.saturating_sub(at)).saturating_add(16).min(src.len().saturating_sub(at));
        let buf = read_vec(src, at, want, RESYNC_CHUNK + 16).await?;
        let mut i = 0usize;
        while let Some(rel) = buf.get(i..).and_then(|b| b.windows(id.len()).position(|w| w == id)) {
            let p = i.saturating_add(rel);
            let pos = at.saturating_add(p as u64);
            if pos >= limit {
                break;
            }
            if let Ok(h) = read_head(buf.get(p..).unwrap_or(&[]))
                && let Some(size) = h.size
                && size <= MAX_CLUSTER
                && pos.saturating_add(h.head_len as u64).saturating_add(size) <= index.segment_end
            {
                return Ok(Some(pos));
            }
            i = p.saturating_add(1);
        }
        at = at.saturating_add(RESYNC_CHUNK);
    }
    if limit >= index.segment_end { Ok(None) } else { Err(MkvError::Corrupt("no cluster after the damage")) }
}

/// Atoms nested inside each other are read this deep.
const MAX_CHAPTER_DEPTH: u8 = 4;
/// Atoms read from one file.
const MAX_ATOMS: usize = 5_000;

/// The chapters of the default edition (else the first that is not hidden): enabled, not hidden
/// atoms, nested ones after their parent. Times are nanoseconds in the file. Damage ends the list.
fn parse_chapters(body: &[u8]) -> Vec<super::chapters::Raw> {
    let editions: Vec<&[u8]> =
        children(body).filter_map(Result::ok).filter(|e| e.id == ebml::EDITION_ENTRY).map(|e| e.body).collect();
    let flag = |ed: &[u8], id: u32| children(ed).filter_map(Result::ok).find(|e| e.id == id).and_then(|e| uint(e.body));
    let chosen = editions
        .iter()
        .find(|ed| flag(ed, ebml::EDITION_FLAG_DEFAULT) == Some(1) && flag(ed, ebml::EDITION_FLAG_HIDDEN) != Some(1))
        .or_else(|| editions.iter().find(|ed| flag(ed, ebml::EDITION_FLAG_HIDDEN) != Some(1)));
    let mut out = Vec::new();
    if let Some(ed) = chosen {
        atoms(ed, 0, &mut out);
    }
    out
}

fn atoms(body: &[u8], depth: u8, out: &mut Vec<super::chapters::Raw>) {
    for atom in children(body).filter_map(Result::ok).filter(|e| e.id == ebml::CHAPTER_ATOM) {
        if out.len() >= MAX_ATOMS {
            return;
        }
        let (mut start, mut end, mut hidden, mut enabled) = (None, None, false, true);
        let mut titles: Vec<(String, String)> = Vec::new();
        for e in children(atom.body).filter_map(Result::ok) {
            match e.id {
                ebml::CHAPTER_TIME_START => start = uint(e.body),
                ebml::CHAPTER_TIME_END => end = uint(e.body),
                ebml::CHAPTER_FLAG_HIDDEN => hidden = uint(e.body) == Some(1),
                ebml::CHAPTER_FLAG_ENABLED => enabled = uint(e.body) != Some(0),
                ebml::CHAPTER_DISPLAY => {
                    let mut title = String::new();
                    let mut lang = String::from("eng");
                    for d in children(e.body).filter_map(Result::ok) {
                        match d.id {
                            ebml::CHAP_STRING => title = text(d.body),
                            ebml::CHAP_LANGUAGE => lang = text(d.body),
                            _ => {}
                        }
                    }
                    titles.push((lang, title));
                }
                _ => {}
            }
        }
        if let Some(start) = start.filter(|_| enabled && !hidden) {
            // The English (or undetermined) title, else the first.
            let title = titles
                .iter()
                .find(|(l, _)| matches!(l.as_str(), "eng" | "und"))
                .or_else(|| titles.first())
                .map(|(_, t)| t.clone())
                .unwrap_or_default();
            out.push(super::chapters::Raw {
                start_ms: start.checked_div(1_000_000).unwrap_or(0),
                end_ms: end.map(|e| e.checked_div(1_000_000).unwrap_or(0)),
                title,
            });
        }
        if depth < MAX_CHAPTER_DEPTH {
            atoms(atom.body, depth.saturating_add(1), out);
        }
    }
}

fn parse_seek_head(body: &[u8]) -> Vec<(u32, u64)> {
    let mut out = Vec::new();
    for seek in children(body).filter_map(Result::ok).filter(|e| e.id == ebml::SEEK) {
        let mut id = None;
        let mut pos = None;
        for e in children(seek.body).filter_map(Result::ok) {
            match e.id {
                ebml::SEEK_ID => {
                    id = e.body.iter().try_fold(0u32, |a, &b| a.checked_mul(256).map(|a| a | u32::from(b)))
                }
                ebml::SEEK_POSITION => pos = uint(e.body),
                _ => {}
            }
        }
        if let (Some(i), Some(p)) = (id, pos) {
            out.push((i, p));
        }
    }
    out
}

fn parse_info(body: &[u8]) -> Result<(u64, Option<f64>), MkvError> {
    let mut scale = 1_000_000u64;
    let mut duration = None;
    for e in children(body) {
        let e = e?;
        match e.id {
            ebml::TIMECODE_SCALE => {
                scale = uint(e.body).filter(|s| *s > 0).ok_or(MkvError::Corrupt("timecode scale"))?
            }
            ebml::DURATION => duration = float(e.body),
            _ => {}
        }
    }
    Ok((scale, duration))
}

fn parse_tracks(body: &[u8]) -> Result<Vec<Track>, MkvError> {
    let mut out = Vec::new();
    for e in children(body) {
        let e = e?;
        if e.id == ebml::TRACK_ENTRY {
            if out.len() >= MAX_TRACKS_COUNT {
                return Err(MkvError::Corrupt("too many tracks"));
            }
            out.push(parse_track(e.body)?);
        }
    }
    Ok(out)
}

fn parse_track(body: &[u8]) -> Result<Track, MkvError> {
    let mut t = Track {
        number: 0,
        uid: 0,
        kind: TrackKind::Other,
        codec_id: String::new(),
        codec_private: Vec::new(),
        language: "eng".into(),
        name: String::new(),
        default: true,
        forced: false,
        default_duration_ns: None,
        video: None,
        audio: None,
        header_strip: None,
        zlib: false,
        unsupported: None,
    };
    let mut bcp47 = None;
    for e in children(body) {
        let e = e?;
        match e.id {
            ebml::TRACK_NUMBER => t.number = uint(e.body).ok_or(MkvError::Corrupt("track number"))?,
            ebml::TRACK_UID => t.uid = uint(e.body).unwrap_or(0),
            ebml::TRACK_TYPE => {
                t.kind = match uint(e.body) {
                    Some(1) => TrackKind::Video,
                    Some(2) => TrackKind::Audio,
                    Some(17) => TrackKind::Text,
                    _ => TrackKind::Other,
                }
            }
            ebml::CODEC_ID => t.codec_id = text(e.body),
            ebml::CODEC_PRIVATE => t.codec_private = e.body.to_vec(),
            ebml::DEFAULT_DURATION => t.default_duration_ns = uint(e.body).filter(|d| *d > 0),
            ebml::LANGUAGE => {
                if let Some(l) = language_tag(e.body) {
                    t.language = l;
                }
            }
            ebml::LANGUAGE_BCP47 => bcp47 = language_tag(e.body),
            ebml::NAME => t.name = text(e.body),
            ebml::FLAG_DEFAULT => t.default = uint(e.body) != Some(0),
            ebml::FLAG_FORCED => t.forced = uint(e.body) == Some(1),
            ebml::VIDEO => t.video = Some(parse_video(e.body)?),
            ebml::AUDIO => t.audio = Some(parse_audio(e.body)?),
            ebml::CONTENT_ENCODINGS => parse_encodings(e.body, &mut t)?,
            _ => {}
        }
    }
    if t.number == 0 {
        return Err(MkvError::Corrupt("track without a number"));
    }
    if let Some(l) = bcp47.filter(|l| !l.is_empty()) {
        t.language = l;
    }
    if t.zlib && t.kind != TrackKind::Text {
        t.unsupported = Some("compressed track");
    }
    Ok(t)
}

fn parse_video(body: &[u8]) -> Result<VideoInfo, MkvError> {
    let mut v = VideoInfo { width: 0, height: 0, colour: Colour::default() };
    for e in children(body) {
        let e = e?;
        let small = |b: &[u8]| uint(b).and_then(|n| u8::try_from(n).ok());
        match e.id {
            ebml::PIXEL_WIDTH => v.width = uint(e.body).and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
            ebml::PIXEL_HEIGHT => v.height = uint(e.body).and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
            ebml::COLOUR => {
                for c in children(e.body) {
                    let c = c?;
                    match c.id {
                        ebml::PRIMARIES => v.colour.primaries = small(c.body),
                        ebml::TRANSFER_CHARACTERISTICS => v.colour.transfer = small(c.body),
                        ebml::MATRIX_COEFFICIENTS => v.colour.matrix = small(c.body),
                        ebml::RANGE => v.colour.range = small(c.body),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(v)
}

fn parse_audio(body: &[u8]) -> Result<AudioInfo, MkvError> {
    let mut a = AudioInfo { sample_rate: 8000.0, channels: 1, bit_depth: None };
    for e in children(body) {
        let e = e?;
        match e.id {
            ebml::SAMPLING_FREQUENCY => {
                a.sample_rate = float(e.body).filter(|f| f.is_finite() && *f > 0.0).unwrap_or(8000.0)
            }
            ebml::CHANNELS => a.channels = uint(e.body).and_then(|n| u32::try_from(n).ok()).unwrap_or(1),
            ebml::BIT_DEPTH => a.bit_depth = uint(e.body).and_then(|n| u32::try_from(n).ok()),
            _ => {}
        }
    }
    Ok(a)
}

/// A language tag as the format defines it. Anything else is free text, which could hold a title,
/// and languages go where a stream's names may not: the diagnostics keep them.
fn language_tag(body: &[u8]) -> Option<String> {
    let tag = text(body);
    (tag.len() <= MAX_LANGUAGE && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')).then_some(tag)
}

/// Header stripping is supported, and zlib on text tracks; any other compression or encryption
/// marks the track unusable.
fn parse_encodings(body: &[u8], t: &mut Track) -> Result<(), MkvError> {
    let encodings: Vec<_> =
        children(body).collect::<Result<Vec<_>, _>>()?.into_iter().filter(|e| e.id == ebml::CONTENT_ENCODING).collect();
    if encodings.len() != 1 {
        t.unsupported = Some("several content encodings");
        return Ok(());
    }
    let mut kind = 0u64;
    let mut algo = 0u64;
    let mut settings = Vec::new();
    for e in children(encodings.first().map_or(&[][..], |e| e.body)) {
        let e = e?;
        match e.id {
            ebml::CONTENT_ENCODING_TYPE => kind = uint(e.body).unwrap_or(0),
            ebml::CONTENT_COMPRESSION => {
                for c in children(e.body) {
                    let c = c?;
                    match c.id {
                        ebml::CONTENT_COMP_ALGO => algo = uint(c.body).unwrap_or(0),
                        ebml::CONTENT_COMP_SETTINGS => settings = c.body.to_vec(),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    if kind == 1 {
        t.unsupported = Some("encrypted track");
    } else if algo == 3 && settings.len() > MAX_HEADER_STRIP {
        t.unsupported = Some("a long stripped header");
    } else if algo == 3 {
        t.header_strip = Some(settings);
    } else if algo == 0 {
        t.zlib = true;
    } else {
        t.unsupported = Some("compressed track");
    }
    Ok(())
}

fn parse_cues(body: &[u8], segment_start: u64, segment_end: u64) -> Result<Vec<CuePoint>, MkvError> {
    let mut out = Vec::new();
    for e in children(body) {
        let e = e?;
        if e.id != ebml::CUE_POINT {
            continue;
        }
        let mut time = None;
        let mut positions = Vec::new();
        for c in children(e.body) {
            let c = c?;
            match c.id {
                ebml::CUE_TIME => time = uint(c.body),
                ebml::CUE_TRACK_POSITIONS => {
                    let (mut track, mut pos) = (None, None);
                    for p in children(c.body) {
                        let p = p?;
                        match p.id {
                            ebml::CUE_TRACK => track = uint(p.body),
                            ebml::CUE_CLUSTER_POSITION => pos = uint(p.body),
                            _ => {}
                        }
                    }
                    if let (Some(t), Some(p)) = (track, pos) {
                        positions.push((t, p));
                    }
                }
                _ => {}
            }
        }
        let Some(time) = time else { continue };
        for (track, rel) in positions {
            let abs = segment_start.checked_add(rel).ok_or(MkvError::Corrupt("cue position"))?;
            if abs < segment_end {
                out.push(CuePoint { time, track, cluster_pos: abs });
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::vfs::read::MemFile;

    use crate::remux::fixtures::{AV1, H264, HEVC};
    const H264_VIDEO: &str = include_str!("../../tests/fixtures/mkv/h264_aac_ac3_srt.video-packets.csv");
    const HEVC_VIDEO: &str = include_str!("../../tests/fixtures/mkv/hevc_opus.video-packets.csv");
    const AV1_VIDEO: &str = include_str!("../../tests/fixtures/mkv/av1_flac.video-packets.csv");

    /// Keyframe presentation times (ms) from ffprobe's packet list.
    fn oracle_keyframes(csv: &str) -> BTreeSet<u64> {
        csv.lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.split(',').collect();
                (f.get(4).is_some_and(|fl| fl.starts_with('K'))).then(|| f[0].parse().unwrap())
            })
            .collect()
    }

    async fn index(bytes: &[u8]) -> MkvIndex {
        open(&MemFile(bytes.to_vec())).await.unwrap()
    }

    #[tokio::test]
    async fn h264_file_tracks_and_codecs() {
        let i = index(H264).await;
        assert!(!i.is_webm);
        assert_eq!(i.timecode_scale, 1_000_000);
        let kinds: Vec<_> = i.tracks.iter().map(|t| (t.kind, t.codec_id.as_str())).collect();
        assert_eq!(
            kinds,
            vec![
                (TrackKind::Video, "V_MPEG4/ISO/AVC"),
                (TrackKind::Audio, "A_AAC"),
                (TrackKind::Audio, "A_AC3"),
                (TrackKind::Text, "D_WEBVTT/SUBTITLES"),
            ]
        );
        let v = i.tracks[0].video.as_ref().unwrap();
        assert_eq!((v.width, v.height), (320, 180));
        assert!(!i.tracks[0].codec_private.is_empty(), "avcC");
        let a = i.tracks[1].audio.as_ref().unwrap();
        assert_eq!((a.sample_rate, a.channels), (48_000.0, 1));
        assert_eq!((i.tracks[1].language.as_str(), i.tracks[2].language.as_str()), ("eng", "deu"));
        assert!(i.duration_ms().unwrap() >= 5_000);
        assert!(i.tracks.iter().all(|t| t.unsupported.is_none()));
    }

    #[tokio::test]
    async fn audio_languages_need_the_start_of_the_file_only() {
        let start = first_cluster(H264).await;
        let got = audio_languages(&MemFile(H264[..start].to_vec())).await.unwrap();
        let tags: Vec<_> = got.iter().map(|(l, _)| l.as_deref()).collect();
        assert_eq!(tags, [Some("eng"), Some("deu")]);
        // Without its language element (its id made a Void) a track is English to the format, but
        // the file does not say so.
        let mut bare = H264[..start].to_vec();
        let at = bare.windows(7).position(|w| w == b"\x22\xB5\x9C\x83deu").unwrap();
        bare[at..at + 7].copy_from_slice(&[0xEC, 0x85, 0, 0, 0, 0, 0]);
        let got = audio_languages(&MemFile(bare)).await.unwrap();
        assert_eq!(got[1].0, None);
        assert_eq!(audio_languages(&MemFile(b"RIFF".to_vec())).await.unwrap_err(), MkvError::NotMatroska);
        for cut in [10, 40, 100, 300] {
            let _ = audio_languages(&MemFile(H264[..cut].to_vec())).await;
        }
    }

    async fn first_cluster(bytes: &[u8]) -> usize {
        usize::try_from(index(bytes).await.cues[0].cluster_pos).unwrap()
    }

    #[tokio::test]
    async fn other_codecs() {
        let i = index(HEVC).await;
        assert_eq!(i.tracks[0].codec_id, "V_MPEGH/ISO/HEVC");
        assert_eq!(i.tracks[1].codec_id, "A_OPUS");
        let i = index(AV1).await;
        assert_eq!(i.tracks[0].codec_id, "V_AV1");
        assert_eq!(i.tracks[1].codec_id, "A_FLAC");
    }

    #[tokio::test]
    async fn cues_list_exactly_the_keyframes_ffprobe_finds() {
        for (bytes, csv) in [(H264, H264_VIDEO), (HEVC, HEVC_VIDEO), (AV1, AV1_VIDEO)] {
            let i = index(bytes).await;
            let video = i.tracks.iter().find(|t| t.kind == TrackKind::Video).unwrap().number;
            let got: BTreeSet<u64> = i.cues.iter().filter(|c| c.track == video).map(|c| i.to_ms(c.time)).collect();
            assert_eq!(got, oracle_keyframes(csv));
            assert!(got.len() >= 5);
            assert!(i.cues.iter().all(|c| c.cluster_pos >= i.segment_start && c.cluster_pos < i.segment_end));
        }
    }

    #[tokio::test]
    async fn refuses_what_is_not_usable() {
        assert_eq!(open(&MemFile(b"RIFF....AVI LIST".to_vec())).await.unwrap_err(), MkvError::NotMatroska);
        assert_eq!(open(&MemFile(Vec::new())).await.unwrap_err(), MkvError::NotMatroska);
        // Cut inside the tracks: an error, not a panic.
        for cut in [10, 40, 100, 400, 2000] {
            let _ = open(&MemFile(H264[..cut].to_vec())).await;
        }
    }

    #[tokio::test]
    async fn the_next_cluster_is_found_past_a_gap_of_zeros() {
        let i = index(H264).await;
        let mut positions: Vec<u64> = i.cues.iter().map(|c| c.cluster_pos).collect();
        positions.dedup();
        let (first, second) = (positions[0], positions[1]);
        // Everything between the two clusters' starts, bar the first header, reads as zeros.
        let mut bad = H264.to_vec();
        for b in &mut bad[usize::try_from(first).unwrap() + 20..usize::try_from(second).unwrap()] {
            *b = 0;
        }
        let src = MemFile(bad);
        assert!(read_cluster(&src, first).await.is_err() || second > first);
        assert_eq!(next_cluster_pos(&src, &i, first + 20).await.unwrap(), Some(second));
        // Nothing but zeros up to the end of the segment: no cluster, no error.
        let zeros = MemFile(vec![0u8; H264.len()]);
        assert_eq!(next_cluster_pos(&zeros, &i, first + 20).await.unwrap(), None);
    }

    #[tokio::test]
    async fn damaged_files_never_panic() {
        let mut s = 3u64;
        for _ in 0..300 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let mut bad = H264[..H264.len().min(6000)].to_vec();
            let at = (s % 3000) as usize;
            bad[at] ^= (s >> 20) as u8 | 1;
            let _ = open(&MemFile(bad)).await;
        }
    }

    #[test]
    fn language_tags_are_tags_and_nothing_else() {
        assert_eq!(language_tag(b"pt-BR").as_deref(), Some("pt-BR"));
        assert_eq!(language_tag(b"The Film (2027)"), None);
        assert_eq!(language_tag(&[b'a'; 36]), None);
    }

    #[test]
    fn content_encodings() {
        use crate::remux::ebml::tests::{el, uint_el};
        let strip = el(
            ebml::CONTENT_ENCODINGS,
            &el(
                ebml::CONTENT_ENCODING,
                &[
                    uint_el(ebml::CONTENT_ENCODING_TYPE, 0),
                    el(
                        ebml::CONTENT_COMPRESSION,
                        &[uint_el(ebml::CONTENT_COMP_ALGO, 3), el(ebml::CONTENT_COMP_SETTINGS, &[1, 2, 3])].concat(),
                    ),
                ]
                .concat(),
            ),
        );
        let track = [uint_el(ebml::TRACK_NUMBER, 1), strip].concat();
        let t = parse_track(&track).unwrap();
        assert_eq!((t.header_strip.as_deref(), t.unsupported), (Some(&[1u8, 2, 3][..]), None));
        let zlib = el(
            ebml::CONTENT_ENCODINGS,
            &el(ebml::CONTENT_ENCODING, &el(ebml::CONTENT_COMPRESSION, &uint_el(ebml::CONTENT_COMP_ALGO, 0))),
        );
        let t = parse_track(&[uint_el(ebml::TRACK_NUMBER, 1), zlib.clone()].concat()).unwrap();
        assert_eq!(t.unsupported, Some("compressed track"));
        let text = [uint_el(ebml::TRACK_NUMBER, 1), uint_el(ebml::TRACK_TYPE, 0x11), zlib].concat();
        let t = parse_track(&text).unwrap();
        assert_eq!((t.zlib, t.unsupported), (true, None));
        let enc = el(ebml::CONTENT_ENCODINGS, &el(ebml::CONTENT_ENCODING, &uint_el(ebml::CONTENT_ENCODING_TYPE, 1)));
        let t = parse_track(&[uint_el(ebml::TRACK_NUMBER, 1), enc].concat()).unwrap();
        assert_eq!(t.unsupported, Some("encrypted track"));
        assert!(parse_track(&uint_el(ebml::TRACK_TYPE, 1)).is_err(), "no number");
    }

    const CHAPTERED: &[u8] = include_bytes!("../../tests/fixtures/chapters/chapters.mkv");

    #[tokio::test]
    async fn chapters_are_read_from_the_default_edition() {
        let idx = index(CHAPTERED).await;
        let got: Vec<(u64, Option<u64>, &str)> =
            idx.chapters.iter().map(|c| (c.start_ms, c.end_ms, c.title.as_str())).collect();
        assert_eq!(
            got,
            [
                (0, Some(1200), "Recap"),
                (1200, Some(3000), "Opening"),
                (3000, Some(5000), "Episode <i>one</i>"),
                (5000, Some(6000), "End Credits")
            ]
        );
        assert!(index(H264).await.chapters.is_empty());
    }

    #[test]
    fn chapter_atoms_nest_hide_and_pick_the_default_edition() {
        use crate::remux::ebml::tests::{el, uint_el};
        let atom = |start: u64, title: &str, extra: &[u8]| {
            let mut b = uint_el(ebml::CHAPTER_TIME_START, start * 1_000_000);
            b.extend(el(ebml::CHAPTER_DISPLAY, &el(ebml::CHAP_STRING, title.as_bytes())));
            b.extend(extra);
            el(ebml::CHAPTER_ATOM, &b)
        };
        let mut inner = atom(5000, "Parent", &atom(6000, "Child", &[]));
        inner.extend(atom(7000, "Hidden", &uint_el(ebml::CHAPTER_FLAG_HIDDEN, 1)));
        inner.extend(atom(8000, "Off", &uint_el(ebml::CHAPTER_FLAG_ENABLED, 0)));
        let first = el(ebml::EDITION_ENTRY, &atom(1, "Other edition", &[]));
        let mut second = uint_el(ebml::EDITION_FLAG_DEFAULT, 1);
        second.extend(inner);
        let mut body = first;
        body.extend(el(ebml::EDITION_ENTRY, &second));
        let titles: Vec<String> = parse_chapters(&body).into_iter().map(|c| c.title).collect();
        assert_eq!(titles, ["Parent", "Child"]);
        assert!(parse_chapters(&[0xB6, 0xFF]).is_empty(), "damage ends the list");
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod frame_oracle_tests {
    use super::*;
    use crate::remux::blocks::{Frame, TrackRule, parse_cluster};
    use crate::remux::fixtures::{AV1, H264, HEVC};
    use crate::vfs::read::MemFile;

    const CSVS: [(&str, &str, &str); 3] = [
        (
            "h264",
            include_str!("../../tests/fixtures/mkv/h264_aac_ac3_srt.video-packets.csv"),
            include_str!("../../tests/fixtures/mkv/h264_aac_ac3_srt.audio0-packets.csv"),
        ),
        (
            "hevc",
            include_str!("../../tests/fixtures/mkv/hevc_opus.video-packets.csv"),
            include_str!("../../tests/fixtures/mkv/hevc_opus.audio0-packets.csv"),
        ),
        (
            "av1",
            include_str!("../../tests/fixtures/mkv/av1_flac.video-packets.csv"),
            include_str!("../../tests/fixtures/mkv/av1_flac.audio0-packets.csv"),
        ),
    ];

    /// (pts ms, size, keyframe) per ffprobe packet, in file order.
    fn oracle(csv: &str) -> Vec<(i64, usize, bool)> {
        csv.lines()
            .map(|l| {
                let f: Vec<&str> = l.split(',').collect();
                (f[0].parse().unwrap(), f[3].parse().unwrap(), f[4].starts_with('K'))
            })
            .collect()
    }

    async fn all_frames(bytes: &[u8], tracks: &[u64]) -> (MkvIndex, Vec<Frame>) {
        let src = MemFile(bytes.to_vec());
        let index = open(&src).await.unwrap();
        let rules: Vec<TrackRule> =
            tracks.iter().map(|&n| TrackRule { number: n, strip: None, frame_units: None }).collect();
        let mut frames = Vec::new();
        let mut pos = next_cluster_pos(&src, &index, index.cues[0].cluster_pos).await.unwrap();
        while let Some(p) = pos {
            let (cluster, next) = read_cluster(&src, p).await.unwrap();
            frames.extend(parse_cluster(&cluster, &rules).unwrap());
            pos = next_cluster_pos(&src, &index, next).await.unwrap();
        }
        (index, frames)
    }

    #[tokio::test]
    async fn every_frame_matches_ffprobes_packets() {
        for ((name, vcsv, acsv), bytes) in CSVS.iter().zip([H264, HEVC, AV1]) {
            let (index, frames) = all_frames(bytes, &[1, 2]).await;
            for (track, csv) in [(1u64, vcsv), (2, acsv)] {
                let got: Vec<(i64, usize, bool)> = frames
                    .iter()
                    .filter(|f| f.track == track)
                    .map(|f| (i64::try_from(index.to_ms(f.time as u64)).unwrap(), f.data.len(), f.keyframe))
                    .collect();
                let want = oracle(csv);
                assert_eq!(got.len(), want.len(), "{name} track {track}: frame count");
                if track == 1 {
                    assert_eq!(got, want, "{name} video");
                } else {
                    // ffprobe shifts audio by the encoder delay (one AAC frame = 21 ms), so compare the
                    // data and flags exactly and the times relative to the first frame.
                    assert_eq!(
                        got.iter().map(|g| (g.1, g.2)).collect::<Vec<_>>(),
                        want.iter().map(|w| (w.1, w.2)).collect::<Vec<_>>(),
                        "{name} audio data"
                    );
                    for (g, w) in got.iter().zip(&want) {
                        let (dg, dw) = (g.0 - got[0].0, w.0 - want[0].0);
                        assert!((dg - dw).abs() <= 1, "{name} audio time {dg} vs {dw}");
                    }
                }
            }
        }
    }
}
