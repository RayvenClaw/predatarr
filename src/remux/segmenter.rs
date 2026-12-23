//! Matroska to HLS segments (docs/specs/streaming.md §8.2–8.3): the segment plan from the Cues, and
//! each segment built on demand as a pure function of the file, the index and the audio track.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use bytes::Bytes;
use futures_util::future::BoxFuture;

use super::audioconv::{self, Target};
use super::avistream::AviStream;
use super::blocks::{Frame, TrackRule, parse_cluster, parse_cluster_salvage, parse_cluster_start};
use super::codec::{self, CodecError, Entry, VIDEO_TIMESCALE};
use super::flvstream::FlvStream;
use super::fmp4::{self, Fragment, Handler, InitTrack, Mp4Error, NON_SYNC, SYNC, Sample};
use super::mkv::{self, MkvError, MkvIndex, Track, TrackKind};
use super::mp4::Mp4Error as Mp4ReadError;
use super::mp4stream::Mp4Stream;
use crate::vfs::read::{ReadAt, while_warming};

/// Shortest segment, and the length segments are cut to, in milliseconds.
pub const MIN_SEGMENT_MS: u64 = 4_000;
/// Most clusters read for one segment, and most bytes (a corrupt index must not read a whole film).
const MAX_CLUSTERS_PER_SEGMENT: usize = 5_000;
const MAX_SEGMENT_BYTES: u64 = 384 << 20;
/// A segment's keyframe is in the cluster its cue points at; a few more are read before giving up.
const MAX_CLUSTERS_PER_KEYFRAME: usize = 8;
/// Bytes read at first of a cluster only the beginning is wanted of; four times as many when they do
/// not hold it. Tests start small, so the short clusters of their films are read in pieces too.
const CLUSTER_START: u64 = if cfg!(test) { 2 << 10 } else { 512 << 10 };
/// How far past the end of a segment the frames of the next cluster are read before everything of the
/// segment is taken to have been seen: tracks are interleaved by time, but not to the frame.
const INTERLEAVE_MS: u64 = 500;
/// A keyframe weighs about as much as this much film.
const KEYFRAME_MS: u64 = 750;
/// Most read at first of the cluster after a segment.
const MAX_BOUNDARY: u64 = 16 << 20;

/// The track id of audio in every init segment.
const AUDIO_TRACK_ID: u32 = 2;
/// The video is track 1 of every init segment.
const VIDEO_TRACK_ID: u32 = 1;

/// Segment `n` from its fragments.
pub(super) fn media_segment(n: usize, fragments: &[Fragment]) -> Result<Vec<u8>, StreamError> {
    let sequence = u32::try_from(n.saturating_add(1)).map_err(|_| StreamError::NoSuchSegment(n))?;
    Ok(fmp4::media_segment(sequence, fragments)?)
}

/// The last `count` samples of the audio of `fragments`, oldest first.
fn last_audio_samples(fragments: &[Fragment], count: usize) -> Vec<Bytes> {
    let Some(audio) = fragments.iter().find(|f| f.track_id == AUDIO_TRACK_ID) else { return Vec::new() };
    let skip = audio.samples.len().saturating_sub(count);
    audio.samples.iter().skip(skip).map(|s| s.data.clone()).collect()
}

