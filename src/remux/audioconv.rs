//! AC-3 and MP3 sound for browsers without a decoder for them (docs/specs/streaming.md §21, §23):
//! the frames of a fragment are decoded and each becomes one FLAC frame of the same length, so
//! everything about the fragment but the sample data stays as it was.
#![allow(clippy::arithmetic_side_effects)] // sample arithmetic on the fixed frame length

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use bytes::Bytes;

use super::codec::{self, Entry};
use super::fmp4::{Fragment, Sample};
use super::segmenter::{AudioChoice, StreamError};
use crate::codec::ac3::{self, Ac3Decoder, Decoded, FRAME_SAMPLES};
use crate::codec::dts::{self, DtsDecoder, DtsError, Speaker};
use crate::codec::eac3::{self, Eac3Decoder};
use crate::codec::flac;
use crate::codec::mp3::{self, Mp3Decoder};

/// What a track is converted from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Ac3,
    /// Dolby Digital Plus: independent substream 0 (docs/specs/streaming.md §34).
    Eac3,
    /// DTS Coherent Acoustics: the core of a DTS or DTS-HD stream (docs/specs/streaming.md §26).
    Dts,
    /// MPEG audio layer III, whatever the container calls it (`mp4a.6B`, `mp4a.69`).
    Mp3,
}

/// What the converted form of a track is: the file's channel count and sample rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub source: Source,
    pub channels: usize,
    pub rate: u32,
    pub timescale: u32,
    /// Samples in each frame of the converted track: the source frame length, which only E-AC-3 and
    /// MP3 vary.
    pub block: usize,
}

/// Frames before a fragment that are decoded, and dropped, to bring a decoder to where it would
/// be had it played the file from the start. AC-3 needs the one frame its transform overlaps; MP3
/// needs the bytes its bit reservoir points back into (up to 511, so up to this many frames at the
/// lowest bit rates) and a granule of overlap. DTS needs one frame for its filter bank, and more where
/// ADPCM predicts from the frame before: how a wrong start fades depends on the predictor, so it gets them
/// all (§26.6).
pub const LEAD_FRAMES: usize = 24;

impl Target {
    /// Samples in each frame of the converted track.
    fn block(&self) -> usize {
        match self.source {
            Source::Ac3 => FRAME_SAMPLES,
            // The container's frame duration if it says one (1, 2, 3 or 6 blocks of 256), else six blocks.
            Source::Eac3 | Source::Dts => self.block,
            // MPEG-1 has 32, 44.1 and 48 kHz; the lower rates are MPEG-2 and 2.5.
            Source::Mp3 if self.rate >= 32_000 => mp3::FRAME_SAMPLES,
            Source::Mp3 => mp3::FRAME_SAMPLES / 2,
        }
    }
}

/// The form this track can be converted to, if it is AC-3 or MP3 of a shape FLAC frames can carry.
pub fn target(a: &AudioChoice) -> Option<Target> {
    let source = match a.entry.codec_string.as_str() {
        "ac-3" => Source::Ac3,
        "ec-3" => Source::Eac3,
        "dtsc" | "dtsh" | "dtsl" => Source::Dts,
        "mp4a.6B" | "mp4a.69" => Source::Mp3,
        _ => return None,
    };
    let info = a.track.audio.as_ref()?;
    let mut rate = info.sample_rate.round() as u32;
    let mut channels = usize::try_from(info.channels).ok()?;
    if source == Source::Eac3 {
        // The sample entry says what the first frame did (the half rates of fscod2, 7.1); a container's own
        // numbers may not name them.
        if let Some((c, r)) = entry_format(&a.entry.sample_entry) {
            (channels, rate) = (c, r);
        }
    }
    let mut eac3_block = eac3::FRAME_SAMPLES;
    if source == Source::Dts {
        // The core frame length is in the sample entry (`ddts`); a DTS-HD 7.1 track plays as its 5.1 core.
        channels = channels.min(6);
        eac3_block = ddts_samples(&a.entry.sample_entry)
            .or_else(|| {
                // No `ddts`: the container's frame duration (MP4 sample durations).
                let ns = a.track.default_duration_ns?;
                let samples = u128::from(ns).saturating_mul(u128::from(rate)) / 1_000_000_000;
                flac::BLOCKS.into_iter().find(|b| (*b as u128).abs_diff(samples) <= 2)
            })
            .unwrap_or(512);
    }
    if source == Source::Eac3 {
        // 7.1 (a dependent substream with the back pair beside the 5.1 one) has eight channels; a count of 7
        // has no FLAC order that fits and plays as the 5.1 of substream 0.
        channels = if channels >= 8 { 8 } else { channels.min(6) };
        if let Some(ns) = a.track.default_duration_ns {
            let samples = u128::from(ns).saturating_mul(u128::from(rate)) / 1_000_000_000;
            eac3_block = [256usize, 512, 768, 1536]
                .into_iter()
                .find(|b| (*b as u128).abs_diff(samples) <= 2)
                .unwrap_or(eac3::FRAME_SAMPLES);
        }
    }
    let fits = match source {
        Source::Ac3 => (1..=6).contains(&channels) && matches!(rate, 32_000 | 44_100 | 48_000),
        // The half rates of fscod2 (24, 22.05 and 16 kHz) have FLAC codes too.
        Source::Eac3 => {
            ((1..=6).contains(&channels) || channels == 8)
                && matches!(rate, 16_000 | 22_050 | 24_000 | 32_000 | 44_100 | 48_000)
        }
        Source::Dts => {
            (1..=6).contains(&channels)
                && matches!(rate, 8_000 | 16_000 | 22_050 | 24_000 | 32_000 | 44_100 | 48_000)
                && flac::BLOCKS.contains(&eac3_block)
        }
        // 11.025 and 12 kHz (MPEG-2.5) have no FLAC rate code; every other MPEG audio rate has.
        Source::Mp3 => (1..=2).contains(&channels) && flac::supports_rate(rate),
    };
    (fits && a.entry.timescale > 0).then_some(Target {
        source,
        channels,
        rate,
        timescale: a.entry.timescale,
        block: eac3_block,
    })
}

/// Channel count and sample rate of an audio sample entry (ISO 14496-12 AudioSampleEntry), if it is whole and its
/// rate is the 16.16 field's.
pub fn entry_format(sample_entry: &[u8]) -> Option<(usize, u32)> {
    let channels = u16::from_be_bytes([*sample_entry.get(24)?, *sample_entry.get(25)?]);
    let rate = u16::from_be_bytes([*sample_entry.get(32)?, *sample_entry.get(33)?]);
    (channels > 0 && rate > 0).then_some((usize::from(channels), u32::from(rate)))
}

/// Samples in a core frame, from the `FrameDuration` of the `ddts` box in a DTS sample entry (512, 1024, 2048
/// or 4096).
pub fn ddts_samples(sample_entry: &[u8]) -> Option<usize> {
    let at = sample_entry.windows(4).position(|w| w == b"ddts")?;
    // type, DTSSamplingFrequency, maxBitrate, avgBitrate, pcmSampleDepth, then FrameDuration in the top 2 bits.
    let byte = *sample_entry.get(at.checked_add(4 + 12 + 1)?)?;
    Some(512usize << (byte >> 6))
}

