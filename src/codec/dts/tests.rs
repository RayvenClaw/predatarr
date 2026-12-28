#![allow(clippy::unwrap_used, clippy::expect_used, clippy::excessive_precision)]

use super::testgen::{self, Rng};
use super::*;

fn frames(stream: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 16 <= stream.len() {
        let n = parse_header(&stream[at..]).unwrap().frame_bytes;
        out.push(&stream[at..at + n]);
        at += n;
    }
    out
}

/// Where ffmpeg puts a speaker: its channel order is that of the layout bits (L R C LFE, back centre, sides).
fn ffmpeg_rank(s: Speaker) -> usize {
    match s {
        Speaker::Left => 0,
        Speaker::Right => 1,
        Speaker::Mono | Speaker::Centre => 2,
        Speaker::Lfe => 3,
        Speaker::Surround => 8,
        Speaker::LeftSurround => 9,
        Speaker::RightSurround => 10,
    }
}

/// Interleaved samples of a whole stream at nominal 1.0, in ffmpeg's channel order.
fn decode_float(stream: &[u8]) -> (usize, Vec<f32>) {
    let mut d = DtsDecoder::new();
    let (mut channels, mut out) = (0, Vec::new());
    for f in frames(stream) {
        let r = d.decode(f).unwrap();
        channels = r.channels;
        let mut order: Vec<usize> = (0..r.channels).collect();
        order.sort_by_key(|&p| ffmpeg_rank(r.header.speakers()[p]));
        for i in 0..r.header.samples {
            for &p in &order {
                out.push(r.pcm[p][i]);
            }
        }
    }
    (channels, out)
}

fn to_s16(v: &[f32]) -> Vec<i16> {
    v.iter().map(|x| (x * 32768.0).round().clamp(-32768.0, 32767.0) as i16).collect()
}

fn read(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/fixtures/dts/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn s16(bytes: &[u8]) -> Vec<i16> {
    bytes.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect()
}

/// Worst distance in 1/32768 against ffmpeg's 16-bit decode.
fn worst(got: &[i16], want: &[i16]) -> i32 {
    got.iter().zip(want).map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs()).max().unwrap_or(0)
}

#[test]
fn the_tables_are_the_standards() {
    assert_eq!((RMS6[0], RMS6[40], RMS6[62]), (1, 31623, 8317638));
    assert_eq!((RMS7[1], RMS7[64], RMS7[124]), (1, 4169, 8317638));
    assert_eq!((STEP_LOSSY[1], STEP_LOSSY[26], STEP_LOSSLESS[9]), (6710886, 21, 131072));
    assert_eq!((JOINT_SCALE[0], JOINT_SCALE[64], JOINT_SCALE[128]), (0.025088, 1.0, 39.8107));
    assert_eq!((tables::QMF_LOSSY[255], tables::QMF_PERFECT[511]), (-1.788828894e-2, -1.140033200e-10));
    assert_eq!((tables::LFE_FIR_64[0], tables::LFE_FIR_128[256]), (2.658434387e-4, 6.860344410e-1));
    // The two corrections of gen_tables.mjs.
    assert!(tables::D65.contains(&(-32, 15, 28848)) && tables::D129.contains(&(-37, 11, 1581)));
}

/// The two code books are not the standard's: they come from FFmpeg.
#[test]
fn the_large_tables_are_ffmpegs() {
    // The standard prints this one element of them (D.10.1).
    assert_eq!(large_tables::ADPCM[0], [9928, -2618, -1093, -1263]);
    assert_eq!(large_tables::HIGH_FREQUENCY[1023][28..], [-4, 27, 23, -5]);
}