/// The first video sample of `fragments` alone: the keyframe a segment starts with.
fn first_video_sample(n: usize, fragments: Vec<Fragment>) -> Result<Fragment, StreamError> {
    let mut video =
        fragments.into_iter().find(|f| f.track_id == VIDEO_TRACK_ID).ok_or(StreamError::NoSuchSegment(n))?;
    video.samples.truncate(1);
    if video.samples.is_empty() {
        return Err(StreamError::NoSuchSegment(n));
    }
    Ok(video)
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StreamError {
    #[error("no video track this player can use")]
    NoVideo,
    #[error("segment {0} does not exist")]
    NoSuchSegment(usize),
    #[error("audio track {0} does not exist")]
    NoSuchAudio(usize),
    #[error("segment does not start with a keyframe")]
    NotAtKeyframe,
    #[error("segment is too large")]
    TooLarge,
    #[error("the video could not be converted: {0}")]
    Convert(String),
    #[error(transparent)]
    Mkv(#[from] MkvError),
    #[error(transparent)]
    Codec(#[from] CodecError),
    #[error(transparent)]
    Mp4(#[from] Mp4Error),
    #[error(transparent)]
    Mp4Read(#[from] Mp4ReadError),
    #[error("MPEG-TS: {0}")]
    Ts(&'static str),
    #[error(transparent)]
    Avi(#[from] super::avi::AviError),
    #[error(transparent)]
    Flv(#[from] super::flv::FlvError),
    #[error(transparent)]
    Subtitle(#[from] super::vtt::VttError),
    #[error(transparent)]
    ImageSubtitle(#[from] super::imgsub::ImageSubError),
}

/// One audio track the player can choose.
#[derive(Debug, Clone)]
pub struct AudioChoice {
    pub track: Track,
    pub entry: Entry,
}

#[derive(Debug, Clone, Copy)]
struct SegmentPlan {
    /// Keyframe time in timecode units.
    start: u64,
    /// Where the cluster holding that keyframe starts.
    cluster_pos: u64,
}

pub struct MkvStream {
    src: Arc<dyn ReadAt>,
    index: MkvIndex,
    video: Track,
    video_entry: Entry,
    audio: Vec<AudioChoice>,
    /// The text tracks that convert to WebVTT.
    text: Vec<Track>,
    /// Their blocks, kept when the clusters pass by (docs/specs/streaming.md §10).
    text_kept: Mutex<TextKept>,
    plan: Vec<SegmentPlan>,
    /// Constant added to every time so decode times are never negative: the largest
    /// (display position − decode position) distance of the video, in video ticks.
    shift: u64,
}

/// What one segment holds, before it is written.
struct Collected {
    video: Vec<Frame>,
    audio: Vec<Frame>,
    text: Arc<Vec<Frame>>,
}

/// Text blocks of the segments read so far, each frame owning its bytes.
#[derive(Default)]
struct TextKept {
    segments: HashMap<usize, Arc<Vec<Frame>>>,
    bytes: usize,
}

impl MkvStream {
    pub async fn open(src: Arc<dyn ReadAt>) -> Result<Self, StreamError> {
        let index = mkv::open(src.as_ref()).await?;
        let video = index
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Video && codec::is_supported(t))
            .max_by_key(|t| t.default)
            .cloned()
            .ok_or(StreamError::NoVideo)?;
        let video_entry = codec::video_entry(&video)?;

        // One cue per keyframe time of the chosen video track, merged into segments.
        let mut cues: Vec<_> = index.cues.iter().filter(|c| c.track == video.number).copied().collect();
        cues.dedup_by_key(|c| c.time);
        if cues.is_empty() {
            return Err(MkvError::NoCues.into());
        }
        let min_units = ms_to_units(&index, MIN_SEGMENT_MS);
        let mut plan: Vec<SegmentPlan> = Vec::new();
        for c in cues {
            if plan.last().is_none_or(|p| c.time.saturating_sub(p.start) >= min_units) {
                plan.push(SegmentPlan { start: c.time, cluster_pos: c.cluster_pos });
            }
        }

        // Image subtitles ride with the text: both are small blocks read with the video's clusters.
        let text = index
            .tracks
            .iter()
            .filter(|t| super::vtt::is_supported(t) || super::imgsub::is_supported(t))
            .cloned()
            .collect();
        let text_kept = Mutex::default();
        let mut s = MkvStream { src, index, video, video_entry, audio: Vec::new(), text, text_kept, plan, shift: 0 };
        let (audio, shift) = tokio::join!(s.load_audio(), s.measure_shift());
        (s.audio, s.shift) = (audio?, shift?);
        Ok(s)
    }

    /// The audio tracks that can be played, default first.
    async fn load_audio(&self) -> Result<Vec<AudioChoice>, StreamError> {
        let mut out = Vec::new();
        let mut tracks: Vec<&Track> =
            self.index.tracks.iter().filter(|t| t.kind == TrackKind::Audio && codec::is_supported(t)).collect();
        tracks.sort_by_key(|t| !t.default);
        // What these are is only in their frames.
        let needs_frame = |t: &Track| matches!(t.codec_id.as_str(), "A_AC3" | "A_EAC3" | "A_DTS" | "A_DTS/LOSSLESS");
        let first_cluster = match self.plan.first() {
            Some(p) if tracks.iter().any(|t| needs_frame(t)) => {
                Some(mkv::read_cluster(self.src.as_ref(), p.cluster_pos).await?.0)
            }
            _ => None,
        };
        for t in tracks {
            let first = match (&first_cluster, needs_frame(t)) {
                (Some(c), true) => parse_cluster(c, &[self.rule(t)])?.into_iter().next().map(|f| f.data),
                _ => None,
            };
            // A track whose configuration is unusable is left out, not fatal.
            if let Ok(entry) = codec::audio_entry(t, first.as_deref()) {
                out.push(AudioChoice { track: t.clone(), entry });
            }
        }
        Ok(out)
    }

    fn rule(&self, t: &Track) -> TrackRule {
        TrackRule {
            number: t.number,
            strip: t.header_strip.clone(),
            frame_units: t
                .default_duration_ns
                .map(|ns| ns.checked_div(self.index.timecode_scale).unwrap_or(0))
                .filter(|u| *u > 0),
        }
    }

    /// The file the stream reads from.
    pub fn source(&self) -> &Arc<dyn ReadAt> {
        &self.src
    }

    /// The text tracks that convert to WebVTT.
    pub fn subtitle_tracks(&self) -> Vec<Track> {
        self.text.iter().filter(|t| super::vtt::is_supported(t)).cloned().collect()
    }

    /// The image subtitle tracks (PGS, VobSub): pictures the player lays over the film (§25).
    pub fn image_tracks(&self) -> Vec<Track> {
        self.text.iter().filter(|t| super::imgsub::is_supported(t)).cloned().collect()
    }

    /// The frames of the subtitle tracks over segment `n`, kept or read.
    async fn text_of(&self, n: usize) -> Result<Arc<Vec<Frame>>, StreamError> {
        let kept = self.text_kept.lock().unwrap_or_else(PoisonError::into_inner).segments.get(&n).cloned();
        match kept {
            Some(text) => Ok(text),
            None => Ok(self.collect(n, None).await?.text),
        }
    }

    /// Image track `track` over segment `n` as cues on the fMP4 timeline.
    pub async fn image_segment(&self, track: &Track, n: usize) -> Result<Vec<super::imgsub::Cue>, StreamError> {
        let text = self.text_of(n).await?;
        let frames: Vec<Frame> = text.iter().filter(|f| f.track == track.number).cloned().collect();
        // Off the async threads: decoding a segment's pictures can take a second or two.
        let (track, scale, offset) = (track.clone(), self.index.timecode_scale, self.shift_ticks() / 90);
        crate::panics::blocking(move || super::imgsub::to_cues(&frames, &track, scale, offset))
            .await
            .ok_or_else(|| StreamError::Convert("the image subtitles could not be decoded".into()))?
            .map_err(StreamError::from)
    }

    /// Whether the text of segment `n` is in memory, so asking for it reads nothing.
    pub fn subtitle_ready(&self, n: usize) -> bool {
        self.text_kept.lock().unwrap_or_else(PoisonError::into_inner).segments.contains_key(&n)
    }

    /// Text track `track` over segment `n` as a WebVTT document.
    pub async fn subtitle_segment(&self, track: &Track, n: usize) -> Result<String, StreamError> {
        let kept = self.text_kept.lock().unwrap_or_else(PoisonError::into_inner).segments.get(&n).cloned();
        let text = match kept {
            Some(text) => text,
            None => self.collect(n, None).await?.text,
        };
        let frames: Vec<Frame> = text.iter().filter(|f| f.track == track.number).cloned().collect();
        // Off the async threads: a segment may hold megabytes of styled text.
        let (track, scale, offset) = (track.clone(), self.index.timecode_scale, self.shift_ticks() / 90);
        crate::panics::blocking(move || super::vtt::to_webvtt(&frames, &track, scale, offset))
            .await
            .ok_or_else(|| StreamError::Convert("the subtitles could not be converted".into()))?
            .map_err(StreamError::from)
    }

    /// Keeps the text of segment `n`. Past the limit everything goes and comes back when asked for.
    fn keep_text(&self, n: usize, frames: Vec<Frame>) -> Arc<Vec<Frame>> {
        let frames = Arc::new(frames);
        let size = frames.iter().map(|f| f.data.len()).fold(0usize, usize::saturating_add);
        let mut kept = self.text_kept.lock().unwrap_or_else(PoisonError::into_inner);
        if kept.segments.contains_key(&n) {
            return frames;
        }
        if kept.bytes.saturating_add(size) > super::vtt::MAX_TEXT {
            kept.segments.clear();
            kept.bytes = 0;
        }
        kept.bytes = kept.bytes.saturating_add(size);
        kept.segments.insert(n, Arc::clone(&frames));
        frames
    }

    pub fn index(&self) -> &MkvIndex {
        &self.index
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

    pub fn segment_count(&self) -> usize {
        self.plan.len()
    }

    /// Duration of segment `n` in milliseconds (the last one runs to the end of the film).
    pub fn segment_ms(&self, n: usize) -> Option<u64> {
        let p = self.plan.get(n)?;
        let end = match self.plan.get(n.saturating_add(1)) {
            Some(next) => next.start,
            None => self.index.duration.map_or(p.start, |d| d as u64).max(p.start),
        };
        Some(self.index.to_ms(end.saturating_sub(p.start)))
    }

    pub fn duration_ms(&self) -> u64 {
        (0..self.plan.len()).filter_map(|n| self.segment_ms(n)).sum()
    }

    /// Ticks of `units` on a track with `timescale` ticks per second, rounded.
    fn ticks(&self, units: i64, timescale: u32) -> i64 {
        let num = i128::from(units)
            .saturating_mul(i128::from(self.index.timecode_scale))
            .saturating_mul(i128::from(timescale));
        let t = num.saturating_add(500_000_000).checked_div(1_000_000_000).unwrap_or(0);
        i64::try_from(t).unwrap_or(i64::MAX)
    }

    /// How many bytes the clusters of segment `n` take up in the file.
    fn clusters_len(&self, n: usize) -> Option<u64> {
        let from = self.plan.get(n)?.cluster_pos;
        let to = self.plan.get(n.saturating_add(1)).map_or(self.index.segment_end, |q| q.cluster_pos);
        to.checked_sub(from)
    }

    /// How much of the cluster after segment `n` is read at first to see where the segment ends: the
    /// keyframe and [`INTERLEAVE_MS`] of film, at the segment's own rate, so once is enough.
    fn boundary_len(&self, n: usize) -> u64 {
        let rate = self.clusters_len(n).unwrap_or(0).checked_div(self.segment_ms(n).unwrap_or(0)).unwrap_or(0);
        rate.saturating_mul(INTERLEAVE_MS.saturating_add(KEYFRAME_MS)).clamp(CLUSTER_START, MAX_BOUNDARY)
    }

    /// The clusters of segment `n`, and the start of the one after, which says where it ends.
    fn span(&self, n: usize) -> Option<(u64, u64)> {
        let len = self.clusters_len(n)?.saturating_add(self.boundary_len(n));
        Some((self.plan.get(n)?.cluster_pos, len.min(MAX_SEGMENT_BYTES)))
    }

    /// From the first segment, which the player asks for next: a second one would hold up the start of a
    /// high-bitrate film by tens of megabytes. A later segment that needs more gets negative offsets,
    /// which is legal (docs/specs/streaming.md §8.3).
    async fn measure_shift(&self) -> Result<u64, StreamError> {
        let Some((off, len)) = self.span(0) else { return Ok(0) };
        let first = while_warming(self.src.warm(off, len), self.collect(0, None)).await?;
        let pts: Vec<i64> = first.video.iter().map(|f| self.ticks(f.time, VIDEO_TIMESCALE)).collect();
        let mut sorted = pts.clone();
        sorted.sort_unstable();
        let shift = sorted.iter().zip(&pts).map(|(q, p)| q.saturating_sub(*p)).max().unwrap_or(0);
        Ok(u64::try_from(shift).unwrap_or(0))
    }

    /// The frames at the start of the cluster at `pos`, of which `want` bytes are read at first: enough
    /// of them for `enough`, or all. With them whether the cluster is damaged, the bytes read, where the
    /// next element is, and whether it was `enough`.
    async fn cluster_start(
        &self,
        pos: u64,
        mut want: u64,
        rules: &[TrackRule],
        enough: impl Fn(&[Frame]) -> bool,
    ) -> Result<(Vec<Frame>, bool, u64, u64, bool), StreamError> {
        loop {
            let (start, next, whole) = mkv::read_cluster_start(self.src.as_ref(), pos, want).await?;
            let len = start.len() as u64;
            if whole {
                let (frames, damaged) = parse_cluster_salvage(&start, rules)?;
                let done = enough(&frames);
                return Ok((frames, damaged, len, next, done));
            }
            // Cut short, or damaged: more of it tells.
            if let Ok(frames) = parse_cluster_start(&start, rules)
                && enough(&frames)
            {
                return Ok((frames, false, len, next, true));
            }
            want = want.saturating_mul(4);
        }
    }

    /// The frames of the cluster at `pos`, as [`Self::cluster_start`] gives them; never `enough`.
    async fn whole_cluster(
        &self,
        pos: u64,
        rules: &[TrackRule],
    ) -> Result<(Vec<Frame>, bool, u64, u64, bool), StreamError> {
        let (cluster, after) = mkv::read_cluster(self.src.as_ref(), pos).await?;
        let (frames, damaged) = parse_cluster_salvage(&cluster, rules)?;
        Ok((frames, damaged, cluster.len() as u64, after, false))
    }

    /// The frames of segment `n`: video in decode order from its keyframe up to the next segment's,
    /// audio (if any) by time.
    ///
    /// Where a gap in the file took the keyframe the segment starts with, the video starts at the next
    /// keyframe the segment has, and there is none when it has no other: the player steps over what is
    /// not there, but asks for a segment that fails again and again.
    async fn collect(&self, n: usize, audio: Option<&Track>) -> Result<Collected, StreamError> {
        let p = *self.plan.get(n).ok_or(StreamError::NoSuchSegment(n))?;
        let next = self.plan.get(n.saturating_add(1)).copied();
        let next_start = next.map(|q| q.start);
        let margin = ms_to_units(&self.index, INTERLEAVE_MS);
        let mut rules = vec![self.rule(&self.video)];
        if let Some(a) = audio {
            rules.push(self.rule(a));
        }
        rules.extend(self.text.iter().map(|t| self.rule(t)));
        let mut out = Collected { video: Vec::new(), audio: Vec::new(), text: Arc::default() };
        let mut text = Vec::new();
        let mut started = false;
        let mut video_done = false;
        let mut gap = false;
        let mut pos = Some(p.cluster_pos);
        let mut bytes_read = 0u64;
        for _ in 0..MAX_CLUSTERS_PER_SEGMENT {
            let Some(at) = pos else { break };
            // Once the next segment's keyframe was seen, only audio near the boundary is left.
            if video_done && let Some(end) = next_start {
                match mkv::peek_cluster_time(self.src.as_ref(), at).await {
                    Ok(time) if time < end => {}
                    Ok(_) => break,
                    // Nothing of this segment can be told apart there.
                    Err(e) if e.is_damage() => break,
                    Err(e) => return Err(e.into()),
                }
            }
            // The cluster the next segment starts in holds what is left of this one near its start.
            let read = match next {
                Some(next) if at >= next.cluster_pos => {
                    let lead = audio.map_or(self.video.number, |a| a.number);
                    let past = i64::try_from(next.start.saturating_add(margin)).unwrap_or(i64::MAX);
                    self.cluster_start(at, self.boundary_len(n), &rules, |frames| {
                        let at_next =
                            |f: &Frame| f.track == self.video.number && f.keyframe && f.time as u64 == next.start;
                        (video_done || frames.iter().any(at_next))
                            && frames.iter().any(|f| f.track == lead && f.time >= past)
                    })
                    .await
                }
                _ => self.whole_cluster(at, &rules).await,
            };
            let (frames, damaged, len, after, ends) = match read {
                Ok((frames, damaged, len, after, ends)) => (frames, damaged, len, Some(after), ends),
                // The gap took the start of the cluster, and with it the times of all its frames.
                Err(StreamError::Mkv(e)) if e.is_damage() => (Vec::new(), true, 0, None, false),
                Err(e) => return Err(e),
            };
            bytes_read = bytes_read.saturating_add(len);
            if bytes_read > MAX_SEGMENT_BYTES {
                return Err(StreamError::TooLarge);
            }
            if damaged {
                tracing::warn!(
                    segment = n,
                    "a cluster is damaged (a gap in the file): its frames up to the damage are used"
                );
                gap = true;
            }
            for f in frames {
                if f.track == self.video.number {
                    let time = u64::try_from(f.time).unwrap_or(0);
                    // The keyframe the next segment starts with may be in the gap: any later frame will do.
                    if gap && next_start.is_some_and(|end| time >= end) {
                        video_done = true;
                    } else if !started {
                        if f.keyframe && (time == p.start || (gap && time > p.start)) {
                            started = true;
                        } else {
                            continue;
                        }
                    } else if f.keyframe && next_start == Some(time) {
                        video_done = true;
                    }
                    if started && !video_done {
                        out.video.push(f);
                    }
                } else if f.time >= 0 {
                    let time = f.time as u64;
                    let within = next_start.is_none_or(|end| time < end);
                    if let Some(t) = self.text.iter().find(|t| t.number == f.track) {
                        // A cue before the first keyframe still has to show somewhere.
                        if within
                            && (time >= p.start || n == 0)
                            && let Some(data) = super::vtt::block_text(t, &f.data)
                        {
                            text.push(Frame { data, ..f });
                        }
                    } else if time >= p.start && within {
                        out.audio.push(f);
                    }
                }
            }
            if ends && (started || gap) {
                break;
            }
            let found = match after {
                Some(after) => mkv::next_cluster_pos(self.src.as_ref(), &self.index, after).await,
                None => mkv::cluster_past_damage(self.src.as_ref(), &self.index, at).await,
            };
            pos = match (found, next) {
                (Ok(pos), _) => pos,
                // A gap too long to look through: the Cues know where the next segment starts.
                (Err(e), Some(next)) if e.is_damage() && at < next.cluster_pos => {
                    gap = true;
                    Some(next.cluster_pos)
                }
                (Err(e), _) => return Err(e.into()),
            };
            // Past the next segment's cluster without having seen it: its start is in the gap.
            if let Some(next) = next
                && at < next.cluster_pos
                && pos.is_none_or(|pos| pos > next.cluster_pos)
            {
                gap = true;
            }
            if after.is_none() {
                // What was looked through counts, so a file of nothing but damage ends too.
                bytes_read = bytes_read.saturating_add(pos.unwrap_or(at).saturating_sub(at));
            }
        }
        if !started && !gap {
            return Err(StreamError::NotAtKeyframe);
        }
        out.text = self.keep_text(n, text);
        Ok(out)
    }

    /// The init segment for the video plus audio track `audio` (an index into [`Self::audio`]).
    pub fn init_segment(&self, audio: Option<usize>) -> Result<Vec<u8>, StreamError> {
        Ok(fmp4::init_segment(&self.init_tracks(audio)?)?)
    }

    /// The tracks of the init segment for the video plus audio track `audio`.
    pub fn init_tracks(&self, audio: Option<usize>) -> Result<Vec<InitTrack>, StreamError> {
        let v = self.video.video.as_ref();
        let mut tracks = vec![InitTrack {
            id: 1,
            handler: Handler::Video,
            timescale: self.video_entry.timescale,
            width: v.map_or(0, |v| v.width),
            height: v.map_or(0, |v| v.height),
            language: self.video.language.clone(),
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

    /// The keyframe segment `n` starts with, alone (docs/specs/streaming.md §44). Reads the clusters
    /// up to that frame, which is the first one unless the file is cut oddly, and nothing after it.
    pub async fn keyframe(&self, n: usize) -> Result<Fragment, StreamError> {
        let p = *self.plan.get(n).ok_or(StreamError::NoSuchSegment(n))?;
        let rules = [self.rule(&self.video)];
        let mut pos = Some(p.cluster_pos);
        let mut bytes_read = 0u64;
        for _ in 0..MAX_CLUSTERS_PER_KEYFRAME {
            let Some(at) = pos else { break };
            // The frame is the first of its cluster in most files: megabytes of film follow it.
            let wanted =
                |f: &Frame| f.track == self.video.number && f.keyframe && u64::try_from(f.time).ok() == Some(p.start);
            let (frames, _, len, after, _) =
                self.cluster_start(at, CLUSTER_START, &rules, |f| f.iter().any(wanted)).await?;
            bytes_read = bytes_read.saturating_add(len);
            if bytes_read > MAX_SEGMENT_BYTES {
                return Err(StreamError::TooLarge);
            }
            if let Some(frame) = frames.into_iter().find(wanted) {
                return Ok(self.video_fragment(&[frame]));
            }
            pos = mkv::next_cluster_pos(self.src.as_ref(), &self.index, after).await?;
        }
        Err(StreamError::NotAtKeyframe)
    }

    /// Media segment `n` with audio track `audio`.
    pub async fn segment(&self, n: usize, audio: Option<usize>) -> Result<Vec<u8>, StreamError> {
        media_segment(n, &self.fragments(n, audio).await?)
    }

    /// The fragments of media segment `n` with audio track `audio`.
    pub async fn fragments(&self, n: usize, audio: Option<usize>) -> Result<Vec<Fragment>, StreamError> {
        let choice = match audio {
            Some(i) => Some(self.audio.get(i).ok_or(StreamError::NoSuchAudio(i))?),
            None => None,
        };
        let c = self.collect(n, choice.map(|a| &a.track)).await?;
        // No frames of a track in this segment: no fragment of it (an empty one carries a bogus time
        // base). Without video only where the file has a gap.
        let mut fragments = Vec::with_capacity(2);
        if !c.video.is_empty() {
            fragments.push(self.video_fragment(&c.video));
        }
        if let Some(a) = choice.filter(|_| !c.audio.is_empty()) {
            fragments.push(self.audio_fragment(&c.audio, a));
        }
        Ok(fragments)
    }

    /// Video samples in decode order. Decode times are the presentation times sorted ascending;
    /// the composition offset is the distance from there to the real presentation time, plus the
    /// constant shift that keeps it from going negative (docs/specs/streaming.md §8.3).
    fn video_fragment(&self, frames: &[Frame]) -> Fragment {
        let pts: Vec<i64> = frames.iter().map(|f| self.ticks(f.time, VIDEO_TIMESCALE)).collect();
        let mut dts = pts.clone();
        dts.sort_unstable();
        let shift = i64::try_from(self.shift).unwrap_or(i64::MAX);
        let fallback = self.video.default_duration_ns.map_or(3_750, |ns| {
            i64::try_from(
                u128::from(ns).saturating_mul(u128::from(VIDEO_TIMESCALE)).checked_div(1_000_000_000).unwrap_or(0),
            )
            .unwrap_or(3_750)
            .max(1)
        });
        let mut samples = Vec::with_capacity(frames.len());
        for (k, f) in frames.iter().enumerate() {
            let d = dts.get(k).copied().unwrap_or(0);
            let next = dts.get(k.saturating_add(1)).copied();
            let prev = k.checked_sub(1).and_then(|i| dts.get(i)).copied();
            let duration = match (next, prev) {
                (Some(nx), _) => nx.saturating_sub(d),
                (None, Some(pv)) => d.saturating_sub(pv),
                (None, None) => fallback,
            };
            let p = pts.get(k).copied().unwrap_or(0);
            samples.push(Sample {
                duration: u32::try_from(duration.max(1)).unwrap_or(u32::MAX),
                flags: if f.keyframe { SYNC } else { NON_SYNC },
                cto: i32::try_from(p.saturating_sub(d).saturating_add(shift)).unwrap_or(i32::MAX),
                data: f.data.clone(),
            });
        }
        Fragment { track_id: 1, base_time: u64::try_from(dts.first().copied().unwrap_or(0)).unwrap_or(0), samples }
    }

    /// Audio samples: decode time = presentation time, shifted like the video.
    fn audio_fragment(&self, frames: &[Frame], a: &AudioChoice) -> Fragment {
        let rate = a.entry.timescale;
        let shift = i64::try_from(self.shift).unwrap_or(0);
        // The shift is in video ticks; convert it to this track's.
        let shift_a = shift.saturating_mul(i64::from(rate)).checked_div(i64::from(VIDEO_TIMESCALE)).unwrap_or(0);
        let times: Vec<i64> = frames.iter().map(|f| self.ticks(f.time, rate).saturating_add(shift_a)).collect();
        let mut samples = Vec::with_capacity(frames.len());
        for (k, f) in frames.iter().enumerate() {
            let t = times.get(k).copied().unwrap_or(0);
            let duration = match (times.get(k.saturating_add(1)), k.checked_sub(1).and_then(|i| times.get(i))) {
                (Some(nx), _) => nx.saturating_sub(t),
                (None, Some(pv)) => t.saturating_sub(*pv),
                (None, None) => i64::from(rate) / 50,
            };
            samples.push(Sample {
                duration: u32::try_from(duration.max(1)).unwrap_or(u32::MAX),
                flags: SYNC,
                cto: 0,
                data: f.data.clone(),
            });
        }
        // When the codec fixes the frame length, use it: durations then tile exactly instead of
        // following the container's millisecond-rounded timestamps. The fragment is still anchored
        // to its first frame's time, so nothing drifts from one segment to the next.
        let exact: Option<Vec<u32>> = frames.iter().map(|f| codec::frame_samples(&a.track, &f.data)).collect();
        if let Some(exact) = exact {
            for (s, d) in samples.iter_mut().zip(exact) {
                s.duration = d;
            }
        }
        Fragment { track_id: 2, base_time: u64::try_from(times.first().copied().unwrap_or(0)).unwrap_or(0), samples }
    }

    /// The reorder shift in video ticks (exposed for tests and diagnostics).
    pub fn shift_ticks(&self) -> u64 {
        self.shift
    }
}

/// One container format's way of playing a file (docs/specs/streaming.md §15.1): video and audio
/// choices with ready sample entries, the segment plan, and segments built on demand as pure
/// functions of the file. Text tracks and the Matroska index are optional.
pub trait StreamBackend: Send + Sync {
    fn video(&self) -> &Track;
    fn video_entry(&self) -> &Entry;
    fn audio(&self) -> &[AudioChoice];
    fn segment_count(&self) -> usize;
    /// Duration of segment `n` in milliseconds.
    fn segment_ms(&self, n: usize) -> Option<u64>;
    fn duration_ms(&self) -> u64;
    fn init_tracks(&self, audio: Option<usize>) -> Result<Vec<InitTrack>, StreamError>;
    fn fragments<'a>(&'a self, n: usize, audio: Option<usize>) -> BoxFuture<'a, Result<Vec<Fragment>, StreamError>>;
    /// Where in the file the bytes of segment `n` are, as (offset, length), if that is known without
    /// reading. A hint for fetching them early: a little too much or too little does no harm.
    fn span(&self, _n: usize) -> Option<(u64, u64)> {
        None
    }
    /// The keyframe segment `n` starts with, as a fragment of that one sample (§44). A format that
    /// can find the frame without reading the segment says so; the others build the segment's video.
    fn keyframe<'a>(&'a self, n: usize) -> BoxFuture<'a, Result<Fragment, StreamError>> {
        Box::pin(async move { first_video_sample(n, self.fragments(n, None).await?) })
    }
    /// The last `count` frames of audio track `audio` in segment `n`, oldest first.
    fn last_audio_frames<'a>(
        &'a self,
        n: usize,
        audio: usize,
        count: usize,
    ) -> BoxFuture<'a, Result<Vec<Bytes>, StreamError>> {
        Box::pin(async move {
            let fragments = self.fragments(n, Some(audio)).await?;
            Ok(last_audio_samples(&fragments, count))
        })
    }
    /// The file the stream reads from.
    fn source(&self) -> &Arc<dyn ReadAt>;
    /// The text tracks that convert to WebVTT (only Matroska has them yet).
    fn subtitle_tracks(&self) -> Vec<Track> {
        Vec::new()
    }
    /// Whether asking for the text of segment `n` reads nothing.
    fn subtitle_ready(&self, _n: usize) -> bool {
        true
    }
    /// Text track `track` over segment `n` as a WebVTT document.
    fn subtitle_segment<'a>(&'a self, _track: &'a Track, n: usize) -> BoxFuture<'a, Result<String, StreamError>> {
        Box::pin(std::future::ready(Err(StreamError::NoSuchSegment(n))))
    }
    /// The chapters of the file on the playlist's timeline (docs/specs/streaming.md §39).
    fn chapters(&self) -> Vec<super::chapters::Chapter> {
        Vec::new()
    }
    /// The image subtitle tracks (only Matroska has them yet).
    fn image_tracks(&self) -> Vec<Track> {
        Vec::new()
    }
    /// Image track `track` over segment `n` as cues.
    fn image_segment<'a>(
        &'a self,
        _track: &'a Track,
        n: usize,
    ) -> BoxFuture<'a, Result<Vec<super::imgsub::Cue>, StreamError>> {
        Box::pin(std::future::ready(Err(StreamError::NoSuchSegment(n))))
    }
    /// The constant a backend shifted its timeline by, in video ticks (0 when it keeps the file's own).
    fn shift_ticks(&self) -> u64 {
        0
    }
    /// Whether the video is converted to H.264 on the server (docs/specs/streaming.md §17).
    fn converted(&self) -> bool {
        false
    }
}

impl StreamBackend for MkvStream {
    fn span(&self, n: usize) -> Option<(u64, u64)> {
        MkvStream::span(self, n)
    }
    fn keyframe<'a>(&'a self, n: usize) -> BoxFuture<'a, Result<Fragment, StreamError>> {
        Box::pin(MkvStream::keyframe(self, n))
    }
    fn chapters(&self) -> Vec<super::chapters::Chapter> {
        // Chapter times are the file's own; the video's timeline is shifted like subtitles are.
        super::chapters::finish(self.index.chapters.clone(), self.duration_ms(), self.shift_ticks() / 90)
    }
    fn video(&self) -> &Track {
        MkvStream::video(self)
    }
    fn video_entry(&self) -> &Entry {
        MkvStream::video_entry(self)
    }
    fn audio(&self) -> &[AudioChoice] {
        MkvStream::audio(self)
    }
    fn segment_count(&self) -> usize {
        MkvStream::segment_count(self)
    }
    fn segment_ms(&self, n: usize) -> Option<u64> {
        MkvStream::segment_ms(self, n)
    }
    fn duration_ms(&self) -> u64 {
        MkvStream::duration_ms(self)
    }
    fn init_tracks(&self, audio: Option<usize>) -> Result<Vec<InitTrack>, StreamError> {
        MkvStream::init_tracks(self, audio)
    }
    fn fragments<'a>(&'a self, n: usize, audio: Option<usize>) -> BoxFuture<'a, Result<Vec<Fragment>, StreamError>> {
        Box::pin(MkvStream::fragments(self, n, audio))
    }
    fn source(&self) -> &Arc<dyn ReadAt> {
        MkvStream::source(self)
    }
    fn subtitle_tracks(&self) -> Vec<Track> {
        MkvStream::subtitle_tracks(self)
    }
    fn subtitle_ready(&self, n: usize) -> bool {
        MkvStream::subtitle_ready(self, n)
    }
    fn subtitle_segment<'a>(&'a self, track: &'a Track, n: usize) -> BoxFuture<'a, Result<String, StreamError>> {
        Box::pin(MkvStream::subtitle_segment(self, track, n))
    }
    fn image_tracks(&self) -> Vec<Track> {
        MkvStream::image_tracks(self)
    }
    fn image_segment<'a>(
        &'a self,
        track: &'a Track,
        n: usize,
    ) -> BoxFuture<'a, Result<Vec<super::imgsub::Cue>, StreamError>> {
        Box::pin(MkvStream::image_segment(self, track, n))
    }
    fn shift_ticks(&self) -> u64 {
        MkvStream::shift_ticks(self)
    }
}