/// The planes of a DTS frame by role.
fn dts_roles(d: &dts::Decoded, len: usize) -> Layout<'_> {
    let mut roles: [Option<&[f32]>; 8] = [None; 8];
    let mut one_surround = false;
    for (speaker, plane) in d.header.speakers().iter().zip(d.pcm.iter()) {
        let slot = match speaker {
            Speaker::Left => 0,
            Speaker::Right => 1,
            Speaker::Centre | Speaker::Mono => 2,
            Speaker::Lfe => 3,
            Speaker::Surround => {
                one_surround = true;
                4
            }
            Speaker::LeftSurround => 4,
            Speaker::RightSurround => 5,
        };
        if let Some(r) = roles.get_mut(slot) {
            *r = plane.get(..len);
        }
    }
    Layout { roles, one_surround }
}

/// The sample entry of the converted track.
pub fn entry(t: &Target) -> Result<Entry, StreamError> {
    Ok(codec::flac_entry(t.channels, t.rate, t.block(), t.timescale)?)
}

/// A channel of a decoded frame by what it is for: left, right, centre, low frequencies, left and
/// right surround. `None` for a channel this mode lacks.
/// What `roles` and `remix` need of a decoded AC-3 or E-AC-3 frame.
struct Layout<'a> {
    /// The planes by role: left, right, centre, low frequencies, left and right surround (the sides), then the
    /// left and right rear surround (the backs) that only 7.1 has.
    roles: [Option<&'a [f32]>; 8],
    /// One surround channel, heard on both sides at -3 dB.
    one_surround: bool,
}

fn ac3_roles<'a>(acmod: u8, lfe: bool, full: usize, pcm: &'a [[f32; FRAME_SAMPLES]; 6]) -> Layout<'a> {
    let plane = |i: usize| pcm.get(i).map(|p| p.as_slice());
    let mut out = match acmod {
        1 => [None, None, plane(0), None, None, None, None, None],
        3 => [plane(0), plane(2), plane(1), None, None, None, None, None],
        // One surround channel: below it is sent to both surround speakers at -3 dB.
        4 => [plane(0), plane(1), None, None, plane(2), None, None, None],
        5 => [plane(0), plane(2), plane(1), None, plane(3), None, None, None],
        6 => [plane(0), plane(1), None, None, plane(2), plane(3), None, None],
        7 => [plane(0), plane(2), plane(1), None, plane(3), plane(4), None, None],
        _ => [plane(0), plane(1), None, None, None, None, None, None],
    };
    if lfe {
        out[3] = plane(full);
    }
    Layout { roles: out, one_surround: acmod == 4 || acmod == 5 }
}

const LOW: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Adds `from` at `gain`.
fn mix(to: &mut [f32], from: Option<&[f32]>, gain: f32) {
    if let Some(from) = from {
        to.iter_mut().zip(from).for_each(|(t, f)| *t += f * gain);
    }
}

/// The frame in the channels of the track, in FLAC's order. They match unless the file changes
/// layout on the way (a trailer in stereo before a 5.1 film); then what has no channel of its own is
/// mixed into the front at -3 dB and the low frequencies are left out, as a stereo receiver would.
fn remix(d: &Decoded, channels: usize) -> Vec<Vec<i32>> {
    let layout = ac3_roles(d.header.acmod, d.header.lfe, d.header.full_channels(), &d.pcm);
    remix_layout(&layout, channels, FRAME_SAMPLES)
}

/// [`remix`] for any frame layout, keeping the first `len` samples.
fn remix_layout(d: &Layout<'_>, channels: usize, len: usize) -> Vec<Vec<i32>> {
    let [l, r, c, lfe, ls, rs, lrs, rrs] = d.roles;
    let one_surround = d.one_surround;
    let surround_gain = if one_surround { LOW } else { 1.0 };
    let mono = l.is_none();
    let plane = |pick: &[(Option<&[f32]>, f32)]| {
        let mut out = vec![0f32; len];
        for (from, gain) in pick {
            mix(&mut out, *from, *gain);
        }
        out
    };
    let has_centre = matches!(channels, 1 | 3 | 5 | 6 | 8);
    let has_surround = channels >= 4;
    let centre = if has_centre {
        0.0
    } else if mono {
        1.0
    } else {
        LOW
    };
    let fold = if has_surround { 0.0 } else { LOW * surround_gain };
    let left = plane(&[(l, 1.0), (c, centre), (ls, fold)]);
    let right = plane(&[(r, 1.0), (c, centre), (if one_surround { ls } else { rs }, fold)]);
    let planes: Vec<Vec<f32>> = match channels {
        1 => vec![plane(&[(c, 1.0), (l, 0.5), (r, 0.5), (ls, 0.5 * surround_gain), (rs, 0.5 * surround_gain)])],
        2 => vec![left, right],
        3 => vec![left, right, plane(&[(c, 1.0)])],
        4 => vec![
            left,
            right,
            plane(&[(ls, surround_gain)]),
            plane(&[(if one_surround { ls } else { rs }, surround_gain)]),
        ],
        5 => vec![
            left,
            right,
            plane(&[(c, 1.0)]),
            plane(&[(ls, surround_gain)]),
            plane(&[(if one_surround { ls } else { rs }, surround_gain)]),
        ],
        // FLAC's order for eight channels: front left and right, centre, LFE, back left and right, side left and right.
        8 => vec![
            left,
            right,
            plane(&[(c, 1.0)]),
            plane(&[(lfe, 1.0)]),
            plane(&[(lrs, 1.0)]),
            plane(&[(rrs, 1.0)]),
            plane(&[(ls, surround_gain)]),
            plane(&[(if one_surround { ls } else { rs }, surround_gain)]),
        ],
        _ => vec![
            left,
            right,
            plane(&[(c, 1.0)]),
            plane(&[(lfe, 1.0)]),
            plane(&[(ls, surround_gain)]),
            plane(&[(if one_surround { ls } else { rs }, surround_gain)]),
        ],
    };
    planes
        .iter()
        .map(|p| p.iter().take(len).map(|&s| (s * 32768.0).round().clamp(-32768.0, 32767.0) as i32).collect())
        .collect()
}

/// The bytes of the DTS access unit that starts `b`: its core frame and the extension substreams after it. `None`
/// if there is no core frame there, or it is cut short.
fn dts_span(b: &[u8]) -> Option<usize> {
    let mut n = dts::parse_header(b).ok()?.frame_bytes;
    if n > b.len() {
        return None;
    }
    while let Some(e) = b.get(n..).and_then(dts::extension_len) {
        if n.saturating_add(e) > b.len() {
            return None;
        }
        n = n.saturating_add(e);
    }
    Some(n)
}

