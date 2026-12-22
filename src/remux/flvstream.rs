//! FLV to HLS segments (docs/specs/streaming.md §15.3). A segment is the run of tags between two
//! keyframes of the index, read in one piece and cut into samples in memory: tags are contiguous and
//! carry their own timestamps (milliseconds, decode time) and composition offsets, so nothing else
//! is needed. Audio is timed on the ideal frame grid anchored at the first audio frame, so the
//! segments abut exactly although the tags' millisecond stamps are rounded.

use std::sync::Arc;

use bytes::Bytes;

use super::avc;
use super::codec::{self, Entry};
use super::flv::{
    self, AudioPacket, FlvAudio, FlvAudioKind, FlvError, FlvFile, TAG_AUDIO, TAG_HEAD, TAG_VIDEO, VideoKind,
    VideoPacket,
};
use super::fmp4::{self, Fragment, Handler, InitTrack, NON_SYNC, SYNC, Sample};
use super::mkv::{AudioInfo, Colour, Track, TrackKind, VideoInfo};
use super::segmenter::{AudioChoice, MIN_SEGMENT_MS, StreamError};
use crate::vfs::read::ReadAt;

const MAX_SEGMENT_BYTES: u64 = 384 << 20;
/// FLV timestamps are milliseconds.
const TIMESCALE: u32 = 1000;

fn bad(m: &'static str) -> StreamError {
    StreamError::Flv(FlvError::Corrupt(m))
}

#[derive(Debug, Clone, Copy)]
struct Seg {
    /// The bytes of the segment's tags: from its keyframe tag (the first one: from the start of the
    /// tags, so no audio before it is lost) to the next segment's keyframe tag.
    start: u64,
    end: u64,
    start_ms: u64,
    end_ms: u64,
}

pub struct FlvStream {
    src: Arc<dyn ReadAt>,
    video: Track,
    video_entry: Entry,
    audio: Vec<AudioChoice>,
    /// What the single audio track (if the player can use it) is timed by.
    timing: Option<AudioTiming>,
    plan: Vec<Seg>,
}

struct AudioTiming {
    sample_rate: u32,
    /// Samples per frame (one per tag), or `None` for MP3 tags that hold several frames.
    frame_samples: Option<u32>,
    first_ts: u64,
}

fn dimensions(f: &FlvFile) -> Option<(u32, u32)> {
    if f.video.kind == VideoKind::Avc {
        let (spses, _) = avc::avcc_parameter_sets(&f.video.config);
        if let Some(s) = spses.iter().find_map(|n| avc::parse_sps(n)).filter(|s| s.width > 0 && s.height > 0) {
            return Some((s.width, s.height));
        }
    }
    let dim = |x: Option<f64>| x.filter(|v| v.is_finite() && *v >= 1.0 && *v <= 16_384.0).map(|v| v as u32);
    Some((dim(f.meta.width)?, dim(f.meta.height)?))
}

fn audio_track(a: &FlvAudio) -> Track {
    let (codec_id, private) = match &a.kind {
        FlvAudioKind::Aac(asc) => ("A_AAC", asc.clone()),
        FlvAudioKind::Mp3 { .. } => ("A_MPEG/L3", Vec::new()),
    };
    Track {
        number: 2,
        uid: 0,
        kind: TrackKind::Audio,
        codec_id: codec_id.to_owned(),
        codec_private: private,
        language: "und".to_owned(),
        name: String::new(),
        default: true,
        forced: false,
        default_duration_ns: None,
        video: None,
        audio: Some(AudioInfo {
            sample_rate: f64::from(a.sample_rate),
            channels: u32::from(a.channels),
            bit_depth: None,
        }),
        header_strip: None,
        zlib: false,
        unsupported: None,
    }
}

/// `ticks` of a clock with `from` ticks per second in one with `to`, rounded to the nearest.
fn rescale(ticks: u64, from: u64, to: u64) -> u64 {
    let half = u128::from(from) / 2;
    u64::try_from(
        u128::from(ticks)
            .saturating_mul(u128::from(to))
            .saturating_add(half)
            .checked_div(u128::from(from.max(1)))
            .unwrap_or(0),
    )
    .unwrap_or(u64::MAX)
}

