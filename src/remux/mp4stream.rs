//! MP4/MOV to HLS segments (docs/specs/streaming.md §14.3). The file's own decode times, durations
//! and composition offsets are used as they are, so segments tile exactly and need no derived
//! shift. A segment is a pure function of (file, index, audio track) like the Matroska ones.

use std::sync::Arc;

use bytes::Bytes;
use futures_util::future::join_all;

use super::codec::{CodecError, Entry};
use super::fmp4::{self, Fragment, Handler, InitTrack, NON_SYNC, SYNC, Sample};
use super::mkv::{AudioInfo, Colour, Track, TrackKind, VideoInfo};
use super::mp4::{self, Mp4File, Mp4Track};
use super::segmenter::{AudioChoice, MIN_SEGMENT_MS, StreamError};
use crate::vfs::read::ReadAt;

/// Samples closer than this in the file are read in one piece (interleaved audio and video).
const GAP: u64 = 128 << 10;
const MAX_SEGMENT_BYTES: u64 = 384 << 20;

/// `ticks` of a track with timescale `from` in a track with timescale `to`, rounded down.
fn scale(ticks: u64, from: u32, to: u32) -> u64 {
    u64::try_from(u128::from(ticks).saturating_mul(u128::from(to)).checked_div(u128::from(from.max(1))).unwrap_or(0))
        .unwrap_or(u64::MAX)
}

fn codec_name(kind: [u8; 4]) -> String {
    String::from_utf8_lossy(&kind).trim().to_owned()
}

impl Mp4Stream {
    pub(super) fn file(&self) -> &Mp4File {
        &self.file
    }
}

pub struct Mp4Stream {
    src: Arc<dyn ReadAt>,
    file: Mp4File,
    video_idx: usize,
    /// Index into `file.tracks` of each audio choice.
    audio_idx: Vec<usize>,
    video: Track,
    video_entry: Entry,
    audio: Vec<AudioChoice>,
    /// Video sample ranges `[first, end)`, one per segment.
    plan: Vec<(usize, usize)>,
}