/// The samples as whole frames. Matroska, MP4 and MPEG-TS hold one frame per sample; AVI's chunks
/// can cut frames anywhere and FLV's tags can hold several, and then they are joined and cut again
/// at the headers.
fn frames_of(samples: &[Sample], t: &Target) -> Vec<Sample> {
    // The length of the whole frame that starts `b`, if one does.
    let frame_len = |b: &[u8]| -> Option<usize> {
        let n = match t.source {
            Source::Ac3 => ac3::parse_header(b).ok()?.frame_bytes,
            Source::Eac3 => eac3::parse_header(b).ok()?.frame_bytes,
            Source::Dts => {
                // The core and the extension substreams after it (DTS-HD); the next frame must follow, or
                // nothing: core-like bits can turn up inside the data of a frame.
                let n = dts_span(b)?;
                match b.get(n..) {
                    Some(next) if next.len() >= 4 => {
                        next.starts_with(&dts::CORE_SYNC).then_some(())?;
                    }
                    Some(_) => {}
                    None => return None,
                }
                n
            }
            Source::Mp3 => {
                let h = mp3::parse_header(b).ok()?;
                // A header's bits can turn up inside the data of a frame: believe it when the
                // next frame starts where this one ends (or when nothing is left to check).
                match b.get(h.frame_bytes..) {
                    Some(next) if next.len() >= 4 => {
                        mp3::parse_header(next).ok().filter(|n| n.sample_rate == h.sample_rate)?;
                    }
                    Some(_) => {}
                    None => return None,
                }
                h.frame_bytes
            }
        };
        (n <= b.len()).then_some(n)
    };
    // A DTS sample may carry padding after the core and its extensions: whole while no second core follows.
    let whole = |s: &Sample| match t.source {
        Source::Dts => {
            dts_span(&s.data).is_some_and(|n| s.data.get(n..).is_some_and(|r| !r.starts_with(&dts::CORE_SYNC)))
        }
        Source::Eac3 => eac3::unit_len(&s.data) == Some(s.data.len()),
        _ => frame_len(&s.data) == Some(s.data.len()),
    };
    if samples.iter().filter(|s| whole(s)).count().saturating_mul(2) >= samples.len() {
        return samples.to_vec();
    }
    let joined: Vec<u8> = samples.iter().flat_map(|s| s.data.iter().copied()).collect();
    let mut out = Vec::new();
    let mut at = 0usize;
    while let Some(rest) = joined.get(at..) {
        if rest.len() < 4 {
            break;
        }
        match frame_len(rest) {
            Some(n) => {
                // An E-AC-3 access unit is substream 0 and the dependent frames behind it (7.1); frames of other
                // programs are left out (§34).
                let (skipped, n) = match t.source {
                    Source::Eac3 => match eac3::unit_len(rest) {
                        Some(unit) => (false, unit),
                        None => (true, n),
                    },
                    _ => (false, n),
                };
                if !skipped {
                    let data = Bytes::copy_from_slice(rest.get(..n).unwrap_or_default());
                    out.push(Sample { duration: 0, flags: samples.first().map_or(0, |s| s.flags), cto: 0, data });
                }
                at = at.saturating_add(n);
            }
            None => at = at.saturating_add(1),
        }
    }
    let block = t.block();
    let ticks = |frames: usize| {
        u128::try_from(frames.saturating_mul(block)).unwrap_or(0).saturating_mul(u128::from(t.timescale))
            / u128::from(t.rate.max(1))
    };
    for (k, s) in out.iter_mut().enumerate() {
        s.duration = u32::try_from(ticks(k.saturating_add(1)).saturating_sub(ticks(k))).unwrap_or(u32::MAX).max(1);
    }
    out
}

/// An MP3 frame in the channels of the track: a different count (a mono frame in a stereo file, or
/// the reverse) is spread or averaged.
fn remix_mp3(d: &mp3::Decoded, channels: usize) -> Vec<Vec<i32>> {
    let level = |s: f32| (s * 32768.0).round().clamp(-32768.0, 32767.0) as i32;
    let plane = |c: usize| d.pcm.get(c).or_else(|| d.pcm.first());
    (0..channels)
        .map(|c| match (d.pcm.as_slice(), channels) {
            ([l, r], 1) => l.iter().zip(r).map(|(l, r)| level((l + r) * 0.5)).collect(),
            _ => plane(c).map(|p| p.iter().map(|&s| level(s)).collect()).unwrap_or_default(),
        })
        .collect()
}

/// The decoder of a track's codec.
enum Decoder {
    Ac3(Box<Ac3Decoder>),
    Eac3(Box<Eac3State>),
    Dts(Box<DtsDecoder>),
    Mp3(Box<Mp3Decoder>),
}

type Eac3Decoded = eac3::Decoded;

/// Independent substream 0 and, for 7.1, a decoder for each dependent substream (each keeps its own overlap).
#[derive(Default)]
struct Eac3State {
    main: Eac3Decoder,
    deps: Vec<Eac3Decoder>,
}

/// Why a frame became silence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Silence {
    /// Damaged, of another rate or length than the track, or of a kind this converter does not make.
    Damaged,
    /// A DTS frame in a form the decoder does not read (docs/specs/streaming.md §26.1).
    Unsupported,
}

/// What conversion has done so far: how many frames became sound, and how many silence and why. The two
/// kinds are told apart so that "this film uses a form we do not read" is not read as "this file is damaged".
#[derive(Debug, Default)]
pub struct Stats {
    frames: AtomicU64,
    unsupported: AtomicU64,
    damaged: AtomicU64,
    logged: AtomicBool,
}

impl Stats {
    fn count(&self, silence: Option<Silence>) {
        let counter = match silence {
            None => &self.frames,
            Some(Silence::Unsupported) => {
                // Once per stream, and no names.
                if !self.logged.swap(true, Ordering::Relaxed) {
                    tracing::info!("DTS sound has frames in a form this decoder does not read; they play as silence");
                }
                &self.unsupported
            }
            Some(Silence::Damaged) => &self.damaged,
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }

    /// (frames with sound, silent for a DTS form the decoder does not read, silent for any other reason).
    pub fn snapshot(&self) -> (u64, u64, u64) {
        (
            self.frames.load(Ordering::Relaxed),
            self.unsupported.load(Ordering::Relaxed),
            self.damaged.load(Ordering::Relaxed),
        )
    }
}

impl Decoder {
    fn new(t: &Target) -> Self {
        match t.source {
            Source::Ac3 => Decoder::Ac3(Box::default()),
            Source::Eac3 => Decoder::Eac3(Box::default()),
            Source::Dts => Decoder::Dts(Box::default()),
            Source::Mp3 => Decoder::Mp3(Box::default()),
        }
    }

