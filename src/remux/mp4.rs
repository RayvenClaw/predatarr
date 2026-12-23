//! MP4 / MOV / M4V reading (docs/specs/streaming.md §14.3): the box tree, the sample tables, edit
//! lists and the sample entries, which are kept as bytes and copied into the output unchanged.
//! The input is untrusted: every size and count is checked against the bytes that are there.

use std::collections::HashSet;

use super::chapters::Raw;
use super::codec::{self, CodecError};
use crate::vfs::read::{ReadAt, ReadError};

/// `moov` is read whole; real ones are well under 20 MiB.
const MAX_MOOV: u64 = 128 << 20;
/// Samples in all tracks together.
const MAX_SAMPLES: usize = 5_000_000;
const MAX_TRACKS: usize = 64;
const MAX_TOP_LEVEL: usize = 100_000;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Mp4Error {
    #[error("not an MP4 file")]
    NotMp4,
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
    #[error("corrupt MP4: {0}")]
    Corrupt(&'static str),
    #[error("read failed: {0}")]
    Read(#[from] ReadError),
    #[error(transparent)]
    Codec(#[from] CodecError),
}

fn bad(m: &'static str) -> Mp4Error {
    Mp4Error::Corrupt(m)
}

// ---- boxes -----------------------------------------------------------------------------------

/// A box header: type, header length and the body length (`None` = to the end of the buffer).
#[derive(Debug, Clone, Copy)]
pub struct BoxHead {
    pub kind: [u8; 4],
    pub head_len: usize,
    pub size: Option<u64>,
}

pub fn read_head(buf: &[u8]) -> Result<BoxHead, Mp4Error> {
    let size32 =
        u32::from_be_bytes(buf.get(..4).ok_or_else(|| bad("box is cut short"))?.try_into().map_err(|_| bad("box"))?);
    let kind: [u8; 4] = buf.get(4..8).ok_or_else(|| bad("box is cut short"))?.try_into().map_err(|_| bad("box"))?;
    match size32 {
        0 => Ok(BoxHead { kind, head_len: 8, size: None }),
        1 => {
            let big = u64::from_be_bytes(
                buf.get(8..16).ok_or_else(|| bad("box is cut short"))?.try_into().map_err(|_| bad("box"))?,
            );
            Ok(BoxHead { kind, head_len: 16, size: Some(big.checked_sub(16).ok_or_else(|| bad("box size"))?) })
        }
        n if n < 8 => Err(bad("box size")),
        n => Ok(BoxHead { kind, head_len: 8, size: Some(u64::from(n).saturating_sub(8)) }),
    }
}

/// The children of a box whose body is `buf`.
pub fn children(buf: &[u8]) -> Boxes<'_> {
    Boxes { buf, pos: 0 }
}

pub struct Boxes<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Iterator for Boxes<'a> {
    type Item = Result<([u8; 4], &'a [u8]), Mp4Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let rest = self.buf.get(self.pos..).filter(|r| !r.is_empty())?;
        let step = (|| {
            let h = read_head(rest)?;
            let body_len = match h.size {
                Some(s) => usize::try_from(s).map_err(|_| bad("box size"))?,
                None => rest.len().saturating_sub(h.head_len),
            };
            let end = h.head_len.checked_add(body_len).ok_or_else(|| bad("box size"))?;
            let body = rest.get(h.head_len..end).ok_or_else(|| bad("box reaches past its parent"))?;
            Ok((h.kind, body, end))
        })();
        match step {
            Ok((kind, body, end)) => {
                self.pos = self.pos.saturating_add(end);
                Some(Ok((kind, body)))
            }
            Err(e) => {
                self.pos = self.buf.len();
                Some(Err(e))
            }
        }
    }
}

fn child<'a>(buf: &'a [u8], kind: &[u8; 4]) -> Result<Option<&'a [u8]>, Mp4Error> {
    for b in children(buf) {
        let (k, body) = b?;
        if &k == kind {
            return Ok(Some(body));
        }
    }
    Ok(None)
}

fn need<'a>(buf: &'a [u8], kind: &[u8; 4], what: &'static str) -> Result<&'a [u8], Mp4Error> {
    child(buf, kind)?.ok_or(Mp4Error::Corrupt(what))
}

// ---- byte readers ----------------------------------------------------------------------------

struct Rd<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Rd<'a> {
    fn new(b: &'a [u8]) -> Self {
        Rd { b, p: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], Mp4Error> {
        let end = self.p.checked_add(n).ok_or_else(|| bad("length overflow"))?;
        let s = self.b.get(self.p..end).ok_or_else(|| bad("box is cut short"))?;
        self.p = end;
        Ok(s)
    }

    fn u8(&mut self) -> Result<u8, Mp4Error> {
        Ok(self.take(1)?.first().copied().unwrap_or(0))
    }

    fn u16(&mut self) -> Result<u16, Mp4Error> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().map_err(|_| bad("box"))?))
    }

    fn u32(&mut self) -> Result<u32, Mp4Error> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().map_err(|_| bad("box"))?))
    }

    fn i32(&mut self) -> Result<i32, Mp4Error> {
        Ok(i32::from_be_bytes(self.take(4)?.try_into().map_err(|_| bad("box"))?))
    }

    fn u64(&mut self) -> Result<u64, Mp4Error> {
        Ok(u64::from_be_bytes(self.take(8)?.try_into().map_err(|_| bad("box"))?))
    }

    fn i64(&mut self) -> Result<i64, Mp4Error> {
        Ok(i64::from_be_bytes(self.take(8)?.try_into().map_err(|_| bad("box"))?))
    }

    fn left(&self) -> usize {
        self.b.len().saturating_sub(self.p)
    }

    /// Version and flags of a full box.
    fn full(&mut self) -> Result<(u8, u32), Mp4Error> {
        let v = self.u32()?;
        Ok(((v >> 24) as u8, v & 0x00FF_FFFF))
    }
}

/// An entry count that the remaining bytes can actually hold (`each` bytes per entry).
fn count(r: &mut Rd<'_>, each: usize) -> Result<usize, Mp4Error> {
    let n = usize::try_from(r.u32()?).map_err(|_| bad("entry count"))?;
    if n.checked_mul(each).is_none_or(|bytes| bytes > r.left()) {
        return Err(bad("entry count is larger than its box"));
    }
    Ok(n)
}

