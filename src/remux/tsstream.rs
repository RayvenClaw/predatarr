//! MPEG-TS and M2TS to HLS segments (docs/specs/streaming.md §15.2). A transport stream has no
//! index, so the segment boundaries are found by searching the file for presentation times: the
//! nominal boundary times are a fixed grid and each snaps to the first video keyframe at or after
//! it. A segment is a pure function of (file, index, audio track): the search starts from the
//! whole file every time and only reads the file, never remembers earlier answers for its result.

// Tick values are 33-bit timestamps in i64 (open() refuses files longer than 12 h) and offsets are
// bounded by the file size, so the arithmetic below cannot overflow.
#![allow(clippy::arithmetic_side_effects)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use futures_util::future::{BoxFuture, join};

use super::codec::{self, CodecError, Entry, VIDEO_TIMESCALE};
use super::fmp4::{self, Fragment, Handler, InitTrack, NON_SYNC, SYNC, Sample};
use super::mkv::{AudioInfo, Colour, Track, TrackKind, VideoInfo};
use super::segmenter::{AudioChoice, StreamBackend, StreamError};
use super::ts::{self, CLOCK, Codec, EsInfo, Layout, Pes};
use super::tscodec as es;
use crate::vfs::read::ReadAt;

/// How much of the head is read to learn the streams.
const HEAD: u64 = 8 << 20;
/// How much of the tail is read to find the end time.
const TAIL: u64 = 4 << 20;
/// Window of one probe of the time-search.
const PROBE: usize = 256 << 10;
const SCAN: usize = 1 << 20;
/// The most a search reads forward looking for a keyframe.
const MAX_SCAN: u64 = 96 << 20;
const MAX_SEGMENT_BYTES: u64 = 384 << 20;
const MAX_AUDIO: usize = 8;
/// Longer files could not unwrap their 33-bit clock unambiguously.
const MAX_TICKS: i64 = 12 * 3600 * CLOCK;

/// A keyframe: where its PES starts and its times (unwrapped, absolute 90 kHz).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Boundary {
    pub off: u64,
    pub pts: i64,
    pub dts: i64,
}

struct AudioStream {
    pid: u16,
    codec: Codec,
}

pub struct TsStream {
    src: Arc<dyn ReadAt>,
    layout: Layout,
    first_off: u64,
    /// The end of the last whole packet.
    end_off: u64,
    video_pid: u16,
    video_codec: Codec,
    audio_streams: Vec<AudioStream>,
    video: Track,
    video_entry: Entry,
    audio: Vec<AudioChoice>,
    /// Decode time of the first keyframe: the timeline's zero.
    origin: i64,
    nominal: i64,
    count: usize,
    total: i64,
    frame: i64,
    first_key: Boundary,
    margin: u64,
    memo: Mutex<HashMap<usize, Option<Boundary>>>,
}

fn synthetic(number: u64, kind: TrackKind, codec_id: &str, private: Vec<u8>, language: &str, default: bool) -> Track {
    Track {
        number,
        uid: 0,
        kind,
        codec_id: codec_id.to_owned(),
        codec_private: private,
        language: language.to_owned(),
        name: String::new(),
        default,
        forced: false,
        default_duration_ns: None,
        video: None,
        audio: None,
        header_strip: None,
        zlib: false,
        unsupported: None,
    }
}

async fn read(src: &dyn ReadAt, off: u64, len: usize) -> Result<Vec<u8>, StreamError> {
    let mut buf = vec![0u8; len];
    let n = src.read_at(off, &mut buf).await.map_err(|e| StreamError::Mp4Read(e.into()))?;
    buf.truncate(n);
    Ok(buf)
}

fn is_key(codec: Codec, nals: &[&[u8]]) -> bool {
    match codec {
        Codec::Hevc => es::hevc_keyframe(nals),
        _ => es::avc_keyframe(nals),
    }
}

/// The access unit of a video PES as an MP4 sample, without the delimiter NAL units.
fn sample_of(codec: Codec, nals: &[&[u8]]) -> Vec<u8> {
    match codec {
        Codec::Hevc => es::length_prefixed(nals, |n| es::hevc_type(n) == 35),
        _ => es::length_prefixed(nals, |n| es::avc_type(n) == 9),
    }
}

fn audio_frames(codec: Codec, data: &[u8]) -> Vec<es::Frame> {
    match codec {
        Codec::Aac => es::adts_frames(data).0,
        Codec::Ac3 => es::ac3_frames(data).0,
        Codec::Eac3 => es::eac3_units(data).0,
        Codec::Dts => es::dts_units(data).0,
        Codec::Mp3 => es::mp3_frames(data).0,
        _ => Vec::new(),
    }
}

fn audio_format(codec: Codec, data: &[u8]) -> (Vec<es::Frame>, Option<es::AudioFormat>) {
    match codec {
        Codec::Aac => es::adts_frames(data),
        Codec::Ac3 => es::ac3_frames(data),
        Codec::Eac3 => es::eac3_units(data),
        Codec::Dts => es::dts_units(data),
        Codec::Mp3 => {
            let (f, m, layer) = es::mp3_frames(data);
            (f, if layer == Some(3) { m } else { None })
        }
        _ => (Vec::new(), None),
    }
}