impl FlvStream {
    pub async fn open(src: Arc<dyn ReadAt>) -> Result<Self, StreamError> {
        let file = flv::open(src.as_ref()).await?;
        let (width, height) = dimensions(&file).ok_or_else(|| bad("video size"))?;
        let codec_id = match file.video.kind {
            VideoKind::Avc => "V_MPEG4/ISO/AVC",
            VideoKind::Hevc => "V_MPEGH/ISO/HEVC",
            VideoKind::Av1 => "V_AV1",
        };
        let video = Track {
            number: 1,
            uid: 0,
            kind: TrackKind::Video,
            codec_id: codec_id.to_owned(),
            codec_private: file.video.config.clone(),
            language: "und".to_owned(),
            name: String::new(),
            default: true,
            forced: false,
            default_duration_ns: None,
            video: Some(VideoInfo { width, height, colour: Colour::default() }),
            audio: None,
            header_strip: None,
            zlib: false,
            unsupported: None,
        };
        let mut video_entry = codec::video_entry(&video)?;
        video_entry.timescale = TIMESCALE;

        let (mut audio, mut timing) = (Vec::new(), None);
        if let Some(a) = &file.audio {
            let track = audio_track(a);
            if let Ok(entry) = codec::audio_entry(&track, None) {
                let frame_samples = match &a.kind {
                    FlvAudioKind::Aac(_) => Some(codec::frame_samples(&track, &[]).unwrap_or(1024)),
                    FlvAudioKind::Mp3 { multi_frame: true } => None,
                    FlvAudioKind::Mp3 { multi_frame: false } => Some(if a.sample_rate >= 32_000 { 1152 } else { 576 }),
                };
                timing = Some(AudioTiming { sample_rate: entry.timescale, frame_samples, first_ts: a.first_ts });
                audio.push(AudioChoice { track, entry });
            }
        }

        // Cut at the index's keyframes into pieces of at least MIN_SEGMENT_MS.
        let mut starts: Vec<flv::Keyframe> = Vec::new();
        for k in &file.keyframes {
            if starts.last().is_none_or(|p| k.ms.saturating_sub(p.ms) >= MIN_SEGMENT_MS) {
                starts.push(*k);
            }
        }
        let plan: Vec<Seg> = starts
            .iter()
            .enumerate()
            .map(|(i, k)| {
                let next = starts.get(i.saturating_add(1));
                Seg {
                    start: if i == 0 { file.body_start } else { k.pos },
                    end: next.map_or(file.len, |n| n.pos),
                    start_ms: if i == 0 { 0 } else { k.ms },
                    end_ms: next.map_or(file.duration_ms, |n| n.ms),
                }
            })
            .collect();
        if plan.is_empty() {
            return Err(StreamError::NotAtKeyframe);
        }
        Ok(FlvStream { src, video, video_entry, audio, timing, plan })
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
        self.plan.len()
    }

    pub fn segment_ms(&self, n: usize) -> Option<u64> {
        let s = self.plan.get(n)?;
        Some(s.end_ms.saturating_sub(s.start_ms))
    }

    pub fn duration_ms(&self) -> u64 {
        self.plan.iter().map(|s| s.end_ms.saturating_sub(s.start_ms)).sum()
    }

    pub fn init_segment(&self, audio: Option<usize>) -> Result<Vec<u8>, StreamError> {
        Ok(fmp4::init_segment(&self.init_tracks(audio)?)?)
    }