// ---- tracks and samples ----------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct Samples {
    /// Decode time of each sample, in the track's timescale (before any edit).
    pub dts: Vec<u64>,
    /// Duration of each sample.
    pub dur: Vec<u32>,
    /// Composition offset: presentation time = decode time + this (before the edit's media time).
    pub cto: Vec<i32>,
    pub size: Vec<u32>,
    pub offset: Vec<u64>,
    pub sync: Vec<bool>,
}

impl Samples {
    pub fn len(&self) -> usize {
        self.size.len()
    }

    pub fn is_empty(&self) -> bool {
        self.size.is_empty()
    }
}

/// The edit that matters: a delay at the start, and the media time the first real edit starts at.
#[derive(Debug, Clone, Copy, Default)]
pub struct Edit {
    /// Ticks (track timescale) the track starts later.
    pub delay: u64,
    pub media_time: i64,
}

#[derive(Debug, Clone)]
pub struct Mp4Track {
    pub id: u32,
    pub handler: [u8; 4],
    pub timescale: u32,
    /// In the track's timescale.
    pub duration: u64,
    pub language: String,
    pub enabled: bool,
    /// Display size from `tkhd` (video).
    pub width: u32,
    pub height: u32,
    /// The first sample entry, whole (header included).
    pub entry: Vec<u8>,
    pub entry_kind: [u8; 4],
    pub edit: Edit,
    pub samples: Samples,
}

#[derive(Debug, Clone)]
pub struct Mp4File {
    pub movie_timescale: u32,
    pub tracks: Vec<Mp4Track>,
    /// Chapters of a Nero `chpl` box (docs/specs/streaming.md §39), in milliseconds.
    pub chapters: Vec<Raw>,
    /// The text track a `tref/chap` reference names: its samples are chapter titles. Read by [`open`].
    pub chapter_track: Option<ChapterTrack>,
}

/// A chapter text track: when each title starts (track ticks) and where its bytes are.
#[derive(Debug, Clone)]
pub struct ChapterTrack {
    pub timescale: u32,
    pub samples: Samples,
}

/// Chapters kept and bytes read per chapter title.
const MAX_CHAPTER_SAMPLES: usize = 500;
const MAX_CHAPTER_BYTES: u32 = 4096;

fn language(code: u16) -> String {
    let letters = [(code >> 10) & 0x1F, (code >> 5) & 0x1F, code & 0x1F];
    if letters.iter().all(|l| (1..=26).contains(l)) {
        letters.iter().filter_map(|l| char::from_u32(u32::from(*l) + 0x60)).collect()
    } else {
        "und".to_owned()
    }
}

fn parse_mdhd(b: &[u8]) -> Result<(u32, u64, String), Mp4Error> {
    let mut r = Rd::new(b);
    let (version, _) = r.full()?;
    if version == 1 {
        r.take(16)?; // creation, modification
        let ts = r.u32()?;
        let dur = r.u64()?;
        Ok((ts, dur, language(r.u16()?)))
    } else {
        r.take(8)?;
        let ts = r.u32()?;
        let dur = u64::from(r.u32()?);
        Ok((ts, dur, language(r.u16()?)))
    }
}

/// `(track id, enabled, width, height)`.
fn parse_tkhd(b: &[u8]) -> Result<(u32, bool, u32, u32), Mp4Error> {
    let mut r = Rd::new(b);
    let (version, flags) = r.full()?;
    if version == 1 {
        r.take(16)?;
    } else {
        r.take(8)?;
    }
    let id = r.u32()?;
    r.take(4)?; // reserved
    r.take(if version == 1 { 8 } else { 4 })?; // duration
    r.take(8 + 2 + 2 + 2 + 2 + 36)?; // reserved, layer, group, volume, reserved, matrix
    let w = r.u32()? >> 16;
    let h = r.u32()? >> 16;
    Ok((id, flags & 1 != 0, w, h))
}

fn parse_elst(b: &[u8], movie_ts: u32, track_ts: u32) -> Result<Edit, Mp4Error> {
    let mut r = Rd::new(b);
    let (version, _) = r.full()?;
    let n = count(&mut r, if version == 1 { 20 } else { 12 })?;
    let mut edit = Edit::default();
    let mut first_real = true;
    for _ in 0..n {
        let (dur, media) = if version == 1 {
            let d = r.u64()?;
            (d, r.i64()?)
        } else {
            let d = u64::from(r.u32()?);
            (d, i64::from(r.i32()?))
        };
        r.take(4)?; // media rate
        if media == -1 {
            // An empty edit: the track starts later, by `dur` in movie ticks.
            let ticks = u128::from(dur)
                .saturating_mul(u128::from(track_ts))
                .checked_div(u128::from(movie_ts.max(1)))
                .unwrap_or(0);
            edit.delay = edit.delay.saturating_add(u64::try_from(ticks).unwrap_or(0));
        } else if first_real {
            edit.media_time = media;
            first_real = false;
        }
    }
    Ok(edit)
}

fn parse_stts(b: &[u8]) -> Result<Vec<(u32, u32)>, Mp4Error> {
    let mut r = Rd::new(b);
    r.full()?;
    let n = count(&mut r, 8)?;
    (0..n).map(|_| Ok((r.u32()?, r.u32()?))).collect()
}

fn parse_ctts(b: &[u8]) -> Result<Vec<(u32, i32)>, Mp4Error> {
    let mut r = Rd::new(b);
    r.full()?;
    let n = count(&mut r, 8)?;
    (0..n)
        .map(|_| {
            let c = r.u32()?;
            // Version 1 offsets are signed. Version 0 are unsigned by the spec, but many muxers write the
            // negative offsets of B-frame streams there as two's complement, so both read as signed.
            Ok((c, r.u32()? as i32))
        })
        .collect()
}

fn parse_stss(b: &[u8]) -> Result<Vec<u32>, Mp4Error> {
    let mut r = Rd::new(b);
    r.full()?;
    let n = count(&mut r, 4)?;
    (0..n).map(|_| r.u32()).collect()
}

fn parse_stsz(b: &[u8]) -> Result<Vec<u32>, Mp4Error> {
    let mut r = Rd::new(b);
    r.full()?;
    let fixed = r.u32()?;
    let n = usize::try_from(r.u32()?).map_err(|_| bad("sample count"))?;
    if n > MAX_SAMPLES {
        return Err(Mp4Error::Unsupported("more than five million samples"));
    }
    if fixed != 0 {
        return Ok(vec![fixed; n]);
    }
    if n.checked_mul(4).is_none_or(|bytes| bytes > r.left()) {
        return Err(bad("sample size table is cut short"));
    }
    (0..n).map(|_| r.u32()).collect()
}