    /// The frame as FLAC's channels, or why it is silence: it cannot be decoded, or is not of the track's
    /// rate and length (a frame of another kind would not fit its FLAC frame).
    fn frame(&mut self, data: &[u8], t: &Target) -> Result<Vec<Vec<i32>>, Silence> {
        let ok = |c: Option<Vec<Vec<i32>>>| c.ok_or(Silence::Damaged);
        match self {
            Decoder::Ac3(d) => {
                let d = d.decode(data).map_err(|_| Silence::Damaged)?;
                ok((d.header.sample_rate == t.rate).then(|| remix(&d, t.channels)))
            }
            Decoder::Eac3(s) => {
                let d = s.main.decode(data).map_err(|_| Silence::Damaged)?;
                let samples = d.header.samples();
                // The dependent substreams are decoded only for a track that has their channels (§34.2); a
                // missing, damaged or foreign one leaves the 5.1 of substream 0 (the back pair silent).
                let mut deps: Vec<(Eac3Decoded, Vec<(usize, usize)>)> = Vec::new();
                if t.channels > 6 {
                    for (h, frame) in eac3::unit_parts(data).unwrap_or_default().into_iter().skip(1) {
                        let id = usize::from(h.substream);
                        while s.deps.len() <= id {
                            s.deps.push(Eac3Decoder::new());
                        }
                        let Some(dec) = s.deps.get_mut(id) else { continue };
                        match (dec.decode_dependent(frame), eac3::dependent_slots(&h)) {
                            (Ok(dep), Some(slots))
                                if dep.header.sample_rate == d.header.sample_rate
                                    && dep.header.blocks == d.header.blocks =>
                            {
                                deps.push((dep, slots));
                            }
                            _ => *dec = Eac3Decoder::new(),
                        }
                    }
                }
                let mut layout = ac3_roles(d.header.acmod, d.header.lfe, d.header.full_channels(), &d.pcm);
                if t.channels < 8 {
                    layout.roles[6] = None;
                    layout.roles[7] = None;
                }
                for (dep, slots) in &deps {
                    for &(plane, slot) in slots {
                        if let (Some(role), Some(p)) = (layout.roles.get_mut(slot), dep.pcm.get(plane)) {
                            *role = Some(p.as_slice());
                            if slot == eac3::SLOT_RS {
                                layout.one_surround = false;
                            }
                        }
                    }
                }
                ok((d.header.sample_rate == t.rate && samples == t.block())
                    .then(|| remix_layout(&layout, t.channels, samples)))
            }
            Decoder::Dts(d) => {
                let d = match d.decode(data) {
                    Ok(d) => d,
                    Err(DtsError::Unsupported(_)) => return Err(Silence::Unsupported),
                    Err(_) => return Err(Silence::Damaged),
                };
                let samples = d.header.samples;
                ok((d.header.sample_rate == t.rate && samples == t.block())
                    .then(|| remix_layout(&dts_roles(&d, samples), t.channels, samples)))
            }
            Decoder::Mp3(d) => {
                let d = d.decode(data).map_err(|_| Silence::Damaged)?;
                ok((d.header.sample_rate == t.rate && d.header.samples == t.block()).then(|| remix_mp3(&d, t.channels)))
            }
        }
    }
}

/// Frames of one fragment: nine minutes of the shortest kind. More are no film's, and each costs an
/// encoded frame however few bytes it has.
const MAX_FRAMES: usize = 100_000;

/// Replaces the frames in `f` by FLAC frames. `tail` are the frames before the fragment, oldest
/// first: they only bring the decoder to where it would be (the overlap into the first frame; for
/// MP3 also the bit reservoir). A frame that cannot be decoded becomes silence of its length.
fn convert_blocking(f: &mut Fragment, tail: &[Bytes], t: &Target, stats: &Stats) -> Result<(), StreamError> {
    let block = t.block();
    let mut decoder = Decoder::new(t);
    // Without them the fragment fades in over 5 ms (AC-3), or its first frames are missing (MP3).
    // They are chunks of the file like the fragment's own samples, so they are framed the same way.
    let chunks: Vec<Sample> =
        tail.iter().map(|data| Sample { duration: 0, flags: 0, cto: 0, data: data.clone() }).collect();
    let before = frames_of(&chunks, t);
    let lead = match t.source {
        Source::Ac3 | Source::Eac3 => before.len().saturating_sub(1),
        Source::Dts | Source::Mp3 => 0,
    };
    for frame in before.iter().skip(lead) {
        let _ = decoder.frame(&frame.data, t);
    }
    let samples: Cow<'_, [Sample]> = Cow::Owned(frames_of(&f.samples, t));
    if samples.len() > MAX_FRAMES {
        return Err(StreamError::Convert("a segment holds too many sound frames".to_owned()));
    }
    let first = u128::from(f.base_time).saturating_mul(u128::from(t.rate)) / u128::from(t.timescale.max(1));
    let first = u64::try_from(first / block as u128).unwrap_or(0);
    let mut out = Vec::with_capacity(samples.len());
    for (k, sample) in samples.iter().enumerate() {
        let decoded = decoder.frame(&sample.data, t);
        stats.count(decoded.as_ref().err().copied());
        let channels = decoded.unwrap_or_else(|_| vec![vec![0; block]; t.channels]);
        let number = first.saturating_add(k as u64);
        let data = flac::encode_frame(number, t.rate, &channels)
            .ok_or(StreamError::Convert("the sound could not be converted".to_owned()))?;
        out.push(Sample { data: Bytes::from(data), ..sample.clone() });
    }
    f.samples = out;
    Ok(())
}

/// [`convert_blocking`] on the blocking pool.
pub async fn convert(mut f: Fragment, tail: Vec<Bytes>, t: Target, stats: Arc<Stats>) -> Result<Fragment, StreamError> {
    crate::panics::blocking(move || convert_blocking(&mut f, &tail, &t, &stats).map(|()| f))
        .await
        .ok_or(StreamError::Convert("the sound could not be converted".to_owned()))?
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use crate::codec::ac3::{BLOCK_SAMPLES, Header};

    fn decoded(acmod: u8, lfe: bool, levels: &[f32]) -> Decoded {
        let mut pcm = Box::new([[0f32; FRAME_SAMPLES]; 6]);
        for (p, v) in pcm.iter_mut().zip(levels) {
            *p = [*v; FRAME_SAMPLES];
        }
        let mut b = vec![0x0B, 0x77, 0, 0, 0, 8 << 3, acmod << 5, 0xFF];
        b.extend([0xFF; 4]);
        let header = ac3::parse_header(&b).unwrap();
        let header = Header { lfe, ..header };
        Decoded { header, channels: levels.len(), pcm }
    }

    fn first(channels: &[Vec<i32>]) -> Vec<i32> {
        channels.iter().map(|c| c[BLOCK_SAMPLES]).collect()
    }

    #[test]
    fn channels_land_in_flac_order() {
        // L C R Ls Rs LFE in the bitstream; L R C LFE Ls Rs in FLAC.
        let d = decoded(7, true, &[0.1, 0.2, 0.3, 0.4, 0.5, 0.6]);
        assert_eq!(first(&remix(&d, 6)), [3277, 9830, 6554, 19661, 13107, 16384]);
        let d = decoded(6, false, &[0.1, 0.2, 0.3, 0.4]);
        assert_eq!(first(&remix(&d, 4)), [3277, 6554, 9830, 13107]);
        let d = decoded(3, false, &[0.1, 0.2, 0.3]);
        assert_eq!(first(&remix(&d, 3)), [3277, 9830, 6554]);
    }

    #[test]
    fn a_layout_change_in_the_film_keeps_every_speaker_fed() {
        let stereo = decoded(2, false, &[0.25, 0.5]);
        assert_eq!(first(&remix(&stereo, 6)), [8192, 16384, 0, 0, 0, 0]);
        let full = decoded(7, true, &[0.25, 0.25, 0.25, 0.25, 0.25, 0.5]);
        let fold = (0.25 + 2.0 * 0.25 * LOW) * 32768.0;
        assert_eq!(first(&remix(&full, 2)), [fold.round() as i32, fold.round() as i32]);
        let mono = decoded(1, false, &[0.5]);
        assert_eq!(first(&remix(&mono, 2)), [16384, 16384]);
    }

    #[test]
    fn one_surround_channel_goes_to_both_sides() {
        let d = decoded(4, false, &[0.0, 0.0, 0.5]);
        let side = (0.5 * LOW * 32768.0).round() as i32;
        assert_eq!(first(&remix(&d, 4)), [0, 0, side, side]);
    }

    #[test]
    fn levels_saturate() {
        let d = decoded(1, false, &[2.0]);
        assert_eq!(first(&remix(&d, 1)), [32767]);
    }

    // ---- MP3 ----

    const JOINT: &[u8] = include_bytes!("../../tests/fixtures/mp3/m1_44k_joint.mp3");
    const LOW_RATE: &[u8] = include_bytes!("../../tests/fixtures/mp3/m2_22k_stereo.mp3");

    fn mp3_frames(mut b: &[u8]) -> Vec<Bytes> {
        let mut out = Vec::new();
        while let Ok(h) = mp3::parse_header(b) {
            let Some((frame, rest)) = b.split_at_checked(h.frame_bytes) else { break };
            out.push(Bytes::copy_from_slice(frame));
            b = rest;
        }
        out
    }

    fn mp3_target(channels: usize, rate: u32) -> Target {
        Target { source: Source::Mp3, channels, rate, timescale: rate, block: 0 }
    }

    fn mp3_fragment(frames: &[Bytes], first: usize, block: u32) -> Fragment {
        Fragment {
            track_id: 2,
            base_time: u64::from(block) * first as u64,
            samples: frames
                .iter()
                .map(|data| Sample { duration: block, flags: 0, cto: 0, data: data.clone() })
                .collect(),
        }
    }

    fn converted(f: &Fragment, tail: &[Bytes], t: &Target) -> Vec<Bytes> {
        let mut f = f.clone();
        convert_blocking(&mut f, tail, t, &Stats::default()).unwrap();
        f.samples.into_iter().map(|s| s.data).collect()
    }

    /// Every frame of a few bytes becomes a FLAC frame: a track of nothing but the smallest ones must not
    /// turn one segment into millions of them.
    #[test]
    fn a_fragment_of_countless_frames_is_refused() {
        let frames = vec![mp3_frames(JOINT)[0].clone(); MAX_FRAMES + 1];
        let mut f = mp3_fragment(&frames, 0, 1152);
        assert!(convert_blocking(&mut f, &[], &mp3_target(2, 44_100), &Stats::default()).is_err());
    }

    #[test]
    fn a_fragment_primed_with_the_frames_before_it_converts_like_the_whole_stream() {
        let all = mp3_frames(JOINT);
        let t = mp3_target(2, 44_100);
        let whole = converted(&mp3_fragment(&all, 0, 1152), &[], &t);
        assert_eq!(whole.len(), all.len());
        // The second half, as the segment that starts there is converted: the frames before it
        // bring back the bit reservoir and the overlap.
        let at = 11;
        let primed = converted(&mp3_fragment(&all[at..], at, 1152), &all[..at], &t);
        assert_eq!(primed, whole[at..], "the same FLAC frames, bit for bit");
        // Without them the first frame refers back to bytes nobody has and is silence.
        let bare = converted(&mp3_fragment(&all[at..], at, 1152), &[], &t);
        assert_ne!(bare[0], whole[at]);
        // Only the lead-in's last LEAD_FRAMES frames are used, as the segmenter keeps no more.
        let last = &all[at.saturating_sub(LEAD_FRAMES)..at];
        assert_eq!(converted(&mp3_fragment(&all[at..], at, 1152), last, &t), whole[at..]);
    }

    #[test]
    fn lower_rates_have_half_the_frame_length() {
        let all = mp3_frames(LOW_RATE);
        let t = mp3_target(2, 22_050);
        assert_eq!(t.block(), 576);
        let out = converted(&mp3_fragment(&all, 0, 576), &[], &t);
        assert_eq!(out.len(), all.len());
        // A frame of another length or rate than the track's is silence, not a broken frame.
        let wrong = converted(&mp3_fragment(&all, 0, 1152), &[], &mp3_target(2, 44_100));
        for (n, f) in wrong.iter().enumerate() {
            let silence = flac::encode_frame(n as u64, 44_100, &vec![vec![0; 1152]; 2]).unwrap();
            assert_eq!(f[..], silence[..], "frame {n}");
        }
    }

    #[test]
    fn frames_cut_anywhere_are_joined_and_cut_again() {
        let all = mp3_frames(JOINT);
        let t = mp3_target(2, 44_100);
        // AVI chunks: pieces of the stream that start and end wherever.
        let pieces: Vec<Sample> = JOINT
            .chunks(700)
            .map(|c| Sample { duration: 1, flags: 0, cto: 0, data: Bytes::copy_from_slice(c) })
            .collect();
        let cut = frames_of(&pieces, &t);
        assert_eq!(cut.iter().map(|s| s.data.clone()).collect::<Vec<_>>(), all);
        assert!(cut.iter().all(|s| s.duration == 1152), "timed by frames, not by the pieces");
        // A header-like byte pair inside a frame does not start one: frames are believed when the
        // next one follows.
        let mut noisy = JOINT.to_vec();
        noisy.splice(0..0, [0x13, 0xFF, 0xFB, 0x90, 0x00, 0x42]);
        let pieces = [Sample { duration: 1, flags: 0, cto: 0, data: Bytes::from(noisy) }];
        assert_eq!(frames_of(&pieces, &t).len(), all.len());
    }

    /// Writes the fixtures as FLAC files (`MP3_OUT=<dir>`), for the cross-check with a real FLAC
    /// decoder in docs/specs/streaming-probe/README.md.
    #[test]
    #[ignore = "writes files; run with MP3_OUT set"]
    fn writes_flac_files_for_ffmpeg() {
        let Ok(dir) = std::env::var("MP3_OUT") else { return };
        let all: [(&str, &[u8], usize, u32); 4] = [
            ("m1_44k_joint", JOINT, 2, 44_100),
            ("m1_44k_mono", include_bytes!("../../tests/fixtures/mp3/m1_44k_mono.mp3"), 1, 44_100),
            ("m2_22k_stereo", LOW_RATE, 2, 22_050),
            ("m25_8k_mono", include_bytes!("../../tests/fixtures/mp3/m25_8k_mono.mp3"), 1, 8_000),
        ];
        for (name, mp3, channels, rate) in all {
            let t = mp3_target(channels, rate);
            let frames = mp3_frames(mp3);
            let block = t.block();
            let frames = converted(&mp3_fragment(&frames, 0, block as u32), &[], &t);
            let mut file = b"fLaC".to_vec();
            file.extend([0x80, 0, 0, 34]);
            file.extend(flac::stream_info(rate, channels as u32, block));
            frames.iter().for_each(|f| file.extend_from_slice(f));
            std::fs::write(std::path::Path::new(&dir).join(format!("{name}.flac")), file).unwrap();
        }
    }

    #[test]
    fn a_frame_is_spread_or_averaged_to_the_channels_of_the_track() {
        let header = mp3::parse_header(&[0xFF, 0xFB, 0x90, 0x00]).unwrap();
        let one = mp3::Decoded { header, pcm: vec![vec![0.5; 1152]] };
        assert_eq!(remix_mp3(&one, 2), [vec![16384; 1152], vec![16384; 1152]]);
        let two = mp3::Decoded { header, pcm: vec![vec![0.25; 1152], vec![0.75; 1152]] };
        assert_eq!(remix_mp3(&two, 1), [vec![16384; 1152]]);
        assert_eq!(remix_mp3(&two, 2)[1][0], 24576);
        let loud = mp3::Decoded { header, pcm: vec![vec![3.0; 1152]] };
        assert_eq!(remix_mp3(&loud, 1)[0][0], 32767);
    }

    // ---- E-AC-3 ----

    fn eac3_frames(mut b: &[u8]) -> Vec<Bytes> {
        let mut out = Vec::new();
        while let Ok(h) = eac3::parse_header(b) {
            let Some((frame, rest)) = b.split_at_checked(h.frame_bytes) else { break };
            out.push(Bytes::copy_from_slice(frame));
            b = rest;
        }
        out
    }

    fn eac3_target(channels: usize, rate: u32, block: usize) -> Target {
        Target { source: Source::Eac3, channels, rate, timescale: rate, block }
    }

    fn eac3_fragment(frames: &[Bytes], first: usize, block: u32) -> Fragment {
        mp3_fragment(frames, first, block)
    }

    #[test]
    fn eac3_frames_become_flac_frames_of_their_length_and_a_primed_fragment_matches_the_whole() {
        let all = eac3_frames(include_bytes!("../../tests/fixtures/eac3/c51_48_192k.eac3"));
        let t = eac3_target(6, 48_000, 1536);
        let whole = converted(&eac3_fragment(&all, 0, 1536), &[], &t);
        assert_eq!(whole.len(), all.len());
        let silence = flac::encode_frame(1, 48_000, &vec![vec![0; 1536]; 6]).unwrap();
        assert!(whole.iter().skip(1).any(|f| f[..] != silence[..]), "the tone is not silence");
        let at = 2;
        let primed = converted(&eac3_fragment(&all[at..], at, 1536), &all[at - 1..at], &t);
        // Not the same bytes as the whole: dither is on in these streams and its noise starts afresh in
        // each fragment (the same fragment always converts to the same bytes, which the cache needs).
        assert_eq!(primed.len(), whole.len() - at);
        assert!(primed.iter().any(|f| f[..] != silence[..]));
        assert_eq!(primed, converted(&eac3_fragment(&all[at..], at, 1536), &all[at - 1..at], &t));
    }

    #[test]
    fn eac3_frames_of_one_to_three_blocks_keep_their_length() {
        // Generated streams 1, 3 and 17 have 1, 2 and 3 blocks per syncframe.
        for (name, block, rate, channels) in
            [("gen1", 256, 44_100, 1), ("gen3", 512, 48_000, 3), ("gen17", 768, 32_000, 1)]
        {
            let path = format!("{}/tests/fixtures/eac3/{name}.eac3", env!("CARGO_MANIFEST_DIR"));
            let all = eac3_frames(&std::fs::read(path).unwrap());
            let t = eac3_target(channels, rate, block);
            let out = converted(&eac3_fragment(&all, 0, block as u32), &[], &t);
            assert_eq!(out.len(), all.len(), "{name}");
            let silence = flac::encode_frame(0, rate, &vec![vec![0; block]; channels]).unwrap();
            assert!(out.iter().any(|f| f[..] != silence[..]), "{name}: some sound");
        }
    }

    /// A frame of another substream with the same sync word, made from `f` (stereo-sized junk is fine: only
    /// the header and the CRC are read when it is skipped).
    fn as_substream(f: &[u8], strmtyp: u8, id: u8) -> Vec<u8> {
        let mut d = f.to_vec();
        d[2] = (strmtyp << 6) | (id << 3) | (d[2] & 7);
        let n = d.len();
        let crc = crate::codec::ac3::crc16(&d[2..n - 2]);
        d[n - 2..].copy_from_slice(&crc.to_be_bytes());
        d
    }

    #[test]
    fn access_units_keep_their_dependent_frames_and_drop_other_programs() {
        let all = eac3_frames(include_bytes!("../../tests/fixtures/eac3/c51_48_192k.eac3"));
        let t = eac3_target(8, 48_000, 1536);
        // A 7.1 film: every container sample is the frame and a dependent frame behind it.
        let unit = |f: &Bytes| [f.to_vec(), as_substream(f, 1, 0)].concat();
        let pairs: Vec<Sample> =
            all.iter().map(|f| Sample { duration: 1536, flags: 0, cto: 0, data: Bytes::from(unit(f)) }).collect();
        let kept = frames_of(&pairs, &t);
        assert_eq!(kept.iter().map(|s| s.data.to_vec()).collect::<Vec<_>>(), all.iter().map(unit).collect::<Vec<_>>());
        assert!(kept.iter().all(|s| s.duration == 1536));
        // Cut anywhere and with a second program (independent substream 1 and its dependent frame) between the
        // units, they are joined and cut again into the same units.
        let joined: Vec<u8> =
            all.iter().flat_map(|f| [unit(f), as_substream(f, 0, 1), as_substream(f, 1, 0)].concat()).collect();
        let pieces: Vec<Sample> = joined
            .chunks(1000)
            .map(|c| Sample { duration: 1, flags: 0, cto: 0, data: Bytes::copy_from_slice(c) })
            .collect();
        let cut = frames_of(&pieces, &t);
        assert_eq!(cut.iter().map(|s| s.data.to_vec()).collect::<Vec<_>>(), all.iter().map(unit).collect::<Vec<_>>());
        assert!(cut.iter().all(|s| s.duration == 1536));
    }

    /// The half rates of fscod2 (24, 22.05 and 16 kHz) are the bits of the rate they halve with another code
    /// (Annex E §2.3.1.5), so a stream rewritten that way must convert to exactly the samples of the full rate,
    /// in FLAC frames of the half rate. ffmpeg cannot decode them, so this is what can be checked.
    #[test]
    fn half_rate_frames_convert_to_the_samples_of_the_rate_they_halve() {
        for (name, channels, full, half) in [
            ("c51_48_192k", 6, 48_000u32, 24_000u32),
            ("c51_44_384k", 6, 44_100, 22_050),
            ("c51_32_256k", 6, 32_000, 16_000),
        ] {
            let path = format!("{}/tests/fixtures/eac3/{name}.eac3", env!("CARGO_MANIFEST_DIR"));
            let all = eac3_frames(&std::fs::read(path).unwrap());
            let slow: Vec<Bytes> = all
                .iter()
                .map(|f| {
                    let mut d = f.to_vec();
                    crate::codec::eac3::testgen::make_half_rate(&mut d);
                    Bytes::from(d)
                })
                .collect();
            assert_eq!(eac3::parse_header(&slow[0]).unwrap().sample_rate, half);
            let (t_full, t_half) = (eac3_target(channels, full, 1536), eac3_target(channels, half, 1536));
            let (mut a, mut b) = (Decoder::new(&t_full), Decoder::new(&t_half));
            let mut sound = 0;
            for (f, h) in all.iter().zip(&slow) {
                let want = a.frame(f, &t_full).unwrap();
                assert_eq!(b.frame(h, &t_half).unwrap(), want, "{name}");
                sound += usize::from(want.iter().flatten().any(|s| *s != 0));
            }
            assert!(sound > 3, "{name}: the tone is not silence");
            // And as a fragment: FLAC frames of the half rate, as many as the frames.
            let flac_frames = converted(&eac3_fragment(&slow, 0, 1536), &[], &t_half);
            assert_eq!(flac_frames.len(), all.len());
            let first = flac::encode_frame(0, half, &b.frame(&slow[0], &t_half).unwrap());
            assert!(first.is_some(), "{name}: the half rate has a FLAC code");
            // A frame of the wrong rate for the track is silence, not noise.
            assert_eq!(a.frame(&slow[1], &t_full), Err(Silence::Damaged), "{name}");
        }
    }

    /// Worst distance per channel (in 1/32768) between this converter and ffmpeg's decoder on an access-unit
    /// stream, for `EAC3_OUT=<dir>` files `<name>.eac3` and `<name>.ff.s16` (see the probe README).
    #[test]
    #[ignore = "reads files; run with EAC3_OUT set"]
    fn program_streams_against_ffmpeg() {
        let dir = std::env::var("EAC3_OUT").unwrap();
        for name in std::env::var("EAC3_NAMES").unwrap().split(',') {
            let stream = std::fs::read(format!("{dir}/{name}.eac3")).unwrap();
            let want: Vec<i16> = std::fs::read(format!("{dir}/{name}.ff.s16"))
                .unwrap()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| i16::from_le_bytes(*c))
                .collect();
            let channels = std::env::var("EAC3_CHANNELS").ok().and_then(|c| c.parse().ok()).unwrap_or(8usize);
            let t = eac3_target(channels, 48_000, 1536);
            let sample = Sample { duration: 1536, flags: 0, cto: 0, data: Bytes::from(stream) };
            let units = frames_of(&[sample], &t);
            let mut d = Decoder::new(&t);
            let mut worst = vec![0i32; channels];
            let mut sum = vec![0f64; channels];
            for (k, u) in units.iter().enumerate() {
                let got = d.frame(&u.data, &t).unwrap();
                for (c, plane) in got.iter().enumerate() {
                    for (j, v) in plane.iter().enumerate() {
                        let w = i32::from(want[(k * 1536 + j) * channels + c]);
                        let e = (v - w).abs();
                        worst[c] = worst[c].max(e);
                        sum[c] += f64::from(e) * f64::from(e);
                    }
                }
            }
            let rms: Vec<f64> = sum.iter().map(|s| (s / (units.len() * 1536) as f64).sqrt()).collect();
            eprintln!("{name}: {} units, worst per channel {worst:?}, rms {rms:.2?}", units.len());
        }
    }

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/fixtures/eac3/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    /// The access units of a fixture converted to `channels` channels.
    fn convert_units(stream: Vec<u8>, channels: usize) -> Vec<Vec<Vec<i32>>> {
        let t = eac3_target(channels, 48_000, 1536);
        let units = frames_of(&[Sample { duration: 1536, flags: 0, cto: 0, data: Bytes::from(stream) }], &t);
        let mut d = Decoder::new(&t);
        units.iter().map(|u| d.frame(&u.data, &t).unwrap()).collect()
    }