impl StreamBackend for FlvStream {
    fn span(&self, n: usize) -> Option<(u64, u64)> {
        FlvStream::span(self, n)
    }
    fn video(&self) -> &Track {
        FlvStream::video(self)
    }
    fn video_entry(&self) -> &Entry {
        FlvStream::video_entry(self)
    }
    fn audio(&self) -> &[AudioChoice] {
        FlvStream::audio(self)
    }
    fn segment_count(&self) -> usize {
        FlvStream::segment_count(self)
    }
    fn segment_ms(&self, n: usize) -> Option<u64> {
        FlvStream::segment_ms(self, n)
    }
    fn duration_ms(&self) -> u64 {
        FlvStream::duration_ms(self)
    }
    fn init_tracks(&self, audio: Option<usize>) -> Result<Vec<InitTrack>, StreamError> {
        FlvStream::init_tracks(self, audio)
    }
    fn fragments<'a>(&'a self, n: usize, audio: Option<usize>) -> BoxFuture<'a, Result<Vec<Fragment>, StreamError>> {
        Box::pin(FlvStream::fragments(self, n, audio))
    }
    fn source(&self) -> &Arc<dyn ReadAt> {
        FlvStream::source(self)
    }
}

impl StreamBackend for AviStream {
    fn span(&self, n: usize) -> Option<(u64, u64)> {
        AviStream::span(self, n)
    }
    fn video(&self) -> &Track {
        AviStream::video(self)
    }
    fn video_entry(&self) -> &Entry {
        AviStream::video_entry(self)
    }
    fn audio(&self) -> &[AudioChoice] {
        AviStream::audio(self)
    }
    fn segment_count(&self) -> usize {
        AviStream::segment_count(self)
    }
    fn segment_ms(&self, n: usize) -> Option<u64> {
        AviStream::segment_ms(self, n)
    }
    fn duration_ms(&self) -> u64 {
        AviStream::duration_ms(self)
    }
    fn init_tracks(&self, audio: Option<usize>) -> Result<Vec<InitTrack>, StreamError> {
        AviStream::init_tracks(self, audio)
    }
    fn fragments<'a>(&'a self, n: usize, audio: Option<usize>) -> BoxFuture<'a, Result<Vec<Fragment>, StreamError>> {
        Box::pin(AviStream::fragments(self, n, audio))
    }
    fn last_audio_frames<'a>(
        &'a self,
        n: usize,
        audio: usize,
        count: usize,
    ) -> BoxFuture<'a, Result<Vec<Bytes>, StreamError>> {
        // Not through `fragments`: that would convert the video of a whole segment for a few frames.
        Box::pin(async move { Ok(last_audio_samples(&self.fragments_with(n, Some(audio), false).await?, count)) })
    }
    fn source(&self) -> &Arc<dyn ReadAt> {
        AviStream::source(self)
    }
    fn shift_ticks(&self) -> u64 {
        AviStream::shift_ticks(self)
    }
    fn converted(&self) -> bool {
        AviStream::converted(self)
    }
}