fn parse_stsc(b: &[u8]) -> Result<Vec<(u32, u32)>, Mp4Error> {
    let mut r = Rd::new(b);
    r.full()?;
    let n = count(&mut r, 12)?;
    (0..n)
        .map(|_| {
            let first = r.u32()?;
            let per = r.u32()?;
            r.u32()?; // sample description index
            Ok((first, per))
        })
        .collect()
}

fn parse_chunk_offsets(b: &[u8], wide: bool) -> Result<Vec<u64>, Mp4Error> {
    let mut r = Rd::new(b);
    r.full()?;
    let n = count(&mut r, if wide { 8 } else { 4 })?;
    (0..n).map(|_| if wide { r.u64() } else { r.u32().map(u64::from) }).collect()
}

/// Everything `stbl` says about the samples, expanded.
fn parse_stbl(stbl: &[u8], file_len: u64) -> Result<(Vec<u8>, [u8; 4], Samples), Mp4Error> {
    let stsd = need(stbl, b"stsd", "no sample description")?;
    let mut r = Rd::new(stsd);
    r.full()?;
    if r.u32()? == 0 {
        return Err(bad("empty sample description"));
    }
    let entry_start = r.p;
    let head = read_head(stsd.get(entry_start..).ok_or_else(|| bad("sample description"))?)?;
    let body = usize::try_from(head.size.ok_or_else(|| bad("sample entry"))?).map_err(|_| bad("sample entry"))?;
    let entry_end =
        entry_start.checked_add(head.head_len).and_then(|n| n.checked_add(body)).ok_or_else(|| bad("sample entry"))?;
    let entry = stsd.get(entry_start..entry_end).ok_or_else(|| bad("sample entry"))?.to_vec();

    let sizes = parse_stsz(need(stbl, b"stsz", "no sample sizes")?)?;
    let total = sizes.len();
    let stts = parse_stts(need(stbl, b"stts", "no sample times")?)?;
    let mut dts = Vec::with_capacity(total);
    let mut dur = Vec::with_capacity(total);
    let mut t = 0u64;
    for (c, d) in stts {
        for _ in 0..c {
            if dts.len() >= total {
                break;
            }
            dts.push(t);
            dur.push(d);
            t = t.saturating_add(u64::from(d));
        }
    }
    if dts.len() != total {
        return Err(bad("sample times do not match the sample count"));
    }
    let mut cto = vec![0i32; total];
    if let Some(b) = child(stbl, b"ctts")? {
        let mut i = 0usize;
        for (c, o) in parse_ctts(b)? {
            for _ in 0..c {
                if let Some(slot) = cto.get_mut(i) {
                    *slot = o;
                    i = i.saturating_add(1);
                } else {
                    break;
                }
            }
        }
    }
    let mut sync = vec![child(stbl, b"stss")?.is_none(); total];
    if let Some(b) = child(stbl, b"stss")? {
        for n in parse_stss(b)? {
            let i = usize::try_from(n).ok().and_then(|n| n.checked_sub(1)).ok_or_else(|| bad("sync sample number"))?;
            *sync.get_mut(i).ok_or_else(|| bad("sync sample number out of range"))? = true;
        }
    }
    // Chunks: which samples sit where.
    let stsc = parse_stsc(need(stbl, b"stsc", "no sample-to-chunk table")?)?;
    let offsets = match child(stbl, b"stco")? {
        Some(b) => parse_chunk_offsets(b, false)?,
        None => parse_chunk_offsets(need(stbl, b"co64", "no chunk offsets")?, true)?,
    };
    let mut offset = Vec::with_capacity(total);
    if stsc.windows(2).any(|w| matches!(w, [a, b] if a.0 >= b.0)) {
        return Err(bad("sample-to-chunk table is not ascending"));
    }
    let mut sample = 0usize;
    let mut next = 0usize; // the stsc entry in force: walked forward, never searched
    for (ci, chunk_off) in offsets.iter().enumerate() {
        if sample >= total {
            break;
        }
        let chunk_no = u32::try_from(ci).map_err(|_| bad("chunk number"))?.saturating_add(1);
        while stsc.get(next).is_some_and(|(first, _)| *first <= chunk_no) {
            next = next.saturating_add(1);
        }
        let per = next.checked_sub(1).and_then(|k| stsc.get(k)).map_or(0, |(_, p)| *p);
        let mut at = *chunk_off;
        for _ in 0..per {
            let Some(sz) = sizes.get(sample) else { break };
            offset.push(at);
            at = at.checked_add(u64::from(*sz)).ok_or_else(|| bad("sample offset"))?;
            sample = sample.saturating_add(1);
        }
    }
    if offset.len() != total {
        return Err(bad("chunk table does not match the sample count"));
    }
    // Every sample must lie inside the file.
    for (o, s) in offset.iter().zip(&sizes) {
        if o.checked_add(u64::from(*s)).is_none_or(|end| end > file_len) {
            return Err(bad("a sample lies past the end of the file"));
        }
    }
    Ok((entry, head.kind, Samples { dts, dur, cto, size: sizes, offset, sync }))
}

fn parse_trak(trak: &[u8], movie_ts: u32, file_len: u64) -> Result<Option<Mp4Track>, Mp4Error> {
    let (id, enabled, width, height) = parse_tkhd(need(trak, b"tkhd", "no track header")?)?;
    let mdia = need(trak, b"mdia", "no media box")?;
    let (timescale, duration, language) = parse_mdhd(need(mdia, b"mdhd", "no media header")?)?;
    if timescale == 0 {
        return Err(bad("track timescale is zero"));
    }
    let hdlr = need(mdia, b"hdlr", "no handler")?;
    let handler: [u8; 4] = hdlr.get(8..12).ok_or_else(|| bad("handler"))?.try_into().map_err(|_| bad("handler"))?;
    if !matches!(&handler, b"vide" | b"soun") {
        return Ok(None); // text, hint, timecode and metadata tracks are not played
    }
    let stbl = need(need(mdia, b"minf", "no media information")?, b"stbl", "no sample table")?;
    let (entry, entry_kind, samples) = parse_stbl(stbl, file_len)?;
    // QuickTime writes audio entries with extra fields; the ISO layout is what the output needs.
    let entry = if &handler == b"soun" { normalize_audio_entry(&entry).unwrap_or(entry) } else { entry };
    let edit = match child(trak, b"edts")?.map(|e| child(e, b"elst")).transpose()?.flatten() {
        Some(b) => parse_elst(b, movie_ts, timescale)?,
        None => Edit::default(),
    };
    Ok(Some(Mp4Track {
        id,
        handler,
        timescale,
        duration,
        language,
        enabled,
        width,
        height,
        entry,
        entry_kind,
        edit,
        samples,
    }))
}