    /// Worst distance in 1/32768 of channel `c` from the 16-bit output of ffmpeg's decoder (`channels` wide).
    fn worst_against(got: &[Vec<Vec<i32>>], want: &[u8], channels: usize, c: usize) -> i32 {
        let want: Vec<i16> = want.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
        assert_eq!(want.len(), got.len() * 1536 * channels);
        let mut worst = 0;
        for (k, unit) in got.iter().enumerate() {
            for (j, v) in unit[c].iter().enumerate() {
                worst = worst.max((v - i32::from(want[(k * 1536 + j) * channels + c])).abs());
            }
        }
        worst
    }

    /// 7.1 as ffmpeg 8.1 decodes it (Annex E §3.8.2): independent substream 0 is 5.1 and a dependent substream
    /// (`chanmap` Ls Rs Lrs Rrs) brings the sides again and the backs. Eight channels in FLAC's order, all
    /// within 2/32768 of ffmpeg's. The streams are generated (`testgen::access_units`), 3 frames each.
    #[test]
    fn a_71_program_sounds_like_ffmpeg() {
        for name in ["p71_a", "p71_b"] {
            let got = convert_units(fixture(&format!("{name}.eac3")), 8);
            assert_eq!(got.len(), 3);
            for c in 0..8 {
                let worst = worst_against(&got, &fixture(&format!("{name}.s16")), 8, c);
                assert!(worst <= 2, "{name}: channel {c} is off by {worst}");
            }
            assert!(
                got.iter().all(|u| u[4].iter().any(|v| *v != 0) && u[7].iter().any(|v| *v != 0)),
                "backs and sides sound"
            );
        }
    }