impl StreamBackend for Mp4Stream {
    fn span(&self, n: usize) -> Option<(u64, u64)> {
        Mp4Stream::span(self, n)
    }
    fn keyframe<'a>(&'a self, n: usize) -> BoxFuture<'a, Result<Fragment, StreamError>> {
        Box::pin(Mp4Stream::keyframe(self, n))
    }
    fn chapters(&self) -> Vec<super::chapters::Chapter> {
        super::chapters::finish(self.file().chapters.clone(), Mp4Stream::duration_ms(self), 0)
    }
    fn video(&self) -> &Track {
        Mp4Stream::video(self)
    }
    fn video_entry(&self) -> &Entry {
        Mp4Stream::video_entry(self)
    }
    fn audio(&self) -> &[AudioChoice] {
        Mp4Stream::audio(self)
    }
    fn segment_count(&self) -> usize {
        Mp4Stream::segment_count(self)
    }
    fn segment_ms(&self, n: usize) -> Option<u64> {
        Mp4Stream::segment_ms(self, n)
    }
    fn duration_ms(&self) -> u64 {
        Mp4Stream::duration_ms(self)
    }
    fn init_tracks(&self, audio: Option<usize>) -> Result<Vec<InitTrack>, StreamError> {
        Mp4Stream::init_tracks(self, audio)
    }
    fn fragments<'a>(&'a self, n: usize, audio: Option<usize>) -> BoxFuture<'a, Result<Vec<Fragment>, StreamError>> {
        Box::pin(Mp4Stream::fragments(self, n, audio))
    }
    fn source(&self) -> &Arc<dyn ReadAt> {
        Mp4Stream::source(self)
    }
}

/// A playable file of any supported format: the format is recognised from the first bytes and
/// everything else (sessions, playlists, the player) goes through this type.
/// How a file is opened.
#[derive(Debug, Clone, Copy)]
pub struct OpenOptions {
    /// Play MPEG-4 part 2 (XviD, DivX) video by converting it to H.264 (docs/specs/streaming.md §17).
    pub convert_video: bool,
}

impl Default for OpenOptions {
    fn default() -> Self {
        OpenOptions { convert_video: true }
    }
}

/// How many segments' last frames are kept for the overlap of the next one.
const TAILS: usize = 8;

/// The last frames of one segment of a source track, by (track, segment).
type Tail = ((usize, usize), Vec<Bytes>);

/// A track the browser gets converted (docs/specs/streaming.md §21, §23).
#[derive(Debug, Clone, Copy)]
struct Converted {
    /// Its source among the backend's tracks.
    source: usize,
    target: Target,
}

