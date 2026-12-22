//! AVI to HLS segments (docs/specs/streaming.md §15.3). AVI stores no presentation times and no
//! decoder configuration: frame times come from the stream header's rate and scale, the display
//! order of H.264 B-frames from the picture order counts in the slice headers, and `avcC` from the
//! SPS and PPS in the stream. Segments are pure functions of (file, index, audio track).

use std::collections::HashMap;
use std::sync::Arc;

use bytes::Bytes;
use futures_util::future::join_all;

use super::avc::{self, Pps, SliceInfo, Sps};
use super::avi::{self, AviError, AviFile, AviTrack, Chunk, Kind};
use super::codec::{self, CodecError, Entry};
use super::fmp4::{self, Fragment, Handler, InitTrack, NON_SYNC, SYNC, Sample};
use super::mkv::{AudioInfo, Colour, Track, TrackKind, VideoInfo};
use super::segmenter::{AudioChoice, MIN_SEGMENT_MS, OpenOptions, StreamError};
use super::transcode::{self, Prepared};
use crate::vfs::read::ReadAt;

/// Samples closer than this in the file are read in one piece (interleaved audio and video).
const GAP: u64 = 128 << 10;
const MAX_SEGMENT_BYTES: u64 = 384 << 20;
/// Frames whose slice headers measure the display delay, and how much of each is read for it.
const PROBE_FRAMES: usize = 48;
const PROBE_BYTES: u32 = 8 << 10;
/// The video timescale is a multiple of the frame rate of at least this many ticks per second.
const MIN_TIMESCALE: u32 = 90_000;
const MAX_RATE: u32 = 1_000_000;
/// What an XviD or DivX stream is called in a refusal (§17).
const MPEG4_ASP: &str = "MPEG-4 part 2 (XviD/DivX)";

/// A failed conversion, as the error the player is told about.
fn convert_error(e: transcode::ConvertError) -> StreamError {
    match e {
        transcode::ConvertError::Unsupported(what) => StreamError::Codec(CodecError::Unsupported(what.to_owned())),
        other => StreamError::Convert(other.to_string()),
    }
}

fn bad(m: &'static str) -> StreamError {
    StreamError::Avi(AviError::Corrupt(m))
}