pub fn parse_moov(moov: &[u8], file_len: u64) -> Result<Mp4File, Mp4Error> {
    let movie_timescale = {
        let mvhd = need(moov, b"mvhd", "no movie header")?;
        let mut r = Rd::new(mvhd);
        let (version, _) = r.full()?;
        r.take(if version == 1 { 16 } else { 8 })?;
        r.u32()?
    };
    let mut tracks = Vec::new();
    let mut seen = HashSet::new();
    let mut total = 0usize;
    for b in children(moov) {
        let (kind, body) = b?;
        match &kind {
            b"trak" => {
                if tracks.len() >= MAX_TRACKS {
                    return Err(bad("too many tracks"));
                }
                if let Some(t) = parse_trak(body, movie_timescale, file_len)? {
                    total = total.saturating_add(t.samples.len());
                    if total > MAX_SAMPLES {
                        return Err(Mp4Error::Unsupported("more than five million samples"));
                    }
                    if seen.insert(t.id) {
                        tracks.push(t);
                    }
                }
            }
            b"mvex" => return Err(Mp4Error::Unsupported("fragmented MP4")),
            _ => {}
        }
    }
    let chapters = match child(moov, b"udta")?.map(|u| child(u, b"chpl")).transpose()?.flatten() {
        Some(b) => parse_chpl(b).unwrap_or_default(),
        None => Vec::new(),
    };
    // A chapter track is a nicety: a table that does not parse leaves the film without chapters.
    let chapter_track = if chapters.is_empty() { find_chapter_track(moov, file_len).unwrap_or(None) } else { None };
    Ok(Mp4File { movie_timescale, tracks, chapters, chapter_track })
}

/// Nero chapters: version, flags, (version 1: 4 reserved bytes), a count byte, then per chapter a
/// start in units of 100 ns, a length byte and the title.
fn parse_chpl(b: &[u8]) -> Result<Vec<Raw>, Mp4Error> {
    let mut r = Rd::new(b);
    let (version, _) = r.full()?;
    if version == 1 {
        r.u32()?;
    }
    let n = usize::from(r.u8()?);
    let mut out = Vec::with_capacity(n.min(MAX_CHAPTER_SAMPLES));
    for _ in 0..n {
        let start = r.u64()?;
        let len = usize::from(r.u8()?);
        let title = String::from_utf8_lossy(r.take(len)?).into_owned();
        out.push(Raw { start_ms: start.checked_div(10_000).unwrap_or(0), end_ms: None, title });
        if out.len() >= MAX_CHAPTER_SAMPLES {
            break;
        }
    }
    Ok(out)
}

/// The text track some track's `tref/chap` names, with its sample table.
fn find_chapter_track(moov: &[u8], file_len: u64) -> Result<Option<ChapterTrack>, Mp4Error> {
    let mut wanted: Vec<u32> = Vec::new();
    for b in children(moov) {
        let (kind, trak) = b?;
        if &kind != b"trak" {
            continue;
        }
        if let Some(tref) = child(trak, b"tref")?
            && let Some(chap) = child(tref, b"chap")?
        {
            // A film names one or two. Every track is compared with all of them.
            let room = MAX_TRACKS.saturating_sub(wanted.len());
            wanted.extend(chap.as_chunks::<4>().0.iter().take(room).map(|c| u32::from_be_bytes(*c)));
        }
    }
    for b in children(moov) {
        let (kind, trak) = b?;
        if &kind != b"trak" {
            continue;
        }
        let (id, ..) = parse_tkhd(need(trak, b"tkhd", "no track header")?)?;
        if !wanted.contains(&id) {
            continue;
        }
        let mdia = need(trak, b"mdia", "no media box")?;
        let (timescale, ..) = parse_mdhd(need(mdia, b"mdhd", "no media header")?)?;
        let hdlr = need(mdia, b"hdlr", "no handler")?;
        if !matches!(hdlr.get(8..12), Some(b"text" | b"sbtl" | b"subt")) || timescale == 0 {
            continue;
        }
        let stbl = need(need(mdia, b"minf", "no media information")?, b"stbl", "no sample table")?;
        let (_, _, samples) = parse_stbl(stbl, file_len)?;
        return Ok(Some(ChapterTrack { timescale, samples }));
    }
    Ok(None)
}

/// A text sample's title: a 16-bit length and the text (UTF-8, or UTF-16 after a byte order mark).
fn sample_title(b: &[u8]) -> String {
    let len = match b.get(..2) {
        Some(&[a, c]) => usize::from(u16::from_be_bytes([a, c])),
        _ => 0,
    };
    let text = b.get(2..).map_or(&[][..], |t| t.get(..len.min(t.len())).unwrap_or(t));
    super::subfile::decode(text)
}

/// The chapters of a chapter text track: the titles are read from the file.
async fn read_chapter_track(src: &dyn ReadAt, t: &ChapterTrack) -> Vec<Raw> {
    let mut out = Vec::new();
    let s = &t.samples;
    for i in 0..s.len().min(MAX_CHAPTER_SAMPLES) {
        let (Some(&size), Some(&off), Some(&dts)) = (s.size.get(i), s.offset.get(i), s.dts.get(i)) else { break };
        if size > MAX_CHAPTER_BYTES {
            continue;
        }
        let mut buf = vec![0u8; usize::try_from(size).unwrap_or(0)];
        if src.read_at(off, &mut buf).await.ok() != Some(buf.len()) {
            break;
        }
        let ms = u128::from(dts).saturating_mul(1000).checked_div(u128::from(t.timescale)).unwrap_or(0);
        out.push(Raw { start_ms: u64::try_from(ms).unwrap_or(u64::MAX), end_ms: None, title: sample_title(&buf) });
    }
    out
}