pub struct Stream {
    inner: Box<dyn StreamBackend>,
    /// The backend's tracks, then a converted copy of each AC-3 and MP3 track.
    audio: Vec<AudioChoice>,
    converted: Vec<Option<Converted>>,
    /// The last frames of recent segments, by source track and segment: sequential playing then
    /// reads no earlier segment again.
    tails: Mutex<VecDeque<Tail>>,
    /// What the conversion of sound has made of its frames so far.
    stats: Arc<audioconv::Stats>,
}

impl Stream {
    pub fn new(backend: impl StreamBackend + 'static) -> Self {
        let mut audio = backend.audio().to_vec();
        let mut converted = vec![None; audio.len()];
        for (source, choice) in backend.audio().iter().enumerate() {
            let Some(target) = audioconv::target(choice) else { continue };
            let Ok(entry) = audioconv::entry(&target) else { continue };
            // The copy has the channels and rate it is converted to, which may not be the container's (E-AC-3's
            // half rates and 7.1, DTS-HD 7.1 played as its core).
            let mut track = choice.track.clone();
            if let Some(a) = track.audio.as_mut() {
                a.channels = u32::try_from(target.channels).unwrap_or(a.channels);
                a.sample_rate = f64::from(target.rate);
            }
            audio.push(AudioChoice { track, entry });
            converted.push(Some(Converted { source, target }));
        }
        Stream { inner: Box::new(backend), audio, converted, tails: Mutex::new(VecDeque::new()), stats: Arc::default() }
    }

    /// Sniffs the first bytes and opens the backend for the format.
    pub async fn open(src: Arc<dyn ReadAt>) -> Result<Self, StreamError> {
        Self::open_with(src, &OpenOptions::default()).await
    }

    pub async fn open_with(src: Arc<dyn ReadAt>, opts: &OpenOptions) -> Result<Self, StreamError> {
        let mut head = [0u8; 16];
        let n = src.read_at(0, &mut head).await.map_err(|e| StreamError::Mkv(MkvError::Read(e)))?;
        let head = head.get(..n).unwrap_or_default();
        if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
            return Ok(Stream::new(MkvStream::open(src).await?));
        }
        // Other formats are added below, one block each (docs/specs/streaming.md §15.1).

        // [ts]
        let mut probe = vec![0u8; 1100];
        let n = src.read_at(0, &mut probe).await.map_err(|e| StreamError::Mkv(MkvError::Read(e)))?;
        if n >= 600 && super::ts::detect(probe.get(..n).unwrap_or_default()).is_some() {
            return Ok(Stream::new(super::tsstream::TsStream::open(src).await?));
        }

        // [avi]
        if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"AVI ") {
            return Ok(Stream::new(AviStream::open_with(src, opts).await?));
        }

        // [flv]
        if head.starts_with(b"FLV\x01") {
            return Ok(Stream::new(FlvStream::open(src).await?));
        }

        // Anything else is tried as MP4/MOV, which refuses what it is not.
        Ok(Stream::new(Mp4Stream::open(src).await?))
    }

    pub fn video(&self) -> &Track {
        self.inner.video()
    }

    pub fn video_entry(&self) -> &Entry {
        self.inner.video_entry()
    }

    /// The tracks the player can choose, the converted ones last.
    pub fn audio(&self) -> &[AudioChoice] {
        &self.audio
    }

    /// The track that audio track `audio` is a converted copy of.
    pub fn converted_from(&self, audio: usize) -> Option<usize> {
        self.converted.get(audio).copied().flatten().map(|c| c.source)
    }

    pub fn segment_count(&self) -> usize {
        self.inner.segment_count()
    }

    /// Duration of segment `n` in milliseconds.
    pub fn segment_ms(&self, n: usize) -> Option<u64> {
        self.inner.segment_ms(n)
    }

    pub fn duration_ms(&self) -> u64 {
        self.inner.duration_ms()
    }

    pub fn init_segment(&self, audio: Option<usize>) -> Result<Vec<u8>, StreamError> {
        let Some((source, _)) = self.split_audio(audio)? else {
            return Ok(fmp4::init_segment(&self.inner.init_tracks(audio)?)?);
        };
        let mut tracks = self.inner.init_tracks(Some(source))?;
        let track = tracks.iter_mut().find(|t| matches!(t.handler, Handler::Audio));
        if let (Some(track), Some(choice)) = (track, audio.and_then(|i| self.audio.get(i))) {
            track.sample_entry = choice.entry.sample_entry.clone();
        }
        Ok(fmp4::init_segment(&tracks)?)
    }

    /// For a converted track, its source and what to convert it to.
    fn split_audio(&self, audio: Option<usize>) -> Result<Option<(usize, Target)>, StreamError> {
        let Some(i) = audio else { return Ok(None) };
        let c = self.converted.get(i).ok_or(StreamError::NoSuchAudio(i))?;
        Ok(c.map(|c| (c.source, c.target)))
    }

    fn tails(&self) -> MutexGuard<'_, VecDeque<Tail>> {
        self.tails.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn remember_tail(&self, source: usize, n: usize, frames: Vec<Bytes>) {
        let mut tails = self.tails();
        tails.retain(|(key, _)| *key != (source, n));
        tails.push_back(((source, n), frames));
        while tails.len() > TAILS {
            tails.pop_front();
        }
    }

    /// The last frames before segment `n`, oldest first. Reading them can fail on a gap; what a
    /// decoder takes from them is then left out.
    async fn tail_before(&self, source: usize, n: usize) -> Vec<Bytes> {
        let Some(before) = n.checked_sub(1) else { return Vec::new() };
        let known = self.tails().iter().find(|(key, _)| *key == (source, before)).map(|(_, frames)| frames.clone());
        match known {
            Some(frames) => frames,
            None => self.inner.last_audio_frames(before, source, audioconv::LEAD_FRAMES).await.unwrap_or_default(),
        }
    }

    /// Where in the file the bytes of segment `n` are, as (offset, length), if that is known.
    pub fn span(&self, n: usize) -> Option<(u64, u64)> {
        self.inner.span(n)
    }

    /// Brings the bytes of segments `from..=to` closer ([`ReadAt::warm`]).
    pub async fn warm(&self, from: usize, to: usize) {
        let (Some((start, _)), Some((off, len))) = (self.span(from), self.span(to)) else { return };
        let end = off.saturating_add(len);
        self.inner.source().warm(start, end.saturating_sub(start)).await;
    }

    pub async fn segment(&self, n: usize, audio: Option<usize>) -> Result<Vec<u8>, StreamError> {
        // The whole segment is asked for at once; the backends read it piece by piece.
        while_warming(Box::pin(self.warm(n, n)), self.build(n, audio)).await
    }

    async fn build(&self, n: usize, audio: Option<usize>) -> Result<Vec<u8>, StreamError> {
        let Some((source, target)) = self.split_audio(audio)? else {
            return media_segment(n, &self.inner.fragments(n, audio).await?);
        };
        // After a seek the frames before the segment have to be read too: beside it, not after it.
        let (fragments, tail) = tokio::join!(self.inner.fragments(n, Some(source)), self.tail_before(source, n));
        let mut fragments = fragments?;
        let last = last_audio_samples(&fragments, audioconv::LEAD_FRAMES);
        if !last.is_empty() {
            self.remember_tail(source, n, last);
        }
        if let Some(at) = fragments.iter().position(|f| f.track_id == AUDIO_TRACK_ID) {
            let fragment = fragments.swap_remove(at);
            fragments.push(audioconv::convert(fragment, tail, target, Arc::clone(&self.stats)).await?);
            fragments.sort_by_key(|f| f.track_id);
        }
        media_segment(n, &fragments)
    }

    /// Whether a seek preview can be had (§44): not when the server converts the video, where one
    /// picture costs the conversion of its whole segment.
    pub fn previews(&self) -> bool {
        !self.inner.converted()
    }

    /// The keyframe segment `n` starts with as a media segment of that one sample, video only: what
    /// a seek preview decodes after the video-only init segment (§44).
    pub async fn preview(&self, n: usize) -> Result<Vec<u8>, StreamError> {
        if !self.previews() {
            return Err(StreamError::NoSuchSegment(n));
        }
        media_segment(n, &[self.inner.keyframe(n).await?])
    }

    /// How many frames of converted sound have been made, and how many of them are silence for a missing DTS table or
    /// for any other reason (docs/specs/streaming.md §26).
    pub fn conversion_stats(&self) -> (u64, u64, u64) {
        self.stats.snapshot()
    }

    pub fn subtitle_tracks(&self) -> Vec<Track> {
        self.inner.subtitle_tracks()
    }

    pub fn subtitle_ready(&self, n: usize) -> bool {
        self.inner.subtitle_ready(n)
    }

    pub async fn subtitle_segment(&self, track: &Track, n: usize) -> Result<String, StreamError> {
        self.inner.subtitle_segment(track, n).await
    }

    pub fn image_tracks(&self) -> Vec<Track> {
        self.inner.image_tracks()
    }

    /// The chapters of the file (§39), on the playlist's timeline.
    pub fn chapters(&self) -> Vec<super::chapters::Chapter> {
        self.inner.chapters()
    }

    pub async fn image_segment(&self, track: &Track, n: usize) -> Result<Vec<super::imgsub::Cue>, StreamError> {
        self.inner.image_segment(track, n).await
    }

    pub fn shift_ticks(&self) -> u64 {
        self.inner.shift_ticks()
    }

    /// Whether the video is converted to H.264 on the server (docs/specs/streaming.md §17).
    pub fn converted(&self) -> bool {
        self.inner.converted()
    }
}