impl TsStream {
    pub async fn open(src: Arc<dyn ReadAt>) -> Result<Self, StreamError> {
        let size = src.len();
        let head = read(src.as_ref(), 0, usize::try_from(size.min(HEAD)).unwrap_or(0)).await?;
        let layout = ts::detect(&head).ok_or(StreamError::Ts("not an MPEG transport stream"))?;
        let first_off = layout.first_packet(&head).ok_or(StreamError::Ts("no packets"))? as u64;
        let end_off = first_off + (size.saturating_sub(first_off) / layout.size as u64) * layout.size as u64;
        let tables = ts::read_tables(&head, layout).ok_or(StreamError::Ts("no program table"))?;

        // The first video stream that can be copied, or the reason there is none.
        let mut refused: Option<&'static str> = None;
        let mut video_info: Option<&EsInfo> = None;
        for s in tables.streams.iter().filter(|s| s.is_video()) {
            match s.codec {
                Codec::H264 | Codec::Hevc => {
                    video_info = Some(s);
                    break;
                }
                Codec::Unsupported(n) => refused = refused.or(Some(n)),
                _ => {}
            }
        }
        let video_info = video_info.ok_or_else(|| match refused {
            Some(n) => StreamError::Codec(CodecError::Unsupported(n.to_owned())),
            None => StreamError::NoVideo,
        })?;
        let (video_pid, video_codec) = (video_info.pid, video_info.codec);

        // The first keyframe, its parameter sets and the keyframe spacing, from the head.
        let units: Vec<Pes> =
            ts::pes_units(&head, layout, &[video_pid]).into_iter().filter(|p| p.pts.is_some()).collect();
        if units.iter().any(|p| p.scrambled) {
            return Err(StreamError::Ts("the stream is scrambled (encrypted)"));
        }
        let mut keys: Vec<(usize, Vec<Vec<u8>>)> = Vec::new();
        for (i, p) in units.iter().enumerate() {
            let nals = es::annexb_nals(&p.payload);
            if is_key(video_codec, &nals) {
                keys.push((i, nals.iter().map(|n| n.to_vec()).collect()));
            }
        }
        let (first_idx, _) = keys.first().ok_or(StreamError::Ts("no keyframe at the start"))?;
        let first = units.get(*first_idx).ok_or(StreamError::NoVideo)?;
        let raw0 = first.dts.or(first.pts).unwrap_or(0);
        let origin = i64::try_from(raw0).unwrap_or(0);
        let rel = |raw: Option<u64>| ts::unwrap_near(origin, raw.unwrap_or(0));
        let first_key = Boundary { off: first.pos as u64, pts: rel(first.pts), dts: rel(first.dts.or(first.pts)) };

        let mut track = synthetic(1, TrackKind::Video, "", Vec::new(), "und", true);
        let find = |ty: u8, hevc: bool| -> Option<&Vec<u8>> {
            keys.iter()
                .flat_map(|(_, n)| n.iter())
                .find(|n| if hevc { es::hevc_type(n) == ty } else { es::avc_type(n) == ty })
        };
        let (width, height);
        match video_codec {
            Codec::Hevc => {
                let sps = find(33, true).ok_or(StreamError::Ts("no HEVC parameter sets"))?;
                let pps = find(34, true).ok_or(StreamError::Ts("no HEVC parameter sets"))?;
                let info = es::parse_hevc_sps(sps).ok_or(StreamError::Ts("unreadable HEVC SPS"))?;
                track.codec_id = "V_MPEGH/ISO/HEVC".to_owned();
                track.codec_private = es::build_hvcc(find(32, true).map(Vec::as_slice), sps, pps, &info)
                    .ok_or(StreamError::Ts("HEVC parameter sets too large"))?;
                (width, height) = (info.width, info.height);
            }
            _ => {
                let sps = find(7, false).ok_or(StreamError::Ts("no H.264 parameter sets"))?;
                let pps = find(8, false).ok_or(StreamError::Ts("no H.264 parameter sets"))?;
                let info = es::parse_avc_sps(sps).ok_or(StreamError::Ts("unreadable H.264 SPS"))?;
                track.codec_id = "V_MPEG4/ISO/AVC".to_owned();
                track.codec_private =
                    es::build_avcc(sps, pps, &info).ok_or(StreamError::Ts("H.264 parameter sets too large"))?;
                (width, height) = (info.width, info.height);
            }
        }
        track.video = Some(VideoInfo { width, height, colour: Colour::default() });
        let video_entry = codec::video_entry(&track)?;

        // Frame duration: the smallest step between presentation times at the start.
        let mut pts: Vec<i64> = units.iter().take(120).map(|p| rel(p.pts)).collect();
        pts.sort_unstable();
        pts.dedup();
        let frame =
            pts.windows(2).filter_map(|w| Some(w.get(1)? - w.first()?)).filter(|d| *d > 0).min().unwrap_or(CLOCK / 24);
        // Keyframe spacing seen in the head (a lower bound when only one keyframe fits).
        let key_pts: Vec<i64> = keys.iter().filter_map(|(i, _)| units.get(*i)).map(|p| rel(p.pts)).collect();
        let mut gop = key_pts.windows(2).filter_map(|w| Some(w.get(1)? - w.first()?)).max().unwrap_or(0);
        if key_pts.len() < 2 {
            // Only one keyframe in the head: the next one lies beyond it, so the GOP is longer than the
            // head. Twice that is a safe step (a longer segment never hurts; a too short one is empty).
            gop = units.last().map_or(0, |p| rel(p.pts)).saturating_sub(first_key.pts).saturating_mul(2);
        }
        let mut nominal = (CLOCK * 6).max(gop.saturating_add(CLOCK - 1) / CLOCK * CLOCK);

        // Audio the player can use.
        let mut audio = Vec::new();
        let mut audio_streams = Vec::new();
        for s in tables.streams.iter().filter(|s| !s.is_video()) {
            if audio.len() >= MAX_AUDIO
                || !matches!(s.codec, Codec::Aac | Codec::Ac3 | Codec::Eac3 | Codec::Dts | Codec::Mp3)
            {
                continue;
            }
            let mut bytes = Vec::new();
            for p in ts::pes_units(&head, layout, &[s.pid]).into_iter().take(6) {
                bytes.extend_from_slice(&p.payload);
            }
            let (frames, fmt) = audio_format(s.codec, &bytes);
            let (Some(fmt), Some(f0)) = (fmt, frames.first()) else { continue };
            let id = match s.codec {
                Codec::Aac => "A_AAC",
                Codec::Ac3 => "A_AC3",
                Codec::Eac3 => "A_EAC3",
                Codec::Dts => "A_DTS",
                _ => "A_MPEG/L3",
            };
            let lang = s.language.as_deref().unwrap_or("und");
            let mut t = synthetic(u64::from(s.pid), TrackKind::Audio, id, fmt.config.clone(), lang, audio.is_empty());
            t.audio = Some(AudioInfo { sample_rate: f64::from(fmt.rate), channels: fmt.channels, bit_depth: None });
            let Ok(entry) = codec::audio_entry(&t, Some(&f0.data)) else { continue };
            audio.push(AudioChoice { track: t, entry });
            audio_streams.push(AudioStream { pid: s.pid, codec: s.codec });
        }

        // The end: the last presentation time in the tail.
        let mut tail_len = TAIL;
        let mut tail_keys: Vec<i64> = Vec::new();
        let (mut last_pts, mut last_key): (Option<i64>, Option<i64>) = (None, None);
        loop {
            tail_keys.clear();
            let from = end_off.saturating_sub(tail_len).max(first_off);
            let from = first_off + (from - first_off) / layout.size as u64 * layout.size as u64;
            let buf = read(src.as_ref(), from, usize::try_from(end_off - from).unwrap_or(0)).await?;
            for p in ts::pes_units(&buf, layout, &[video_pid]) {
                let Some(raw) = p.pts else { continue };
                let t = ts::unwrap_near(origin, raw);
                last_pts = last_pts.max(Some(t));
                if is_key(video_codec, &es::annexb_nals(&p.payload)) {
                    last_key = last_key.max(Some(t));
                    tail_keys.push(t);
                }
            }
            if (last_pts.is_some() && last_key.is_some()) || from <= first_off || tail_len >= 32 << 20 {
                break;
            }
            tail_len *= 2;
        }
        // The tail shows the GOP length too: keep the larger.
        tail_keys.sort_unstable();
        let tail_gop = tail_keys.windows(2).filter_map(|w| Some(w.get(1)? - w.first()?)).max().unwrap_or(0);
        nominal = nominal.max(tail_gop.saturating_add(CLOCK - 1) / CLOCK * CLOCK);
        let total = last_pts.map_or(0, |t| t + frame - origin);
        if total <= 0 || total > MAX_TICKS {
            return Err(StreamError::Ts("the stream's length cannot be determined"));
        }
        // One segment per nominal step that has a keyframe at or after its start.
        let last_rel = last_key.map_or(total, |k| k - origin);
        let mut count = 1usize;
        while (count as i64) * nominal <= last_rel && (count as i64) * nominal < total {
            count += 1;
        }
        let secs = (total / CLOCK).max(1) as u64;
        let margin = (size / secs).saturating_mul(3) / 2;
        let margin = margin.clamp(1 << 20, 16 << 20);
        Ok(TsStream {
            src,
            layout,
            first_off,
            end_off,
            video_pid,
            video_codec,
            audio_streams,
            video: track,
            video_entry,
            audio,
            origin,
            nominal,
            count,
            total,
            frame,
            first_key,
            margin,
            memo: Mutex::new(HashMap::new()),
        })
    }

