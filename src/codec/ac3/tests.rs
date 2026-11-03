#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::testgen::{self, Rng};
use super::*;

fn frames(stream: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < stream.len() {
        let n = parse_header(&stream[at..]).unwrap().frame_bytes;
        out.push(&stream[at..at + n]);
        at += n;
    }
    out
}

/// Bitstream channels in the order ffmpeg writes them: left, right, centre, LFE, surrounds.
pub(crate) fn ffmpeg_order(acmod: u8, channels: usize) -> Vec<usize> {
    let mut order: Vec<usize> = match acmod {
        3 => vec![0, 2, 1],
        5 => vec![0, 2, 1, 3],
        7 => vec![0, 2, 1, 3, 4],
        _ => (0..channels).collect(),
    };
    let full = [2, 1, 2, 3, 3, 4, 4, 5][usize::from(acmod)];
    if channels > full {
        order.truncate(full);
        let front = [2, 1, 2, 3, 2, 3, 2, 3][usize::from(acmod)].min(full);
        order.insert(if acmod == 1 { 1 } else { front }, full);
    }
    order
}

/// Interleaved 16-bit samples of a whole stream, in ffmpeg's channel order.
fn decode_all(stream: &[u8]) -> (usize, Vec<i16>) {
    let mut d = Ac3Decoder::new();
    let (mut channels, mut out) = (0, Vec::new());
    for f in frames(stream) {
        let r = d.decode(f).unwrap();
        channels = r.channels;
        for i in 0..FRAME_SAMPLES {
            for c in ffmpeg_order(r.header.acmod, r.channels) {
                out.push((r.pcm[c][i] * 32768.0).round().clamp(-32768.0, 32767.0) as i16);
            }
        }
    }
    (channels, out)
}

#[test]
fn the_window_is_the_one_in_the_standard() {
    let w = imdct::window();
    for (i, want) in [(0, 0.00014), (9, 0.00187), (100, 0.44030), (127, 0.70269), (255, 1.0)] {
        assert!((w[i] - want).abs() < 0.00001, "w[{i}] = {}", w[i]);
    }
}

#[test]
fn every_frame_size_of_the_table_comes_out() {
    let size = |fscod: u8, code: u8| {
        let b = [0x0B, 0x77, 0, 0, (fscod << 6) | code, 8 << 3, 0, 0, 0];
        parse_header(&b).unwrap().frame_bytes / 2
    };
    assert_eq!((size(0, 0), size(1, 0), size(1, 1), size(2, 0)), (64, 69, 70, 96));
    assert_eq!((size(1, 8), size(1, 9)), (139, 140));
    assert_eq!((size(0, 37), size(1, 36), size(1, 37), size(2, 37)), (1280, 1393, 1394, 1920));
}

#[test]
fn a_header_tells_channels_and_lfe() {
    // 3/2: acmod 7, cmixlev, surmixlev, then lfeon.
    let h = parse_header(&[0x0B, 0x77, 0, 0, 0, 8 << 3, 0b1110_0000, 0x80]).unwrap();
    assert_eq!((h.acmod, h.lfe, h.full_channels()), (7, false, 5));
    let h = parse_header(&[0x0B, 0x77, 0, 0, 0, 8 << 3, 0b1110_0001, 0]).unwrap();
    assert!(h.lfe);
    assert!(parse_header(&[0x0B, 0x77, 0, 0, 0, 16 << 3, 0, 0]).is_err(), "E-AC-3 is not AC-3");
    assert!(parse_header(&[0x0B, 0x77, 0, 0, 0xC0, 8 << 3, 0, 0]).is_err(), "reserved rate");
    assert!(parse_header(&[0x0B, 0x77, 0, 0, 38, 8 << 3, 0, 0]).is_err(), "reserved size");
}