#[test]
fn a_header_tells_rate_length_and_channels() {
    let s = read("s51_48.dts");
    let h = parse_header(&s).unwrap();
    assert_eq!((h.sample_rate, h.samples, h.amode, h.lff), (48000, 512, 9, 2));
    use Speaker::*;
    assert_eq!(h.speakers(), [Centre, Left, Right, LeftSurround, RightSurround, Lfe]);
    let mut b = s[..16].to_vec();
    b[0] = 0;
    assert_eq!(parse_header(&b).err(), Some(DtsError::NotAFrame));
    let fourteen = [0x1F, 0xFF, 0xE8, 0x00, 7, 0xF0];
    assert_eq!(parse_header(&fourteen).err(), Some(DtsError::Unsupported("the 14-bit form")));
    assert!(matches!(parse_header(&[0x64, 0x58, 0x20, 0x25, 0, 0]), Err(DtsError::Unsupported(_))));
    assert_eq!(parse_header(&s[..10]).err(), Some(DtsError::Short));
}

#[test]
fn committed_streams_sound_like_ffmpeg() {
    for name in ["adpcm", "st48", "st44", "st48_768", "s51_48", "s51_44", "s51_48_768", "s50_48"] {
        let (_, got) = decode_float(&read(&format!("{name}.dts")));
        let want = s16(&read(&format!("{name}.s16")));
        assert_eq!(got.len(), want.len(), "{name}");
        let off = worst(&to_s16(&got), &want);
        assert!(off <= 2, "{name}: off by {off}");
    }
}

#[test]
fn the_little_endian_form_decodes_the_same() {
    let s = read("st48.dts");
    let swapped: Vec<u8> = s.as_chunks::<2>().0.iter().flat_map(|p| [p[1], p[0]]).collect();
    let (mut a, mut b) = (DtsDecoder::new(), DtsDecoder::new());
    let mut at = 0;
    for f in frames(&s) {
        let le = &swapped[at..at + f.len()];
        assert_eq!(a.decode(f).unwrap().pcm, b.decode(le).unwrap().pcm, "frame at {at}");
        at += f.len();
    }
}

#[test]
fn a_damaged_frame_is_an_error_and_the_next_one_decodes() {
    let s = testgen::stream(11, &testgen::plan(14));
    let all = frames(&s);
    let mut d = DtsDecoder::new();
    d.decode(all[0]).unwrap();
    // Some damage to the bytes of the last subframe is caught by its DSYNC word, and the decoder says so.
    let end = all[1].len();
    let caught = (end - 60..end).any(|at| {
        let mut bad = all[1].to_vec();
        bad[at] ^= 0x10;
        d.decode(&bad).err() == Some(DtsError::Bad("DSYNC"))
    });
    assert!(caught);
    assert!(d.decode(all[2]).is_ok());
    assert_eq!(d.decode(&all[3][..50]).err(), Some(DtsError::Short));
}

#[test]
fn random_frames_never_panic() {
    let mut rng = Rng(77);
    let mut d = DtsDecoder::new();
    for round in 0..3000u64 {
        let mut f = testgen::stream(round, &testgen::Plan { frames: 1, ..testgen::plan(round) });
        for _ in 0..1 + rng.below(40) {
            let at = 5 + rng.below(f.len() as u64 - 5) as usize;
            f[at] = rng.below(256) as u8;
        }
        if round % 3 == 0 {
            // Noise from the header on: every field at random, not only a few.
            let from = 6 + rng.below(30) as usize;
            f[from..].iter_mut().for_each(|b| *b = rng.below(256) as u8);
        }
        let _ = d.decode(&f);
    }
}

#[test]
fn every_tool_of_generated_streams_decodes() {
    for i in 0..60 {
        let plan = testgen::plan(i);
        let s = testgen::stream(i + 3, &plan);
        let (channels, pcm) = decode_float(&s);
        assert!(channels >= 1 && !pcm.is_empty(), "plan {i}");
    }
}