    /// The tracks of the init segment for the video plus audio track `audio`.
    pub fn init_tracks(&self, audio: Option<usize>) -> Result<Vec<InitTrack>, StreamError> {
        let v = self.video.video.as_ref().ok_or(StreamError::NoVideo)?;
        let mut tracks = vec![InitTrack {
            id: 1,
            handler: Handler::Video,
            timescale: TIMESCALE,
            width: v.width,
            height: v.height,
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

    /// Where the tags of segment `n` are (offset, length).
    pub fn span(&self, n: usize) -> Option<(u64, u64)> {
        let seg = self.plan.get(n)?;
        Some((seg.start, seg.end.checked_sub(seg.start)?.min(MAX_SEGMENT_BYTES)))
    }

    pub async fn segment(&self, n: usize, audio: Option<usize>) -> Result<Vec<u8>, StreamError> {
        super::segmenter::media_segment(n, &self.fragments(n, audio).await?)
    }

    /// The fragments of media segment `n` with audio track `audio`.
    pub async fn fragments(&self, n: usize, audio: Option<usize>) -> Result<Vec<Fragment>, StreamError> {
        let seg = *self.plan.get(n).ok_or(StreamError::NoSuchSegment(n))?;
        if let Some(i) = audio
            && i >= self.audio.len()
        {
            return Err(StreamError::NoSuchAudio(i));
        }
        let len = seg.end.saturating_sub(seg.start);
        if len > MAX_SEGMENT_BYTES {
            return Err(StreamError::TooLarge);
        }
        // The tags of the segment, and the header of the tag after it (the next keyframe) for the time
        // the last frame lasts until.
        let want = usize::try_from(len.saturating_add(TAG_HEAD as u64)).map_err(|_| StreamError::TooLarge)?;
        let mut buf = vec![0u8; want];
        let got = self.src.read_at(seg.start, &mut buf).await.map_err(|e| StreamError::Flv(e.into()))?;
        buf.truncate(got);
        let body_len = usize::try_from(len).map_err(|_| StreamError::TooLarge)?;
        let body = buf.get(..body_len.min(buf.len())).unwrap_or_default();
        let next_ts =
            buf.get(body_len..).and_then(flv::tag_head).filter(|h| h.kind == TAG_VIDEO).map(|h| u64::from(h.ts));

        struct V<'a> {
            ts: u64,
            cto: i32,
            key: bool,
            data: &'a [u8],
        }
        let mut videos: Vec<V<'_>> = Vec::new();
        let mut frames: Vec<(u64, &[u8])> = Vec::new();
        for (head, tag) in flv::tags(body) {
            match head.kind {
                TAG_VIDEO => {
                    if let Some(VideoPacket::Frame { key, cto, data, .. }) = flv::video_packet(tag)
                        && !data.is_empty()
                    {
                        // A stream can start between keyframes: what cannot be decoded is left out.
                        if videos.is_empty() && !key {
                            if n == 0 {
                                continue;
                            }
                            return Err(bad("the keyframe index does not match the file"));
                        }
                        videos.push(V { ts: u64::from(head.ts), cto, key, data });
                    }
                }
                TAG_AUDIO if audio.is_some() => match flv::audio_packet(tag) {
                    Some(AudioPacket::Aac(d) | AudioPacket::Mp3(d)) if !d.is_empty() => {
                        frames.push((u64::from(head.ts), d));
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        if videos.is_empty() {
            return Err(bad("no video in the segment"));
        }

        let mut samples = Vec::with_capacity(videos.len());
        let mut last_duration = 0u32;
        for (i, v) in videos.iter().enumerate() {
            let next = videos.get(i.saturating_add(1)).map(|x| x.ts).or(next_ts);
            let duration = match next {
                Some(t) if t > v.ts => u32::try_from(t.saturating_sub(v.ts)).unwrap_or(u32::MAX),
                _ => last_duration.max(1),
            };
            last_duration = duration;
            samples.push(Sample {
                duration,
                flags: if v.key { SYNC } else { NON_SYNC },
                cto: v.cto,
                data: Bytes::copy_from_slice(v.data),
            });
        }
        let base = videos.first().map_or(0, |v| v.ts);
        let mut fragments = vec![Fragment { track_id: 1, base_time: base, samples }];

        if let (Some(timing), Some(first)) = (self.timing.as_ref(), frames.first())
            && audio.is_some()
        {
            let rate = u64::from(timing.sample_rate);
            let on_grid = |ts: u64| -> u64 {
                let origin = rescale(timing.first_ts, 1000, rate);
                match timing.frame_samples {
                    Some(spf) => {
                        let spf = u64::from(spf.max(1));
                        let k = u128::from(ts.saturating_sub(timing.first_ts))
                            .saturating_mul(u128::from(rate))
                            .saturating_add(u128::from(spf).saturating_mul(500))
                            .checked_div(u128::from(spf).saturating_mul(1000))
                            .unwrap_or(0);
                        origin.saturating_add(u64::try_from(k).unwrap_or(0).saturating_mul(spf))
                    }
                    None => rescale(ts, 1000, rate),
                }
            };
            let a: Vec<Sample> = frames
                .iter()
                .map(|(_, d)| Sample {
                    duration: timing.frame_samples.or_else(|| flv::mp3_samples(d)).unwrap_or(1152),
                    flags: SYNC,
                    cto: 0,
                    data: Bytes::copy_from_slice(d),
                })
                .collect();
            fragments.push(Fragment { track_id: 2, base_time: on_grid(first.0), samples: a });
        }
        Ok(fragments)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use crate::remux::codec::CodecError;
    use crate::remux::fixtures::{FLV_H264_AAC, FLV_H264_AAC_NOMETA, FLV_H264_MP3, FLV_SORENSON_MP3};
    use crate::remux::fmp4::tests::{boxes, find};
    use crate::remux::segmenter::Stream;
    use crate::vfs::read::MemFile;

    struct Fixture {
        name: &'static str,
        bytes: &'static [u8],
        video_csv: &'static str,
        audio_csv: &'static str,
        audio_codec: &'static str,
    }

    fn fixtures() -> Vec<Fixture> {
        vec![
            Fixture {
                name: "h264_aac.flv",
                bytes: FLV_H264_AAC,
                video_csv: include_str!("../../tests/fixtures/flv/h264_aac.flv.video-packets.csv"),
                audio_csv: include_str!("../../tests/fixtures/flv/h264_aac.flv.audio0-packets.csv"),
                audio_codec: "mp4a.40.2",
            },
            Fixture {
                name: "h264_mp3.flv",
                bytes: FLV_H264_MP3,
                video_csv: include_str!("../../tests/fixtures/flv/h264_mp3.flv.video-packets.csv"),
                audio_csv: include_str!("../../tests/fixtures/flv/h264_mp3.flv.audio0-packets.csv"),
                audio_codec: "mp4a.6B",
            },
            Fixture {
                name: "h264_aac_nometa.flv",
                bytes: FLV_H264_AAC_NOMETA,
                video_csv: include_str!("../../tests/fixtures/flv/h264_aac_nometa.flv.video-packets.csv"),
                audio_csv: include_str!("../../tests/fixtures/flv/h264_aac_nometa.flv.audio0-packets.csv"),
                audio_codec: "mp4a.40.2",
            },
        ]
    }

    /// (pts, dts, size, pos, key) per ffprobe packet; times in milliseconds.
    fn oracle(csv: &str) -> Vec<(i64, i64, usize, usize, bool)> {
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

    #[tokio::test]
    async fn the_facade_recognises_flv_and_describes_it() {
        for f in fixtures() {
            let s = stream(f.bytes).await;
            assert_eq!(s.video_entry().codec_string, "avc1.64000c", "{}", f.name);
            assert_eq!(s.video().video.as_ref().map(|v| (v.width, v.height)), Some((320, 180)), "{}", f.name);
            let audio: Vec<&str> = s.audio().iter().map(|a| a.entry.codec_string.as_str()).collect();
            // An MP3 track comes with a FLAC copy for browsers that cannot decode it (spec §23).
            let copy: &[&str] = if f.audio_codec == "mp4a.6B" { &["flac"] } else { &[] };
            assert_eq!(audio, [&[f.audio_codec][..], copy].concat(), "{}", f.name);
            assert_eq!(s.segment_count(), 2, "{}: 6 s in segments of at least 4 s", f.name);
            let total = s.duration_ms();
            assert!((5_900..=6_100).contains(&total), "{}: {total}", f.name);
            assert_eq!(s.shift_ticks(), 0);
            assert_eq!(s.video_entry().timescale, 1000);
        }
    }

    #[tokio::test]
    async fn video_samples_equal_ffprobes_packets_byte_for_byte_and_tile_exactly() {
        for f in fixtures() {
            let s = stream(f.bytes).await;
            let want = oracle(f.video_csv);
            let mut got: Vec<(i64, i64, bool, Vec<u8>)> = Vec::new();
            let mut prev_end: Option<u64> = None;
            for n in 0..s.segment_count() {
                let tr = parse_segment(&s.segment(n, None).await.unwrap());
                assert_eq!(tr.len(), 1, "{}: video only", f.name);
                let v = &tr[0];
                assert_ne!(v.samples[0].flags & 0x0200_0000, 0, "{} segment {n} starts at a sync sample", f.name);
                if let Some(end) = prev_end {
                    assert_eq!(v.base, end, "{}: decode times are exactly contiguous at segment {n}", f.name);
                }
                let mut dts = v.base;
                for sm in &v.samples {
                    got.push((
                        dts as i64 + i64::from(sm.cto),
                        dts as i64,
                        sm.flags & 0x0200_0000 != 0,
                        sm.data.clone(),
                    ));
                    dts += u64::from(sm.duration);
                }
                prev_end = Some(dts);
            }
            assert_eq!(got.len(), want.len(), "{}: sample count", f.name);
            for (i, (g, w)) in got.iter().zip(&want).enumerate() {
                assert_eq!((g.0, g.1, g.2), (w.0, w.1, w.4), "{} sample {i}: pts, dts, key", f.name);
                // ffprobe's position is the tag's: 11 header bytes and the 5-byte AVC header come first.
                assert_eq!(g.3, f.bytes[w.3 + 16..w.3 + 16 + w.2], "{} sample {i}: the file's own bytes", f.name);
            }
        }
    }

    #[tokio::test]
    async fn every_audio_frame_appears_once_in_order_on_a_gapless_grid() {
        for f in fixtures() {
            let s = stream(f.bytes).await;
            let want = oracle(f.audio_csv);
            let rate = u64::from(s.audio()[0].entry.timescale);
            let mut seen: Vec<(u64, Vec<u8>)> = Vec::new();
            let mut prev_end: Option<u64> = None;
            for n in 0..s.segment_count() {
                let tr = parse_segment(&s.segment(n, Some(0)).await.unwrap());
                assert_eq!(tr.len(), 2, "{}: video + audio", f.name);
                let a = tr.iter().find(|t| t.id == 2).unwrap();
                if let Some(end) = prev_end {
                    assert_eq!(a.base, end, "{}: audio decode times are contiguous at segment {n}", f.name);
                }
                let mut t = a.base;
                for sm in &a.samples {
                    assert_eq!((sm.flags, sm.cto), (0x0200_0000, 0));
                    seen.push((t, sm.data.clone()));
                    t += u64::from(sm.duration);
                }
                prev_end = Some(t);
            }
            assert_eq!(seen.len(), want.len(), "{}: audio frame count", f.name);
            for (i, (g, w)) in seen.iter().zip(&want).enumerate() {
                let skip = if f.audio_codec == "mp4a.6B" { 12 } else { 13 }; // tag header + sound byte (+ AAC packet type)
                assert_eq!(g.1, f.bytes[w.3 + skip..w.3 + skip + w.2], "{} audio frame {i}", f.name);
                // The grid is within a millisecond of the tag's own stamp.
                let ms = (g.0 * 1000 + rate / 2) / rate;
                assert!((ms as i64 - w.0).abs() <= 1, "{} audio frame {i}: {ms} ms vs {} ms", f.name, w.0);
            }
        }
    }

    #[tokio::test]
    async fn the_keyframe_index_from_the_metadata_equals_the_one_from_scanning() {
        for f in fixtures() {
            let src = MemFile(f.bytes.to_vec());
            let file = flv::open(&src).await.unwrap();
            let (scanned, last) = flv::scan(&src, file.body_start, file.len).await.unwrap();
            assert_eq!(file.keyframes, scanned, "{}", f.name);
            assert!(last >= 5_900, "{}: last timestamp {last}", f.name);
        }
        // The fixture with metadata really takes the metadata path.
        let with = flv::open(&MemFile(FLV_H264_AAC.to_vec())).await.unwrap();
        assert!(with.meta.keyframes.is_some() && with.meta.duration.is_some());
        let without = flv::open(&MemFile(FLV_H264_AAC_NOMETA.to_vec())).await.unwrap();
        assert!(without.meta.keyframes.is_none());
    }

    #[tokio::test]
    async fn segments_are_the_same_in_any_order_and_bad_requests_are_errors() {
        let s = stream(FLV_H264_AAC).await;
        let mut first = Vec::new();
        for n in [1usize, 0, 1, 0] {
            for a in [None, Some(0)] {
                first.push((n, a, s.segment(n, a).await.unwrap()));
            }
        }
        for (n, a, bytes) in &first {
            assert_eq!(*bytes, s.segment(*n, *a).await.unwrap());
        }
        assert!(matches!(s.segment(9, None).await, Err(StreamError::NoSuchSegment(9))));
        assert!(matches!(s.segment(0, Some(3)).await, Err(StreamError::NoSuchAudio(3))));
        assert!(matches!(s.init_segment(Some(3)), Err(StreamError::NoSuchAudio(3))));
    }

    #[tokio::test]
    async fn sorenson_h263_is_refused_by_name() {
        match Stream::open(Arc::new(MemFile(FLV_SORENSON_MP3.to_vec()))).await {
            Err(StreamError::Flv(FlvError::Codec(CodecError::Unsupported(c)))) => assert_eq!(c, "Sorenson H.263"),
            other => panic!("{:?}", other.err()),
        }
    }

    /// FLV bytes from (kind, ts, body) tags.
    fn build(tags: &[(u8, u32, Vec<u8>)]) -> Vec<u8> {
        let mut o = b"FLV\x01\x05\0\0\0\x09\0\0\0\0".to_vec();
        for (kind, ts, body) in tags {
            let start = o.len();
            o.push(*kind);
            o.extend(&(body.len() as u32).to_be_bytes()[1..]);
            o.extend(&ts.to_be_bytes()[1..]);
            o.push((ts >> 24) as u8);
            o.extend([0, 0, 0]);
            o.extend(body);
            let size = (o.len() - start) as u32;
            o.extend(size.to_be_bytes());
        }
        o
    }

    /// The tags of a fixture as (kind, ts, body).
    fn tags_of(bytes: &[u8]) -> Vec<(u8, u32, Vec<u8>)> {
        flv::tags(&bytes[13..]).map(|(h, b)| (h.kind, h.ts, b.to_vec())).collect()
    }

    #[tokio::test]
    async fn audio_the_player_cannot_use_leaves_the_video_playable_and_is_named() {
        let mut tags = tags_of(FLV_H264_AAC_NOMETA);
        for t in tags.iter_mut().filter(|t| t.0 == flv::TAG_AUDIO) {
            t.2[0] = (11 << 4) | (t.2[0] & 0x0F); // Speex
        }
        let bytes = build(&tags);
        let file = flv::open(&MemFile(bytes.clone())).await.unwrap();
        assert_eq!(file.audio_refused.as_deref(), Some("Speex"));
        let s = stream(&bytes).await;
        assert!(s.audio().is_empty());
        assert!(parse_segment(&s.segment(0, None).await.unwrap())[0].samples.len() > 50);
    }

    #[tokio::test]
    async fn a_metadata_index_that_does_not_match_the_file_falls_back_to_scanning() {
        // Point the first keyframe at the wrong place by shifting the whole file by a junk byte block:
        // the tags still chain, but the listed positions no longer hit tag boundaries.
        let tags = tags_of(FLV_H264_AAC);
        let mut bytes = build(&tags);
        let real = flv::open(&MemFile(FLV_H264_AAC.to_vec())).await.unwrap();
        let at = bytes.windows(13).position(|w| w == b"filepositions").unwrap();
        // The positions array is the first value after the name: type byte 0x0A, 4-byte count, then doubles.
        let first = at + 13 + 1 + 4 + 1;
        let wrong = (real.keyframes[0].pos as f64 + 3.0).to_be_bytes();
        bytes[first..first + 8].copy_from_slice(&wrong);
        let src = MemFile(bytes);
        let file = flv::open(&src).await.unwrap();
        let (scanned, _) = flv::scan(&src, file.body_start, file.len).await.unwrap();
        assert_eq!(file.keyframes, scanned, "the index in use points at real video tags");
        assert_ne!(file.keyframes[0].pos, real.keyframes[0].pos + 3);
    }

    #[test]
    fn amf_metadata_and_hostile_values() {
        // onMetaData ECMA array with duration, width and a keyframes object.
        let mut b = vec![2, 0, 10];
        b.extend(b"onMetaData");
        b.extend([8, 0, 0, 0, 3]);
        let prop = |b: &mut Vec<u8>, name: &str, v: f64| {
            b.extend((name.len() as u16).to_be_bytes());
            b.extend(name.as_bytes());
            b.push(0);
            b.extend(v.to_be_bytes());
        };
        prop(&mut b, "duration", 12.5);
        prop(&mut b, "width", 640.0);
        b.extend([0, 9]);
        b.extend(b"keyframes");
        b.extend([3]);
        for name in ["times", "filepositions"] {
            b.extend((name.len() as u16).to_be_bytes());
            b.extend(name.as_bytes());
            b.extend([10, 0, 0, 0, 2]);
            for v in [0.0f64, 4.0] {
                b.push(0);
                b.extend(v.to_be_bytes());
            }
        }
        b.extend([0, 0, 9]); // end of keyframes
        b.extend([0, 0, 9]); // end of the array
        let m = flv::parse_script(&b).unwrap();
        assert_eq!((m.duration, m.width, m.height), (Some(12.5), Some(640.0), None));
        assert_eq!(m.keyframes, Some((vec![0.0, 4.0], vec![0.0, 4.0])));
        // A strict array claiming four billion elements is refused, not allocated.
        let mut hostile = vec![2, 0, 10];
        hostile.extend(b"onMetaData");
        hostile.extend([3, 0, 5]);
        hostile.extend(b"times");
        hostile.extend([10, 0xFF, 0xFF, 0xFF, 0xFF]);
        assert!(flv::parse_script(&hostile).is_none());
        // Nesting without end is cut off.
        let mut deep = vec![2, 0, 10];
        deep.extend(b"onMetaData");
        for _ in 0..50 {
            deep.extend([3, 0, 1, b'a']);
        }
        assert!(flv::parse_script(&deep).is_none());
        assert!(flv::parse_script(&[]).is_none() && flv::parse_script(&[2, 0, 3, b'a', b'b', b'c']).is_none());
    }

    #[test]
    fn tag_bodies_and_headers() {
        // Composition time is signed 24 bit.
        let neg = [0x17, 1, 0xFF, 0xFF, 0xFE, 9, 9];
        assert!(matches!(flv::video_packet(&neg), Some(VideoPacket::Frame { cto: -2, key: true, .. })));
        assert!(matches!(
            flv::video_packet(&[0x27, 1, 0, 0, 5, 1]),
            Some(VideoPacket::Frame { cto: 5, key: false, .. })
        ));
        assert!(matches!(flv::video_packet(&[0x27, 2, 0, 0, 0]), Some(VideoPacket::Skip)));
        assert!(matches!(flv::video_packet(&[0x57, 0, 0, 0, 0, 0]), Some(VideoPacket::Skip)), "command frame");
        assert!(
            matches!(flv::video_packet(&[0x12, 0, 0, 0, 0]), Some(VideoPacket::Refused(n)) if n == "Sorenson H.263")
        );
        assert!(matches!(flv::video_packet(&[0x14, 0, 0, 0, 0]), Some(VideoPacket::Refused(n)) if n == "VP6"));
        // Enhanced FLV: HEVC config, coded frames with and without composition time.
        let mut cfg = vec![0x90];
        cfg.extend(b"hvc1");
        cfg.push(7);
        assert!(matches!(flv::video_packet(&cfg), Some(VideoPacket::Config(VideoKind::Hevc, [7]))));
        let mut frame = vec![0x91];
        frame.extend(b"hvc1");
        frame.extend([0, 0, 40, 1, 2]);
        assert!(matches!(flv::video_packet(&frame), Some(VideoPacket::Frame { cto: 40, key: true, data: [1, 2], .. })));
        let mut x = vec![0xA3];
        x.extend(b"av01");
        x.extend([3]);
        assert!(matches!(flv::video_packet(&x), Some(VideoPacket::Frame { cto: 0, key: false, data: [3], .. })));
        let mut vp9 = vec![0x91];
        vp9.extend(b"vp09");
        assert!(matches!(flv::video_packet(&vp9), Some(VideoPacket::Refused(n)) if n == "vp09"));
        assert!(flv::video_packet(&[]).is_none() && flv::video_packet(&[0x17, 1]).is_none());
        // Audio.
        assert!(matches!(flv::audio_packet(&[0xAF, 0, 0x12, 0x10]), Some(AudioPacket::AacConfig([0x12, 0x10]))));
        assert!(matches!(flv::audio_packet(&[0xAF, 1, 7]), Some(AudioPacket::Aac([7]))));
        assert!(matches!(flv::audio_packet(&[0x2F, 7, 7]), Some(AudioPacket::Mp3([7, 7]))));
        assert!(matches!(flv::audio_packet(&[0x5F, 7]), Some(AudioPacket::Refused(n)) if n == "Nellymoser"));
        assert_eq!(flv::aac_params(&[0x11, 0x90]), Some((48_000, 2)));
        assert_eq!(flv::aac_params(&[0x12, 0x08]), Some((44_100, 1)));
        assert_eq!(flv::aac_params(&[0x12]), None);
        // MP3 frame headers: MPEG-1 Layer III 128 kbit/s 44.1 kHz is 417 bytes, 1152 samples.
        let h = flv::mp3_header(&[0xFF, 0xFB, 0x90, 0x00]).unwrap();
        assert_eq!((h.sample_rate, h.channels, h.samples, h.frame_len), (44_100, 2, 1152, 417));
        let low = flv::mp3_header(&[0xFF, 0xF3, 0x80, 0xC0]).unwrap();
        assert_eq!((low.sample_rate, low.channels, low.samples), (22_050, 1, 576));
        assert!(flv::mp3_header(&[0xFF, 0xFB, 0xF0, 0]).is_none() && flv::mp3_header(&[0, 0, 0, 0]).is_none());
        // Tag headers: the extended timestamp byte is the top byte.
        let head = flv::tag_head(&[9, 0, 0, 5, 0x01, 0x02, 0x03, 0x04, 0, 0, 0]).unwrap();
        assert_eq!((head.kind, head.size, head.ts), (9, 5, 0x0401_0203));
        assert!(flv::tag_head(&[9, 0, 0]).is_none());
    }

    #[tokio::test]
    async fn damage_never_panics_and_files_that_are_not_flv_are_errors() {
        for src in [FLV_H264_AAC, FLV_H264_AAC_NOMETA] {
            let mut seed = 11u64;
            for round in 0..150 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let mut d = src.to_vec();
                let i = if round % 2 == 0 { seed as usize % 1500 } else { seed as usize % src.len() };
                d[i] ^= (seed >> 30) as u8 | 1;
                if let Ok(s) = Stream::open(Arc::new(MemFile(d))).await {
                    for n in 0..s.segment_count() {
                        let _ = s.segment(n, Some(0)).await;
                    }
                }
            }
            for cut in [5, 13, 60, 400, 900, 20_000, src.len() - 7] {
                let _ = Stream::open(Arc::new(MemFile(src[..cut].to_vec()))).await;
            }
        }
        assert!(matches!(flv::open(&MemFile(b"FLX\x01".to_vec())).await, Err(FlvError::NotFlv)));
        assert!(flv::open(&MemFile(Vec::new())).await.is_err());
    }

    #[tokio::test]
    async fn a_file_without_an_index_that_is_too_large_to_scan_is_refused() {
        struct Big(Vec<u8>);
        impl ReadAt for Big {
            fn len(&self) -> u64 {
                flv::MAX_SCAN + 1_000_000
            }
            fn read_at<'a>(
                &'a self,
                off: u64,
                buf: &'a mut [u8],
            ) -> futures_util::future::BoxFuture<'a, Result<usize, crate::vfs::read::ReadError>> {
                Box::pin(async move {
                    let off = off as usize;
                    let n = self.0.len().saturating_sub(off).min(buf.len());
                    buf[..n].copy_from_slice(&self.0[off..off + n]);
                    Ok(n)
                })
            }
        }
        // The real fixture's start; the file claims to be huge.
        match flv::open(&Big(FLV_H264_AAC_NOMETA.to_vec())).await {
            Err(FlvError::Unsupported(w)) => assert!(w.contains("keyframe index"), "{w}"),
            other => panic!("{:?}", other.err()),
        }
    }

    /// `STREAM_DUMP_DIR=/dump cargo test --lib dump_flv_for_ffmpeg -- --ignored`.
    #[tokio::test]
    #[ignore = "writes files for the ffmpeg cross-check"]
    async fn dump_flv_for_ffmpeg() {
        let dir = std::path::PathBuf::from(std::env::var("STREAM_DUMP_DIR").unwrap());
        for f in fixtures() {
            let s = stream(f.bytes).await;
            let mut out = s.init_segment(Some(0)).unwrap();
            for n in 0..s.segment_count() {
                out.extend(s.segment(n, Some(0)).await.unwrap());
            }
            std::fs::write(dir.join(format!("{}.a0.mp4", f.name)), out).unwrap();
        }
    }
}