/// Reads the structure of an MP4 file: walks the top-level boxes by header and reads `moov`.
pub async fn open(src: &dyn ReadAt) -> Result<Mp4File, Mp4Error> {
    let len = src.len();
    let mut pos = 0u64;
    let mut saw_any = false;
    for _ in 0..MAX_TOP_LEVEL {
        if pos >= len {
            break;
        }
        let mut head = [0u8; 16];
        let want = usize::try_from(len.saturating_sub(pos).min(16)).unwrap_or(16);
        let got = src.read_at(pos, head.get_mut(..want).ok_or_else(|| bad("read"))?).await?;
        let h = match read_head(head.get(..got).unwrap_or_default()) {
            Ok(h) => h,
            Err(_) if !saw_any => return Err(Mp4Error::NotMp4),
            Err(e) => return Err(e),
        };
        if !saw_any && !matches!(&h.kind, b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip" | b"pnot") {
            return Err(Mp4Error::NotMp4);
        }
        saw_any = true;
        let body = h.size.unwrap_or_else(|| len.saturating_sub(pos).saturating_sub(h.head_len as u64));
        let total = body.checked_add(h.head_len as u64).ok_or_else(|| bad("box size"))?;
        match &h.kind {
            b"moov" => {
                if body > MAX_MOOV {
                    return Err(Mp4Error::Unsupported("movie header larger than 128 MiB"));
                }
                let mut buf = vec![0u8; usize::try_from(body).map_err(|_| bad("box size"))?];
                let at = pos.checked_add(h.head_len as u64).ok_or_else(|| bad("offset"))?;
                if src.read_at(at, &mut buf).await? != buf.len() {
                    return Err(bad("moov reaches past the end of the file"));
                }
                let mut file = parse_moov(&buf, len)?;
                if let Some(t) = file.chapter_track.take() {
                    file.chapters = read_chapter_track(src, &t).await;
                }
                return Ok(file);
            }
            b"moof" => return Err(Mp4Error::Unsupported("fragmented MP4")),
            _ => {}
        }
        pos = pos.checked_add(total).ok_or_else(|| bad("offset"))?;
    }
    if saw_any { Err(bad("no moov box (the file is cut short)")) } else { Err(Mp4Error::NotMp4) }
}

// ---- sample entries ---------------------------------------------------------------------------

/// What a sample entry says, after checking that the player can use it.
#[derive(Debug, Clone)]
pub struct EntryInfo {
    pub codec_string: String,
    /// Audio: channels and the 16-bit integer part of the sample rate; video: 0.
    pub channels: u16,
    pub sample_rate: u32,
    pub colour: Option<(u8, u8, u8, u8)>,
}

/// A QuickTime version-1 `mp4a` entry (16 extra field bytes, the `esds` possibly inside a `wave` box)
/// rewritten as the ISO entry: version 0, then the `esds`. `None` when the entry is not that.
fn normalize_audio_entry(entry: &[u8]) -> Option<Vec<u8>> {
    let fields = entry.get(8..8 + AUDIO_FIELDS)?;
    let version = u16::from_be_bytes([*fields.get(8)?, *fields.get(9)?]);
    if version != 1 || entry.get(4..8)? != b"mp4a" {
        return None;
    }
    let kids = entry.get(8 + AUDIO_FIELDS + 16..)?;
    let esds = find_esds(kids, 0)?;
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(b"mp4a");
    out.extend_from_slice(fields);
    out.get_mut(8 + 8..8 + 10)?.copy_from_slice(&[0, 0]); // version 0
    out.get_mut(8 + 10..8 + 12)?.copy_from_slice(&[0, 0]); // revision
    let body = u32::try_from(esds.len().checked_add(8)?).ok()?;
    out.extend_from_slice(&body.to_be_bytes());
    out.extend_from_slice(b"esds");
    out.extend_from_slice(esds);
    let total = u32::try_from(out.len()).ok()?;
    out.get_mut(..4)?.copy_from_slice(&total.to_be_bytes());
    Some(out)
}

/// The body of the first `esds` box in `buf`, looking one `wave` level down.
fn find_esds(buf: &[u8], depth: u8) -> Option<&[u8]> {
    for b in children(buf) {
        let (kind, body) = b.ok()?;
        match &kind {
            b"esds" => return Some(body),
            b"wave" if depth == 0 => {
                if let Some(e) = find_esds(body, 1) {
                    return Some(e);
                }
            }
            _ => {}
        }
    }
    None
}

/// Visual sample entries have 78 bytes of fields before their child boxes, audio ones 28.
const VISUAL_FIELDS: usize = 78;
const AUDIO_FIELDS: usize = 28;

fn entry_children(entry: &[u8], fields: usize) -> Result<&[u8], Mp4Error> {
    entry.get(8usize.saturating_add(fields)..).ok_or_else(|| bad("sample entry is cut short"))
}

pub fn video_info(entry: &[u8], kind: [u8; 4]) -> Result<EntryInfo, Mp4Error> {
    let kids = entry_children(entry, VISUAL_FIELDS)?;
    let codec_string = match &kind {
        b"avc1" | b"avc3" => {
            let c = need(kids, b"avcC", "no avcC")?;
            if c.first() != Some(&1) || c.len() < 7 {
                return Err(bad("avcC"));
            }
            format!(
                "avc1.{:02x}{:02x}{:02x}",
                c.get(1).copied().unwrap_or(0),
                c.get(2).copied().unwrap_or(0),
                c.get(3).copied().unwrap_or(0)
            )
        }
        b"hvc1" | b"hev1" => {
            let c = need(kids, b"hvcC", "no hvcC")?;
            if c.first() != Some(&1) || c.len() < 23 {
                return Err(bad("hvcC"));
            }
            codec::hevc_string(c)?
        }
        b"av01" => {
            let c = need(kids, b"av1C", "no av1C")?;
            if c.len() < 4 || c.first() != Some(&0x81) {
                return Err(bad("av1C"));
            }
            codec::av1_string(c)?
        }
        b"vp09" => {
            let c = need(kids, b"vpcC", "no vpcC")?;
            if c.first() != Some(&1) || c.len() < 12 {
                return Err(bad("vpcC"));
            }
            codec::vp9_string(c)?
        }
        _ => return Err(Mp4Error::Unsupported("video codec")),
    };
    let colour = match child(kids, b"colr")? {
        Some(c) if c.get(..4) == Some(b"nclx") => {
            let g = |i: usize| {
                c.get(i..i.saturating_add(2)).and_then(|b| <[u8; 2]>::try_from(b).ok()).map(u16::from_be_bytes)
            };
            match (g(4), g(6), g(8), c.get(10)) {
                (Some(p), Some(t), Some(m), Some(r)) => Some((
                    u8::try_from(p).unwrap_or(2),
                    u8::try_from(t).unwrap_or(2),
                    u8::try_from(m).unwrap_or(2),
                    if r & 0x80 != 0 { 2 } else { 1 },
                )),
                _ => None,
            }
        }
        _ => None,
    };
    Ok(EntryInfo { codec_string, channels: 0, sample_rate: 0, colour })
}