/// Generated streams with ffmpeg's decode (from 24 on with ADPCM and high frequency VQ), made by the recipe in docs/specs/streaming-probe/README.md.
#[test]
fn generated_streams_sound_like_ffmpeg() {
    for i in 0..32 {
        let (_, got) = decode_float(&read(&format!("gen{i}.dts")));
        let want = s16(&read(&format!("gen{i}.s16")));
        assert_eq!(got.len(), want.len(), "gen{i}");
        let off = worst(&to_s16(&got), &want);
        // Predictors drawn at random ring with ffmpeg's rounding to whole 24-bit samples; here they are not rounded.
        let bound = if testgen::plan(i).prediction { 4 } else { 2 };
        assert!(off <= bound, "gen{i}: off by {off}");
    }
}

/// Writes generated streams for the comparison in docs/specs/streaming-probe/README.md.
#[test]
#[ignore = "writes files; run with DTS_OUT set"]
fn write_generated_streams() {
    let dir = std::env::var("DTS_OUT").unwrap();
    let (first, count, frames) = (var("DTS_FIRST", 0), var("DTS_COUNT", 200), var("DTS_FRAMES", 4));
    for i in first..first + count {
        let plan = testgen::Plan { frames: frames as usize, ..testgen::plan(i) };
        std::fs::write(format!("{dir}/gen{i}.dts"), testgen::stream(i * 7 + 3, &plan)).unwrap();
    }
}

fn var(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|c| c.parse().ok()).unwrap_or(default)
}

/// Compares the streams of `write_generated_streams` with ffmpeg's 32-bit float decode of each beside them
/// (`gen<n>.f32`), and prints the worst distance of each in 1/32768 and the plan.
#[test]
#[ignore = "reads files; run with DTS_OUT set"]
fn compare_generated_streams() {
    let dir = std::env::var("DTS_OUT").unwrap();
    let (first, count) = (var("DTS_FIRST", 0), var("DTS_COUNT", 200));
    let mut over = 0;
    for i in first..first + count {
        let (_, got) = decode_float(&std::fs::read(format!("{dir}/gen{i}.dts")).unwrap());
        let Ok(want) = std::fs::read(format!("{dir}/gen{i}.f32")) else {
            println!("gen{i}: no ffmpeg output");
            over += 1;
            continue;
        };
        let want: Vec<f32> = want.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
        let worst = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max) * 32768.0;
        let peak = want.iter().map(|v| v.abs()).fold(0f32, f32::max);
        let flag = if got.len() != want.len() || worst > 4.0 { "  <-- differs" } else { "" };
        over += usize::from(!flag.is_empty());
        println!(
            "gen{i}: {} vs {} samples, worst {worst:.3}/32768, peak {peak:.3}, {:?}{flag}",
            got.len(),
            want.len(),
            testgen::plan(i)
        );
    }
    println!("{over} of {count} differ");
}

/// Decode time per frame of 5.1 at 48 kHz (`cargo test --release -- --ignored decode_speed --nocapture`).
#[test]
#[ignore = "a measurement, not a check"]
fn decode_speed() {
    let s = read("s51_48.dts");
    let all = frames(&s);
    let mut d = DtsDecoder::new();
    let start = std::time::Instant::now();
    let rounds = 20;
    for _ in 0..rounds {
        for f in &all {
            d.decode(f).unwrap();
        }
    }
    let per = start.elapsed() / (rounds * all.len() as u32);
    let real = 512.0 / 48000.0;
    println!("5.1 at 48 kHz: {per:?} per frame of 512 samples, {:.0} x real time", real / per.as_secs_f64());
}

/// Counts how a file of frames decodes: `DTS_FILE=/path cargo test --lib probe_file -- --ignored --nocapture`.
#[test]
#[ignore = "reads the file named by DTS_FILE"]
fn probe_file() {
    let data = std::fs::read(std::env::var("DTS_FILE").unwrap()).unwrap();
    let mut d = DtsDecoder::new();
    let mut counts = std::collections::BTreeMap::new();
    for f in frames(&data) {
        *counts.entry(format!("{:?}", d.decode(f).map(|_| ()))).or_insert(0) += 1;
    }
    println!("{counts:?}");
}
