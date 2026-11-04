//! AC-3 and MP3 sound for browsers without a decoder for them (docs/specs/streaming.md §21, §23):
//! the frames of a fragment are decoded and each becomes one FLAC frame of the same length, so
//! everything about the fragment but the sample data stays as it was.
#![allow(clippy::arithmetic_side_effects)] // sample arithmetic on the fixed frame length

use std::borrow::Cow;

use bytes::Bytes;

use super::codec::{self, Entry};
use super::fmp4::{Fragment, Sample};
use super::segmenter::{AudioChoice, StreamError};
use crate::codec::ac3::{self, Ac3Decoder, Decoded, FRAME_SAMPLES};
use crate::codec::eac3::{self, Eac3Decoder};
use crate::codec::flac;
use crate::codec::mp3::{self, Mp3Decoder};

/// What a track is converted from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Ac3,
    /// Dolby Digital Plus: independent substream 0 (docs/specs/streaming.md §34).
    Eac3,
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
/// lowest bit rates) and a granule of overlap.
pub const LEAD_FRAMES: usize = 24;

impl Target {
    /// Samples in each frame of the converted track.
    fn block(&self) -> usize {
        match self.source {
            Source::Ac3 => FRAME_SAMPLES,
            // The container's frame duration if it says one (1, 2, 3 or 6 blocks of 256), else six blocks.
            Source::Eac3 => self.block,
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
        "mp4a.6B" | "mp4a.69" => Source::Mp3,
        _ => return None,
    };
    let info = a.track.audio.as_ref()?;
    let rate = info.sample_rate.round() as u32;
    let mut channels = usize::try_from(info.channels).ok()?;
    let mut eac3_block = eac3::FRAME_SAMPLES;
    if source == Source::Eac3 {
        // A 7.1 track (a dependent substream beside the 5.1 one) plays as the 5.1 of substream 0.
        channels = channels.min(6);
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
            (1..=6).contains(&channels) && matches!(rate, 16_000 | 22_050 | 24_000 | 32_000 | 44_100 | 48_000)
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

/// The sample entry of the converted track.
pub fn entry(t: &Target) -> Result<Entry, StreamError> {
    Ok(codec::flac_entry(t.channels, t.rate, t.block(), t.timescale)?)
}

/// A channel of a decoded frame by what it is for: left, right, centre, low frequencies, left and
/// right surround. `None` for a channel this mode lacks.
/// What `roles` and `remix` need of a decoded AC-3 or E-AC-3 frame.
struct Layout<'a> {
    acmod: u8,
    lfe: bool,
    full: usize,
    pcm: &'a [[f32; FRAME_SAMPLES]; 6],
}

fn roles<'a>(d: &Layout<'a>) -> [Option<&'a [f32; FRAME_SAMPLES]>; 6] {
    let plane = |i: usize| d.pcm.get(i);
    let full = d.full;
    let mut out = match d.acmod {
        1 => [None, None, plane(0), None, None, None],
        3 => [plane(0), plane(2), plane(1), None, None, None],
        // One surround channel: below it is sent to both surround speakers at -3 dB.
        4 => [plane(0), plane(1), None, None, plane(2), None],
        5 => [plane(0), plane(2), plane(1), None, plane(3), None],
        6 => [plane(0), plane(1), None, None, plane(2), plane(3)],
        7 => [plane(0), plane(2), plane(1), None, plane(3), plane(4)],
        _ => [plane(0), plane(1), None, None, None, None],
    };
    if d.lfe {
        out[3] = plane(full);
    }
    out
}

const LOW: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Adds `from` at `gain`.
fn mix(to: &mut [f32], from: Option<&[f32; FRAME_SAMPLES]>, gain: f32) {
    if let Some(from) = from {
        to.iter_mut().zip(from).for_each(|(t, f)| *t += f * gain);
    }
}

/// The frame in the channels of the track, in FLAC's order. They match unless the file changes
/// layout on the way (a trailer in stereo before a 5.1 film); then what has no channel of its own is
/// mixed into the front at -3 dB and the low frequencies are left out, as a stereo receiver would.
fn remix(d: &Decoded, channels: usize) -> Vec<Vec<i32>> {
    let layout = Layout { acmod: d.header.acmod, lfe: d.header.lfe, full: d.header.full_channels(), pcm: &d.pcm };
    remix_layout(&layout, channels, FRAME_SAMPLES)
}

/// [`remix`] for any frame layout, keeping the first `len` samples.
fn remix_layout(d: &Layout<'_>, channels: usize, len: usize) -> Vec<Vec<i32>> {
    let [l, r, c, lfe, ls, rs] = roles(d);
    let one_surround = d.acmod == 4 || d.acmod == 5;
    let surround_gain = if one_surround { LOW } else { 1.0 };
    let mono = l.is_none();
    let plane = |pick: &[(Option<&[f32; FRAME_SAMPLES]>, f32)]| {
        let mut out = vec![0f32; FRAME_SAMPLES];
        for (from, gain) in pick {
            mix(&mut out, *from, *gain);
        }
        out
    };
    let has_centre = matches!(channels, 1 | 3 | 5 | 6);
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

/// The samples as whole frames. Matroska, MP4 and MPEG-TS hold one frame per sample; AVI's chunks
/// can cut frames anywhere and FLV's tags can hold several, and then they are joined and cut again
/// at the headers.
fn frames_of(samples: &[Sample], t: &Target) -> Vec<Sample> {
    // The length of the whole frame that starts `b`, if one does.
    let frame_len = |b: &[u8]| -> Option<usize> {
        let n = match t.source {
            Source::Ac3 => ac3::parse_header(b).ok()?.frame_bytes,
            Source::Eac3 => eac3::parse_header(b).ok()?.frame_bytes,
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
    let whole = |s: &Sample| frame_len(&s.data) == Some(s.data.len());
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
                // The dependent substreams of a 7.1 film follow each frame; they are not played (§34).
                let skipped = t.source == Source::Eac3 && !eac3::parse_header(rest).is_ok_and(|h| h.is_main());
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
    Eac3(Box<Eac3Decoder>),
    Mp3(Box<Mp3Decoder>),
}

impl Decoder {
    fn new(t: &Target) -> Self {
        match t.source {
            Source::Ac3 => Decoder::Ac3(Box::default()),
            Source::Eac3 => Decoder::Eac3(Box::default()),
            Source::Mp3 => Decoder::Mp3(Box::default()),
        }
    }

    /// The frame as FLAC's channels, or `None` when it cannot be decoded or is not of the track's
    /// rate and length (a frame of another kind would not fit its FLAC frame).
    fn frame(&mut self, data: &[u8], t: &Target) -> Option<Vec<Vec<i32>>> {
        match self {
            Decoder::Ac3(d) => {
                let d = d.decode(data).ok()?;
                (d.header.sample_rate == t.rate).then(|| remix(&d, t.channels))
            }
            Decoder::Eac3(d) => {
                let d = d.decode(data).ok()?;
                let samples = d.header.samples();
                let layout =
                    Layout { acmod: d.header.acmod, lfe: d.header.lfe, full: d.header.full_channels(), pcm: &d.pcm };
                (d.header.sample_rate == t.rate && samples == t.block())
                    .then(|| remix_layout(&layout, t.channels, samples))
            }
            Decoder::Mp3(d) => {
                let d = d.decode(data).ok()?;
                (d.header.sample_rate == t.rate && d.header.samples == t.block()).then(|| remix_mp3(&d, t.channels))
            }
        }
    }
}

/// Replaces the frames in `f` by FLAC frames. `tail` are the frames before the fragment, oldest
/// first: they only bring the decoder to where it would be (the overlap into the first frame; for
/// MP3 also the bit reservoir). A frame that cannot be decoded becomes silence of its length.
fn convert_blocking(f: &mut Fragment, tail: &[Bytes], t: &Target) -> Result<(), StreamError> {
    let block = t.block();
    let mut decoder = Decoder::new(t);
    // Without them the fragment fades in over 5 ms (AC-3), or its first frames are missing (MP3).
    // They are chunks of the file like the fragment's own samples, so they are framed the same way.
    let chunks: Vec<Sample> =
        tail.iter().map(|data| Sample { duration: 0, flags: 0, cto: 0, data: data.clone() }).collect();
    let before = frames_of(&chunks, t);
    let lead = match t.source {
        Source::Ac3 | Source::Eac3 => before.len().saturating_sub(1),
        Source::Mp3 => 0,
    };
    for frame in before.iter().skip(lead) {
        let _ = decoder.frame(&frame.data, t);
    }
    let samples: Cow<'_, [Sample]> = Cow::Owned(frames_of(&f.samples, t));
    let first = u128::from(f.base_time).saturating_mul(u128::from(t.rate)) / u128::from(t.timescale.max(1));
    let first = u64::try_from(first / block as u128).unwrap_or(0);
    let mut out = Vec::with_capacity(samples.len());
    for (k, sample) in samples.iter().enumerate() {
        let channels = decoder.frame(&sample.data, t).unwrap_or_else(|| vec![vec![0; block]; t.channels]);
        let number = first.saturating_add(k as u64);
        let data = flac::encode_frame(number, t.rate, &channels)
            .ok_or(StreamError::Convert("the sound could not be converted".to_owned()))?;
        out.push(Sample { data: Bytes::from(data), ..sample.clone() });
    }
    f.samples = out;
    Ok(())
}

/// [`convert_blocking`] on the blocking pool.
pub async fn convert(mut f: Fragment, tail: Vec<Bytes>, t: Target) -> Result<Fragment, StreamError> {
    crate::panics::blocking(move || convert_blocking(&mut f, &tail, &t).map(|()| f))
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
        convert_blocking(&mut f, tail, t).unwrap();
        f.samples.into_iter().map(|s| s.data).collect()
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

    #[test]
    fn dependent_substreams_are_cut_out_and_do_not_shift_the_timing() {
        let all = eac3_frames(include_bytes!("../../tests/fixtures/eac3/c51_48_192k.eac3"));
        let t = eac3_target(6, 48_000, 1536);
        // A 7.1 film: every container sample is the frame and a dependent frame behind it.
        let dependent = |f: &Bytes| {
            let mut d = f.to_vec();
            d[2] = (d[2] & 0x3F) | 0x40;
            let n = d.len();
            let crc = crate::codec::ac3::crc16(&d[2..n - 2]);
            d[n - 2..].copy_from_slice(&crc.to_be_bytes());
            d
        };
        let pairs: Vec<Sample> = all
            .iter()
            .map(|f| {
                let mut data = f.to_vec();
                data.extend(dependent(f));
                Sample { duration: 1536, flags: 0, cto: 0, data: Bytes::from(data) }
            })
            .collect();
        let cut = frames_of(&pairs, &t);
        assert_eq!(cut.iter().map(|s| s.data.clone()).collect::<Vec<_>>(), all);
        assert!(cut.iter().all(|s| s.duration == 1536));
    }
}