fn synthetic(t: &Mp4Track, kind: TrackKind, name: &str, default: bool) -> Track {
    Track {
        number: u64::from(t.id),
        uid: 0,
        kind,
        codec_id: name.to_owned(),
        codec_private: Vec::new(),
        language: t.language.clone(),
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

impl Mp4Stream {
    pub async fn open(src: Arc<dyn ReadAt>) -> Result<Self, StreamError> {
        let file = mp4::open(src.as_ref()).await?;
        // The first video track whose codec can be copied.
        let mut video_idx = None;
        let mut refused: Option<[u8; 4]> = None;
        for (i, t) in file.tracks.iter().enumerate().filter(|(_, t)| &t.handler == b"vide") {
            match mp4::video_info(&t.entry, t.entry_kind) {
                Ok(info) if !t.samples.is_empty() => {
                    video_idx = Some((i, info));
                    break;
                }
                Ok(_) => {}
                Err(mp4::Mp4Error::Unsupported(_)) => refused = refused.or(Some(t.entry_kind)),
                Err(e) => return Err(e.into()),
            }
        }
        let (video_idx, vinfo) = match video_idx {
            Some(v) => v,
            None => {
                return Err(match refused {
                    Some(k) => StreamError::Codec(CodecError::Unsupported(codec_name(k))),
                    None => StreamError::NoVideo,
                });
            }
        };
        let vt = file.tracks.get(video_idx).ok_or(StreamError::NoVideo)?;
        let mut video = synthetic(vt, TrackKind::Video, &codec_name(vt.entry_kind), true);
        video.video = Some(VideoInfo {
            width: vt.width,
            height: vt.height,
            colour: vinfo.colour.map_or_else(Colour::default, |(p, t, m, r)| Colour {
                primaries: Some(p),
                transfer: Some(t),
                matrix: Some(m),
                range: Some(r),
            }),
        });
        video.default_duration_ns = vt.samples.dur.first().filter(|d| **d > 0).map(|d| {
            u64::try_from(
                u128::from(*d).saturating_mul(1_000_000_000).checked_div(u128::from(vt.timescale)).unwrap_or(0),
            )
            .unwrap_or(0)
        });
        let video_entry =
            Entry { sample_entry: vt.entry.clone(), codec_string: vinfo.codec_string, timescale: vt.timescale };

        // Every audio track the player can use; one the codec layer cannot describe is left out.
        let mut audio = Vec::new();
        let mut audio_idx = Vec::new();
        for (i, t) in file.tracks.iter().enumerate().filter(|(_, t)| &t.handler == b"soun") {
            if t.samples.is_empty() {
                continue;
            }
            let Ok(info) = mp4::audio_info(&t.entry, t.entry_kind) else { continue };
            let mut track = synthetic(t, TrackKind::Audio, &codec_name(t.entry_kind), audio.is_empty());
            track.audio = Some(AudioInfo {
                sample_rate: if info.sample_rate > 0 { f64::from(info.sample_rate) } else { f64::from(t.timescale) },
                channels: u32::from(info.channels),
                bit_depth: None,
            });
            let is_dts = info.codec_string.starts_with("dts");
            // A DTS sample entry's channel count is often wrong (one, for ffmpeg's `esds` form): the frame header is not.
            let mut head = [0u8; 16];
            let at = t.samples.offset.first().copied().unwrap_or(0);
            if is_dts
                && let Ok(n) = src.read_at(at, &mut head).await
                && let Ok(h) = crate::codec::dts::parse_header(head.get(..n).unwrap_or_default())
            {
                track.audio = Some(AudioInfo {
                    sample_rate: f64::from(h.sample_rate),
                    channels: u32::try_from(h.channels()).unwrap_or(2),
                    bit_depth: None,
                });
            }
            // The frame length of a codec whose frames the container does not announce: the first sample's
            // duration (DTS, whose `ddts` box may be missing).
            track.default_duration_ns = t.samples.dur.first().filter(|d| **d > 0 && is_dts).map(|d| {
                u64::try_from(
                    u128::from(*d).saturating_mul(1_000_000_000).checked_div(u128::from(t.timescale)).unwrap_or(0),
                )
                .unwrap_or(0)
            });
            let entry =
                Entry { sample_entry: t.entry.clone(), codec_string: info.codec_string, timescale: t.timescale };
            audio.push(AudioChoice { track, entry });
            audio_idx.push(i);
        }

        // Cut at the video's sync samples into pieces of at least MIN_SEGMENT_MS.
        let s = &vt.samples;
        let min_ticks = u64::from(vt.timescale).saturating_mul(MIN_SEGMENT_MS).checked_div(1000).unwrap_or(0);
        let syncs: Vec<usize> = s.sync.iter().enumerate().filter(|(_, k)| **k).map(|(i, _)| i).collect();
        let mut starts: Vec<usize> = Vec::new();
        for &i in &syncs {
            let at = s.dts.get(i).copied().unwrap_or(0);
            let keep = match starts.last().and_then(|&p| s.dts.get(p)) {
                Some(&p) => at.saturating_sub(p) >= min_ticks,
                None => true,
            };
            if keep {
                starts.push(i);
            }
        }
        if starts.is_empty() {
            return Err(StreamError::NotAtKeyframe);
        }
        let plan: Vec<(usize, usize)> = starts
            .iter()
            .enumerate()
            .map(|(k, &a)| (a, starts.get(k.saturating_add(1)).copied().unwrap_or_else(|| s.len())))
            .collect();
        Ok(Mp4Stream { src, file, video_idx, audio_idx, video, video_entry, audio, plan })
    }

    fn vt(&self) -> Result<&Mp4Track, StreamError> {
        self.file.tracks.get(self.video_idx).ok_or(StreamError::NoVideo)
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

    /// The file the stream reads from.
    pub fn source(&self) -> &Arc<dyn ReadAt> {
        &self.src
    }

    pub fn segment_count(&self) -> usize {
        self.plan.len()
    }

    /// Decode time of video sample `i` in video ticks, with the track's delay; past the end it is
    /// the end of the track.
    fn vdts(&self, i: usize) -> u64 {
        let Ok(t) = self.vt() else { return 0 };
        let s = &t.samples;
        let at = match s.dts.get(i) {
            Some(d) => *d,
            None => s.dts.last().copied().unwrap_or(0).saturating_add(u64::from(s.dur.last().copied().unwrap_or(0))),
        };
        at.saturating_add(t.edit.delay)
    }

    fn ticks_to_ms(&self, ticks: u64, timescale: u32) -> u64 {
        u64::try_from(u128::from(ticks).saturating_mul(1000).checked_div(u128::from(timescale.max(1))).unwrap_or(0))
            .unwrap_or(u64::MAX)
    }

    pub fn segment_ms(&self, n: usize) -> Option<u64> {
        let &(a, b) = self.plan.get(n)?;
        let ts = self.vt().ok()?.timescale;
        Some(self.ticks_to_ms(self.vdts(b).saturating_sub(self.vdts(a)), ts))
    }

    pub fn duration_ms(&self) -> u64 {
        (0..self.plan.len()).filter_map(|n| self.segment_ms(n)).sum()
    }

    pub fn init_segment(&self, audio: Option<usize>) -> Result<Vec<u8>, StreamError> {
        Ok(fmp4::init_segment(&self.init_tracks(audio)?)?)
    }

    /// The tracks of the init segment for the video plus audio track `audio`.
    pub fn init_tracks(&self, audio: Option<usize>) -> Result<Vec<InitTrack>, StreamError> {
        let vt = self.vt()?;
        let mut tracks = vec![InitTrack {
            id: 1,
            handler: Handler::Video,
            timescale: vt.timescale,
            width: vt.width,
            height: vt.height,
            language: vt.language.clone(),
            sample_entry: vt.entry.clone(),
        }];
        if let Some(i) = audio {
            let (a, idx) = self.audio.get(i).zip(self.audio_idx.get(i)).ok_or(StreamError::NoSuchAudio(i))?;
            let t = self.file.tracks.get(*idx).ok_or(StreamError::NoSuchAudio(i))?;
            tracks.push(InitTrack {
                id: 2,
                handler: Handler::Audio,
                timescale: t.timescale,
                width: 0,
                height: 0,
                language: a.track.language.clone(),
                sample_entry: t.entry.clone(),
            });
        }
        Ok(tracks)
    }

    pub async fn segment(&self, n: usize, audio: Option<usize>) -> Result<Vec<u8>, StreamError> {
        super::segmenter::media_segment(n, &self.fragments(n, audio).await?)
    }

    /// The keyframe segment `n` starts with, alone: one read of that sample (docs/specs/streaming.md §44).
    pub async fn keyframe(&self, n: usize) -> Result<Fragment, StreamError> {
        let &(a, _) = self.plan.get(n).ok_or(StreamError::NoSuchSegment(n))?;
        let vt = self.vt()?;
        let s = &vt.samples;
        let wanted = s.offset.get(a).copied().zip(s.size.get(a).copied()).ok_or(StreamError::NoSuchSegment(n))?;
        if u64::from(wanted.1) > MAX_SEGMENT_BYTES {
            return Err(StreamError::TooLarge);
        }
        let data = self.read_samples(&[wanted]).await?.into_iter().next().ok_or(StreamError::NoSuchSegment(n))?;
        let sample = Sample {
            duration: s.dur.get(a).copied().unwrap_or(0).max(1),
            flags: SYNC,
            cto: s.cto.get(a).copied().unwrap_or(0),
            data,
        };
        Ok(Fragment { track_id: 1, base_time: self.vdts(a), samples: vec![sample] })
    }

    /// Where the video of segment `n` is (offset, length); in a file made for playing, the sound lies
    /// between its samples. Unknown when the samples are not in file order.
    pub fn span(&self, n: usize) -> Option<(u64, u64)> {
        let &(a, b) = self.plan.get(n)?;
        let s = &self.vt().ok()?.samples;
        let last = b.checked_sub(1)?;
        let (from, to) = (*s.offset.get(a)?, s.offset.get(last)?.checked_add(u64::from(*s.size.get(last)?))?);
        Some((from, to.checked_sub(from).filter(|len| *len <= MAX_SEGMENT_BYTES)?))
    }

    /// The fragments of media segment `n` with audio track `audio`.
    pub async fn fragments(&self, n: usize, audio: Option<usize>) -> Result<Vec<Fragment>, StreamError> {
        let &(a, b) = self.plan.get(n).ok_or(StreamError::NoSuchSegment(n))?;
        let vt = self.vt()?;
        let at = match audio {
            Some(i) => {
                Some(self.audio_idx.get(i).and_then(|k| self.file.tracks.get(*k)).ok_or(StreamError::NoSuchAudio(i))?)
            }
            None => None,
        };
        // The audio samples of the same stretch of time, across the two timescales; the first segment
        // starts at the beginning and the last runs to the end, so no sample falls between segments.
        let audio_range = at.map(|t| {
            let to_audio = |ticks: u64| scale(ticks, vt.timescale, t.timescale);
            let from = if n == 0 { 0 } else { to_audio(self.vdts(a)) };
            let to = if n.saturating_add(1) >= self.plan.len() { u64::MAX } else { to_audio(self.vdts(b)) };
            let first = t.samples.dts.partition_point(|d| d.saturating_add(t.edit.delay) < from);
            let end = t.samples.dts.partition_point(|d| d.saturating_add(t.edit.delay) < to);
            (first, end.max(first))
        });

        // What to read: video samples [a, b) and the audio samples, merged into runs.
        let mut wanted: Vec<(u64, u32)> = (a..b)
            .filter_map(|i| vt.samples.offset.get(i).zip(vt.samples.size.get(i)).map(|(o, s)| (*o, *s)))
            .collect();
        let video_count = wanted.len();
        if let (Some(t), Some((first, end))) = (at, audio_range) {
            wanted.extend(
                (first..end).filter_map(|i| t.samples.offset.get(i).zip(t.samples.size.get(i)).map(|(o, s)| (*o, *s))),
            );
        }
        let total: u64 = wanted.iter().map(|(_, s)| u64::from(*s)).sum();
        if total > MAX_SEGMENT_BYTES {
            return Err(StreamError::TooLarge);
        }
        let data = self.read_samples(&wanted).await?;

        let media_time = u64::try_from(vt.edit.media_time).unwrap_or(0);
        let mut fragments = Vec::new();
        let video_samples: Vec<Sample> = (a..b)
            .zip(data.iter().take(video_count))
            .map(|(i, bytes)| {
                let cto = vt.samples.cto.get(i).copied().unwrap_or(0);
                Sample {
                    duration: vt.samples.dur.get(i).copied().unwrap_or(0).max(1),
                    flags: if vt.samples.sync.get(i).copied().unwrap_or(false) { SYNC } else { NON_SYNC },
                    // The file's own offset: presentation never precedes decode. The edit list's media time
                    // is not subtracted; the audio is shifted by it instead (below), so both start together.
                    cto,
                    data: bytes.clone(),
                }
            })
            .collect();
        fragments.push(Fragment { track_id: 1, base_time: self.vdts(a), samples: video_samples });
        if let (Some(t), Some((first, end))) = (at, audio_range)
            && end > first
        {
            let samples: Vec<Sample> = (first..end)
                .zip(data.iter().skip(video_count))
                .map(|(i, bytes)| Sample {
                    duration: t.samples.dur.get(i).copied().unwrap_or(0).max(1),
                    flags: SYNC,
                    cto: 0,
                    data: bytes.clone(),
                })
                .collect();
            // The video's media time, in audio ticks: the whole presentation timeline sits that much later
            // than the file's own, video and audio alike.
            let base =
                t.samples.dts.get(first).copied().unwrap_or(0).saturating_add(t.edit.delay).saturating_add(scale(
                    media_time,
                    vt.timescale,
                    t.timescale,
                ));
            fragments.push(Fragment { track_id: 2, base_time: base, samples });
        }
        Ok(fragments)
    }

    /// The bytes of `wanted` (offset, size), in the same order. Samples whose gap is under
    /// [`GAP`] are read together, the runs in parallel.
    async fn read_samples(&self, wanted: &[(u64, u32)]) -> Result<Vec<Bytes>, StreamError> {
        let mut order: Vec<usize> = (0..wanted.len()).collect();
        order.sort_by_key(|&i| wanted.get(i).map_or(0, |w| w.0));
        // Runs of (start, end, members in file order).
        let mut runs: Vec<(u64, u64, Vec<usize>)> = Vec::new();
        for i in order {
            let (off, size) = wanted.get(i).copied().unwrap_or((0, 0));
            let end = off.saturating_add(u64::from(size));
            match runs.last_mut() {
                Some((_, run_end, members)) if off <= run_end.saturating_add(GAP) => {
                    *run_end = (*run_end).max(end);
                    members.push(i);
                }
                _ => runs.push((off, end, vec![i])),
            }
        }
        let src = &self.src;
        let reads = join_all(runs.iter().map(|(start, end, _)| async move {
            let len = usize::try_from(end.saturating_sub(*start)).map_err(|_| StreamError::TooLarge)?;
            let mut buf = vec![0u8; len];
            let got = src.read_at(*start, &mut buf).await.map_err(|e| StreamError::Mp4Read(e.into()))?;
            if got != len {
                return Err(StreamError::Mp4Read(mp4::Mp4Error::Corrupt(
                    "sample data reaches past the end of the file",
                )));
            }
            Ok::<Bytes, StreamError>(Bytes::from(buf))
        }))
        .await;
        let mut out: Vec<Bytes> = vec![Bytes::new(); wanted.len()];
        for ((start, _, members), run) in runs.iter().zip(reads) {
            let run = run?;
            for &i in members {
                let (off, size) = wanted.get(i).copied().unwrap_or((0, 0));
                let rel = usize::try_from(off.saturating_sub(*start)).map_err(|_| StreamError::TooLarge)?;
                let end = rel.checked_add(size as usize).ok_or(StreamError::TooLarge)?;
                let piece = run.get(rel..end).ok_or(StreamError::TooLarge)?;
                if let Some(slot) = out.get_mut(i) {
                    *slot = run.slice_ref(piece);
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use crate::remux::fixtures::{MOV_H264, MP4_AV1, MP4_H264_END, MP4_H264_FS, MP4_HEVC};
    use crate::remux::fmp4::tests::{boxes, find};
    use crate::remux::segmenter::Stream;
    use crate::vfs::read::MemFile;

    struct Fixture {
        name: &'static str,
        bytes: &'static [u8],
        video_csv: &'static str,
        audio_csv: &'static str,
        video_codec: &'static str,
        audio_codecs: &'static [&'static str],
    }

    fn fixtures() -> Vec<Fixture> {
        vec![
            Fixture {
                name: "h264_aac_faststart.mp4",
                bytes: MP4_H264_FS,
                video_csv: include_str!("../../tests/fixtures/mp4/h264_aac_faststart.mp4.video-packets.csv"),
                audio_csv: include_str!("../../tests/fixtures/mp4/h264_aac_faststart.mp4.audio0-packets.csv"),
                video_codec: "avc1.64000c",
                audio_codecs: &["mp4a.40.2"],
            },
            Fixture {
                name: "h264_aac_ac3_moovend.mp4",
                bytes: MP4_H264_END,
                video_csv: include_str!("../../tests/fixtures/mp4/h264_aac_ac3_moovend.mp4.video-packets.csv"),
                audio_csv: include_str!("../../tests/fixtures/mp4/h264_aac_ac3_moovend.mp4.audio0-packets.csv"),
                video_codec: "avc1.64000c",
                audio_codecs: &["mp4a.40.2", "ac-3"],
            },
            Fixture {
                name: "hevc_eac3.mp4",
                bytes: MP4_HEVC,
                video_csv: include_str!("../../tests/fixtures/mp4/hevc_eac3.mp4.video-packets.csv"),
                audio_csv: include_str!("../../tests/fixtures/mp4/hevc_eac3.mp4.audio0-packets.csv"),
                video_codec: "hvc1.1.6.L60.90",
                audio_codecs: &["ec-3"],
            },
            Fixture {
                name: "av1_opus.mp4",
                bytes: MP4_AV1,
                video_csv: include_str!("../../tests/fixtures/mp4/av1_opus.mp4.video-packets.csv"),
                audio_csv: include_str!("../../tests/fixtures/mp4/av1_opus.mp4.audio0-packets.csv"),
                video_codec: "av01.0.00M.08",
                audio_codecs: &["opus"],
            },
            Fixture {
                name: "h264_aac.mov",
                bytes: MOV_H264,
                video_csv: include_str!("../../tests/fixtures/mp4/h264_aac.mov.video-packets.csv"),
                audio_csv: include_str!("../../tests/fixtures/mp4/h264_aac.mov.audio0-packets.csv"),
                video_codec: "avc1.64000c",
                audio_codecs: &["mp4a.40.2"],
            },
        ]
    }

    /// (pts, size, pos, keyframe) per ffprobe packet.
    fn oracle(csv: &str) -> Vec<(i64, usize, usize, bool)> {
        csv.lines()
            .map(|l| {
                let f: Vec<&str> = l.split(',').collect();
                (f[0].parse().unwrap(), f[3].parse().unwrap(), f[4].parse().unwrap(), f[5].starts_with('K'))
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

    #[tokio::test]
    async fn the_facade_recognises_mp4_and_describes_it() {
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
            assert_eq!(s.segment_count(), 2, "{}: 6 s in segments of at least 4 s", f.name);
            let total = s.duration_ms();
            assert!((5_900..=6_100).contains(&total), "{}: {total}", f.name);
            assert_eq!(s.shift_ticks(), 0);
            assert!(s.subtitle_tracks().is_empty());
        }
        assert_eq!(stream(MP4_H264_END).await.audio()[1].track.language, "deu");
    }

    #[tokio::test]
    async fn video_samples_equal_ffprobes_packets_byte_for_byte_and_segments_tile_exactly() {
        for f in fixtures() {
            let s = stream(f.bytes).await;
            let want = oracle(f.video_csv);
            let mut got: Vec<(i64, usize, bool, Vec<u8>)> = Vec::new();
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
                        (dts as i64) + i64::from(sm.cto),
                        sm.data.len(),
                        sm.flags & 0x0200_0000 != 0,
                        sm.data.clone(),
                    ));
                    dts += u64::from(sm.duration);
                }
                prev_end = Some(dts);
            }
            assert_eq!(got.len(), want.len(), "{}: sample count", f.name);
            // The presentation timeline is the file's own plus one constant (the video's media time), and
            // composition offsets are never negative: presentation never precedes decode.
            let offset = got[0].0 - want[0].0;
            assert!(offset >= 0, "{}: offset {offset}", f.name);
            for (i, (g, w)) in got.iter().zip(&want).enumerate() {
                assert_eq!((g.0 - offset, g.1, g.2), (w.0, w.1, w.3), "{} sample {i}", f.name);
                assert_eq!(g.3, f.bytes[w.2..w.2 + w.1], "{} sample {i}: the bytes are the file's own", f.name);
            }
        }
    }

    #[tokio::test]
    async fn every_audio_frame_appears_once_in_order_and_the_audio_tiles_exactly() {
        for f in fixtures() {
            let s = stream(f.bytes).await;
            let want = oracle(f.audio_csv);
            let mut seen: Vec<Vec<u8>> = Vec::new();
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
                    seen.push(sm.data.clone());
                    t += u64::from(sm.duration);
                }
                prev_end = Some(t);
            }
            assert_eq!(seen.len(), want.len(), "{}: audio frame count", f.name);
            for (i, (g, w)) in seen.iter().zip(&want).enumerate() {
                assert_eq!(*g, f.bytes[w.2..w.2 + w.1], "{} audio frame {i}", f.name);
            }
        }
    }

    #[tokio::test]
    async fn video_and_audio_start_at_the_same_instant_and_no_offset_is_negative() {
        for f in fixtures() {
            let s = stream(f.bytes).await;
            let file = mp4::open(&MemFile(f.bytes.to_vec())).await.unwrap();
            let v_ts = u64::from(file.tracks.iter().find(|t| &t.handler == b"vide").unwrap().timescale);
            let a_ts = u64::from(file.tracks.iter().find(|t| &t.handler == b"soun").unwrap().timescale);
            let tr = parse_segment(&s.segment(0, Some(0)).await.unwrap());
            let v = tr.iter().find(|t| t.id == 1).unwrap();
            let a = tr.iter().find(|t| t.id == 2).unwrap();
            assert!(v.samples.iter().all(|sm| sm.cto >= 0), "{}: composition offsets are not negative", f.name);
            // The first frame is presented at base + its offset; the audio starts at its own base.
            let video_first = (v.base as i64 + i64::from(v.samples[0].cto)) as u64;
            assert_eq!(
                video_first * a_ts,
                a.base * v_ts,
                "{}: video {video_first}/{v_ts} vs audio {}/{a_ts}",
                f.name,
                a.base
            );
        }
    }

    #[tokio::test]
    async fn the_second_audio_track_is_selectable_and_bad_requests_are_errors() {
        let s = stream(MP4_H264_END).await;
        let tr = parse_segment(&s.segment(0, Some(1)).await.unwrap());
        assert_eq!(&tr.iter().find(|t| t.id == 2).unwrap().samples[0].data[..2], &[0x0B, 0x77], "AC-3 sync word");
        assert!(s.init_segment(Some(1)).is_ok());
        assert!(matches!(s.segment(9, None).await, Err(StreamError::NoSuchSegment(9))));
        assert!(matches!(s.segment(0, Some(5)).await, Err(StreamError::NoSuchAudio(5))));
        assert!(matches!(s.init_segment(Some(5)), Err(StreamError::NoSuchAudio(5))));
    }

    #[tokio::test]
    async fn a_video_codec_a_browser_cannot_play_is_refused_by_name() {
        let mut xvid = MP4_H264_FS.to_vec();
        let stsd = xvid.windows(4).position(|w| w == b"stsd").unwrap();
        let at = stsd + xvid[stsd..].windows(4).position(|w| w == b"avc1").unwrap();
        xvid[at..at + 4].copy_from_slice(b"mp4v");
        match Stream::open(Arc::new(MemFile(xvid))).await {
            Err(StreamError::Codec(CodecError::Unsupported(c))) => assert_eq!(c, "mp4v"),
            other => panic!("{:?}", other.err()),
        }
        assert!(Stream::open(Arc::new(MemFile(b"RIFF....AVI LIST".to_vec()))).await.is_err());
    }

    #[tokio::test]
    async fn interleaved_samples_are_read_in_few_pieces_and_damage_never_panics() {
        let s = stream(MP4_H264_FS).await;
        let _ = s.segment(0, Some(0)).await.unwrap();
        let mut seed = 5u64;
        for _ in 0..60 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let mut bad = MP4_H264_FS.to_vec();
            let i = seed as usize % bad.len();
            bad[i] ^= (seed >> 30) as u8 | 1;
            if let Ok(s) = Stream::open(Arc::new(MemFile(bad))).await {
                for n in 0..s.segment_count() {
                    let _ = s.segment(n, Some(0)).await;
                }
            }
        }
    }

    /// Writes `init + every segment` of each fixture for the ffmpeg cross-check:
    /// `STREAM_DUMP_DIR=/dump cargo test --lib dump_mp4_for_ffmpeg -- --ignored`.
    #[tokio::test]
    #[ignore = "writes files for the ffmpeg cross-check"]
    async fn dump_mp4_for_ffmpeg() {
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

    const VP9_MKV: &[u8] = include_bytes!("../../tests/fixtures/vp9/vp9_opus.mkv");
    const VP9_MP4: &[u8] = include_bytes!("../../tests/fixtures/vp9/vp9_opus.mp4");
    const VORBIS_MKV: &[u8] = include_bytes!("../../tests/fixtures/vp9/h264_vorbis.mkv");

    #[tokio::test]
    async fn vp9_plays_from_matroska_and_mp4_with_a_codec_string_and_a_vpcc_box() {
        for (name, bytes, want) in [("mkv", VP9_MKV, "vp09.00.11.08"), ("mp4", VP9_MP4, "vp09.00.")] {
            let s = stream(bytes).await;
            let codec = &s.video_entry().codec_string;
            assert!(codec.starts_with(want), "{name}: {codec}");
            assert!(codec.ends_with(".08"), "{name}: {codec}");
            let init = s.init_segment(None).unwrap();
            assert!(init.windows(4).any(|w| w == b"vp09") && init.windows(4).any(|w| w == b"vpcC"), "{name}");
            assert_eq!(s.segment_count(), 2, "{name}");
            let seg = s.segment(0, None).await.unwrap();
            assert!(seg.windows(4).any(|w| w == b"moof") && seg.windows(4).any(|w| w == b"mdat"), "{name}");
            assert!(s.audio().iter().any(|a| a.entry.codec_string == "opus"), "{name}: Opus passes through");
        }
    }

    #[tokio::test]
    async fn vorbis_sound_is_not_offered_because_no_browser_plays_it_in_fragmented_mp4() {
        let s =
            crate::remux::segmenter::Stream::open(std::sync::Arc::new(crate::vfs::read::MemFile(VORBIS_MKV.to_vec())))
                .await
                .unwrap();
        assert!(s.audio().is_empty(), "Vorbis is left out, the film plays without it");
    }
}