#[test]
fn a_damaged_frame_fails_its_crc_and_the_next_one_decodes() {
    let s = testgen::stream(11, &testgen::plan(14));
    let all = frames(&s);
    let mut bad = all[1].to_vec();
    bad[40] ^= 0x10;
    let mut d = Ac3Decoder::new();
    d.decode(all[0]).unwrap();
    assert_eq!(d.decode(&bad).err(), Some(Ac3Error::Crc));
    assert!(d.decode(all[2]).is_ok());
    assert_eq!(d.decode(&all[3][..50]).err(), Some(Ac3Error::Short));
}

#[test]
fn a_decoder_needs_only_the_frame_before_to_join_a_stream() {
    let s = testgen::stream(5, &testgen::plan(6));
    let all = frames(&s);
    let mut whole = Ac3Decoder::new();
    let wanted: Vec<_> = all.iter().map(|f| whole.decode(f).unwrap()).collect();
    let mut late = Ac3Decoder::new();
    late.decode(all[2]).unwrap();
    let got = late.decode(all[3]).unwrap();
    assert_eq!(got.pcm, wanted[3].pcm);
}

#[test]
fn random_frames_never_panic() {
    let s = testgen::stream(21, &testgen::plan(7));
    let all = frames(&s);
    let mut rng = Rng(77);
    let mut d = Ac3Decoder::new();
    for round in 0..3000 {
        let mut f = all[round % all.len()].to_vec();
        for _ in 0..1 + rng.below(40) {
            let at = 5 + rng.below(f.len() as u64 - 5) as usize;
            f[at] = rng.below(256) as u8;
        }
        if round % 3 == 0 {
            // Noise from the header on: every field at random, not only a few.
            let from = 10 + rng.below(30) as usize;
            f[from..].iter_mut().for_each(|b| *b = rng.below(256) as u8);
        }
        let _ = d.decode_unchecked(&f);
    }
}

#[test]
fn every_exponent_and_mode_of_generated_streams_decodes() {
    for i in 0..40 {
        let plan = testgen::plan(i);
        let s = testgen::stream(i + 3, &plan);
        let (channels, pcm) = decode_all(&s);
        assert!(channels >= 1 && !pcm.is_empty());
    }
}

fn read(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/fixtures/ac3/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// Worst distance in 1/32768, against 16-bit output of ffmpeg 's AC-3 decoder.
fn worst(name: &str) -> i32 {
    let (_, got) = decode_all(&read(&format!("{name}.ac3")));
    let want: Vec<i16> =
        read(&format!("{name}.s16")).as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect();
    assert_eq!(got.len(), want.len(), "{name}");
    got.iter().zip(&want).map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs()).max().unwrap_or(0)
}

#[test]
fn committed_streams_sound_like_ffmpeg() {
    for name in ["gen47", "gen48", "gen49", "gen50", "gen51", "gen52", "gen53", "gen54"] {
        assert!(worst(name) <= 2, "{name}: off by {}", worst(name));
    }
}

/// Writes generated streams for the comparison in docs/specs/streaming-probe/README.md.
#[test]
#[ignore = "writes files; run with AC3_OUT set"]
fn write_generated_streams() {
    let dir = std::env::var("AC3_OUT").unwrap();
    let var = |name: &str, default: u64| std::env::var(name).ok().and_then(|c| c.parse().ok()).unwrap_or(default);
    let (first, count) = (var("AC3_FIRST", 0), var("AC3_COUNT", 200));
    for i in first..first + count {
        let plan = testgen::Plan { frames: var("AC3_FRAMES", 6) as usize, ..testgen::plan(i) };
        std::fs::write(format!("{dir}/gen{i}.ac3"), testgen::stream(i * 7 + 3, &plan)).unwrap();
        let (_, pcm) = decode_all(&testgen::stream(i * 7 + 3, &plan));
        let bytes: Vec<u8> = pcm.iter().flat_map(|v| v.to_le_bytes()).collect();
        std::fs::write(format!("{dir}/gen{i}.ours"), bytes).unwrap();
    }
}
