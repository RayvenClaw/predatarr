//! AC-3 sound for browsers without an AC-3 decoder (docs/specs/streaming.md §21): the frames of a
//! fragment are decoded and each becomes one FLAC frame of the same length, so everything about the
//! fragment but the sample data stays as it was.
#![allow(clippy::arithmetic_side_effects)] // sample arithmetic on the fixed frame length

use std::borrow::Cow;

use bytes::Bytes;

use super::codec::{self, Entry};
use super::fmp4::{Fragment, Sample};
use super::segmenter::{AudioChoice, StreamError};
use crate::codec::ac3::{self, Ac3Decoder, Decoded, FRAME_SAMPLES};
use crate::codec::flac;

/// What the converted form of a track is: the file's channel count and sample rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub channels: usize,
    pub rate: u32,
    pub timescale: u32,
}

/// The form this track can be converted to, if it is AC-3 of a shape FLAC frames can carry.
pub fn target(a: &AudioChoice) -> Option<Target> {
    if a.entry.codec_string != "ac-3" {
        return None;
    }
    let info = a.track.audio.as_ref()?;
    let rate = info.sample_rate.round() as u32;
    let channels = usize::try_from(info.channels).ok()?;
    ((1..=6).contains(&channels) && matches!(rate, 32_000 | 44_100 | 48_000) && a.entry.timescale > 0)
        .then_some(Target { channels, rate, timescale: a.entry.timescale })
}

/// The sample entry of the converted track.
pub fn entry(t: &Target) -> Result<Entry, StreamError> {
    Ok(codec::flac_entry(t.channels, t.rate, t.timescale)?)
}

/// A channel of a decoded frame by what it is for: left, right, centre, low frequencies, left and
/// right surround. `None` for a channel this mode lacks.
fn roles(d: &Decoded) -> [Option<&[f32; FRAME_SAMPLES]>; 6] {
    let plane = |i: usize| d.pcm.get(i);
    let full = d.header.full_channels();
    let mut out = match d.header.acmod {
        1 => [None, None, plane(0), None, None, None],
        3 => [plane(0), plane(2), plane(1), None, None, None],
        // One surround channel: below it is sent to both surround speakers at -3 dB.
        4 => [plane(0), plane(1), None, None, plane(2), None],
        5 => [plane(0), plane(2), plane(1), None, plane(3), None],
        6 => [plane(0), plane(1), None, None, plane(2), plane(3)],
        7 => [plane(0), plane(2), plane(1), None, plane(3), plane(4)],
        _ => [plane(0), plane(1), None, None, None, None],
    };
    if d.header.lfe {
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
    let [l, r, c, lfe, ls, rs] = roles(d);
    let one_surround = d.header.acmod == 4 || d.header.acmod == 5;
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
    planes.iter().map(|p| p.iter().map(|&s| (s * 32768.0).round().clamp(-32768.0, 32767.0) as i32).collect()).collect()
}

/// The samples as AC-3 frames. Matroska, MP4 and MPEG-TS hold one frame per sample; AVI's chunks
/// can cut frames anywhere, and then they are joined and cut again at the sync words.
fn frames_of(samples: &[Sample], t: &Target) -> Vec<Sample> {
    let whole = |s: &Sample| ac3::parse_header(&s.data).is_ok_and(|h| h.frame_bytes == s.data.len());
    if samples.iter().filter(|s| whole(s)).count().saturating_mul(2) >= samples.len() {
        return samples.to_vec();
    }
    let joined: Vec<u8> = samples.iter().flat_map(|s| s.data.iter().copied()).collect();
    let mut out = Vec::new();
    let mut at = 0usize;
    while let Some(rest) = joined.get(at..) {
        if rest.len() < 7 {
            break;
        }
        match ac3::parse_header(rest) {
            Ok(h) if h.frame_bytes <= rest.len() => {
                let data = Bytes::copy_from_slice(rest.get(..h.frame_bytes).unwrap_or_default());
                out.push(Sample { duration: 0, flags: samples.first().map_or(0, |s| s.flags), cto: 0, data });
                at = at.saturating_add(h.frame_bytes);
            }
            _ => at = at.saturating_add(1),
        }
    }
    let ticks = |frames: usize| {
        u128::try_from(frames.saturating_mul(FRAME_SAMPLES)).unwrap_or(0).saturating_mul(u128::from(t.timescale))
            / u128::from(t.rate.max(1))
    };
    for (k, s) in out.iter_mut().enumerate() {
        s.duration = u32::try_from(ticks(k.saturating_add(1)).saturating_sub(ticks(k))).unwrap_or(u32::MAX).max(1);
    }
    out
}

/// Replaces the frames in `f` by FLAC frames. `tail` is the frame before the fragment: it only gives
/// the overlap into the first one. A frame that cannot be decoded becomes silence of its length.
fn convert_blocking(f: &mut Fragment, tail: Option<&[u8]>, t: &Target) -> Result<(), StreamError> {
    let mut decoder = Ac3Decoder::new();
    if let Some(tail) = tail {
        // Without it the fragment fades in over 5 ms.
        let _ = decoder.decode(tail);
    }
    let samples: Cow<'_, [Sample]> = Cow::Owned(frames_of(&f.samples, t));
    let first = u128::from(f.base_time).saturating_mul(u128::from(t.rate)) / u128::from(t.timescale.max(1));
    let first = u64::try_from(first / FRAME_SAMPLES as u128).unwrap_or(0);
    let mut out = Vec::with_capacity(samples.len());
    for (k, sample) in samples.iter().enumerate() {
        let channels = match decoder.decode(&sample.data) {
            Ok(d) if d.header.sample_rate == t.rate => remix(&d, t.channels),
            _ => vec![vec![0; FRAME_SAMPLES]; t.channels],
        };
        let number = first.saturating_add(k as u64);
        let data = flac::encode_frame(number, t.rate, &channels)
            .ok_or(StreamError::Convert("the sound could not be converted".to_owned()))?;
        out.push(Sample { data: Bytes::from(data), ..sample.clone() });
    }
    f.samples = out;
    Ok(())
}

/// [`convert_blocking`] on the blocking pool.
pub async fn convert(mut f: Fragment, tail: Option<Bytes>, t: Target) -> Result<Fragment, StreamError> {
    crate::panics::blocking(move || convert_blocking(&mut f, tail.as_deref(), &t).map(|()| f))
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
}