    fn align(&self, off: u64) -> u64 {
        let s = self.layout.size as u64;
        self.first_off + off.saturating_sub(self.first_off) / s * s
    }

    /// The video PES units starting in `[off, off + len)`, positions made absolute.
    async fn video_units(&self, off: u64, len: usize) -> Result<(Vec<Pes>, bool), StreamError> {
        let want = len.min(usize::try_from(self.end_off.saturating_sub(off)).unwrap_or(0));
        let buf = read(self.src.as_ref(), off, want).await?;
        let eof = off + buf.len() as u64 >= self.end_off;
        let mut units = ts::pes_units(&buf, self.layout, &[self.video_pid]);
        for u in &mut units {
            u.pos += off as usize;
        }
        Ok((units, eof))
    }

    /// The smallest presentation time of the video PES units starting at `off`.
    async fn min_pts_at(&self, off: u64) -> Result<Option<i64>, StreamError> {
        for mult in [1usize, 4, 16] {
            let (units, _) = self.video_units(off, PROBE * mult).await?;
            let m = units.iter().filter_map(|u| u.pts).map(|p| ts::unwrap_near(self.origin, p)).min();
            if m.is_some() {
                return Ok(m);
            }
        }
        Ok(None)
    }

    /// The first keyframe whose presentation time is at or after `target` (absolute ticks).
    async fn locate(&self, target: i64) -> Result<Option<Boundary>, StreamError> {
        let (mut lo, mut hi) = (self.first_off, self.end_off);
        while hi - lo > 2 * PROBE as u64 {
            let mid = self.align(lo + (hi - lo) / 2);
            if mid <= lo || mid >= hi {
                break;
            }
            match self.min_pts_at(mid).await? {
                Some(t) if t < target => lo = mid,
                _ => hi = mid,
            }
        }
        // Scan forward from a little before `lo`, since presentation order is not decode order.
        let mut p = self.align(lo.saturating_sub(PROBE as u64));
        let limit = p + MAX_SCAN;
        loop {
            if p >= self.end_off || p > limit {
                return Ok(None);
            }
            let (units, eof) = self.video_units(p, SCAN + PROBE).await?;
            let upto = if eof { units.len() } else { units.len().saturating_sub(1) };
            for u in units.iter().take(upto) {
                let Some(raw) = u.pts else { continue };
                let pts = ts::unwrap_near(self.origin, raw);
                if pts >= target && is_key(self.video_codec, &es::annexb_nals(&u.payload)) {
                    let dts = u.dts.map_or(pts, |d| ts::unwrap_near(self.origin, d));
                    return Ok(Some(Boundary { off: u.pos as u64, pts, dts }));
                }
            }
            if eof {
                return Ok(None);
            }
            let next = units.last().map_or(0, |u| u.pos as u64);
            p = if next > p { next } else { self.align(p + SCAN as u64) };
        }
    }