    /// A dependent substream that only adds to 5.1 (here one centre channel without a channel map, which replaces
    /// the centre) is not played by a 5.1 track: ffmpeg's 5.1 output equals ours.
    #[test]
    fn a_dependent_substream_is_not_played_by_a_51_track() {
        let got = convert_units(fixture("p51_dep.eac3"), 6);
        for c in 0..6 {
            let worst = worst_against(&got, &fixture("p51_dep.s16"), 6, c);
            assert!(worst <= 2, "channel {c} is off by {worst}");
        }
    }

    /// A dependent substream with only the back pair (`chanmap` Lrs/Rrs): ffmpeg 8.1's own eight channels are not
    /// consistent for it (its centre differs from its decode of substream 0 alone, its side left is silent), so
    /// only the channels it gets right are compared with it (front, LFE and the backs); centre and sides are
    /// those of substream 0 as the 5.1 track plays them.
    #[test]
    fn a_dependent_substream_with_the_back_pair_adds_two_channels() {
        let eight = convert_units(fixture("p71_back.eac3"), 8);
        let six = convert_units(fixture("p71_back.eac3"), 6);
        for c in [0, 1, 3, 4, 5] {
            let worst = worst_against(&eight, &fixture("p71_back.ffmpeg.s16"), 8, c);
            assert!(worst <= 2, "channel {c} is off by {worst}");
        }
        for (k, (e, s)) in eight.iter().zip(&six).enumerate() {
            // L R C LFE are the same in both; the sides of 5.1 (Ls Rs) are channels 6 and 7 of the 7.1.
            assert_eq!([&e[0], &e[1], &e[2], &e[3]], [&s[0], &s[1], &s[2], &s[3]], "unit {k}");
            assert_eq!([&e[6], &e[7]], [&s[4], &s[5]], "unit {k}");
            assert!(e[4].iter().any(|v| *v != 0));
        }
    }