fn ms_to_units(index: &MkvIndex, ms: u64) -> u64 {
    let ns = u128::from(ms) * 1_000_000;
    u64::try_from(ns.checked_div(u128::from(index.timecode_scale)).unwrap_or(0)).unwrap_or(u64::MAX)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use crate::remux::fixtures::{AV1, H264, HEVC};
    use crate::remux::fmp4::tests::{boxes, find};
    use crate::vfs::read::MemFile;

    const CSV: [(&str, &str, &str); 3] = [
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

    /// (pts ms, size, keyframe) in file order from ffprobe.
    fn oracle(csv: &str) -> Vec<(i64, usize, bool)> {
        csv.lines()
            .map(|l| {
                let f: Vec<&str> = l.split(',').collect();
                (f[0].parse().unwrap(), f[3].parse().unwrap(), f[4].starts_with('K'))
            })
            .collect()
    }

    #[derive(Debug)]
    struct Sam {
        duration: u32,
        flags: u32,
        cto: i32,
        data: Vec<u8>,
    }

    #[derive(Debug)]
    struct Traf {
        id: u32,
        base: u64,
        samples: Vec<Sam>,
    }

    /// Reads a media segment back with a parser that shares no code with the writer.
    fn parse_segment(seg: &[u8]) -> Vec<Traf> {
        let top = boxes(seg);
        let moof = top[0].1;
        let mut out = Vec::new();
        for (name, traf) in boxes(moof) {
            if &name != b"traf" {
                continue;
            }
            let tfhd = find(traf, &[b"tfhd"]);
            let id = u32::from_be_bytes(tfhd[4..8].try_into().unwrap());
            let base = u64::from_be_bytes(find(traf, &[b"tfdt"])[4..12].try_into().unwrap());
            let trun = find(traf, &[b"trun"]);
            let count = u32::from_be_bytes(trun[4..8].try_into().unwrap()) as usize;
            let mut at = u32::from_be_bytes(trun[8..12].try_into().unwrap()) as usize; // from the moof start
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

    /// The stream of `bytes`, opened whole, in which `range` then reads as a gap does: zeros.
    async fn with_gap(bytes: &[u8], range: std::ops::Range<u64>) -> MkvStream {
        let mut s = mkv_stream(bytes).await;
        let mut bad = bytes.to_vec();
        bad[range.start as usize..range.end as usize].fill(0);
        s.src = Arc::new(MemFile(bad));
        s
    }

    /// The clusters of `s` from `from` on.
    async fn clusters(s: &MkvStream, from: u64) -> Vec<u64> {
        let mut out = vec![from];
        loop {
            let (_, after) = mkv::read_cluster(s.src.as_ref(), *out.last().unwrap()).await.unwrap();
            match mkv::next_cluster_pos(s.src.as_ref(), &s.index, after).await.unwrap() {
                Some(pos) => out.push(pos),
                None => return out,
            }
        }
    }

    async fn mkv_stream(bytes: &[u8]) -> MkvStream {
        MkvStream::open(Arc::new(MemFile(bytes.to_vec()))).await.unwrap()
    }

    #[tokio::test]
    async fn a_gap_over_a_segments_first_cluster_does_not_stop_the_film() {
        for (name, bytes) in [("h264", H264), ("hevc", HEVC), ("av1", AV1)] {
            let whole = mkv_stream(bytes).await;
            let at = whole.plan[1].cluster_pos;
            let end = whole.index.segment_end;
            // The lost cluster may hold the last frames of the segment before, too.
            let mut before = 0;
            for pos in clusters(&whole, whole.plan[0].cluster_pos).await.into_iter().filter(|pos| *pos < at) {
                let (cluster, _) = mkv::read_cluster(whole.src.as_ref(), pos).await.unwrap();
                before += parse_cluster(&cluster, &[whole.rule(&whole.video)]).unwrap().len();
            }
            // The header alone; the timecode behind a header that still reads; everything to the end.
            for gap in [at..at + 12, at + 5..at + 40, at..end] {
                let s = with_gap(bytes, gap.clone()).await;
                let mut want = whole.collect(0, None).await.unwrap().video;
                want.truncate(before);
                let got = s.collect(0, None).await.unwrap().video;
                assert!(!got.is_empty() && got == want, "{name} {gap:?}: {} of {}", got.len(), want.len());
                let second = s.collect(1, None).await.unwrap();
                let times: Vec<i64> = second.video.iter().map(|f| f.time).collect();
                assert!(second.video.first().is_none_or(|f| f.keyframe), "{name} {gap:?}: {times:?}");
                assert!(times.iter().all(|t| *t > whole.plan[1].start as i64), "{name} {gap:?}: {times:?}");
                let seg = parse_segment(&s.segment(1, Some(0)).await.unwrap());
                assert!(seg.iter().all(|t| !t.samples.is_empty()), "{name} {gap:?}: no empty fragment");
            }
        }
    }

    #[tokio::test]
    async fn a_segment_whose_keyframe_is_in_a_gap_starts_at_its_next_one() {
        let whole = mkv_stream(H264).await;
        let all = whole.collect(0, None).await.unwrap().video;
        let positions = clusters(&whole, whole.plan[0].cluster_pos).await;
        assert!(positions.len() > 2, "{positions:?}");
        let s = with_gap(H264, positions[0]..positions[0] + 12).await;
        let got = s.collect(0, None).await.unwrap().video;
        assert!(!got.is_empty() && got[0].keyframe && got.len() < all.len(), "{} of {}", got.len(), all.len());
        assert_eq!(got, all[all.len() - got.len()..], "the rest of the segment as it was");
    }

    #[tokio::test]
    async fn the_plan_and_the_audio_choices() {
        let s = stream(H264).await;
        assert_eq!(s.segment_count(), 2, "6 s of film in segments of at least 4 s");
        assert_eq!(s.audio().len(), 3, "the two tracks and the AC-3 converted");
        assert_eq!((s.audio()[0].track.codec_id.as_str(), s.audio()[1].track.codec_id.as_str()), ("A_AAC", "A_AC3"));
        assert_eq!(s.video_entry().codec_string, "avc1.64000c");
        assert!(s.segment_ms(0).unwrap() >= 4_000);
        let total = s.duration_ms();
        assert!((5_000..=6_500).contains(&total), "{total}");
        assert!(s.shift_ticks() > 0, "this file has B-frames");
        assert!(matches!(s.segment(9, None).await, Err(StreamError::NoSuchSegment(9))));
        assert!(matches!(s.segment(0, Some(5)).await, Err(StreamError::NoSuchAudio(5))));
        assert!(s.init_segment(Some(0)).is_ok());
    }

    #[tokio::test]
    async fn video_samples_equal_ffprobes_packets_with_gapless_decode_times() {
        for ((name, vcsv, _), bytes) in CSV.iter().zip([H264, HEVC, AV1]) {
            let s = stream(bytes).await;
            let want = oracle(vcsv);
            let shift = s.shift_ticks() as i64;
            let mut got: Vec<(i64, usize, bool)> = Vec::new();
            let mut prev_end: Option<u64> = None;
            for n in 0..s.segment_count() {
                let seg = s.segment(n, None).await.unwrap();
                let tr = parse_segment(&seg);
                assert_eq!(tr.len(), 1, "video only");
                let v = &tr[0];
                assert_eq!(v.id, 1);
                assert_ne!(v.samples[0].flags & 0x0200_0000, 0, "{name} segment {n} starts with a keyframe");
                if let Some(end) = prev_end {
                    let gap = v.base as i64 - end as i64;
                    assert!(
                        gap.abs() <= 90,
                        "{name}: decode time jumps by {gap} ticks between segments {} and {n}",
                        n - 1
                    );
                }
                let mut dts = v.base as i64;
                for sm in &v.samples {
                    assert!(sm.cto >= 0, "{name}: negative composition offset {}", sm.cto);
                    got.push(((dts + sm.cto as i64 - shift) / 90, sm.data.len(), sm.flags & 0x0200_0000 != 0));
                    dts += sm.duration as i64;
                }
                prev_end = Some(dts as u64);
            }
            // Presentation time is the file's own, plus the constant shift; sizes and keyframes agree.
            assert_eq!(got.len(), want.len(), "{name}: sample count");
            for (i, (g, w)) in got.iter().zip(&want).enumerate() {
                assert_eq!(g.1, w.1, "{name} sample {i} size");
                assert_eq!(g.2, w.2, "{name} sample {i} keyframe");
                assert_eq!(g.0, w.0, "{name} sample {i} presentation time");
            }
        }
    }

    #[tokio::test]
    async fn audio_is_contiguous_and_complete_in_every_variant() {
        for ((name, _, acsv), bytes) in CSV.iter().zip([H264, HEVC, AV1]) {
            let s = stream(bytes).await;
            let want = oracle(acsv);
            let mut sizes = Vec::new();
            let mut prev_end: Option<u64> = None;
            for n in 0..s.segment_count() {
                let tr = parse_segment(&s.segment(n, Some(0)).await.unwrap());
                assert_eq!(tr.len(), 2, "video + audio");
                let a = tr.iter().find(|t| t.id == 2).unwrap();
                if let Some(end) = prev_end {
                    let gap = a.base as i64 - end as i64;
                    let rate = s.audio()[0].entry.timescale as i64;
                    assert!(gap.abs() <= rate / 100, "{name}: audio decode time jumps by {gap} ticks at segment {n}");
                }
                let mut t = a.base;
                for sm in &a.samples {
                    assert_eq!((sm.flags, sm.cto), (0x0200_0000, 0));
                    sizes.push(sm.data.len());
                    t += sm.duration as u64;
                }
                prev_end = Some(t);
            }
            assert_eq!(
                sizes,
                want.iter().map(|w| w.1).collect::<Vec<_>>(),
                "{name}: every audio frame, once, in order"
            );
        }
    }

    #[tokio::test]
    async fn audio_durations_are_exact_where_the_codec_fixes_them() {
        for (name, bytes, audio, want) in [
            ("aac", H264, 0usize, Some(1024u32)),
            ("ac3", H264, 1, Some(1536)),
            ("opus", HEVC, 0, Some(960)),
            ("flac", AV1, 0, None),
        ] {
            let s = stream(bytes).await;
            let rate = s.audio()[audio].entry.timescale as i64;
            let mut prev_end: Option<i64> = None;
            for n in 0..s.segment_count() {
                let tr = parse_segment(&s.segment(n, Some(audio)).await.unwrap());
                let a = tr.iter().find(|t| t.id == 2).unwrap();
                if let Some(w) = want {
                    assert!(
                        a.samples.iter().all(|sm| sm.duration == w),
                        "{name}: every frame lasts exactly {w} samples"
                    );
                    if let Some(end) = prev_end {
                        let gap = a.base as i64 - end;
                        // Anchored to millisecond timestamps: within about a millisecond of seamless.
                        assert!(gap.abs() <= rate / 500, "{name}: {gap} ticks between segments");
                    }
                }
                prev_end = Some(a.base as i64 + a.samples.iter().map(|sm| i64::from(sm.duration)).sum::<i64>());
            }
        }
    }

    #[tokio::test]
    async fn the_second_audio_track_is_selectable() {
        let s = stream(H264).await;
        let tr = parse_segment(&s.segment(0, Some(1)).await.unwrap());
        let a = tr.iter().find(|t| t.id == 2).unwrap();
        assert_eq!(&a.samples[0].data[..2], &[0x0B, 0x77], "AC-3 sync word");
    }

    #[tokio::test]
    async fn segments_are_deterministic_and_independent_of_order() {
        let s = stream(HEVC).await;
        let a1 = s.segment(1, Some(0)).await.unwrap();
        let a0 = s.segment(0, Some(0)).await.unwrap();
        assert_eq!(s.segment(1, Some(0)).await.unwrap(), a1, "asked again, or after another segment");
        assert_eq!(s.segment(0, Some(0)).await.unwrap(), a0);
    }

    /// Writes `init + every segment` of each fixture as an MP4 file for the ffmpeg cross-check:
    /// `STREAM_DUMP_DIR=/out cargo test --lib dump_for_ffmpeg -- --ignored`.
    #[tokio::test]
    #[ignore = "writes files for the ffmpeg cross-check"]
    async fn dump_for_ffmpeg() {
        let dir = std::path::PathBuf::from(std::env::var("STREAM_DUMP_DIR").unwrap());
        for (name, bytes, audio) in [
            ("h264_aac", H264, 0usize),
            ("h264_ac3", H264, 1),
            ("h264_flac", H264, 2),
            ("hevc_opus", HEVC, 0),
            ("av1_flac", AV1, 0),
            ("av1_ac3_flac", include_bytes!("../../tests/fixtures/mkv/av1_ac3.mkv"), 1),
        ] {
            let s = stream(bytes).await;
            let mut out = s.init_segment(Some(audio)).unwrap();
            for n in 0..s.segment_count() {
                out.extend(s.segment(n, Some(audio)).await.unwrap());
            }
            std::fs::write(dir.join(format!("{name}.mp4")), out).unwrap();
        }
    }

    /// The seek preview (§44): the keyframe a segment starts with and nothing else, shown at the
    /// moment it has in the film.
    #[tokio::test]
    async fn a_preview_is_the_first_picture_of_its_segment_in_every_container() {
        use crate::remux::fixtures::{AVI_H264_MP3, FLV_H264_AAC, MP4_AV1, MP4_H264_FS, MP4_HEVC};
        for (name, bytes) in [
            ("mkv h264", H264),
            ("mkv hevc", HEVC),
            ("mkv av1", AV1),
            ("mp4 h264", MP4_H264_FS),
            ("mp4 hevc", MP4_HEVC),
            ("mp4 av1", MP4_AV1),
            ("avi", AVI_H264_MP3),
            ("flv", FLV_H264_AAC),
        ] {
            let s = stream(bytes).await;
            assert!(s.previews(), "{name}");
            for n in 0..s.segment_count() {
                let whole = parse_segment(&s.segment(n, None).await.unwrap());
                let one = parse_segment(&s.preview(n).await.unwrap());
                assert_eq!(one.len(), 1, "{name} {n}: video only");
                assert_eq!((one[0].id, one[0].samples.len()), (1, 1), "{name} {n}: one sample");
                let (w, o) = (&whole[0].samples[0], &one[0].samples[0]);
                assert_eq!(o.data, w.data, "{name} {n}: the segment's first frame");
                assert_eq!(o.flags, w.flags, "{name} {n}: a keyframe");
                assert_eq!(
                    one[0].base as i64 + i64::from(o.cto),
                    whole[0].base as i64 + i64::from(w.cto),
                    "{name} {n}: shown when the film shows it"
                );
            }
            assert!(s.preview(s.segment_count()).await.is_err(), "{name}: past the end");
        }
    }

    #[tokio::test]
    async fn a_preview_reads_its_picture_and_not_its_segment() {
        use crate::remux::fixtures::MP4_H264_FS;
        let file = Arc::new(Counted(MemFile(MP4_H264_FS.to_vec()), Default::default()));
        let s = Stream::open(Arc::clone(&file) as Arc<dyn ReadAt>).await.unwrap();
        let read = || file.1.load(std::sync::atomic::Ordering::Relaxed);
        let n = s.segment_count() - 1;
        let before = read();
        let one = parse_segment(&s.preview(n).await.unwrap());
        assert_eq!(read() - before, one[0].samples[0].data.len() as u64, "MP4: the sample and no byte more");

        let (mkv, _, mkv_read) = counted().await;
        let n = mkv.segment_count() - 1;
        let key = mkv.keyframe(n).await.unwrap();
        let for_key = mkv_read();
        mkv.fragments(n, None).await.unwrap();
        assert!(for_key > 0 && for_key <= mkv_read() - for_key, "Matroska: no more than the segment costs");
        assert_eq!(key.samples.len(), 1);
    }

    #[tokio::test]
    async fn video_the_server_converts_has_no_previews() {
        use crate::remux::fixtures::AVI_XVID_MP3;
        let s = stream(AVI_XVID_MP3).await;
        assert!(s.converted() && !s.previews());
        assert!(matches!(s.preview(0).await, Err(StreamError::NoSuchSegment(0))));
    }

    #[tokio::test]
    async fn ac3_tracks_get_a_converted_copy_in_every_container() {
        use crate::remux::fixtures::{AVI_H264_AAC_AC3, MP4_H264_END};
        for bytes in [H264, MP4_H264_END, AVI_H264_AAC_AC3] {
            let s = Stream::open(Arc::new(MemFile(bytes.to_vec()))).await.unwrap();
            let last = s.audio().len() - 1;
            let source = s.converted_from(last).expect("a converted track");
            assert_eq!(s.audio()[source].entry.codec_string, "ac-3");
            assert_eq!(s.audio()[last].entry.codec_string, "flac");
            assert_eq!(s.audio()[last].track.language, s.audio()[source].track.language);
            assert_eq!(s.converted_from(0), None);
            let init = s.init_segment(Some(last)).unwrap();
            assert!(init.windows(4).any(|w| w == b"fLaC") && init.windows(4).any(|w| w == b"dfLa"));
            assert!(!init.windows(4).any(|w| w == b"ac-3"));

            // The same bytes however the viewer gets there: a seek has the overlap too.
            let count = s.segment_count();
            let mut forward = Vec::new();
            for n in 0..count {
                forward.push(s.segment(n, Some(last)).await.unwrap());
            }
            let seeking = Stream::open(Arc::new(MemFile(bytes.to_vec()))).await.unwrap();
            for n in (0..count).rev() {
                assert!(seeking.segment(n, Some(last)).await.unwrap() == forward[n], "segment {n}");
            }
            assert!(forward.iter().any(|seg| seg.windows(2).any(|w| w == [0xFF, 0xF8])), "FLAC frames");
        }
    }

    /// Dolby Digital Plus gets its FLAC copy like AC-3 (docs/specs/streaming.md §34): MKV, MP4 and
    /// MPEG-TS, the same bytes forward and seeking, one FLAC frame of 1536 samples for each syncframe.
    #[tokio::test]
    async fn eac3_tracks_get_a_converted_copy_in_every_container() {
        use crate::remux::fixtures::MP4_HEVC;
        const MKV: &[u8] = include_bytes!("../../tests/fixtures/mkv/av1_eac3.mkv");
        const TS: &[u8] = include_bytes!("../../tests/fixtures/ts/h264_aac_eac3.ts");
        for (name, bytes) in [("mkv", MKV), ("mp4", MP4_HEVC), ("ts", TS)] {
            let s = Stream::open(Arc::new(MemFile(bytes.to_vec()))).await.unwrap();
            let last = s.audio().len() - 1;
            let source = s.converted_from(last).unwrap_or_else(|| panic!("{name}: a converted track"));
            assert_eq!(s.audio()[source].entry.codec_string, "ec-3", "{name}");
            assert_eq!(s.audio()[last].entry.codec_string, "flac", "{name}");
            let init = s.init_segment(Some(last)).unwrap();
            assert!(init.windows(4).any(|w| w == b"fLaC") && init.windows(4).any(|w| w == b"dfLa"), "{name}");
            assert!(!init.windows(4).any(|w| w == b"ec-3"), "{name}");

            let count = s.segment_count();
            let mut forward = Vec::new();
            for n in 0..count {
                forward.push(s.segment(n, Some(last)).await.unwrap());
            }
            let seeking = Stream::open(Arc::new(MemFile(bytes.to_vec()))).await.unwrap();
            for n in (0..count).rev() {
                assert!(seeking.segment(n, Some(last)).await.unwrap() == forward[n], "{name}: segment {n}");
            }
            assert!(forward.iter().any(|seg| seg.windows(2).any(|w| w == [0xFF, 0xF8])), "{name}: FLAC frames");
        }
    }

    /// DTS gets its FLAC copy (docs/specs/streaming.md §26): MKV (`A_DTS`), MP4 (`mp4a` with object type 0xA9),
    /// MPEG-TS (stream type 0x06 or 0x82) and AVI (tag 0x2001), the same bytes forward and seeking, one FLAC
    /// frame of 512 samples for each core frame, none of them silent for a missing table or damage.
    #[tokio::test]
    async fn dts_tracks_get_a_converted_copy_in_every_container() {
        const MKV: &[u8] = include_bytes!("../../tests/fixtures/mkv/av1_dts.mkv");
        const MP4: &[u8] = include_bytes!("../../tests/fixtures/mp4/h264_dts.mp4");
        const TS: &[u8] = include_bytes!("../../tests/fixtures/ts/h264_dts.ts");
        const AVI: &[u8] = include_bytes!("../../tests/fixtures/avi/h264_dts.avi");
        for (name, bytes) in [("mkv", MKV), ("mp4", MP4), ("ts", TS), ("avi", AVI)] {
            let s = Stream::open(Arc::new(MemFile(bytes.to_vec()))).await.unwrap();
            let last = s.audio().len().checked_sub(1).unwrap_or_else(|| panic!("{name}: no audio track"));
            let source = s.converted_from(last).unwrap_or_else(|| panic!("{name}: a converted track"));
            assert!(s.audio()[source].entry.codec_string.starts_with("dts"), "{name}");
            assert_eq!(s.audio()[last].entry.codec_string, "flac", "{name}");
            assert_eq!(s.audio()[last].track.audio.as_ref().map(|a| (a.channels, a.sample_rate)), Some((6, 48_000.0)));
            let init = s.init_segment(Some(last)).unwrap();
            assert!(init.windows(4).any(|w| w == b"fLaC") && init.windows(4).any(|w| w == b"dfLa"), "{name}");

            let count = s.segment_count();
            let mut forward = Vec::new();
            for n in 0..count {
                forward.push(s.segment(n, Some(last)).await.unwrap());
            }
            let seeking = Stream::open(Arc::new(MemFile(bytes.to_vec()))).await.unwrap();
            for n in (0..count).rev() {
                assert!(seeking.segment(n, Some(last)).await.unwrap() == forward[n], "{name}: segment {n}");
            }
            assert!(forward.iter().any(|seg| seg.windows(2).any(|w| w == [0xFF, 0xF8])), "{name}: FLAC frames");
            let (sound, missing_table, other) = s.conversion_stats();
            assert!(
                sound > 150 && missing_table == 0,
                "{name}: {sound} frames with sound, {missing_table} without a table"
            );
            // AVI chunks and TS packets can cut a frame at a segment's end: a few are lost, none is torn.
            assert!(other <= 2, "{name}: {other} silent frames");
        }
    }

    /// Rewrites every E-AC-3 frame in `bytes` (found by sync word, size and CRC) with `rewrite`.
    fn rewrite_eac3_frames(bytes: &mut [u8], mut rewrite: impl FnMut(&mut [u8])) -> usize {
        let (mut at, mut count) = (0, 0);
        while at + 8 < bytes.len() {
            let whole = (bytes[at] == 0x0B && bytes[at + 1] == 0x77)
                .then(|| crate::codec::eac3::parse_header(&bytes[at..]).ok())
                .flatten()
                .map(|h| at + h.frame_bytes)
                .filter(|end| *end <= bytes.len() && crate::codec::ac3::crc16(&bytes[at + 2..*end]) == 0);
            if let Some(end) = whole {
                rewrite(&mut bytes[at..end]);
                count += 1;
                at = end;
            } else {
                at += 1;
            }
        }
        count
    }

    /// A half-rate E-AC-3 track (fscod2: 24 kHz here) gets its converted copy at the half rate even though
    /// the container (Matroska, which says 48 kHz) and the `dec3` box cannot name it (docs/specs/streaming.md
    /// §34.1). The file is the AV1 + E-AC-3 fixture with its audio frames rewritten as 24 kHz frames: same
    /// bits, same bit allocation, and the same samples as the 48 kHz reading (checked in audioconv).
    #[tokio::test]
    async fn a_half_rate_eac3_track_gets_a_converted_copy_at_the_half_rate() {
        let mut bytes = include_bytes!("../../tests/fixtures/mkv/av1_eac3.mkv").to_vec();
        let frames = rewrite_eac3_frames(&mut bytes, crate::codec::eac3::testgen::make_half_rate);
        assert!(frames > 150, "{frames} frames rewritten");
        let s = Stream::open(Arc::new(MemFile(bytes.clone()))).await.unwrap();
        let last = s.audio().len() - 1;
        let source = s.converted_from(last).expect("a converted track for a half-rate track");
        assert_eq!(s.audio()[source].entry.codec_string, "ec-3");
        let info = s.audio()[last].track.audio.as_ref().unwrap();
        assert_eq!((info.channels, info.sample_rate), (6, 24_000.0));
        let init = s.init_segment(Some(last)).unwrap();
        let streaminfo = crate::codec::flac::stream_info(24_000, 6, 1536);
        assert!(init.windows(34).any(|w| w == streaminfo), "the FLAC header says 24 kHz, six channels");
        for n in 0..s.segment_count() {
            assert!(s.segment(n, Some(last)).await.is_ok());
        }
        let (sound, missing_table, other) = s.conversion_stats();
        assert!(sound > 150 && missing_table == 0 && other == 0, "{sound} sound, {other} silent");
    }

    /// A 7.1 E-AC-3 track (each Matroska block holds substream 0 and a dependent substream with the sides and the
    /// back pair) gets an eight-channel FLAC copy (docs/specs/streaming.md §34.2); the file was muxed by ffmpeg
    /// from generated frames (`tests/fixtures/mkv/README`).
    #[tokio::test]
    async fn a_71_eac3_track_gets_an_eight_channel_copy() {
        let bytes = include_bytes!("../../tests/fixtures/mkv/av1_eac3_71.mkv").to_vec();
        let s = Stream::open(Arc::new(MemFile(bytes))).await.unwrap();
        let last = s.audio().len() - 1;
        let source = s.converted_from(last).expect("a converted track");
        assert_eq!(s.audio()[source].entry.codec_string, "ec-3");
        let info = s.audio()[last].track.audio.as_ref().unwrap();
        assert_eq!((info.channels, info.sample_rate), (8, 48_000.0));
        let init = s.init_segment(Some(last)).unwrap();
        let streaminfo = crate::codec::flac::stream_info(48_000, 8, 1536);
        assert!(init.windows(34).any(|w| w == streaminfo), "the FLAC header says eight channels");
        for n in 0..s.segment_count() {
            assert!(s.segment(n, Some(last)).await.is_ok());
        }
        let (sound, missing_table, other) = s.conversion_stats();
        assert!(sound >= 12 && missing_table == 0 && other == 0, "{sound} sound, {other} silent");
    }

    #[tokio::test]
    async fn a_track_that_is_not_ac3_gets_no_copy() {
        let s = Stream::open(Arc::new(MemFile(HEVC.to_vec()))).await.unwrap();
        assert!(s.audio().iter().enumerate().all(|(i, _)| s.converted_from(i).is_none()));
        assert_eq!(s.init_segment(Some(9)).err(), Some(StreamError::NoSuchAudio(9)));
    }

    #[tokio::test]
    async fn files_that_cannot_be_streamed_are_refused() {
        assert!(Stream::open(Arc::new(MemFile(b"not matroska".to_vec()))).await.is_err());
        // Cut inside the media data: still opens (the index is up front), later segments fail cleanly.
        for cut in [3000, 20_000, 60_000] {
            if let Ok(s) = Stream::open(Arc::new(MemFile(H264[..cut].to_vec()))).await {
                for n in 0..s.segment_count() {
                    let _ = s.segment(n, Some(0)).await;
                }
            }
        }
    }

    /// A file that counts the bytes read from it.
    struct Counted(MemFile, std::sync::atomic::AtomicU64);

    impl ReadAt for Counted {
        fn len(&self) -> u64 {
            self.0.len()
        }

        fn read_at<'a>(
            &'a self,
            off: u64,
            buf: &'a mut [u8],
        ) -> BoxFuture<'a, Result<usize, crate::vfs::read::ReadError>> {
            self.1.fetch_add(buf.len() as u64, std::sync::atomic::Ordering::Relaxed);
            self.0.read_at(off, buf)
        }
    }

    /// The stream of a fixture and how much has been read from it since it opened, with the text
    /// kept during the open forgotten: the fixtures are so short that opening reads all of them.
    async fn counted() -> (MkvStream, Track, impl Fn() -> u64) {
        let file = Arc::new(Counted(MemFile(H264.to_vec()), Default::default()));
        let s = MkvStream::open(Arc::clone(&file) as Arc<dyn ReadAt>).await.unwrap();
        let track = s.subtitle_tracks().remove(0);
        *s.text_kept.lock().unwrap() = TextKept::default();
        let opened = file.1.load(std::sync::atomic::Ordering::Relaxed);
        (s, track, move || file.1.load(std::sync::atomic::Ordering::Relaxed) - opened)
    }

    /// A PGS track a real muxer (mkvmerge) wrote from a .sup of two display sets: a picture at 1.0 s,
    /// cleared at 3.5 s. It is a picture track, not a text one.
    #[tokio::test]
    async fn pgs_pictures_come_out_of_the_segments_that_hold_them() {
        let bytes = include_bytes!("../../tests/fixtures/mkv/h264_aac_ac3_pgs.mkv").to_vec();
        let s = MkvStream::open(Arc::new(MemFile(bytes))).await.unwrap();
        assert!(s.subtitle_tracks().is_empty(), "image tracks are not WebVTT tracks");
        let track = s.image_tracks().remove(0);
        assert_eq!((track.codec_id.as_str(), track.language.as_str()), ("S_HDMV/PGS", "en"));
        let shift = s.shift_ticks() / 90;
        let mut cues = Vec::new();
        for n in 0..s.segment_count() {
            for c in s.image_segment(&track, n).await.unwrap() {
                cues.push((n, c));
            }
        }
        assert_eq!(cues.len(), 2, "one picture and the clearing: {cues:?}");
        let (n, shown) = &cues[0];
        assert_eq!((shown.start_ms, shown.frame_width, shown.frame_height), (1000 + shift, 1920, 1080));
        // Each cue comes out of exactly one segment, whichever one the plan puts it in.
        assert!(*n <= cues[1].0 && cues[1].0 < s.segment_count());
        let p = &shown.pictures[0];
        assert_eq!((p.x, p.y, p.width, p.height), (100, 900, 4, 2));
        assert_eq!(&p.png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!((cues[1].1.start_ms, cues[1].1.pictures.len()), (3500 + shift, 0));
    }

    #[tokio::test]
    async fn subtitles_need_no_more_of_the_file_than_their_segment() {
        let (s, track, read) = counted().await;
        let last = s.segment_count() - 1;
        assert!(last > 0 && !s.subtitle_ready(last));
        s.subtitle_segment(&track, last).await.unwrap();
        let one = read();
        assert!(one > 0 && one < H264.len() as u64, "{one} of {}", H264.len());
        assert!(s.subtitle_ready(last));
    }

    #[tokio::test]
    async fn the_video_build_keeps_the_text_so_subtitles_read_nothing() {
        let (s, track, read) = counted().await;
        let n = s.segment_count() - 1;
        s.segment(n, None).await.unwrap();
        let built = read();
        assert!(s.subtitle_ready(n));
        s.subtitle_segment(&track, n).await.unwrap();
        assert_eq!(read(), built);
    }

    #[tokio::test]
    async fn every_cue_lands_in_exactly_one_segment_on_the_video_timeline() {
        let (s, track, _) = counted().await;
        let mut all = String::new();
        for n in 0..s.segment_count() {
            all.push_str(&s.subtitle_segment(&track, n).await.unwrap());
        }
        assert_eq!(all.matches("-->").count(), 2, "{all}");
        let shift = s.shift_ticks() / 90;
        assert!(shift > 0, "the fixture has B-frames");
        assert!(all.contains(&format!("00:00:00.{:03} -->", 500 + shift)), "{all}");
    }

    #[tokio::test]
    async fn text_past_the_limit_is_dropped_and_read_again() {
        let (s, track, read) = counted().await;
        let big = Frame { track: 0, time: 0, keyframe: true, duration: None, data: vec![0u8; 9 << 20].into() };
        s.keep_text(100, vec![big.clone()]);
        s.keep_text(101, vec![big]);
        assert!(!s.subtitle_ready(100) && s.subtitle_ready(101) && !s.subtitle_ready(0));
        s.subtitle_segment(&track, 0).await.unwrap();
        assert!(read() > 0 && s.subtitle_ready(0));
    }
}