/// `(object type, AudioSpecificConfig)` from an `esds` box body.
fn parse_esds(body: &[u8]) -> Result<(u8, Option<Vec<u8>>), Mp4Error> {
    fn tag_len(r: &mut Rd<'_>) -> Result<(u8, usize), Mp4Error> {
        let tag = r.u8()?;
        let mut len = 0usize;
        for _ in 0..4 {
            let b = r.u8()?;
            len = (len << 7) | usize::from(b & 0x7F);
            if b & 0x80 == 0 {
                break;
            }
        }
        Ok((tag, len))
    }
    let mut r = Rd::new(body);
    r.full()?;
    let (tag, _) = tag_len(&mut r)?;
    if tag != 0x03 {
        return Err(bad("esds"));
    }
    r.u16()?; // ES id
    let flags = r.u8()?;
    if flags & 0x80 != 0 {
        r.u16()?;
    }
    if flags & 0x40 != 0 {
        let n = usize::from(r.u8()?);
        r.take(n)?;
    }
    if flags & 0x20 != 0 {
        r.u16()?;
    }
    let (tag, _) = tag_len(&mut r)?;
    if tag != 0x04 {
        return Err(bad("esds"));
    }
    let oti = r.u8()?;
    r.take(12)?; // stream type, buffer size, bit rates
    if r.left() == 0 {
        return Ok((oti, None));
    }
    let (tag, len) = tag_len(&mut r)?;
    if tag != 0x05 {
        return Ok((oti, None));
    }
    Ok((oti, Some(r.take(len)?.to_vec())))
}