    /// A missing or damaged dependent substream leaves the 5.1 of substream 0 with the back pair silent, and the
    /// next unit is decoded as before.
    #[test]
    fn a_missing_or_damaged_dependent_substream_leaves_the_51() {
        let stream = fixture("p71_a.eac3");
        let t = eac3_target(8, 48_000, 1536);
        let units = frames_of(&[Sample { duration: 1536, flags: 0, cto: 0, data: Bytes::from(stream) }], &t);
        let all: Vec<Vec<Vec<i32>>> = {
            let mut d = Decoder::new(&t);
            units.iter().map(|u| d.frame(&u.data, &t).unwrap()).collect()
        };
        let parts: Vec<_> = units.iter().map(|u| eac3::unit_parts(&u.data).unwrap()).collect();
        assert!(parts.iter().all(|p| p.len() == 2));
        // Unit 1 without its dependent frame, and unit 2 with a damaged one.
        let mut d = Decoder::new(&t);
        d.frame(&units[0].data, &t).unwrap();
        let cut = d.frame(parts[1][0].1, &t).unwrap();
        assert!(cut[4].iter().chain(&cut[5]).all(|v| *v == 0), "the backs are silent");
        assert_eq!(cut[0], all[1][0], "the fronts are those of substream 0");
        assert!(cut[6].iter().any(|v| *v != 0), "the sides play");
        let mut damaged = units[2].data.to_vec();
        let at = damaged.len() - 40;
        damaged[at] ^= 0x55;
        let out = d.frame(&damaged, &t).unwrap();
        assert!(out[4].iter().chain(&out[5]).all(|v| *v == 0), "a dependent frame that fails its CRC is left out");
        assert_eq!(out[1], all[2][1]);
    }

    // ---- DTS ----

    use crate::codec::dts::testgen;

    fn dts_target(channels: usize, block: usize) -> Target {
        Target { source: Source::Dts, channels, rate: 48_000, timescale: 48_000, block }
    }