    /// Segment `k`'s first keyframe (`None` past the last segment).
    async fn boundary(&self, k: usize) -> Result<Option<Boundary>, StreamError> {
        if k == 0 {
            return Ok(Some(self.first_key));
        }
        if k >= self.count {
            return Ok(None);
        }
        if let Some(b) = self.memo.lock().ok().and_then(|m| m.get(&k).copied()) {
            return Ok(b);
        }
        let target = self.origin + (k as i64) * self.nominal;
        let b = self.locate(target).await?;
        if let Ok(mut m) = self.memo.lock() {
            m.insert(k, b);
        }
        Ok(b)
    }

    pub fn video(&self) -> &Track {
        &self.video
    }

    pub fn video_entry(&self) -> &Entry {
        &self.video_entry
    }

    pub fn audio(&self) -> &[AudioChoice] {
        &self.audio
    }

    pub fn source(&self) -> &Arc<dyn ReadAt> {
        &self.src
    }

    pub fn segment_count(&self) -> usize {
        self.count
    }

    /// The nominal length; the real segments start at the keyframe at or after their nominal start.
    pub fn segment_ms(&self, n: usize) -> Option<u64> {
        if n >= self.count {
            return None;
        }
        let ticks = if n + 1 == self.count { self.total - (n as i64) * self.nominal } else { self.nominal };
        u64::try_from(ticks.max(0) * 1000 / CLOCK).ok()
    }

    pub fn duration_ms(&self) -> u64 {
        u64::try_from(self.total * 1000 / CLOCK).unwrap_or(0)
    }

    pub fn origin_ticks(&self) -> u64 {
        u64::try_from(self.origin).unwrap_or(0)
    }

    pub fn init_segment(&self, audio: Option<usize>) -> Result<Vec<u8>, StreamError> {
        Ok(fmp4::init_segment(&self.init_tracks(audio)?)?)
    }

    /// The tracks of the init segment for the video plus audio track `audio`.
    pub fn init_tracks(&self, audio: Option<usize>) -> Result<Vec<InitTrack>, StreamError> {
        let mut tracks = vec![InitTrack {
            id: 1,
            handler: Handler::Video,
            timescale: VIDEO_TIMESCALE,
            width: self.video.video.as_ref().map_or(0, |v| v.width),
            height: self.video.video.as_ref().map_or(0, |v| v.height),
            language: "und".to_owned(),
            sample_entry: self.video_entry.sample_entry.clone(),
        }];
        if let Some(i) = audio {
            let a = self.audio.get(i).ok_or(StreamError::NoSuchAudio(i))?;
            tracks.push(InitTrack {
                id: 2,
                handler: Handler::Audio,
                timescale: a.entry.timescale,
                width: 0,
                height: 0,
                language: a.track.language.clone(),
                sample_entry: a.entry.sample_entry.clone(),
            });
        }
        Ok(tracks)
    }

    pub async fn segment(&self, n: usize, audio: Option<usize>) -> Result<Vec<u8>, StreamError> {
        super::segmenter::media_segment(n, &self.fragments(n, audio).await?)
    }