/// The bytes of `wanted` (offset, size), in the same order. Samples whose gap is under [`GAP`] are
/// read together, the runs in parallel.
pub(super) async fn read_runs(src: &Arc<dyn ReadAt>, wanted: &[(u64, u32)]) -> Result<Vec<Bytes>, StreamError> {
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
    let reads = join_all(runs.iter().map(|(start, end, _)| async move {
        let len = usize::try_from(end.saturating_sub(*start)).map_err(|_| StreamError::TooLarge)?;
        let mut buf = vec![0u8; len];
        let got = src.read_at(*start, &mut buf).await.map_err(|e| StreamError::Avi(e.into()))?;
        if got != len {
            return Err(bad("sample data reaches past the end of the file"));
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

/// `ticks` of a clock with `from` ticks per second in one with `to`, rounded down.
fn scale(ticks: u64, from: u64, to: u64) -> u64 {
    u64::try_from(u128::from(ticks).saturating_mul(u128::from(to)).checked_div(u128::from(from.max(1))).unwrap_or(0))
        .unwrap_or(u64::MAX)
}

fn printable(c: [u8; 4]) -> String {
    let s: String = c.iter().map(|b| if b.is_ascii_graphic() || *b == b' ' { char::from(*b) } else { '?' }).collect();
    s.trim().to_owned()
}

/// The video's clock: frame period = scale/rate. The timescale is a multiple of the rate so every
/// frame time is a whole number of ticks. Returns it with the decode time of each sample and one past
/// the end.
fn video_timeline(vt: &AviTrack, samples: &VideoSamples) -> (u32, Vec<u64>) {
    let k = MIN_TIMESCALE.div_ceil(vt.rate).max(1);
    let timescale = vt.rate.saturating_mul(k);
    let tick = u64::from(vt.scale).saturating_mul(u64::from(k));
    let mut dts = Vec::with_capacity(samples.chunks.len().saturating_add(1));
    let mut at = 0u64;
    for p in &samples.periods {
        dts.push(at);
        at = at.saturating_add(tick.saturating_mul(u64::from(*p)));
    }
    dts.push(at);
    (timescale, dts)
}

/// The audio streams the player can use; the first frame is read for AC-3's configuration.
async fn collect_audio(
    file: &AviFile,
    video_index: usize,
    src: &Arc<dyn ReadAt>,
) -> Result<(Vec<AudioChoice>, Vec<AudioTrack>), StreamError> {
    let mut audio = Vec::new();
    let mut atracks = Vec::new();
    for (i, t) in file.tracks.iter().enumerate() {
        if i == video_index || t.kind != Kind::Audio || t.chunks.is_empty() {
            continue;
        }
        let first_chunk = t.chunks.iter().find(|c| c.size > 0);
        let first_frame = match first_chunk {
            Some(c) => Some(read_head(src, c, 4096).await?),
            None => None,
        };
        let Some((choice, chunks, dts, sample_rate)) = audio_choice(t, first_frame.as_deref(), audio.is_empty()) else {
            continue;
        };
        audio.push(choice);
        atracks.push(AudioTrack { chunks, dts, sample_rate });
    }
    Ok((audio, atracks))
}
enum VideoCodec {
    H264,
    /// MPEG-4 part 2: not playable as it is, converted to H.264 when allowed (§17).
    Mpeg4Asp,
    Refused(String),
}

fn video_codec(compression: [u8; 4]) -> VideoCodec {
    let mut upper = compression;
    upper.make_ascii_uppercase();
    let name = match &upper {
        b"H264" | b"X264" | b"AVC1" | b"DAVC" | b"VSSH" | b"Z264" => return VideoCodec::H264,
        b"XVID" | b"DIVX" | b"DX50" | b"MP4V" | b"FMP4" | b"3IV2" | b"MP4S" | b"M4S2" | b"RMP4" | b"SEDG" | b"BLZ0"
        | b"DXGM" | b"FVFW" => return VideoCodec::Mpeg4Asp,
        b"MP41" | b"MP42" | b"MP43" | b"MPG4" | b"DIV1" | b"DIV2" | b"DIV3" | b"DIV4" | b"DIV5" | b"DIV6" | b"COL1" => {
            "Microsoft MPEG-4".to_owned()
        }
        b"WMV1" | b"WMV2" | b"WMV3" | b"WVC1" | b"WMVA" | b"WMVP" | b"WVP2" => "WMV".to_owned(),
        b"MJPG" | b"AVRN" | b"LJPG" => "Motion JPEG".to_owned(),
        b"HEVC" | b"HEV1" | b"HVC1" | b"H265" | b"X265" => "HEVC in AVI".to_owned(),
        b"MPG1" | b"MPG2" | b"MPEG" | b"MP2V" => "MPEG-1/2 video".to_owned(),
        b"VP80" | b"VP90" | b"AV01" => printable(compression),
        [0, 0, 0, 0] | b"DIB " => "uncompressed video".to_owned(),
        _ => format!("AVI video codec {}", printable(compression)),
    };
    VideoCodec::Refused(name)
}

/// What the player needs to tell about a decoded H.264 stream.
struct H264 {
    /// Annex B samples (start codes) to be converted; otherwise they are length-prefixed already.
    annexb: bool,
    len_size: usize,
    spses: HashMap<u32, Sps>,
    ppses: HashMap<u32, Pps>,
    log2_max_poc_lsb: u32,
}

impl H264 {
    fn nals<'a>(&self, frame: &'a [u8]) -> Vec<&'a [u8]> {
        if self.annexb { avc::split_annexb(frame) } else { avc::split_length_prefixed(frame, self.len_size) }
    }

    /// The first slice's order count data of each frame; parameter sets met on the way count.
    fn slice_infos(&self, frames: &[&[u8]]) -> Vec<Option<SliceInfo>> {
        let (mut spses, mut ppses) = (self.spses.clone(), self.ppses.clone());
        frames
            .iter()
            .map(|f| {
                let nals = self.nals(f);
                for n in &nals {
                    match avc::nal_type(n) {
                        7 => {
                            if let Some(s) = avc::parse_sps(n) {
                                spses.insert(s.id, s);
                            }
                        }
                        8 => {
                            if let Some((id, p)) = avc::parse_pps(n) {
                                ppses.insert(id, p);
                            }
                        }
                        _ => {}
                    }
                }
                let vcl = nals.iter().find(|n| matches!(avc::nal_type(n), 1 | 5))?;
                avc::slice_info_nal(vcl, &spses, &ppses)
            })
            .collect()
    }

    fn convert(&self, frame: &[u8]) -> Vec<u8> {
        if self.annexb { avc::to_length_prefixed(frame) } else { frame.to_vec() }
    }
}

struct AudioTrack {
    chunks: Vec<Chunk>,
    /// Start of each chunk in the track's sample rate.
    dts: Vec<u64>,
    sample_rate: u32,
}

pub struct AviStream {
    src: Arc<dyn ReadAt>,
    video: Track,
    video_entry: Entry,
    audio: Vec<AudioChoice>,
    atracks: Vec<AudioTrack>,
    h264: H264,
    chunks: Vec<Chunk>,
    /// Decode time of each video sample, in video ticks, and one past the end.
    dts: Vec<u64>,
    /// Video ticks per second.
    timescale: u64,
    /// Video sample ranges `[first, end)`, one per segment.
    plan: Vec<(usize, usize)>,
    /// The display delay in video ticks: every presentation time is this much after its decode time.
    shift: u64,
    /// Set when the video is MPEG-4 part 2 and plays through the converter.
    converted: Option<Converted>,
}

/// A stream whose MPEG-4 part 2 video is converted to H.264 segment by segment (§17).
struct Converted {
    prepared: Prepared,
}

struct VideoSamples {
    chunks: Vec<Chunk>,
    /// Frame durations in frame periods (a chunk of size 0 is a dropped frame: the previous one lasts on).
    periods: Vec<u32>,
}

fn video_samples(t: &AviTrack) -> VideoSamples {
    let mut chunks: Vec<Chunk> = Vec::new();
    let mut periods: Vec<u32> = Vec::new();
    for c in &t.chunks {
        if c.size == 0 {
            if let Some(p) = periods.last_mut() {
                *p = p.saturating_add(1);
            }
        } else {
            chunks.push(*c);
            periods.push(1);
        }
    }
    VideoSamples { chunks, periods }
}

async fn read_head(src: &Arc<dyn ReadAt>, c: &Chunk, max: u32) -> Result<Vec<u8>, StreamError> {
    let len = c.size.min(max) as usize;
    let mut buf = vec![0u8; len];
    let n = src.read_at(c.offset, &mut buf).await.map_err(|e| StreamError::Avi(e.into()))?;
    buf.truncate(n);
    Ok(buf)
}

fn audio_choice(
    t: &AviTrack,
    first_frame: Option<&[u8]>,
    first: bool,
) -> Option<(AudioChoice, Vec<Chunk>, Vec<u64>, u32)> {
    let f = t.audio_format()?;
    let codec_id = match f.tag {
        0x55 => "A_MPEG/L3",
        0xFF => "A_AAC",
        // DTS (core; DTS-HD extension bytes after it are ignored).
        0x2001 => "A_DTS",
        0x2000 => {
            // E-AC-3 travels under the AC-3 tag: the bitstream id says which.
            if first_frame.and_then(|b| b.get(5)).is_some_and(|b| b >> 3 > 10) { "A_EAC3" } else { "A_AC3" }
        }
        _ => return None,
    };
    // The WAVEFORMATEX of a DTS track often lies about channels and rate; the frame header does not.
    let (rate, channels) = match (codec_id, first_frame.and_then(|b| crate::codec::dts::parse_header(b).ok())) {
        ("A_DTS", Some(h)) => (h.sample_rate, u32::try_from(h.channels()).ok()?),
        _ => (f.rate, u32::from(f.channels)),
    };
    let track = Track {
        number: 0,
        uid: 0,
        kind: TrackKind::Audio,
        codec_id: codec_id.to_owned(),
        codec_private: if codec_id == "A_AAC" { f.extra.to_vec() } else { Vec::new() },
        language: "und".to_owned(),
        name: String::new(),
        default: first,
        forced: false,
        default_duration_ns: None,
        video: None,
        audio: Some(AudioInfo { sample_rate: f64::from(rate), channels, bit_depth: None }),
        header_strip: None,
        zlib: false,
        unsupported: None,
    };
    let entry = codec::audio_entry(&track, first_frame).ok()?;
    if t.scale == 0 || t.rate == 0 {
        return None;
    }
    // Empty chunks are padding. Time is the stream's own: one scale/rate period per chunk (variable
    // size) or per `sample_size` bytes (fixed size).
    let chunks: Vec<Chunk> = t.chunks.iter().filter(|c| c.size > 0).copied().collect();
    let per = u128::from(t.sample_size.max(1));
    let (mut cum, mut dts) = (0u128, Vec::with_capacity(chunks.len()));
    for c in &chunks {
        let ticks = cum
            .saturating_mul(u128::from(t.scale))
            .saturating_mul(u128::from(entry.timescale))
            .checked_div(u128::from(t.rate).saturating_mul(per))?;
        dts.push(u64::try_from(ticks).ok()?);
        cum = cum.saturating_add(if t.sample_size == 0 { 1 } else { u128::from(c.size) });
    }
    let end = cum
        .saturating_mul(u128::from(t.scale))
        .saturating_mul(u128::from(entry.timescale))
        .checked_div(u128::from(t.rate).saturating_mul(per))?;
    dts.push(u64::try_from(end).ok()?);
    let rate = entry.timescale;
    Some((AudioChoice { track, entry }, chunks, dts, rate))
}

impl AviStream {
    pub async fn open(src: Arc<dyn ReadAt>) -> Result<Self, StreamError> {
        Self::open_with(src, &OpenOptions::default()).await
    }

    pub async fn open_with(src: Arc<dyn ReadAt>, opts: &OpenOptions) -> Result<Self, StreamError> {
        let file: AviFile = avi::open(src.as_ref()).await?;
        let (vi, vt) = file
            .tracks
            .iter()
            .enumerate()
            .find(|(_, t)| t.kind == Kind::Video && !t.chunks.is_empty())
            .ok_or(StreamError::NoVideo)?;
        let vf = vt.video_format().ok_or_else(|| bad("video format"))?;
        match video_codec(vf.compression) {
            VideoCodec::Refused(name) => return Err(StreamError::Codec(CodecError::Unsupported(name))),
            VideoCodec::Mpeg4Asp if !opts.convert_video => {
                return Err(StreamError::Codec(CodecError::Unsupported(MPEG4_ASP.to_owned())));
            }
            VideoCodec::Mpeg4Asp => return Self::open_converted(src, &file, vi).await,
            VideoCodec::H264 => {}
        }
        if vf.width == 0 || vf.height == 0 || vf.width > 16_384 || vf.height > 16_384 {
            return Err(bad("video size"));
        }
        if vt.scale == 0 || vt.rate == 0 || vt.rate > MAX_RATE || vt.scale > MAX_RATE {
            return Err(bad("video frame rate"));
        }
        let samples = video_samples(vt);
        let first_key = samples.chunks.iter().position(|c| c.key).ok_or(StreamError::NotAtKeyframe)?;
        let key_chunk = samples.chunks.get(first_key).ok_or(StreamError::NotAtKeyframe)?;
        let key_data = read_head(&src, key_chunk, 256 << 10).await?;

        // The decoder configuration: length-prefixed files carry an avcC, Annex B ones the SPS/PPS.
        let annexb = avc::is_annexb(&key_data);
        let mut h264 = H264 { annexb, len_size: 4, spses: HashMap::new(), ppses: HashMap::new(), log2_max_poc_lsb: 8 };
        let avcc = if !annexb {
            if vf.extra.first() != Some(&1) || vf.extra.len() < 7 {
                return Err(StreamError::Codec(CodecError::Unsupported(
                    "H.264 without a decoder configuration".into(),
                )));
            }
            h264.len_size = usize::from(vf.extra.get(4).copied().unwrap_or(3) & 3).saturating_add(1);
            vf.extra.to_vec()
        } else {
            let mut sets: Vec<&[u8]> = Vec::new();
            if avc::is_annexb(vf.extra) {
                sets.extend(avc::split_annexb(vf.extra));
            }
            sets.extend(avc::split_annexb(&key_data));
            let mut sps_nals: Vec<&[u8]> = Vec::new();
            let mut pps_nals: Vec<&[u8]> = Vec::new();
            for n in sets {
                match avc::nal_type(n) {
                    7 if !sps_nals.contains(&n) => sps_nals.push(n),
                    8 if !pps_nals.contains(&n) => pps_nals.push(n),
                    _ => {}
                }
            }
            if sps_nals.is_empty() || pps_nals.is_empty() {
                return Err(bad("no SPS and PPS in the first keyframe"));
            }
            avc::build_avcc(&sps_nals, &pps_nals).ok_or_else(|| bad("H.264 parameter sets"))?
        };
        // Parameter sets for the slice headers.
        let param_nals: Vec<&[u8]> = if annexb {
            avc::split_annexb(vf.extra).into_iter().chain(avc::split_annexb(&key_data)).collect()
        } else {
            Vec::new()
        };
        for n in &param_nals {
            match avc::nal_type(n) {
                7 => {
                    if let Some(s) = avc::parse_sps(n) {
                        h264.spses.insert(s.id, s);
                    }
                }
                8 => {
                    if let Some((id, p)) = avc::parse_pps(n) {
                        h264.ppses.insert(id, p);
                    }
                }
                _ => {}
            }
        }
        if !annexb {
            let record = avcc.get(5..).unwrap_or_default();
            let mut at = 0usize;
            let n_sps = usize::from(record.first().copied().unwrap_or(0) & 0x1F);
            let mut rest = record.get(1..).unwrap_or_default();
            for _ in 0..n_sps {
                let len = usize::from(u16::from_be_bytes([
                    rest.first().copied().unwrap_or(0),
                    rest.get(1).copied().unwrap_or(0),
                ]));
                if let Some(s) = rest.get(2..2usize.saturating_add(len)).and_then(avc::parse_sps) {
                    h264.spses.insert(s.id, s);
                }
                rest = rest.get(2usize.saturating_add(len)..).unwrap_or_default();
                at = at.saturating_add(1);
            }
            let n_pps = usize::from(rest.first().copied().unwrap_or(0));
            rest = rest.get(1..).unwrap_or_default();
            for _ in 0..n_pps {
                let len = usize::from(u16::from_be_bytes([
                    rest.first().copied().unwrap_or(0),
                    rest.get(1).copied().unwrap_or(0),
                ]));
                if let Some((id, p)) = rest.get(2..2usize.saturating_add(len)).and_then(avc::parse_pps) {
                    h264.ppses.insert(id, p);
                }
                rest = rest.get(2usize.saturating_add(len)..).unwrap_or_default();
            }
            let _ = at;
        }
        if let Some(s) = h264.spses.values().next() {
            h264.log2_max_poc_lsb = s.log2_max_poc_lsb;
        }

        let (timescale, dts) = video_timeline(vt, &samples);

        let track = Track {
            number: 1,
            uid: 0,
            kind: TrackKind::Video,
            codec_id: "V_MPEG4/ISO/AVC".to_owned(),
            codec_private: avcc,
            language: "und".to_owned(),
            name: String::new(),
            default: true,
            forced: false,
            default_duration_ns: Some(
                u64::try_from(
                    u128::from(vt.scale).saturating_mul(1_000_000_000).checked_div(u128::from(vt.rate)).unwrap_or(0),
                )
                .unwrap_or(0),
            ),
            video: Some(VideoInfo { width: vf.width, height: vf.height, colour: Colour::default() }),
            audio: None,
            header_strip: None,
            zlib: false,
            unsupported: None,
        };
        let mut video_entry = codec::video_entry(&track)?;
        video_entry.timescale = timescale;

        // Cut at the keyframes into pieces of at least MIN_SEGMENT_MS.
        let min_ticks = u64::from(timescale).saturating_mul(MIN_SEGMENT_MS).checked_div(1000).unwrap_or(0);
        let mut starts: Vec<usize> = Vec::new();
        for (i, _) in samples.chunks.iter().enumerate().filter(|(_, c)| c.key) {
            let at = dts.get(i).copied().unwrap_or(0);
            let keep = match starts.last().and_then(|&p| dts.get(p)) {
                Some(&p) => at.saturating_sub(p) >= min_ticks,
                None => true,
            };
            if keep {
                starts.push(i);
            }
        }
        let plan: Vec<(usize, usize)> = starts
            .iter()
            .enumerate()
            .map(|(k, &a)| (a, starts.get(k.saturating_add(1)).copied().unwrap_or(samples.chunks.len())))
            .collect();
        if plan.is_empty() {
            return Err(StreamError::NotAtKeyframe);
        }

        let (audio, atracks) = collect_audio(&file, vi, &src).await?;

        let mut s = AviStream {
            src,
            video: track,
            video_entry,
            audio,
            atracks,
            h264,
            chunks: samples.chunks,
            dts,
            timescale: u64::from(timescale),
            plan,
            shift: 0,
            converted: None,
        };
        s.shift = s.measure_shift().await?;
        Ok(s)
    }

    /// An MPEG-4 part 2 stream: the playlist is cut every `SEGMENT_MS` by time (the converter starts
    /// every segment with an IDR picture), and the init segment describes the H.264 the converter writes.
    async fn open_converted(src: Arc<dyn ReadAt>, file: &AviFile, vi: usize) -> Result<Self, StreamError> {
        let vt = file.tracks.get(vi).ok_or(StreamError::NoVideo)?;
        let vf = vt.video_format().ok_or_else(|| bad("video format"))?;
        if vt.scale == 0 || vt.rate == 0 || vt.rate > MAX_RATE || vt.scale > MAX_RATE {
            return Err(bad("video frame rate"));
        }
        let samples = video_samples(vt);
        let first_key = samples.chunks.iter().position(|c| c.key).ok_or(StreamError::NotAtKeyframe)?;
        let key_chunk = samples.chunks.get(first_key).ok_or(StreamError::NotAtKeyframe)?;
        let key_data = read_head(&src, key_chunk, 4 << 20).await?;
        let prepared = Prepared::new(vf.extra, &key_data, vt.rate, vt.scale).map_err(convert_error)?;
        let (timescale, dts) = video_timeline(vt, &samples);

        let track = Track {
            number: 1,
            uid: 0,
            kind: TrackKind::Video,
            codec_id: "V_MPEG4/ISO/AVC".to_owned(),
            codec_private: prepared.avcc.clone(),
            language: "und".to_owned(),
            name: String::new(),
            default: true,
            forced: false,
            default_duration_ns: None,
            video: Some(VideoInfo { width: prepared.width, height: prepared.height, colour: Colour::default() }),
            audio: None,
            header_strip: None,
            zlib: false,
            unsupported: None,
        };
        let mut video_entry = codec::video_entry(&track)?;
        video_entry.timescale = timescale;

        // Segments of about SEGMENT_MS: a sample starts one when its time passes the next multiple.
        let step = u64::from(timescale).saturating_mul(transcode::SEGMENT_MS).checked_div(1000).unwrap_or(1).max(1);
        let count = samples.chunks.len();
        let mut starts: Vec<usize> = vec![0];
        let mut next = step;
        for (i, t) in dts.iter().enumerate().take(count) {
            if *t >= next {
                starts.push(i);
                next = t.saturating_sub(t.checked_rem(step).unwrap_or(0)).saturating_add(step);
            }
        }
        let plan: Vec<(usize, usize)> = starts
            .iter()
            .enumerate()
            .map(|(k, &a)| (a, starts.get(k.saturating_add(1)).copied().unwrap_or(count)))
            .collect();

        let (audio, atracks) = collect_audio(file, vi, &src).await?;
        let h264 =
            H264 { annexb: false, len_size: 4, spses: HashMap::new(), ppses: HashMap::new(), log2_max_poc_lsb: 8 };
        Ok(AviStream {
            src,
            video: track,
            video_entry,
            audio,
            atracks,
            h264,
            chunks: samples.chunks,
            dts,
            timescale: u64::from(timescale),
            plan,
            shift: 0,
            converted: Some(Converted { prepared }),
        })
    }

    /// The pictures `a..b` as H.264 samples: the packets are read from the keyframe at or before `a`,
    /// decoded, and the pictures of the segment encoded again.
    async fn converted_samples(&self, c: &Converted, a: usize, b: usize) -> Result<Vec<Sample>, StreamError> {
        let key = (0..=a).rev().find(|&i| self.chunks.get(i).is_some_and(|c| c.key)).unwrap_or(0);
        let end = b.saturating_add(transcode::lag()).min(self.chunks.len());
        let wanted: Vec<(u64, u32)> =
            (key..end).filter_map(|i| self.chunks.get(i)).map(|c| (c.offset, c.size)).collect();
        let total: u64 = wanted.iter().map(|(_, s)| u64::from(*s)).sum();
        if total > MAX_SEGMENT_BYTES {
            return Err(StreamError::TooLarge);
        }
        let packets = read_runs(&self.src, &wanted).await?;
        let skip = a.saturating_sub(key);
        let units = transcode::convert(&c.prepared, packets, skip, b.saturating_sub(a), end >= self.chunks.len())
            .await
            .map_err(convert_error)?;
        Ok(units
            .into_iter()
            .enumerate()
            .map(|(k, data)| {
                let i = a.saturating_add(k);
                Sample {
                    duration: u32::try_from(self.vdts(i.saturating_add(1)).saturating_sub(self.vdts(i)))
                        .unwrap_or(u32::MAX)
                        .max(1),
                    flags: if k == 0 { SYNC } else { NON_SYNC },
                    cto: 0,
                    data: Bytes::from(data),
                }
            })
            .collect())
    }

    /// The display delay: how many ticks a frame is decoded after the instant it is shown, at most, over
    /// the first frames. Presentation times are decode times plus this, so none precedes its decode time.
    async fn measure_shift(&self) -> Result<u64, StreamError> {
        let &(a, b) = self.plan.first().ok_or(StreamError::NotAtKeyframe)?;
        let end = b.min(a.saturating_add(PROBE_FRAMES));
        let heads =
            join_all((a..end).filter_map(|i| self.chunks.get(i)).map(|c| read_head(&self.src, c, PROBE_BYTES))).await;
        let heads = heads.into_iter().collect::<Result<Vec<_>, _>>()?;
        let frames: Vec<&[u8]> = heads.iter().map(Vec::as_slice).collect();
        let ranks = avc::display_ranks(&self.h264.slice_infos(&frames), self.h264.log2_max_poc_lsb);
        Ok(self.max_delay(a, &ranks))
    }

    /// The largest `decode time - display time` over the frames starting at sample `a`.
    fn max_delay(&self, a: usize, ranks: &[usize]) -> u64 {
        ranks
            .iter()
            .enumerate()
            .map(|(k, r)| {
                let dec = self.dts.get(a.saturating_add(k)).copied().unwrap_or(0);
                let shown = self.dts.get(a.saturating_add(*r)).copied().unwrap_or(0);
                dec.saturating_sub(shown)
            })
            .max()
            .unwrap_or(0)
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

    pub fn converted(&self) -> bool {
        self.converted.is_some()
    }

    /// The display delay in 90 kHz ticks.
    pub fn shift_ticks(&self) -> u64 {
        scale(self.shift, self.timescale, 90_000)
    }

    fn vdts(&self, i: usize) -> u64 {
        self.dts.get(i).copied().unwrap_or_else(|| self.dts.last().copied().unwrap_or(0))
    }

    pub fn segment_ms(&self, n: usize) -> Option<u64> {
        let &(a, b) = self.plan.get(n)?;
        Some(scale(self.vdts(b).saturating_sub(self.vdts(a)), self.timescale, 1000))
    }

    pub fn duration_ms(&self) -> u64 {
        (0..self.plan.len()).filter_map(|n| self.segment_ms(n)).sum()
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
            timescale: self.video_entry.timescale,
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

    pub async fn segment(&self, n: usize, audio: Option<usize>) -> Result<Vec<u8>, StreamError> {
        super::segmenter::media_segment(n, &self.fragments(n, audio).await?)
    }

    /// The fragments of media segment `n` with audio track `audio`.
    pub async fn fragments(&self, n: usize, audio: Option<usize>) -> Result<Vec<Fragment>, StreamError> {
        self.fragments_with(n, audio, true).await
    }

    /// Where the video of segment `n` is (offset, length); the sound lies between its frames.
    pub fn span(&self, n: usize) -> Option<(u64, u64)> {
        let &(a, b) = self.plan.get(n)?;
        let (first, last) = (self.chunks.get(a)?, self.chunks.get(b.checked_sub(1)?)?);
        let end = last.offset.saturating_add(u64::from(last.size));
        Some((first.offset, end.checked_sub(first.offset)?.min(MAX_SEGMENT_BYTES)))
    }

    /// [`Self::fragments`], with an empty video fragment when `with_video` is false.
    pub async fn fragments_with(
        &self,
        n: usize,
        audio: Option<usize>,
        with_video: bool,
    ) -> Result<Vec<Fragment>, StreamError> {
        let &(a, b) = self.plan.get(n).ok_or(StreamError::NoSuchSegment(n))?;
        let at = match audio {
            Some(i) => Some(self.atracks.get(i).ok_or(StreamError::NoSuchAudio(i))?),
            None => None,
        };
        // The audio chunks of the same stretch of time; the first segment starts at the beginning and the
        // last runs to the end, so none falls between segments.
        let audio_range = at.map(|t| {
            let rate = u64::from(t.sample_rate);
            let from = if n == 0 { 0 } else { scale(self.vdts(a), self.timescale, rate) };
            let to = if n.saturating_add(1) >= self.plan.len() {
                u64::MAX
            } else {
                scale(self.vdts(b), self.timescale, rate)
            };
            let count = t.chunks.len();
            let first = t.dts.partition_point(|d| *d < from).min(count);
            let end = t.dts.partition_point(|d| *d < to).min(count);
            (first, end.max(first))
        });

        // A converted stream reads its video packets itself (from the keyframe before the segment).
        let mut wanted: Vec<(u64, u32)> = if self.converted.is_some() || !with_video {
            Vec::new()
        } else {
            (a..b).filter_map(|i| self.chunks.get(i)).map(|c| (c.offset, c.size)).collect()
        };
        let video_count = wanted.len();
        if let (Some(t), Some((first, end))) = (at, audio_range) {
            wanted.extend((first..end).filter_map(|i| t.chunks.get(i)).map(|c| (c.offset, c.size)));
        }
        let total: u64 = wanted.iter().map(|(_, s)| u64::from(*s)).sum();
        if total > MAX_SEGMENT_BYTES {
            return Err(StreamError::TooLarge);
        }
        let data = read_runs(&self.src, &wanted).await?;

        // Display order of this stretch of frames, and each frame's presentation time: the decode time of
        // the frame that is shown at its position, plus the constant delay.
        let frames: Vec<&[u8]> = data.iter().take(video_count).map(Bytes::as_ref).collect();
        let ranks = avc::display_ranks(&self.h264.slice_infos(&frames), self.h264.log2_max_poc_lsb);
        let video_samples: Vec<Sample> = if !with_video {
            Vec::new()
        } else if let Some(c) = &self.converted {
            self.converted_samples(c, a, b).await?
        } else {
            frames
                .iter()
                .enumerate()
                .map(|(k, frame)| {
                    let i = a.saturating_add(k);
                    let shown = self.vdts(a.saturating_add(ranks.get(k).copied().unwrap_or(k)));
                    let cto = i128::from(shown)
                        .saturating_sub(i128::from(self.vdts(i)))
                        .saturating_add(i128::from(self.shift));
                    Sample {
                        duration: u32::try_from(self.vdts(i.saturating_add(1)).saturating_sub(self.vdts(i)))
                            .unwrap_or(u32::MAX)
                            .max(1),
                        flags: if self.chunks.get(i).is_some_and(|c| c.key) { SYNC } else { NON_SYNC },
                        cto: i32::try_from(cto).unwrap_or(0),
                        data: Bytes::from(self.h264.convert(frame)),
                    }
                })
                .collect()
        };
        let mut fragments = vec![Fragment { track_id: 1, base_time: self.vdts(a), samples: video_samples }];
        if let (Some(t), Some((first, end))) = (at, audio_range)
            && end > first
        {
            let samples: Vec<Sample> = (first..end)
                .zip(data.iter().skip(video_count))
                .map(|(i, bytes)| Sample {
                    duration: u32::try_from(
                        t.dts
                            .get(i.saturating_add(1))
                            .copied()
                            .unwrap_or(0)
                            .saturating_sub(t.dts.get(i).copied().unwrap_or(0)),
                    )
                    .unwrap_or(u32::MAX)
                    .max(1),
                    flags: SYNC,
                    cto: 0,
                    data: bytes.clone(),
                })
                .collect();
            // The video's display delay, in audio ticks: the whole presentation timeline sits that much later.
            let base = t.dts.get(first).copied().unwrap_or(0).saturating_add(scale(
                self.shift,
                self.timescale,
                u64::from(t.sample_rate),
            ));
            fragments.push(Fragment { track_id: 2, base_time: base, samples });
        }
        Ok(fragments)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use crate::remux::fixtures::{AVI_H264_AAC_AC3, AVI_H264_MP3, AVI_XVID_MP3};
    use crate::remux::fmp4::tests::{boxes, find};
    use crate::remux::segmenter::Stream;
    use crate::vfs::read::MemFile;

    struct Fixture {
        name: &'static str,
        bytes: &'static [u8],
        video_csv: &'static str,
        frames_csv: &'static str,
        audio_csv: &'static str,
        audio_codecs: &'static [&'static str],
        /// The first audio stream's time base (seconds) from ffprobe: numerator, denominator.
        audio_tb: (u64, u64),
    }

    fn fixtures() -> Vec<Fixture> {
        vec![
            Fixture {
                name: "h264_mp3.avi",
                bytes: AVI_H264_MP3,
                video_csv: include_str!("../../tests/fixtures/avi/h264_mp3.avi.video-packets.csv"),
                frames_csv: include_str!("../../tests/fixtures/avi/h264_mp3.avi.video-frames.csv"),
                audio_csv: include_str!("../../tests/fixtures/avi/h264_mp3.avi.audio0-packets.csv"),
                audio_codecs: &["mp4a.6B"],
                audio_tb: (3, 125),
            },
            Fixture {
                name: "h264_aac_ac3.avi",
                bytes: AVI_H264_AAC_AC3,
                video_csv: include_str!("../../tests/fixtures/avi/h264_aac_ac3.avi.video-packets.csv"),
                frames_csv: include_str!("../../tests/fixtures/avi/h264_aac_ac3.avi.video-frames.csv"),
                audio_csv: include_str!("../../tests/fixtures/avi/h264_aac_ac3.avi.audio0-packets.csv"),
                audio_codecs: &["mp4a.40.2", "ac-3"],
                audio_tb: (8, 375),
            },
        ]
    }

    /// (dts, size, pos, key) per ffprobe packet.
    fn oracle(csv: &str) -> Vec<(i64, usize, usize, bool)> {
        csv.lines()
            .map(|l| {
                let f: Vec<&str> = l.split(',').collect();
                (f[1].parse().unwrap(), f[3].parse().unwrap(), f[4].parse().unwrap(), f[5].starts_with('K'))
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

    /// The NAL units of an Annex B chunk, found by scanning for start codes (independent of `avc`).
    fn nals_by_scan(b: &[u8]) -> Vec<Vec<u8>> {
        let mut starts = Vec::new();
        let mut i = 0;
        while i + 3 <= b.len() {
            if b[i..i + 3] == [0, 0, 1] {
                starts.push(i + 3);
                i += 3;
            } else {
                i += 1;
            }
        }
        starts
            .iter()
            .enumerate()
            .map(|(k, &s)| {
                let mut e = starts.get(k + 1).map_or(b.len(), |n| n - 3);
                while e > s && b[e - 1] == 0 {
                    e -= 1;
                }
                b[s..e].to_vec()
            })
            .collect()
    }

    /// The NAL units of a length-prefixed sample (4-byte lengths).
    fn nals_by_length(b: &[u8]) -> Vec<Vec<u8>> {
        let (mut out, mut at) = (Vec::new(), 0);
        while at < b.len() {
            let n = u32::from_be_bytes(b[at..at + 4].try_into().unwrap()) as usize;
            out.push(b[at + 4..at + 4 + n].to_vec());
            at += 4 + n;
        }
        assert_eq!(at, b.len());
        out
    }

    #[tokio::test]
    async fn the_facade_recognises_avi_and_describes_it() {
        for f in fixtures() {
            let s = stream(f.bytes).await;
            assert!(s.video_entry().codec_string.starts_with("avc1.64"), "{}", f.name);
            assert_eq!(s.video().video.as_ref().map(|v| (v.width, v.height)), Some((320, 180)));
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
            assert!(s.shift_ticks() > 0, "{}: the file has B-frames", f.name);
            assert!(s.subtitle_tracks().is_empty());
            assert_eq!(s.video_entry().timescale % 24, 0);
            assert!(s.video_entry().timescale >= 90_000);
        }
    }

    /// Every video sample of every segment, in decode order: (dts, pts, key, bytes).
    async fn video_samples_of(s: &Stream) -> Vec<(u64, u64, bool, Vec<u8>)> {
        let mut out = Vec::new();
        let mut prev_end: Option<u64> = None;
        for n in 0..s.segment_count() {
            let tr = parse_segment(&s.segment(n, None).await.unwrap());
            assert_eq!(tr.len(), 1, "video only");
            let v = &tr[0];
            assert_ne!(v.samples[0].flags & 0x0200_0000, 0, "segment {n} starts at a sync sample");
            if let Some(end) = prev_end {
                assert_eq!(v.base, end, "decode times are exactly contiguous at segment {n}");
            }
            let mut dts = v.base;
            for sm in &v.samples {
                assert!(sm.cto >= 0, "composition offsets are not negative");
                out.push((dts, dts + sm.cto as u64, sm.flags & 0x0200_0000 != 0, sm.data.clone()));
                dts += u64::from(sm.duration);
            }
            prev_end = Some(dts);
        }
        out
    }

    #[tokio::test]
    async fn video_samples_are_the_files_frames_and_keyframes_match_ffprobe() {
        for f in fixtures() {
            let s = stream(f.bytes).await;
            let want = oracle(f.video_csv);
            let got = video_samples_of(&s).await;
            assert_eq!(got.len(), want.len(), "{}: sample count", f.name);
            for (i, (g, w)) in got.iter().zip(&want).enumerate() {
                assert_eq!(g.2, w.3, "{} sample {i}: keyframe", f.name);
                // The parameter sets and delimiters go; every other NAL unit is the file's own.
                let kept: Vec<Vec<u8>> = nals_by_scan(&f.bytes[w.2..w.2 + w.1])
                    .into_iter()
                    .filter(|n| !matches!(n[0] & 0x1F, 7..=11))
                    .collect();
                assert_eq!(nals_by_length(&g.3), kept, "{} sample {i}", f.name);
            }
            // Decode times: one frame period each, from 0.
            let period = got[1].0 - got[0].0;
            assert!(got.iter().enumerate().all(|(i, g)| g.0 == i as u64 * period), "{}", f.name);
        }
    }

    #[tokio::test]
    async fn display_order_equals_the_order_ffmpeg_decodes() {
        for f in fixtures() {
            let s = stream(f.bytes).await;
            let got = video_samples_of(&s).await;
            let packets = oracle(f.video_csv);
            // Decode order is the file order of the video chunks; ffprobe's decoded frames list the
            // chunk each frame came from, in display order.
            let shown: Vec<usize> =
                f.frames_csv.lines().map(|l| l.split(',').nth(2).unwrap().parse().unwrap()).collect();
            assert_eq!(shown.len(), got.len());
            let mut by_pts: Vec<(u64, usize)> = got.iter().enumerate().map(|(i, g)| (g.1, packets[i].2)).collect();
            by_pts.sort();
            let ours: Vec<usize> = by_pts.iter().map(|p| p.1).collect();
            assert_eq!(ours, shown, "{}: frames in presentation order", f.name);
            // Presentation times are distinct and evenly spaced: one per frame period.
            let period = got[1].0 - got[0].0;
            for (k, (pts, _)) in by_pts.iter().enumerate() {
                assert_eq!(*pts, by_pts[0].0 + k as u64 * period, "{} presentation slot {k}", f.name);
            }
            assert_eq!(by_pts[0].0, s.shift_ticks() * s.video_entry().timescale as u64 / 90_000);
        }
    }

    #[tokio::test]
    async fn every_audio_frame_appears_once_with_ffprobes_times_and_starts_with_the_video() {
        for f in fixtures() {
            let s = stream(f.bytes).await;
            let want: Vec<_> = oracle(f.audio_csv);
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
                if n == 0 {
                    let v = tr.iter().find(|t| t.id == 1).unwrap();
                    let mut dts = v.base;
                    let first_pts = v
                        .samples
                        .iter()
                        .map(|x| {
                            let p = dts + x.cto as u64;
                            dts += u64::from(x.duration);
                            p
                        })
                        .min()
                        .unwrap();
                    assert_eq!(first_pts * rate, a.base * s.video_entry().timescale as u64, "{}: same start", f.name);
                }
                let mut t = a.base;
                for sm in &a.samples {
                    assert_eq!((sm.flags, sm.cto), (0x0200_0000, 0));
                    seen.push((t, sm.data.clone()));
                    t += u64::from(sm.duration);
                }
                prev_end = Some(t);
            }
            let want: Vec<_> = want.into_iter().filter(|w| w.1 > 0).collect();
            assert_eq!(seen.len(), want.len(), "{}: audio frame count", f.name);
            let shift_audio = s.shift_ticks() * rate / 90_000;
            for (i, (g, w)) in seen.iter().zip(&want).enumerate() {
                assert_eq!(g.1, f.bytes[w.2..w.2 + w.1], "{} audio frame {i}", f.name);
                // ffprobe's time base is exact: seconds = dts * num / den.
                let ffprobe_ticks = w.0 as u64 * f.audio_tb.0 * rate / f.audio_tb.1;
                assert_eq!(g.0 - shift_audio, ffprobe_ticks, "{} audio frame {i} time", f.name);
            }
        }
    }

    #[tokio::test]
    async fn the_second_audio_track_is_selectable_and_bad_requests_are_errors() {
        let s = stream(AVI_H264_AAC_AC3).await;
        let tr = parse_segment(&s.segment(0, Some(1)).await.unwrap());
        assert_eq!(&tr.iter().find(|t| t.id == 2).unwrap().samples[0].data[..2], &[0x0B, 0x77], "AC-3 sync word");
        assert!(s.init_segment(Some(1)).is_ok());
        assert!(matches!(s.segment(9, None).await, Err(StreamError::NoSuchSegment(9))));
        assert!(matches!(s.segment(0, Some(5)).await, Err(StreamError::NoSuchAudio(5))));
        assert!(matches!(s.init_segment(Some(5)), Err(StreamError::NoSuchAudio(5))));
    }

    #[tokio::test]
    async fn an_mp3_track_comes_with_a_flac_copy_that_lasts_as_long() {
        let s = stream(AVI_H264_MP3).await;
        assert_eq!(s.audio().iter().map(|a| a.entry.codec_string.as_str()).collect::<Vec<_>>(), ["mp4a.6B", "flac"]);
        assert_eq!(s.converted_from(1), Some(0));
        let (mut original, mut copy) = (0u64, 0u64);
        for n in 0..s.segment_count() {
            let tr = parse_segment(&s.segment(n, Some(0)).await.unwrap());
            original +=
                tr.iter().find(|t| t.id == 2).unwrap().samples.iter().map(|x| u64::from(x.duration)).sum::<u64>();
            let tr = parse_segment(&s.segment(n, Some(1)).await.unwrap());
            let a = tr.iter().find(|t| t.id == 2).unwrap();
            assert!(a.samples.iter().all(|x| x.data[..2] == [0xFF, 0xF8]), "FLAC frames");
            copy += a.samples.iter().map(|x| u64::from(x.duration)).sum::<u64>();
        }
        // The chunks are cut where the file cuts them and the copy is made of whole frames: a frame
        // or two apart over the whole film.
        assert!(original.abs_diff(copy) <= 2 * 1152, "{original} against {copy}");
        assert!(copy > 0);
    }

    #[tokio::test]
    async fn segments_are_the_same_in_any_order() {
        let s = stream(AVI_H264_AAC_AC3).await;
        let mut first = Vec::new();
        for n in [1usize, 0, 1, 0] {
            for a in [None, Some(0), Some(1)] {
                first.push((n, a, s.segment(n, a).await.unwrap()));
            }
        }
        for (n, a, bytes) in &first {
            assert_eq!(*bytes, s.segment(*n, *a).await.unwrap());
        }
    }

    #[tokio::test]
    async fn codecs_a_browser_cannot_play_are_refused_by_name() {
        // XviD is converted when the setting allows it and refused by name when it does not.
        let off = OpenOptions { convert_video: false };
        match Stream::open_with(Arc::new(MemFile(AVI_XVID_MP3.to_vec())), &off).await {
            Err(StreamError::Codec(CodecError::Unsupported(c))) => assert_eq!(c, "MPEG-4 part 2 (XviD/DivX)"),
            other => panic!("{:?}", other.err()),
        }
        for (fourcc, name) in [
            (b"WMV3", "WMV"),
            (b"MJPG", "Motion JPEG"),
            (b"DIV3", "Microsoft MPEG-4"),
            (b"HEVC", "HEVC in AVI"),
            (b"FOO1", "AVI video codec FOO1"),
            (&[0u8; 4], "uncompressed video"),
        ] {
            let mut bytes = AVI_H264_MP3.to_vec();
            let at = bytes.windows(4).position(|w| w == b"H264").unwrap();
            // The first match is the strh handler; the strf compression follows it in the same header list.
            let strf = at + bytes[at + 4..].windows(4).position(|w| w == b"H264").unwrap() + 4;
            bytes[at..at + 4].copy_from_slice(fourcc);
            bytes[strf..strf + 4].copy_from_slice(fourcc);
            match Stream::open(Arc::new(MemFile(bytes))).await {
                Err(StreamError::Codec(CodecError::Unsupported(c))) => assert_eq!(c, name),
                other => panic!("{name}: {:?}", other.err()),
            }
        }
    }

    #[tokio::test]
    async fn damage_never_panics_and_reads_stay_bounded() {
        for src in [AVI_H264_MP3, AVI_H264_AAC_AC3] {
            let mut seed = 7u64;
            for round in 0..120 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let mut d = src.to_vec();
                // Damage the headers and the index more often than the frame data.
                let i = if round % 2 == 0 { seed as usize % 2000 } else { src.len() - 1 - seed as usize % 4000 };
                d[i] ^= (seed >> 30) as u8 | 1;
                if let Ok(s) = Stream::open(Arc::new(MemFile(d))).await {
                    for n in 0..s.segment_count() {
                        let _ = s.segment(n, Some(0)).await;
                    }
                }
            }
            for cut in [20, 200, 1500, 9000, 50_000, src.len() - 3] {
                let _ = Stream::open(Arc::new(MemFile(src[..cut].to_vec()))).await;
            }
        }
    }

    // ---- files built from the fixtures' own frames ----

    /// A one-video, optional-audio AVI with an idx1 index.
    struct Builder {
        video_strf: Vec<u8>,
        scale: u32,
        rate: u32,
        chunks: Vec<(u8, Vec<u8>, bool)>,
    }

    fn riff(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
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
        riff(b"LIST", &b)
    }

    fn strh(kind: &[u8; 4], handler: &[u8; 4], scale: u32, rate: u32, sample_size: u32) -> Vec<u8> {
        let mut b = kind.to_vec();
        b.extend(handler);
        b.extend([0u8; 12]);
        b.extend(scale.to_le_bytes());
        b.extend(rate.to_le_bytes());
        b.extend([0u8; 16]);
        b.extend(sample_size.to_le_bytes());
        b.extend([0u8; 8]);
        riff(b"strh", &b)
    }

    impl Builder {
        fn build(&self) -> Vec<u8> {
            let mut strls = list(
                b"strl",
                &[strh(b"vids", b"H264", self.scale, self.rate, 0), riff(b"strf", &self.video_strf)].concat(),
            );
            // Stream 1: constant-bit-rate MP3 at 44.1 kHz, 16000 bytes/s, one "sample" per byte.
            let mut wf = vec![0x55, 0, 2, 0];
            wf.extend(44_100u32.to_le_bytes());
            wf.extend(16_000u32.to_le_bytes());
            wf.extend([1, 0, 0, 0, 0, 0]);
            strls.extend(list(b"strl", &[strh(b"auds", &[0; 4], 1, 16_000, 1), riff(b"strf", &wf)].concat()));
            let hdrl = list(b"hdrl", &[riff(b"avih", &[0u8; 56]), strls].concat());
            let mut movi = b"movi".to_vec();
            let mut idx = Vec::new();
            for (s, data, key) in &self.chunks {
                idx.extend([b'0', b'0' + s, b'd', if *s == 0 { b'c' } else { b'b' }]);
                idx.extend((if *key { 0x10u32 } else { 0 }).to_le_bytes());
                idx.extend((movi.len() as u32).to_le_bytes());
                idx.extend((data.len() as u32).to_le_bytes());
                let id = [b'0', b'0' + s, if *s == 0 { b'd' } else { b'w' }, if *s == 0 { b'c' } else { b'b' }];
                movi.extend(riff(&id, data));
            }
            let idx1: Vec<u8> = idx
                .chunks(16)
                .flat_map(|e| {
                    let mut e = e.to_vec();
                    if e[1] == b'1' {
                        e[2] = b'w';
                        e[3] = b'b';
                    }
                    e
                })
                .collect();
            let mut file = b"RIFF\0\0\0\0AVI ".to_vec();
            file.extend(hdrl);
            file.extend(riff(b"LIST", &movi));
            file.extend(riff(b"idx1", &idx1));
            let n = (file.len() - 8) as u32;
            file[4..8].copy_from_slice(&n.to_le_bytes());
            file
        }
    }

    /// The fixture's video as (chunk bytes, key) in file order.
    fn fixture_frames(f: &Fixture) -> Vec<(Vec<u8>, bool)> {
        oracle(f.video_csv).iter().map(|w| (f.bytes[w.2..w.2 + w.1].to_vec(), w.3)).collect()
    }

    fn bitmapinfo(w: i32, h: i32, fourcc: &[u8; 4], extra: &[u8]) -> Vec<u8> {
        let mut b = 40u32.to_le_bytes().to_vec();
        b.extend(w.to_le_bytes());
        b.extend(h.to_le_bytes());
        b.extend([1, 0, 24, 0]);
        b.extend(fourcc);
        b.extend([0u8; 20]);
        b.extend(extra);
        b
    }

    #[tokio::test]
    async fn length_prefixed_avc_in_avi_gives_the_same_segments_as_annex_b() {
        let f = &fixtures()[0];
        let annexb_stream = stream(f.bytes).await;
        let avcc = annexb_stream.video().codec_private.clone();
        let frames = fixture_frames(f);
        let lp: Vec<(u8, Vec<u8>, bool)> = frames.iter().map(|(d, k)| (0, avc::to_length_prefixed(d), *k)).collect();
        let b = Builder { video_strf: bitmapinfo(320, 180, b"avc1", &avcc), scale: 1, rate: 24, chunks: lp };
        let s = stream(&b.build()).await;
        assert_eq!(s.video_entry().codec_string, annexb_stream.video_entry().codec_string);
        assert_eq!(s.segment_count(), annexb_stream.segment_count());
        for n in 0..s.segment_count() {
            let a = parse_segment(&s.segment(n, None).await.unwrap());
            let b = parse_segment(&annexb_stream.segment(n, None).await.unwrap());
            assert_eq!(a[0].base, b[0].base);
            let (a, b): (Vec<_>, Vec<_>) = (a[0].samples.iter().collect(), b[0].samples.iter().collect());
            assert_eq!(a.len(), b.len());
            for (x, y) in a.iter().zip(&b) {
                assert_eq!((x.duration, x.flags, x.cto, &x.data), (y.duration, y.flags, y.cto, &y.data));
            }
        }
        // Without the configuration length-prefixed H.264 cannot be played.
        let none = Builder { video_strf: bitmapinfo(320, 180, b"avc1", &[]), ..b }.build();
        assert!(matches!(
            Stream::open(Arc::new(MemFile(none))).await,
            Err(StreamError::Codec(CodecError::Unsupported(_)))
        ));
    }

    #[tokio::test]
    async fn an_empty_video_chunk_is_a_dropped_frame_that_lengthens_the_one_before() {
        let f = &fixtures()[0];
        let frames = fixture_frames(f);
        let mut chunks: Vec<(u8, Vec<u8>, bool)> = Vec::new();
        for (i, (d, k)) in frames.iter().enumerate() {
            chunks.push((0, d.clone(), *k));
            if i == 40 {
                chunks.push((0, Vec::new(), false));
            }
        }
        let b = Builder { video_strf: bitmapinfo(320, 180, b"H264", &[]), scale: 1, rate: 24, chunks };
        let s = stream(&b.build()).await;
        let got = video_samples_of(&s).await;
        assert_eq!(got.len(), frames.len(), "the empty chunk is not a sample");
        let period = got[1].0 - got[0].0;
        assert_eq!(got[41].0 - got[40].0, 2 * period, "the frame before it lasts two periods");
        assert_eq!(got[42].0 - got[41].0, period);
        assert_eq!(s.duration_ms(), 6_041);
    }

    #[tokio::test]
    async fn fixed_size_audio_is_timed_by_its_bytes() {
        let f = &fixtures()[0];
        let frames = fixture_frames(f);
        // Four 4000-byte chunks of a 16000 bytes/s stream: 0.25 s each, at 44100 Hz = 11025 ticks.
        let mut chunks: Vec<(u8, Vec<u8>, bool)> = frames.iter().map(|(d, k)| (0, d.clone(), *k)).collect();
        for _ in 0..4 {
            chunks.insert(1, (1, vec![0xFF, 0xFB, 0x90, 0x44].into_iter().cycle().take(4000).collect(), true));
        }
        let b = Builder { video_strf: bitmapinfo(320, 180, b"H264", &[]), scale: 1, rate: 24, chunks };
        let s = stream(&b.build()).await;
        assert_eq!(s.audio().len(), 2, "the MP3 track and its FLAC copy (spec §23)");
        assert_eq!(s.converted_from(1), Some(0));
        let tr = parse_segment(&s.segment(0, Some(0)).await.unwrap());
        let a = tr.iter().find(|t| t.id == 2).unwrap();
        assert_eq!(a.samples.len(), 4);
        assert!(a.samples.iter().all(|x| x.duration == 11_025));
    }

    #[test]
    fn fourcc_names() {
        assert!(matches!(video_codec(*b"h264"), VideoCodec::H264));
        assert!(matches!(video_codec(*b"AVC1"), VideoCodec::H264));
        assert!(matches!(video_codec(*b"xvid"), VideoCodec::Mpeg4Asp));
        assert_eq!(printable([0x01, b'a', b'b', b'c']), "?abc");
    }

    /// Writes `init + every segment` of each fixture for the ffmpeg cross-check:
    /// `STREAM_DUMP_DIR=/dump cargo test --lib dump_avi_for_ffmpeg -- --ignored`.
    #[tokio::test]
    #[ignore = "writes files for the ffmpeg cross-check"]
    async fn dump_avi_for_ffmpeg() {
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

    /// The converted XviD fixture as one fMP4 for the ffmpeg cross-check (decoded picture by picture
    /// against ffmpeg's own decode of the AVI): `STREAM_DUMP_DIR=/dump cargo test --lib dump_xvid_for_ffmpeg -- --ignored`.
    #[tokio::test]
    #[ignore = "writes files for the ffmpeg cross-check"]
    async fn dump_xvid_for_ffmpeg() {
        let dir = std::path::PathBuf::from(std::env::var("STREAM_DUMP_DIR").unwrap());
        let s = stream(AVI_XVID_MP3).await;
        let mut out = s.init_segment(Some(0)).unwrap();
        for n in 0..s.segment_count() {
            out.extend(s.segment(n, Some(0)).await.unwrap());
        }
        std::fs::write(dir.join("xvid_converted.mp4"), out).unwrap();
        std::fs::write(dir.join("xvid_source.avi"), AVI_XVID_MP3).unwrap();
    }

    #[tokio::test]
    async fn an_xvid_film_is_converted_in_segments_that_tile_it_and_start_with_idr_pictures() {
        let s = stream(AVI_XVID_MP3).await;
        let video = s.video();
        assert_eq!(video.codec_id, "V_MPEG4/ISO/AVC", "the init segment describes the H.264 that is written");
        assert!(s.video_entry().codec_string.starts_with("avc1.42"), "{}", s.video_entry().codec_string);
        let frames = oracle(include_str!("../../tests/fixtures/avi/xvid_mp3.avi.video-packets.csv")).len();
        let mut total = 0usize;
        let mut expected_base = 0u64;
        for n in 0..s.segment_count() {
            let seg = s.segment(n, Some(0)).await.unwrap();
            let trafs = parse_segment(&seg);
            let v = trafs.iter().find(|t| t.id == 1).unwrap();
            assert_eq!(v.base, expected_base, "segment {n} starts where the one before ended");
            assert!(!v.samples.is_empty(), "segment {n}");
            // Length-prefixed access units: an IDR slice first, then non-IDR pictures.
            assert_eq!(v.samples[0].data[4] & 0x1F, 5, "segment {n} starts with an IDR picture");
            assert_eq!(v.samples[0].flags, SYNC);
            assert!(v.samples[1..].iter().all(|x| x.data[4] & 0x1F == 1 && x.flags == NON_SYNC && x.cto == 0));
            expected_base += v.samples.iter().map(|x| u64::from(x.duration)).sum::<u64>();
            total += v.samples.len();
            assert!(trafs.iter().any(|t| t.id == 2 && !t.samples.is_empty()), "audio comes along");
        }
        assert_eq!(total, frames, "every source picture comes out exactly once");
        // Any order gives the same bytes: a segment is a function of (file, index, audio).
        let a = s.segment(s.segment_count() - 1, Some(0)).await.unwrap();
        let _ = s.segment(0, Some(0)).await.unwrap();
        assert_eq!(a, s.segment(s.segment_count() - 1, Some(0)).await.unwrap());
        assert!(s.init_segment(Some(0)).is_ok());
    }
}