    /// Core frames of 512 samples at 48 kHz in 5.0 plus LFE, with every tool the generator has but prediction.
    fn dts_frames(seed: u64, count: usize) -> Vec<Bytes> {
        let plan = testgen::Plan {
            sfreq: 13,
            amode: 9,
            lff: 2,
            blocks: 16,
            frames: count,
            prediction: false,
            vq: false,
            ..testgen::plan(seed)
        };
        let stream = testgen::stream(seed, &plan);
        let mut out = Vec::new();
        let mut at = 0;
        while let Ok(h) = dts::parse_header(stream.get(at..).unwrap_or_default()) {
            out.push(Bytes::copy_from_slice(&stream[at..at + h.frame_bytes]));
            at += h.frame_bytes;
        }
        assert_eq!(out.len(), count);
        out
    }

    fn dts_fragment(frames: &[Bytes], first: usize) -> Fragment {
        Fragment {
            track_id: 2,
            base_time: 512 * first as u64,
            samples: frames.iter().map(|data| Sample { duration: 512, flags: 0, cto: 0, data: data.clone() }).collect(),
        }
    }

    #[test]
    fn a_dts_fragment_primed_with_the_frames_before_it_converts_like_the_whole_stream() {
        let all = dts_frames(3, 10);
        let t = dts_target(6, 512);
        let whole = converted(&dts_fragment(&all, 0), &[], &t);
        assert_eq!(whole.len(), all.len());
        let silence = flac::encode_frame(0, 48_000, &vec![vec![0; 512]; 6]).unwrap();
        assert!(whole.iter().skip(1).all(|f| f[..] != silence[..]), "sound in every frame");
        for from in [1usize, 4, 7] {
            for lead in [2, 1] {
                let tail = &all[from - lead.min(from)..from];
                let got = converted(&dts_fragment(&all[from..], from), tail, &t);
                assert_eq!(got, whole[from..], "from {from}, {lead} frame(s) of lead");
            }
            // One frame of 512 samples already fills the filter bank (§26.3); none does not.
            let cold = converted(&dts_fragment(&all[from..], from), &[], &t);
            assert_ne!(cold[0], whole[from], "without a lead the first frame starts from silence");
        }
    }

    /// ADPCM carries a sample's error on for as long as its predictor rings. A real encoder's frames, as a segment
    /// from the middle of the film is converted: the frames the segmenter keeps are enough.
    #[test]
    fn a_dts_fragment_with_prediction_starts_where_the_whole_stream_would_be() {
        let stream = include_bytes!("../../tests/fixtures/dts/adpcm.dts");
        let mut all = Vec::new();
        let mut at = 0;
        while let Ok(h) = dts::parse_header(stream.get(at..).unwrap_or_default()) {
            all.push(Bytes::copy_from_slice(&stream[at..at + h.frame_bytes]));
            at += h.frame_bytes;
        }
        let t = dts_target(2, 512);
        let stats = Stats::default();
        let from = LEAD_FRAMES + 4;
        let mut whole = Decoder::new(&t);
        let want: Vec<_> = all.iter().map(|f| whole.frame(f, &t).unwrap()).collect();
        let mut primed = Decoder::new(&t);
        for f in &all[from - LEAD_FRAMES..from] {
            let _ = primed.frame(f, &t);
        }
        for (k, f) in all[from..].iter().enumerate() {
            let got = primed.frame(f, &t).unwrap();
            let off = got.iter().flatten().zip(want[from + k].iter().flatten()).map(|(a, b)| (a - b).abs()).max();
            assert!(off <= Some(1), "frame {k}: off by {off:?}");
        }
        convert_blocking(&mut dts_fragment(&all[from..], from), &all[from - LEAD_FRAMES..from], &t, &stats).unwrap();
        assert_eq!(stats.snapshot(), ((all.len() - from) as u64, 0, 0));
    }

    #[test]
    fn a_dts_frame_of_an_unread_form_is_silence_and_is_counted_apart_from_damage() {
        let good = dts_frames(5, 4);
        let plan = testgen::Plan { sfreq: 13, amode: 9, lff: 2, blocks: 16, frames: 1, ..testgen::plan(9) };
        let tools = testgen::stream(9, &testgen::Plan { prediction: true, vq: true, ..plan });
        // An encoder revision (VERNUM) above 7.
        let mut unread = good[1].to_vec();
        let vernum = if dts::parse_header(&unread).unwrap().cpf { 13 } else { 11 };
        unread[vernum] |= 0x78;
        let mut damaged = good[1].to_vec();
        damaged.truncate(40);
        let frames = [good[0].clone(), Bytes::from(tools), Bytes::from(unread), Bytes::from(damaged), good[2].clone()];
        let t = dts_target(6, 512);
        let mut f = dts_fragment(&frames, 0);
        let stats = Stats::default();
        convert_blocking(&mut f, &[], &t, &stats).unwrap();
        assert_eq!(stats.snapshot(), (3, 1, 1), "sound, unread, damaged");
        assert_eq!(f.samples.len(), 5, "every frame keeps its place and length");
        let quiet = |k: usize| {
            let silence = flac::encode_frame(k as u64, 48_000, &vec![vec![0; 512]; 6]).unwrap();
            f.samples[k].data[..] == silence[..]
        };
        assert_eq!([0, 1, 2, 3, 4].map(quiet), [false, false, true, true, false]);
    }

    #[test]
    fn dts_access_units_with_extensions_and_chunks_cut_anywhere_become_whole_frames() {
        let all = dts_frames(7, 6);
        let t = dts_target(6, 512);
        // DTS-HD: an extension substream (sync 0x64582025, short header, size field) behind each core frame.
        let extension = |n: usize| {
            // UserDefinedBits(8) nExtSSIndex(2) bHeaderSizeType(1)=0 nuExtSSHeaderSize(8) nuExtSSFsize(16): 35 bits.
            let fields: u64 = (0x12 << 27) | (15 << 16) | u64::try_from(n - 1).unwrap();
            let mut e = vec![0x64, 0x58, 0x20, 0x25];
            e.extend_from_slice(&(fields << 5).to_be_bytes()[3..]);
            e.resize(n, 0xAB);
            e
        };
        let hd: Vec<Sample> = all
            .iter()
            .map(|f| {
                let mut d = f.to_vec();
                d.extend(extension(100));
                Sample { duration: 512, flags: 0, cto: 0, data: Bytes::from(d) }
            })
            .collect();
        assert_eq!(dts::extension_len(&hd[0].data[all[0].len()..]), Some(100), "the extension header reads back");
        let cut = frames_of(&hd, &t);
        assert_eq!(cut.len(), all.len());
        assert!(cut.iter().all(|s| s.duration == 512));
        // AVI: the same core frames in chunks of 1000 bytes that cut them anywhere.
        let joined: Vec<u8> = all.iter().flat_map(|f| f.to_vec()).collect();
        let chunks: Vec<Sample> = joined
            .chunks(1000)
            .map(|c| Sample { duration: 0, flags: 0, cto: 0, data: Bytes::copy_from_slice(c) })
            .collect();
        let cut = frames_of(&chunks, &t);
        // The last frame is whole only if its chunk ends with it; none may be torn.
        assert!(cut.len() >= all.len() - 1);
        for (a, b) in cut.iter().zip(&all) {
            assert_eq!(&a.data, b);
        }
    }

    #[test]
    fn a_dts_track_is_converted_only_with_a_frame_length_flac_can_carry() {
        assert_eq!(
            ddts_samples(&[0, 0, 0, 0, b'd', b'd', b't', b's', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 16, 0x40]),
            Some(1024)
        );
        assert_eq!(ddts_samples(b"no box"), None);
        for (block, ok) in [(512, true), (1024, true), (2048, true), (4096, true), (128, false)] {
            assert_eq!(flac::BLOCKS.contains(&block), ok, "{block}");
        }
    }
}