pub fn audio_info(entry: &[u8], kind: [u8; 4]) -> Result<EntryInfo, Mp4Error> {
    let fields = entry.get(8..8 + AUDIO_FIELDS).ok_or_else(|| bad("sample entry is cut short"))?;
    let version = u16::from_be_bytes([fields.get(8).copied().unwrap_or(0), fields.get(9).copied().unwrap_or(0)]);
    if version != 0 {
        return Err(Mp4Error::Unsupported("QuickTime sound description of version 2"));
    }
    let channels = u16::from_be_bytes([fields.get(16).copied().unwrap_or(0), fields.get(17).copied().unwrap_or(0)]);
    let sample_rate =
        u32::from(u16::from_be_bytes([fields.get(24).copied().unwrap_or(0), fields.get(25).copied().unwrap_or(0)]));
    let kids = entry_children(entry, AUDIO_FIELDS)?;
    let codec_string = match &kind {
        b"mp4a" => {
            let (oti, asc) = parse_esds(need(kids, b"esds", "no esds")?)?;
            match oti {
                0x40 | 0x66..=0x68 => {
                    let asc = asc.ok_or_else(|| bad("AAC without a decoder configuration"))?;
                    format!("mp4a.40.{}", codec::aac_object_type(&asc)?)
                }
                0x69 | 0x6B => format!("mp4a.{oti:02X}"),
                // MPEG-4 Systems object types for DTS core, DTS-HD high resolution and master audio.
                0xA9 => "dtsc".to_owned(),
                0xAA => "dtsh".to_owned(),
                0xAB => "dtsl".to_owned(),
                _ => return Err(Mp4Error::Unsupported("audio codec in mp4a")),
            }
        }
        b"ac-3" => {
            need(kids, b"dac3", "no dac3")?;
            "ac-3".to_owned()
        }
        b"ec-3" => {
            need(kids, b"dec3", "no dec3")?;
            "ec-3".to_owned()
        }
        // DTS (ETSI TS 102 114 Annex E). Muxers that skip `ddts` (ffmpeg's QuickTime writer) are read all the same:
        // the frame length then comes from the sample durations.
        b"dtsc" | b"dtsh" | b"dtsl" => String::from_utf8_lossy(&kind).into_owned(),
        b"Opus" => {
            need(kids, b"dOps", "no dOps")?;
            "opus".to_owned()
        }
        b"fLaC" => {
            need(kids, b"dfLa", "no dfLa")?;
            "flac".to_owned()
        }
        _ => return Err(Mp4Error::Unsupported("audio codec")),
    };
    Ok(EntryInfo { codec_string, channels, sample_rate, colour: None })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use crate::remux::fixtures::{MOV_H264, MP4_AV1, MP4_H264_END, MP4_H264_FS, MP4_HEVC};
    use crate::vfs::read::MemFile;

    /// A `ctts` body with the given version and (count, offset) entries.
    fn ctts(version: u8, entries: &[(u32, u32)]) -> Vec<u8> {
        let mut b = vec![version, 0, 0, 0];
        b.extend_from_slice(&u32::try_from(entries.len()).unwrap().to_be_bytes());
        for (c, o) in entries {
            b.extend_from_slice(&c.to_be_bytes());
            b.extend_from_slice(&o.to_be_bytes());
        }
        b
    }

    /// Millions of named chapter tracks beside thousands of tracks: compared once each, not all with all.
    #[test]
    fn a_long_list_of_chapter_tracks_is_cut() {
        let boxed = |kind: &[u8; 4], body: &[u8]| {
            let size = u32::try_from(body.len() + 8).unwrap();
            [&size.to_be_bytes()[..], kind, body].concat()
        };
        let track = boxed(b"trak", &boxed(b"tkhd", &[0; 84]));
        let names = boxed(b"tref", &boxed(b"chap", &vec![1; 8 << 20]));
        let list = boxed(b"trak", &[boxed(b"tkhd", &[0; 84]), names].concat());
        let moov = [list, track.repeat(5_000)].concat();
        let began = std::time::Instant::now();
        assert!(find_chapter_track(&moov, 0).unwrap().is_none());
        assert!(began.elapsed() < std::time::Duration::from_secs(10), "{:?}", began.elapsed());
    }

    #[test]
    fn negative_composition_offsets_read_in_both_versions() {
        // Muxers write B-frame streams' negative offsets as two's complement even in version 0.
        let neg = (-2048i32) as u32;
        for version in [0, 1] {
            let got = parse_ctts(&ctts(version, &[(1, 4096), (3, neg)])).unwrap();
            assert_eq!(got, vec![(1, 4096), (3, -2048)], "version {version}");
        }
    }

    /// Every fixture with its ffprobe packet lists (pts,dts,duration,size,pos,flags in file order).
    fn fixtures() -> Vec<(&'static str, &'static [u8], &'static str, &'static str)> {
        vec![
            (
                "h264_aac_faststart.mp4",
                MP4_H264_FS,
                include_str!("../../tests/fixtures/mp4/h264_aac_faststart.mp4.video-packets.csv"),
                include_str!("../../tests/fixtures/mp4/h264_aac_faststart.mp4.audio0-packets.csv"),
            ),
            (
                "h264_aac_ac3_moovend.mp4",
                MP4_H264_END,
                include_str!("../../tests/fixtures/mp4/h264_aac_ac3_moovend.mp4.video-packets.csv"),
                include_str!("../../tests/fixtures/mp4/h264_aac_ac3_moovend.mp4.audio0-packets.csv"),
            ),
            (
                "hevc_eac3.mp4",
                MP4_HEVC,
                include_str!("../../tests/fixtures/mp4/hevc_eac3.mp4.video-packets.csv"),
                include_str!("../../tests/fixtures/mp4/hevc_eac3.mp4.audio0-packets.csv"),
            ),
            (
                "av1_opus.mp4",
                MP4_AV1,
                include_str!("../../tests/fixtures/mp4/av1_opus.mp4.video-packets.csv"),
                include_str!("../../tests/fixtures/mp4/av1_opus.mp4.audio0-packets.csv"),
            ),
            (
                "h264_aac.mov",
                MOV_H264,
                include_str!("../../tests/fixtures/mp4/h264_aac.mov.video-packets.csv"),
                include_str!("../../tests/fixtures/mp4/h264_aac.mov.audio0-packets.csv"),
            ),
        ]
    }

    /// (pts, dts, size, pos, keyframe) per ffprobe packet.
    fn oracle(csv: &str) -> Vec<(i64, i64, u32, u64, bool)> {
        csv.lines()
            .map(|l| {
                let f: Vec<&str> = l.split(',').collect();
                (
                    f[0].parse().unwrap(),
                    f[1].parse().unwrap(),
                    f[3].parse().unwrap(),
                    f[4].parse().unwrap(),
                    f[5].starts_with('K'),
                )
            })
            .collect()
    }

    async fn parsed(bytes: &[u8]) -> Mp4File {
        open(&MemFile(bytes.to_vec())).await.unwrap()
    }

    #[tokio::test]
    async fn every_sample_matches_ffprobes_packets() {
        for (name, bytes, vcsv, acsv) in fixtures() {
            let f = parsed(bytes).await;
            let video = f.tracks.iter().find(|t| &t.handler == b"vide").unwrap();
            let audio = f.tracks.iter().find(|t| &t.handler == b"soun").unwrap();
            for (t, csv) in [(video, vcsv), (audio, acsv)] {
                let want = oracle(csv);
                let s = &t.samples;
                assert_eq!(s.len(), want.len(), "{name} {:?}: sample count", String::from_utf8_lossy(&t.handler));
                let shift = t.edit.media_time - i64::try_from(t.edit.delay).unwrap();
                for (i, w) in want.iter().enumerate() {
                    assert_eq!(s.size[i], w.2, "{name} sample {i} size");
                    assert_eq!(s.offset[i], w.3, "{name} sample {i} file offset");
                    if &t.handler == b"vide" {
                        assert_eq!(s.sync[i], w.4, "{name} sample {i} keyframe");
                        // The edit list turns decode time + offset into presentation time.
                        assert_eq!(
                            s.dts[i] as i64 + i64::from(s.cto[i]) - shift,
                            w.0,
                            "{name} sample {i} presentation time"
                        );
                    }
                    // Decode time differences are the source's own.
                    assert_eq!(s.dts[i] as i64 - s.dts[0] as i64, w.1 - want[0].1, "{name} sample {i} decode time");
                }
            }
        }
    }

    #[tokio::test]
    async fn tracks_languages_and_edits_are_read() {
        let f = parsed(MP4_H264_END).await;
        assert_eq!(f.tracks.len(), 3);
        assert_eq!(f.tracks.iter().map(|t| t.language.as_str()).collect::<Vec<_>>(), ["und", "eng", "deu"]);
        let v = &f.tracks[0];
        assert_eq!((v.width, v.height, v.enabled), (320, 180, true));
        assert_eq!(&v.entry_kind, b"avc1");
        assert!(v.edit.media_time > 0, "B-frames: the edit list starts after the first composition offset");
        let a = parsed(MP4_AV1).await;
        assert_eq!(&a.tracks[0].entry_kind, b"av01");
        assert_eq!(&a.tracks[1].entry_kind, b"Opus");
    }

    #[tokio::test]
    async fn sample_entries_give_codec_strings_and_stay_whole() {
        let want = [
            (MP4_H264_FS, "avc1.64000c", "mp4a.40.2"),
            (MP4_H264_END, "avc1.64000c", "mp4a.40.2"),
            (MP4_HEVC, "hvc1.1.6.L60.90", "ec-3"),
            (MP4_AV1, "av01.0.00M.08", "opus"),
            (MOV_H264, "avc1.64000c", "mp4a.40.2"),
        ];
        for (bytes, vc, ac) in want {
            let f = parsed(bytes).await;
            let v = f.tracks.iter().find(|t| &t.handler == b"vide").unwrap();
            let a = f.tracks.iter().find(|t| &t.handler == b"soun").unwrap();
            let vi = video_info(&v.entry, v.entry_kind).unwrap();
            let ai = audio_info(&a.entry, a.entry_kind).unwrap();
            assert_eq!((vi.codec_string.as_str(), ai.codec_string.as_str()), (vc, ac));
            assert_eq!((ai.channels, ai.sample_rate), (1, 48_000));
            // The entry is one complete box.
            let h = read_head(&v.entry).unwrap();
            assert_eq!(h.head_len as u64 + h.size.unwrap(), v.entry.len() as u64);
        }
        let f = parsed(MP4_H264_END).await;
        let ac3 = &f.tracks[2];
        assert_eq!(audio_info(&ac3.entry, ac3.entry_kind).unwrap().codec_string, "ac-3");
    }

    #[tokio::test]
    async fn dts_is_read_from_ffmpegs_esds_form_and_from_the_iso_form() {
        // ffmpeg writes DTS as `mp4a` with an `esds` of object type 0xA9 (MPEG-4 Systems: DTS core).
        let f = parsed(include_bytes!("../../tests/fixtures/mp4/h264_dts.mp4")).await;
        let a = f.tracks.iter().find(|t| &t.handler == b"soun").unwrap();
        assert_eq!(audio_info(&a.entry, a.entry_kind).unwrap().codec_string, "dtsc");
        // Annex E: `dtsc`, `dtsh`, `dtsl` with a `ddts` box, which this crate's own writer makes.
        let stream = include_bytes!("../../tests/fixtures/dts/s51_48.dts");
        let track = crate::remux::mkv::Track {
            number: 1,
            uid: 0,
            kind: crate::remux::mkv::TrackKind::Audio,
            codec_id: "A_DTS".into(),
            codec_private: Vec::new(),
            language: "und".into(),
            name: String::new(),
            default: true,
            forced: false,
            default_duration_ns: None,
            video: None,
            audio: Some(crate::remux::mkv::AudioInfo { sample_rate: 48_000.0, channels: 6, bit_depth: None }),
            header_strip: None,
            zlib: false,
            unsupported: None,
        };
        let e = codec::audio_entry(&track, Some(stream)).unwrap();
        let info = audio_info(&e.sample_entry, *b"dtsc").unwrap();
        assert_eq!((info.codec_string.as_str(), info.channels, info.sample_rate), ("dtsc", 6, 48_000));
    }

    #[tokio::test]
    async fn what_is_not_an_mp4_or_cannot_be_read_is_refused_without_panicking() {
        assert_eq!(open(&MemFile(b"RIFF....AVI LIST".to_vec())).await.unwrap_err(), Mp4Error::NotMp4);
        assert_eq!(open(&MemFile(Vec::new())).await.unwrap_err(), Mp4Error::NotMp4);
        assert!(matches!(open(&MemFile(MP4_H264_FS[..200].to_vec())).await, Err(Mp4Error::Corrupt(_))));
        // A fragmented file is named as such.
        let mut frag = Vec::new();
        frag.extend_from_slice(&[0, 0, 0, 16, b'f', b't', b'y', b'p', b'i', b's', b'o', b'6', 0, 0, 0, 0]);
        frag.extend_from_slice(&[0, 0, 0, 8, b'm', b'o', b'o', b'f']);
        assert_eq!(open(&MemFile(frag)).await.unwrap_err(), Mp4Error::Unsupported("fragmented MP4"));
        // Cut at every offset in the first 3000 bytes, and random byte damage in the moov.
        for cut in (0..3000).step_by(7) {
            let _ = open(&MemFile(MP4_H264_FS[..cut].to_vec())).await;
        }
        let moov_at = MP4_H264_END.windows(4).position(|w| w == b"moov").unwrap();
        let mut s = 21u64;
        for _ in 0..400 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let mut bad = MP4_H264_END.to_vec();
            let i = moov_at + (s as usize % (bad.len() - moov_at).min(4000));
            bad[i] ^= (s >> 24) as u8 | 1;
            let _ = open(&MemFile(bad)).await;
        }
    }

    #[tokio::test]
    async fn a_sample_table_that_points_past_the_file_is_an_error() {
        // Chop the media data off a file whose moov is at the end: the tables now point past the end.
        let moov_at = MP4_H264_END.windows(4).position(|w| w == b"moov").unwrap() - 4;
        let mdat_at = MP4_H264_END.windows(4).position(|w| w == b"mdat").unwrap() - 4;
        let mut cut = MP4_H264_END[..mdat_at + 8 + 100].to_vec();
        cut.extend_from_slice(&MP4_H264_END[moov_at..]);
        assert!(matches!(open(&MemFile(cut)).await, Err(Mp4Error::Corrupt(_))));
    }

    #[tokio::test]
    async fn a_sample_to_chunk_table_that_does_not_ascend_is_refused() {
        // Two entries with the same first chunk: a lookup per chunk used to scan them all.
        let mut b = MP4_H264_END.to_vec();
        let at = b.windows(4).position(|w| w == b"stsc").unwrap() + 4;
        let entries = u32::from_be_bytes(b[at + 4..at + 8].try_into().unwrap());
        assert!(entries >= 2, "the fixture has two stsc entries");
        let first = [b[at + 8], b[at + 9], b[at + 10], b[at + 11]];
        b[at + 20..at + 24].copy_from_slice(&first);
        assert!(matches!(open(&MemFile(b)).await, Err(Mp4Error::Corrupt(_))));
    }

    const CHAPTERED_MP4: &[u8] = include_bytes!("../../tests/fixtures/chapters/chapters.mp4");
    const CHAPTERED_MOV: &[u8] = include_bytes!("../../tests/fixtures/chapters/chapters.mov");

    fn rename(bytes: &[u8], from: &[u8; 4], to: &[u8; 4]) -> Vec<u8> {
        let mut out = bytes.to_vec();
        let at: Vec<usize> = out.windows(4).enumerate().filter(|(_, w)| *w == from).map(|(i, _)| i).collect();
        assert!(!at.is_empty());
        for i in at {
            out[i..i + 4].copy_from_slice(to);
        }
        out
    }

    fn titles(f: &Mp4File) -> Vec<(u64, &str)> {
        f.chapters.iter().map(|c| (c.start_ms, c.title.as_str())).collect()
    }

    #[tokio::test]
    async fn chapters_come_from_the_chpl_box_or_a_chapter_text_track() {
        // ffmpeg wrote the times with the file's own start offset (21 ms of AAC priming) added.
        let want: Vec<(u64, &str)> =
            vec![(21, "Recap"), (1221, "Opening"), (3021, "Episode <i>one</i>"), (5021, "End Credits")];
        // As ffmpeg wrote them: both a chpl box and a chapter track.
        assert_eq!(titles(&parsed(CHAPTERED_MP4).await), want);
        // Only the box: the reference to the track is gone.
        assert_eq!(titles(&parsed(&rename(CHAPTERED_MP4, b"tref", b"free")).await), want);
        // Only the track: the box is not one any more.
        let only_track = parsed(&rename(CHAPTERED_MOV, b"chpl", b"free")).await;
        // the track's first title starts at its own time 0
        let mut from_track = want.clone();
        from_track[0].0 = 0;
        assert_eq!(titles(&only_track), from_track);
        assert!(parsed(&rename(&rename(CHAPTERED_MP4, b"tref", b"free"), b"chpl", b"free")).await.chapters.is_empty());
    }

    #[test]
    fn a_damaged_chpl_box_is_an_error_and_so_no_chapters() {
        // version 1, reserved, two chapters announced, the second cut short
        let mut b = vec![1, 0, 0, 0, 0, 0, 0, 0, 2];
        b.extend(10_000u64.to_be_bytes());
        b.extend([2, b'h', b'i']);
        b.extend([0, 0, 0]);
        assert!(parse_chpl(&b).is_err());
        assert!(parse_chpl(&[]).is_err());
    }
}