    /// The fragments of media segment `n` with audio track `audio`.
    pub async fn fragments(&self, n: usize, audio: Option<usize>) -> Result<Vec<Fragment>, StreamError> {
        if n >= self.count {
            return Err(StreamError::NoSuchSegment(n));
        }
        let astream = match audio {
            Some(i) => Some((self.audio_streams.get(i).ok_or(StreamError::NoSuchAudio(i))?, i)),
            None => None,
        };
        let start = self.boundary(n).await?.ok_or(StreamError::NoSuchSegment(n))?;
        let end = self.boundary(n + 1).await?;
        let end_off = end.map_or(self.end_off, |b| b.off);
        if end_off.saturating_sub(start.off) > MAX_SEGMENT_BYTES {
            return Err(StreamError::TooLarge);
        }
        let vlen = usize::try_from(end_off.saturating_sub(start.off)).map_err(|_| StreamError::TooLarge)?;
        let a_from = self.align(start.off.saturating_sub(self.margin));
        let a_to = (end_off + self.margin).min(self.end_off);
        let alen = usize::try_from(a_to.saturating_sub(a_from)).map_err(|_| StreamError::TooLarge)?;
        let src = self.src.as_ref();
        let (vbuf, abuf) = join(read(src, start.off, vlen), async {
            if astream.is_some() { read(src, a_from, alen).await } else { Ok(Vec::new()) }
        })
        .await;
        let (vbuf, abuf) = (vbuf?, abuf?);

        // Video: every access unit in [start, end) in decode order.
        let mut aus: Vec<(i64, i64, bool, Vec<u8>)> = Vec::new();
        for p in ts::pes_units(&vbuf, self.layout, &[self.video_pid]) {
            let Some(raw) = p.pts else { continue };
            let pts = ts::unwrap_near(self.origin, raw);
            let dts = p.dts.map_or(pts, |d| ts::unwrap_near(self.origin, d));
            let nals = es::annexb_nals(&p.payload);
            if nals.is_empty() {
                continue;
            }
            aus.push((dts, pts, is_key(self.video_codec, &nals), sample_of(self.video_codec, &nals)));
        }
        if aus.first().is_some_and(|a| !a.2) {
            return Err(StreamError::NotAtKeyframe);
        }
        let mut samples = Vec::with_capacity(aus.len());
        for (i, (dts, pts, key, data)) in aus.iter().enumerate() {
            let next = aus.get(i + 1).map(|a| a.0).or(end.map(|b| b.dts));
            let dur = next.map_or(self.frame, |d| d - dts);
            samples.push(Sample {
                duration: u32::try_from(if dur > 0 { dur } else { self.frame }).unwrap_or(u32::MAX).max(1),
                flags: if *key { SYNC } else { NON_SYNC },
                cto: i32::try_from(pts - dts).unwrap_or(0),
                data: Bytes::from(data.clone()),
            });
        }
        let mut fragments = Vec::new();
        if let Some(first) = aus.first() {
            fragments.push(Fragment {
                track_id: 1,
                base_time: u64::try_from(first.0 - self.origin).unwrap_or(0),
                samples,
            });
        }

        // Audio: the frames whose presentation time falls in [start, end).
        if let Some((a, i)) = astream {
            let rate = i64::from(self.audio.get(i).map_or(48_000, |c| c.entry.timescale)).max(1);
            let lo = if n == 0 { self.origin } else { start.pts };
            let hi = end.map_or(i64::MAX, |b| b.pts);
            let mut frames: Vec<(i64, es::Frame)> = Vec::new();
            for p in ts::pes_units(&abuf, self.layout, &[a.pid]) {
                let Some(raw) = p.pts else { continue };
                let base = ts::unwrap_near(self.origin, raw);
                let mut acc = 0i64;
                for f in audio_frames(a.codec, &p.payload) {
                    let t = base + acc * CLOCK / rate;
                    acc += i64::from(f.samples);
                    if t >= lo && t < hi {
                        frames.push((t, f));
                    }
                }
            }
            if let Some((t0, _)) = frames.first() {
                let base = u64::try_from((t0 - self.origin) * rate / CLOCK).unwrap_or(0);
                let samples = frames
                    .into_iter()
                    .map(|(_, f)| Sample { duration: f.samples.max(1), flags: SYNC, cto: 0, data: Bytes::from(f.data) })
                    .collect();
                fragments.push(Fragment { track_id: 2, base_time: base, samples });
            }
        }
        Ok(fragments)
    }
}

impl StreamBackend for TsStream {
    fn video(&self) -> &Track {
        TsStream::video(self)
    }
    fn video_entry(&self) -> &Entry {
        TsStream::video_entry(self)
    }
    fn audio(&self) -> &[AudioChoice] {
        TsStream::audio(self)
    }
    fn segment_count(&self) -> usize {
        TsStream::segment_count(self)
    }
    fn segment_ms(&self, n: usize) -> Option<u64> {
        TsStream::segment_ms(self, n)
    }
    fn duration_ms(&self) -> u64 {
        TsStream::duration_ms(self)
    }
    fn init_tracks(&self, audio: Option<usize>) -> Result<Vec<InitTrack>, StreamError> {
        TsStream::init_tracks(self, audio)
    }
    fn fragments<'a>(&'a self, n: usize, audio: Option<usize>) -> BoxFuture<'a, Result<Vec<Fragment>, StreamError>> {
        Box::pin(TsStream::fragments(self, n, audio))
    }
    fn source(&self) -> &Arc<dyn ReadAt> {
        TsStream::source(self)
    }
    fn shift_ticks(&self) -> u64 {
        self.origin_ticks()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use crate::remux::fmp4::tests::{boxes, find};
    use crate::remux::segmenter::Stream;
    use crate::vfs::read::MemFile;

    struct Fx {
        name: &'static str,
        bytes: &'static [u8],
        video_csv: &'static str,
        audio_csv: &'static str,
        video_codec: &'static str,
        audio_codecs: &'static [&'static str],
    }

    macro_rules! fx {
        ($name:literal, $v:literal, $a:expr) => {
            Fx {
                name: $name,
                bytes: include_bytes!(concat!("../../tests/fixtures/ts/", $name)),
                video_csv: include_str!(concat!("../../tests/fixtures/ts/", $name, ".video-packets.csv")),
                audio_csv: include_str!(concat!("../../tests/fixtures/ts/", $name, ".audio0-packets.csv")),
                video_codec: $v,
                audio_codecs: $a,
            }
        };
    }

    fn fixtures() -> Vec<Fx> {
        vec![
            fx!("h264_aac.ts", "avc1.64000c", &["mp4a.40.2"]),
            fx!("h264_aac.m2ts", "avc1.64000c", &["mp4a.40.2"]),
            fx!("hevc_ac3.ts", "hvc1.1.6.L60.90", &["ac-3"]),
            fx!("h264_mp3.ts", "avc1.64000c", &["mp4a.6B"]),
            fx!("h264_aac_eac3.ts", "avc1.64000c", &["mp4a.40.2", "ec-3"]),
            fx!("h264_aac_offset.ts", "avc1.64000c", &["mp4a.40.2"]),
            fx!("h264_aac_wrap.ts", "avc1.64000c", &["mp4a.40.2"]),
        ]
    }

    /// (pts, dts, size, keyframe) per ffprobe packet.
    fn oracle(csv: &str) -> Vec<(i64, i64, usize, bool)> {
        csv.lines()
            .filter(|l| !l.is_empty())
            .map(|l| {
                let f: Vec<&str> = l.split(',').collect();
                (f[0].parse().unwrap(), f[1].parse().unwrap(), f[3].parse().unwrap(), f[5].starts_with('K'))
            })
            .collect()
    }

    struct Sam {
        duration: u32,
        flags: u32,
        cto: i32,
        data: Vec<u8>,
    }

    struct Traf {
        id: u32,
        base: u64,
        samples: Vec<Sam>,
    }

    /// Reads a media segment back with a parser that shares no code with the writer.
    fn parse_segment(seg: &[u8]) -> Vec<Traf> {
        let moof = boxes(seg)[0].1;
        let mut out = Vec::new();
        for (name, traf) in boxes(moof) {
            if &name != b"traf" {
                continue;
            }
            let id = u32::from_be_bytes(find(traf, &[b"tfhd"])[4..8].try_into().unwrap());
            let base = u64::from_be_bytes(find(traf, &[b"tfdt"])[4..12].try_into().unwrap());
            let trun = find(traf, &[b"trun"]);
            let count = u32::from_be_bytes(trun[4..8].try_into().unwrap()) as usize;
            let mut at = u32::from_be_bytes(trun[8..12].try_into().unwrap()) as usize;
            let mut samples = Vec::new();
            for s in 0..count {
                let e = &trun[12 + s * 16..12 + (s + 1) * 16];
                let size = u32::from_be_bytes(e[4..8].try_into().unwrap()) as usize;
                samples.push(Sam {
                    duration: u32::from_be_bytes(e[0..4].try_into().unwrap()),
                    flags: u32::from_be_bytes(e[8..12].try_into().unwrap()),
                    cto: i32::from_be_bytes(e[12..16].try_into().unwrap()),
                    data: seg[at..at + size].to_vec(),
                });
                at += size;
            }
            out.push(Traf { id, base, samples });
        }
        out
    }

    async fn stream(bytes: &[u8]) -> Stream {
        Stream::open(Arc::new(MemFile(bytes.to_vec()))).await.unwrap()
    }

    const IS_SYNC: u32 = 0x0200_0000;

    #[tokio::test]
    async fn the_facade_recognises_ts_and_describes_it() {
        for f in fixtures() {
            let s = stream(f.bytes).await;
            assert_eq!(s.video_entry().codec_string, f.video_codec, "{}", f.name);
            let audio: Vec<&str> = s
                .audio()
                .iter()
                .enumerate()
                .filter(|(i, _)| s.converted_from(*i).is_none())
                .map(|(_, a)| a.entry.codec_string.as_str())
                .collect();
            assert_eq!(audio, f.audio_codecs, "{}", f.name);
            let v = oracle(f.video_csv);
            let first_dts = v[0].1;
            let end = v.iter().map(|p| p.0).max().unwrap() + 3750;
            let want_ms = ((end - first_dts) * 1000 / 90_000) as u64;
            assert_eq!(s.duration_ms(), want_ms, "{}: duration from first dts to the last frame's end", f.name);
            assert_eq!(s.segment_count(), 3, "{}: 14 s in nominal steps of 6 s", f.name);
            let ms: Vec<u64> = (0..3).map(|n| s.segment_ms(n).unwrap()).collect();
            assert_eq!(ms[0], 6000);
            assert_eq!(ms.iter().sum::<u64>(), s.duration_ms(), "{}: playlist durations add up", f.name);
            assert_eq!(s.segment_ms(3), None);
            if f.name == "h264_aac_eac3.ts" {
                assert_eq!(s.audio()[1].track.language, "deu");
            }
        }
    }

    #[tokio::test]
    async fn video_samples_equal_ffprobes_packets_and_segments_tile_exactly() {
        for f in fixtures() {
            let s = stream(f.bytes).await;
            let want = oracle(f.video_csv);
            let mut got: Vec<(i64, bool, Vec<u8>)> = Vec::new();
            let mut prev_end: Option<u64> = None;
            for n in 0..s.segment_count() {
                let tr = parse_segment(&s.segment(n, None).await.unwrap());
                assert_eq!(tr.len(), 1, "{}: video only", f.name);
                let v = &tr[0];
                assert_ne!(v.samples[0].flags & IS_SYNC, 0, "{} segment {n} starts at a keyframe", f.name);
                match prev_end {
                    Some(end) => assert_eq!(v.base, end, "{}: decode times contiguous at segment {n}", f.name),
                    None => assert_eq!(v.base, 0, "{}: the timeline starts at zero", f.name),
                }
                // Real start vs the playlist's: late by less than one keyframe interval (1 s here).
                let nominal = n as u64 * 6 * 90_000;
                let shown = v.base + v.samples[0].cto as u64;
                assert!(shown >= nominal && shown < nominal + 90_000, "{} segment {n} starts at {shown}", f.name);
                let mut dts = v.base;
                for sm in &v.samples {
                    got.push(((dts as i64) + i64::from(sm.cto), sm.flags & IS_SYNC != 0, sm.data.clone()));
                    dts += u64::from(sm.duration);
                }
                prev_end = Some(dts);
            }
            assert_eq!(got.len(), want.len(), "{}: sample count", f.name);
            for (i, (g, w)) in got.iter().zip(&want).enumerate() {
                assert_eq!(
                    (g.0, g.1),
                    (w.0 - want[0].1, w.3),
                    "{} sample {i}: presentation time and keyframe flag",
                    f.name
                );
                // Length-prefixed NAL units that account for every byte, without delimiters.
                let (mut at, mut kinds) = (0usize, Vec::new());
                while at < g.2.len() {
                    let len = u32::from_be_bytes(g.2[at..at + 4].try_into().unwrap()) as usize;
                    kinds.push(g.2[at + 4]);
                    at += 4 + len;
                }
                assert_eq!(at, g.2.len(), "{} sample {i}: NAL lengths add up", f.name);
                let hevc = f.name.starts_with("hevc");
                let aud = |b: u8| if hevc { (b >> 1) & 63 == 35 } else { b & 31 == 9 };
                assert!(kinds.iter().all(|k| !aud(*k)), "{} sample {i}: no delimiter NAL", f.name);
                // Each NAL costs a 3- or 4-byte start code in the file and 4 bytes of length here.
                assert!(
                    g.2.len().abs_diff(w.2) < 6 + 4 * kinds.len() + 12,
                    "{} sample {i}: size {} vs {}",
                    f.name,
                    g.2.len(),
                    w.2
                );
            }
        }
    }

    #[tokio::test]
    async fn every_audio_frame_appears_once_in_order_and_the_audio_tiles() {
        for f in fixtures() {
            let s = stream(f.bytes).await;
            let want = oracle(f.audio_csv);
            let v0 = oracle(f.video_csv)[0].1;
            let rate = i64::from(s.audio()[0].entry.timescale);
            let aac = f.audio_codecs[0].starts_with("mp4a.40");
            let mut sizes = Vec::new();
            let mut prev_end: Option<u64> = None;
            for n in 0..s.segment_count() {
                let tr = parse_segment(&s.segment(n, Some(0)).await.unwrap());
                assert_eq!(tr.len(), 2, "{}: video + audio", f.name);
                let a = tr.iter().find(|t| t.id == 2).unwrap();
                if let Some(end) = prev_end {
                    assert!(
                        a.base.abs_diff(end) <= 1,
                        "{}: audio contiguous at segment {n}: {} vs {end}",
                        f.name,
                        a.base
                    );
                } else {
                    // The first frame sits where ffprobe puts it, to a tick of the audio clock.
                    let at = (want[0].0 - v0) * rate / 90_000;
                    assert!((a.base as i64 - at).abs() <= 1, "{}: audio starts at {} not {at}", f.name, a.base);
                }
                let mut t = a.base;
                for sm in &a.samples {
                    assert_eq!((sm.flags, sm.cto), (IS_SYNC, 0));
                    sizes.push(sm.data.len());
                    t += u64::from(sm.duration);
                }
                prev_end = Some(t);
            }
            assert_eq!(sizes.len(), want.len(), "{}: audio frame count", f.name);
            for (i, (g, w)) in sizes.iter().zip(&want).enumerate() {
                assert_eq!(*g, if aac { w.2 - 7 } else { w.2 }, "{} audio frame {i}", f.name);
            }
        }
    }

    #[tokio::test]
    async fn the_second_audio_track_is_selectable_and_bad_requests_are_errors() {
        let f = &fixtures()[4];
        let s = stream(f.bytes).await;
        let tr = parse_segment(&s.segment(0, Some(1)).await.unwrap());
        assert_eq!(&tr.iter().find(|t| t.id == 2).unwrap().samples[0].data[..2], &[0x0B, 0x77], "E-AC-3 sync word");
        assert!(s.init_segment(Some(1)).is_ok());
        assert!(matches!(s.segment(9, None).await, Err(StreamError::NoSuchSegment(9))));
        assert!(matches!(s.segment(0, Some(5)).await, Err(StreamError::NoSuchAudio(5))));
        assert!(matches!(s.init_segment(Some(5)), Err(StreamError::NoSuchAudio(5))));
    }

    #[tokio::test]
    async fn a_segment_does_not_depend_on_which_were_asked_for_before() {
        let f = &fixtures()[0];
        let in_order = {
            let s = stream(f.bytes).await;
            vec![
                s.segment(0, Some(0)).await.unwrap(),
                s.segment(1, Some(0)).await.unwrap(),
                s.segment(2, Some(0)).await.unwrap(),
            ]
        };
        for order in [[2usize, 0, 1], [1, 2, 0], [2, 1, 0]] {
            let s = stream(f.bytes).await;
            for n in order {
                assert_eq!(s.segment(n, Some(0)).await.unwrap(), in_order[n], "segment {n} after {order:?}");
            }
        }
    }

    /// Two nominal boundaries can snap to one keyframe when a later GOP is longer than the ones the
    /// head showed; that segment is then empty, which must still be a valid, playable no-op.
    #[test]
    fn an_empty_segment_is_valid_fmp4() {
        let seg = fmp4::media_segment(5, &[]).unwrap();
        assert_eq!(boxes(&seg).iter().map(|b| b.0).collect::<Vec<_>>(), [*b"moof", *b"mdat"]);
    }

    #[tokio::test]
    async fn a_codec_a_browser_cannot_play_is_refused_by_name() {
        // Stream type 0x1B (H.264) -> 0x02 (MPEG-2 video) in the PMT.
        let mut bytes = fixtures()[0].bytes.to_vec();
        let pmt = bytes.chunks(188).position(|p| p[1] & 0x1F == 0x10 && p[2] == 0).unwrap_or(0);
        let at = pmt * 188 + bytes[pmt * 188..].windows(1).position(|w| w[0] == 0x1B).unwrap();
        bytes[at] = 0x02;
        match Stream::open(Arc::new(MemFile(bytes))).await {
            Err(StreamError::Codec(CodecError::Unsupported(c))) => assert!(c.contains("MPEG"), "{c}"),
            other => panic!("{:?}", other.err()),
        }
        // A scrambled video packet (transport_scrambling_control set) is refused, not decoded as noise.
        let mut scrambled = fixtures()[0].bytes.to_vec();
        let video =
            scrambled.chunks(188).position(|p| p[1] & 0x1F == 0x01 && p[2] == 0x00 && p[1] & 0x40 != 0).unwrap();
        scrambled[video * 188 + 3] |= 0xC0;
        assert!(
            matches!(Stream::open(Arc::new(MemFile(scrambled))).await, Err(StreamError::Ts(m)) if m.contains("scrambled"))
        );
        let noise = vec![0x47u8; 5000];
        assert!(Stream::open(Arc::new(MemFile(noise))).await.is_err());
    }

    #[tokio::test]
    async fn damage_never_panics_and_truncation_still_plays_what_is_there() {
        let f = &fixtures()[0];
        let mut seed = 7u64;
        for round in 0..60 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let mut bad = f.bytes.to_vec();
            for k in 0..=(round % 6) {
                let i = (seed.rotate_left(k as u32 * 9) as usize) % bad.len();
                bad[i] ^= (seed >> 30) as u8 | 1;
            }
            if round % 4 == 0 {
                bad.truncate(bad.len() - (seed as usize % 100_000));
            }
            if let Ok(s) = Stream::open(Arc::new(MemFile(bad))).await {
                for n in 0..s.segment_count() {
                    let _ = s.segment(n, Some(0)).await;
                }
            }
        }
        // Cut in the middle: the stream opens and its segments are readable.
        let cut = f.bytes[..f.bytes.len() / 2 / 188 * 188 + 77].to_vec();
        let s = stream(&cut).await;
        assert!(s.segment_count() >= 1);
        assert!(s.segment(0, Some(0)).await.is_ok());
    }

    /// Files too big to commit (50 MB, 240 s, 2 s keyframes), made as tests/fixtures/ts/gen.sh does:
    /// `STREAM_TS_BIG=/big cargo test --lib big_files -- --ignored` with big.ts, big_wrap.ts (crosses the
    /// 33-bit wrap after 100 s) and their `.video-packets.csv`. This exercises the bisection that the
    /// small fixtures skip.
    #[tokio::test]
    #[ignore = "needs the big files"]
    async fn big_files_split_at_keyframes_and_match_ffprobe() {
        let dir = std::path::PathBuf::from(std::env::var("STREAM_TS_BIG").unwrap());
        for name in ["big.ts", "big_wrap.ts"] {
            let bytes = std::fs::read(dir.join(name)).unwrap();
            let want = oracle(&std::fs::read_to_string(dir.join(format!("{name}.video-packets.csv"))).unwrap());
            let s = stream(&bytes).await;
            assert!(s.segment_count() >= 39, "{name}: {}", s.segment_count());
            let mut got = Vec::new();
            let mut prev_end: Option<u64> = None;
            for n in 0..s.segment_count() {
                let tr = parse_segment(&s.segment(n, Some(0)).await.unwrap());
                let v = tr.iter().find(|t| t.id == 1).unwrap();
                assert_ne!(v.samples[0].flags & IS_SYNC, 0, "{name} segment {n} starts at a keyframe");
                if let Some(end) = prev_end {
                    assert_eq!(v.base, end, "{name}: contiguous at {n}");
                }
                let shown = v.base + v.samples[0].cto as u64;
                let nominal = n as u64 * 6 * 90_000;
                assert!(shown >= nominal && shown < nominal + 2 * 90_000, "{name} segment {n} starts at {shown}");
                let mut dts = v.base;
                for sm in &v.samples {
                    got.push(((dts as i64) + i64::from(sm.cto), sm.flags & IS_SYNC != 0));
                    dts += u64::from(sm.duration);
                }
                prev_end = Some(dts);
            }
            assert_eq!(got.len(), want.len(), "{name}: sample count");
            for (i, (g, w)) in got.iter().zip(&want).enumerate() {
                assert_eq!(*g, (w.0 - want[0].1, w.3), "{name} sample {i}");
            }
            // Out of order, cold: the same bytes.
            let again = stream(&bytes).await;
            for n in [37usize, 3, 20, 0] {
                assert_eq!(again.segment(n, Some(0)).await.unwrap(), s.segment(n, Some(0)).await.unwrap());
            }
        }
    }

    /// Writes `init + every segment` of each fixture for the ffmpeg cross-check:
    /// `STREAM_DUMP_DIR=/dump cargo test --lib dump_ts_for_ffmpeg -- --ignored`.
    #[tokio::test]
    #[ignore = "writes files for the ffmpeg cross-check"]
    async fn dump_ts_for_ffmpeg() {
        let dir = std::path::PathBuf::from(std::env::var("STREAM_DUMP_DIR").unwrap());
        for f in fixtures() {
            let s = stream(f.bytes).await;
            for a in 0..s.audio().len() {
                let mut out = s.init_segment(Some(a)).unwrap();
                for n in 0..s.segment_count() {
                    out.extend(s.segment(n, Some(a)).await.unwrap());
                }
                std::fs::write(dir.join(format!("{}.a{a}.mp4", f.name)), out).unwrap();
            }
        }
    }
}
