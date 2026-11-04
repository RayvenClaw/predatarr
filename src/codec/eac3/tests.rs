#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::testgen::{self, Plan};
use super::*;
use crate::codec::ac3::testgen::Rng;
use crate::codec::ac3::tests::ffmpeg_order;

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

fn to_i16(v: f32) -> i16 {
    (v * 32768.0).round().clamp(-32768.0, 32767.0) as i16
}

/// Interleaved 16-bit samples of a whole stream, in ffmpeg's channel order.
fn decode_all(stream: &[u8]) -> (usize, Vec<i16>) {
    let mut d = Eac3Decoder::new();
    let (mut channels, mut out) = (0, Vec::new());
    for f in frames(stream) {
        let r = d.decode(f).unwrap();
        channels = r.channels;
        for i in 0..r.header.samples() {
            for c in ffmpeg_order(r.header.acmod, r.channels) {
                out.push(to_i16(r.pcm[c][i]));
            }
        }
    }
    (channels, out)
}

#[test]
fn headers_tell_rate_blocks_and_substream() {
    // strmtyp 0, substream 0, 384 words; 48 kHz with one block, 3/2 with LFE; bsid 16.
    let h = parse_header(&[0x0B, 0x77, 0x01, 0x7F, 0b0000_1111, 16 << 3]).unwrap();
    assert_eq!((h.sample_rate, h.blocks, h.samples(), h.frame_bytes), (48_000, 1, 256, 768));
    assert_eq!((h.acmod, h.lfe, h.full_channels(), h.is_main()), (7, true, 5, true));
    let h = parse_header(&[0x0B, 0x77, 0x00, 0x10, 0b0110_0100, 16 << 3]).unwrap();
    assert_eq!((h.sample_rate, h.blocks, h.acmod), (44_100, 3, 2));
    // The half rates: fscod 3 and fscod2, always six blocks.
    for (code, rate) in [(0u8, 24_000), (1, 22_050), (2, 16_000)] {
        let h = parse_header(&[0x0B, 0x77, 0, 0x10, 0xC0 | code << 4 | 0b0100, 16 << 3]).unwrap();
        assert_eq!((h.sample_rate, h.blocks, h.rate_code), (rate, 6, usize::from(code)));
    }
    assert!(parse_header(&[0x0B, 0x77, 0, 0x10, 0xF0, 16 << 3]).is_err(), "reserved fscod2");
    // A dependent substream and a second programme are not the one played.
    assert!(!parse_header(&[0x0B, 0x77, 0x40, 0x10, 0x30, 16 << 3]).unwrap().is_main());
    assert!(!parse_header(&[0x0B, 0x77, 0x08, 0x10, 0x30, 16 << 3]).unwrap().is_main());
    // bsid 9, 10 and above 16 mute (Annex E §2.3.1.6); AC-3 is read as AC-3.
    for bsid in [9u8, 10, 17, 31] {
        assert!(parse_header(&[0x0B, 0x77, 0, 0x10, 0x30, bsid << 3]).is_err(), "bsid {bsid}");
    }
    let h = parse_header(&[0x0B, 0x77, 0, 0, 0, 8 << 3, 0b1110_0001, 0]).unwrap();
    assert_eq!((h.bsid, h.blocks, h.frame_bytes, h.lfe), (8, 6, 128, true));
}

#[test]
fn every_tool_of_generated_streams_decodes() {
    for i in 0..66 {
        let plan = testgen::plan(i);
        let s = testgen::stream(i + 3, &plan);
        let mut d = Eac3Decoder::new();
        for (n, f) in frames(&s).into_iter().enumerate() {
            let r = d.decode(f).unwrap_or_else(|e| panic!("stream {i} frame {n} ({plan:?}): {e}"));
            assert_eq!(r.header.samples(), plan.blocks * BLOCK_SAMPLES);
        }
    }
}

#[test]
fn a_damaged_frame_fails_its_crc_and_the_next_one_decodes() {
    let s = testgen::stream(11, &testgen::plan(14));
    let all = frames(&s);
    let mut bad = all[1].to_vec();
    bad[40] ^= 0x10;
    let mut d = Eac3Decoder::new();
    d.decode(all[0]).unwrap();
    assert_eq!(d.decode(&bad).err(), Some(Ac3Error::Crc));
    assert!(d.decode(all[2]).is_ok());
    assert_eq!(d.decode(&all[3][..50]).err(), Some(Ac3Error::Short));
}

#[test]
fn a_decoder_needs_only_the_frame_before_to_join_a_stream() {
    let s = testgen::stream(5, &testgen::plan(6));
    let all = frames(&s);
    let mut whole = Eac3Decoder::new();
    let wanted: Vec<_> = all.iter().map(|f| whole.decode(f).unwrap()).collect();
    let mut late = Eac3Decoder::new();
    late.decode(all[2]).unwrap();
    assert_eq!(late.decode(all[3]).unwrap().pcm, wanted[3].pcm);
}

/// A copy of `frame` as another substream, with its CRC made good again.
fn as_substream(frame: &[u8], strmtyp: u8, id: u8) -> Vec<u8> {
    let mut f = frame.to_vec();
    f[2] = (strmtyp << 6) | (id << 3) | (f[2] & 7);
    let n = f.len();
    let crc = crc16(&f[2..n - 2]);
    f[n - 2..].copy_from_slice(&crc.to_be_bytes());
    f
}

#[test]
fn other_substreams_are_left_out_without_touching_the_overlap() {
    let s = testgen::stream(9, &testgen::plan(4));
    let all = frames(&s);
    let mut plain = Eac3Decoder::new();
    let want: Vec<_> = all.iter().map(|f| plain.decode(f).unwrap().pcm).collect();
    let mut d = Eac3Decoder::new();
    for (n, f) in all.iter().enumerate() {
        assert_eq!(d.decode(f).unwrap().pcm, want[n]);
        // A 7.1 film puts its dependent substream after each frame; a second programme too.
        assert!(matches!(d.decode(&as_substream(f, 1, 0)), Err(Ac3Error::Skipped(_))));
        assert!(matches!(d.decode(&as_substream(f, 0, 1)), Err(Ac3Error::Skipped(_))));
    }
}

#[test]
fn ac3_frames_in_the_track_go_to_the_ac3_decoder() {
    let s = crate::codec::ac3::testgen::stream(3, &crate::codec::ac3::testgen::plan(7));
    let mut ac3 = Ac3Decoder::new();
    let mut d = Eac3Decoder::new();
    let mut at = 0;
    while at < s.len() {
        let n = ac3::parse_header(&s[at..]).unwrap().frame_bytes;
        let want = ac3.decode(&s[at..at + n]).unwrap();
        let got = d.decode(&s[at..at + n]).unwrap();
        assert_eq!((got.pcm, got.header.samples()), (want.pcm, 1536));
        at += n;
    }
}

#[test]
fn random_frames_never_panic() {
    let mut rng = Rng(77);
    let mut d = Eac3Decoder::new();
    for (k, i) in [0u64, 4, 7, 13, 21, 30].into_iter().enumerate() {
        let s = testgen::stream(21 + i, &testgen::plan(i));
        let all = frames(&s);
        for round in 0..600 {
            let mut f = all[round % all.len()].to_vec();
            for _ in 0..1 + rng.below(40) {
                let at = 6 + rng.below(f.len() as u64 - 6) as usize;
                f[at] = rng.below(256) as u8;
            }
            if (round + k) % 3 == 0 {
                // Noise from the header on: every field at random, not only a few.
                let from = 6 + rng.below(30) as usize;
                f[from..].iter_mut().for_each(|b| *b = rng.below(256) as u8);
            }
            if let Ok(r) = d.decode_unchecked(&f) {
                assert!(r.pcm.iter().flatten().all(|v| v.is_finite()));
            }
        }
    }
}

fn read(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/fixtures/eac3/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// Worst distance in 1/32768, against 16-bit output of ffmpeg's E-AC-3 decoder.
fn worst(name: &str) -> i32 {
    let (_, got) = decode_all(&read(&format!("{name}.eac3")));
    let want: Vec<i16> =
        read(&format!("{name}.s16")).as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect();
    assert_eq!(got.len(), want.len(), "{name}");
    got.iter().zip(&want).map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs()).max().unwrap_or(0)
}

/// Writes generated streams and this decoder's output for the comparison in
/// docs/specs/streaming-probe/README.md (`EAC3_OUT=<dir>`).
#[test]
#[ignore = "writes files; run with EAC3_OUT set"]
fn write_generated_streams() {
    let dir = std::env::var("EAC3_OUT").unwrap();
    let var = |name: &str, default: u64| std::env::var(name).ok().and_then(|c| c.parse().ok()).unwrap_or(default);
    let (first, count, noise) = (var("EAC3_FIRST", 0), var("EAC3_COUNT", 200), var("EAC3_NOISE", 0) == 1);
    for i in first..first + count {
        let mut plan = Plan { frames: var("EAC3_FRAMES", 6) as usize, spx_noise: noise, ..testgen::plan(i) };
        // EAC3_OFF: a mask of tools to leave out (1 coupling, 2 SPX, 4 AHT, 8 frame exponents, 16
        // short blocks, 32 delta, 64 transients), for finding where two decoders part.
        let off = var("EAC3_OFF", 0);
        plan.coupling &= off & 1 == 0;
        plan.spx &= off & 2 == 0;
        plan.aht &= off & 4 == 0;
        plan.frame_exps &= off & 8 == 0;
        plan.short_blocks &= off & 16 == 0;
        plan.delta &= off & 32 == 0;
        plan.transients &= off & 64 == 0;
        plan.extras = var("EAC3_EXTRAS", u64::from(u32::MAX)) as u32;
        let s = testgen::stream(i * 7 + 3, &plan);
        std::fs::write(format!("{dir}/gen{i}.eac3"), &s).unwrap();
        let (_, pcm) = decode_all(&s);
        let bytes: Vec<u8> = pcm.iter().flat_map(|v| v.to_le_bytes()).collect();
        std::fs::write(format!("{dir}/gen{i}.ours"), bytes).unwrap();
    }
}

#[test]
fn encoder_streams_sound_like_ffmpeg() {
    for name in [
        "s48_96k",
        "s48_256k",
        "s44_192k",
        "s32_64k",
        "m48_64k",
        "c51_48_192k",
        "c51_48_640k",
        "c51_44_384k",
        "c51_32_256k",
    ] {
        // ffmpeg's encoder leaves dither on, which is random in both decoders and shows in the bins it
        // left empty: a few steps in 32768 (rms 0.3 to 2.2 here, nothing in a wrong table), where the generated streams below switch it off.
        assert!(worst(name) <= 24, "{name}: off by {}", worst(name));
    }
}

/// Streams from `write_generated_streams` (EAC3_FRAMES=3), which use block counts 1, 2, 3 and 6,
/// every channel mode, coupling, spectral extension, AHT, frame exponent strategies, block
/// switching and delta allocation, besides what no common encoder writes. The streams were picked
/// among those on which ffmpeg 8.1 agrees within 2/32768 (see the probe README for the recipe).
#[test]
fn generated_streams_sound_like_ffmpeg() {
    for i in [0, 1, 2, 3, 6, 7, 9, 12, 17, 21, 32] {
        let name = format!("gen{i}");
        assert!(worst(&name) <= 2, "{name}: off by {}", worst(&name));
    }
}

/// ffmpeg cannot decode the half rates, so they are checked against the same stream read as
/// 48/44.1/32 kHz: the bits are the same and so is the allocation table, which the half rate takes
/// from the full rate it halves (24 from 48, 22.05 from 44.1, 16 from 32 kHz).
#[test]
fn a_half_rate_frame_decodes_like_the_same_bits_at_the_full_rate() {
    for (i, extras) in [(5u64, 0u32), (16, 0), (27, 0)] {
        let plan = Plan { extras, frames: 3, ..testgen::plan(i) };
        assert!(plan.rate >= 3);
        let half = testgen::stream(i * 7 + 3, &plan);
        let mut full = half.clone();
        let mut at = 0;
        while at < full.len() {
            let n = parse_header(&full[at..]).unwrap().frame_bytes;
            let code = (full[at + 4] >> 4) & 3;
            assert_eq!(full[at + 4] >> 6, 3);
            full[at + 4] = (code << 6) | (3 << 4) | (full[at + 4] & 0x0F);
            let crc = crc16(&full[at + 2..at + n - 2]);
            full[at + n - 2..at + n].copy_from_slice(&crc.to_be_bytes());
            at += n;
        }
        let (mut a, mut b) = (Eac3Decoder::new(), Eac3Decoder::new());
        for (x, y) in frames(&half).into_iter().zip(frames(&full)) {
            let (hx, hy) = (parse_header(x).unwrap(), parse_header(y).unwrap());
            assert_eq!((hx.blocks, hy.blocks), (6, 6));
            assert!(hx.sample_rate * 2 == hy.sample_rate || hy.sample_rate == 32_000 && hx.sample_rate == 16_000);
            assert_eq!(a.decode(x).unwrap().pcm, b.decode(y).unwrap().pcm, "stream {i}");
        }
    }
}

/// Writes this decoder's output for the committed encoder streams (`EAC3_OUT=<dir>`), to look at how
/// far from ffmpeg's they are.
#[test]
#[ignore = "writes files; run with EAC3_OUT set"]
fn write_fixture_outputs() {
    let dir = std::env::var("EAC3_OUT").unwrap();
    for name in ["s48_96k", "s44_192k", "c51_48_192k", "c51_48_640k", "c51_32_256k"] {
        let (_, pcm) = decode_all(&read(&format!("{name}.eac3")));
        let bytes: Vec<u8> = pcm.iter().flat_map(|v| v.to_le_bytes()).collect();
        std::fs::write(format!("{dir}/{name}.ours"), bytes).unwrap();
        std::fs::copy(
            format!("{}/tests/fixtures/eac3/{name}.s16", env!("CARGO_MANIFEST_DIR")),
            format!("{dir}/{name}.s16"),
        )
        .unwrap();
    }
}

/// Decode time per frame, for the figures in docs/specs/streaming.md §34.5 (`cargo test --release`).
#[test]
#[ignore = "timing; run by hand with --nocapture"]
fn decode_speed() {
    for name in ["c51_48_640k.eac3", "c51_48_192k.eac3", "gen0.eac3"] {
        let s = read(name);
        let all = frames(&s);
        let mut d = Eac3Decoder::new();
        let start = std::time::Instant::now();
        let mut n = 0;
        for _ in 0..200 {
            for f in &all {
                n += usize::from(d.decode(f).is_ok());
            }
        }
        let per = start.elapsed().as_secs_f64() * 1000.0 / n as f64;
        println!("{name}: {per:.3} ms per frame ({n} frames), real time is 32 ms");
    }
}

/// The 7.1 shapes the tests use: independent 5.1 plus one dependent substream, with the channel maps real
/// encoders write (Ls Rs and the back pair; the back pair alone) or none (`chanmape` 0: centre replaced).
fn program_plans(variant: u64) -> (Plan, Vec<Plan>) {
    let tools = testgen::plan(variant / 3 + 1);
    // No block start information and no AC-3 conversion in the main stream (ffmpeg does not read the first), and no
    // AHT (its dither is random, §34.4).
    let base = Plan {
        rate: 0,
        blocks: 6,
        frames: std::env::var("EAC3_FRAMES").ok().and_then(|c| c.parse().ok()).unwrap_or(3),
        aht: false,
        extras: !(16 | 8),
        ..tools
    };
    let main = Plan { acmod: 7, lfe: true, ..base };
    let (acmod, map) = match variant % 3 {
        0 => (6, Some(0x1A00)),
        1 => (2, Some(0x0200)),
        _ => (1, None),
    };
    (main, vec![Plan { acmod, lfe: false, dependent: Some(map), ..base }])
}

/// Writes 7.1 access-unit streams and the substreams alone (`EAC3_OUT=<dir>`), for the comparison in
/// docs/specs/streaming-probe/README.md.
#[test]
#[ignore = "writes files; run with EAC3_OUT set"]
fn write_program_streams() {
    let Ok(dir) = std::env::var("EAC3_OUT") else { return };
    for v in 0..std::env::var("EAC3_COUNT").ok().and_then(|c| c.parse().ok()).unwrap_or(3u64) {
        let (main, deps) = program_plans(v);
        let s = testgen::access_units(v * 5 + 1, &main, &deps);
        std::fs::write(format!("{dir}/u{v}.eac3"), &s).unwrap();
        std::fs::write(format!("{dir}/u{v}_main.eac3"), testgen::stream(v * 5 + 1, &main)).unwrap();
    }
}

#[test]
fn a_dependent_substream_says_where_its_channels_go() {
    let stream = read("p71_a.eac3");
    let parts = unit_parts(&stream).unwrap();
    assert_eq!(parts.len(), 2);
    let (main, dep) = (parts[0].0, parts[1].0);
    assert!(main.is_main() && dep.strmtyp == 1 && !dep.is_main());
    assert_eq!(unit_len(&stream), Some(parts[0].1.len() + parts[1].1.len()));
    assert_eq!(unit_channels(&stream), Some(8));
    // Ls Rs and the back pair, in the order of the map's bits.
    assert_eq!(dep.chanmap, Some(0x1A00));
    assert_eq!(dependent_slots(&dep), Some(vec![(0, SLOT_LS), (1, SLOT_RS), (2, SLOT_LRS), (3, SLOT_RRS)]));
    // A map that names more or fewer channels than the frame codes is refused (§2.3.1.8) ...
    assert_eq!(dependent_slots(&Header { chanmap: Some(0x1A00 | 0x8000), ..dep }), None);
    assert_eq!(dependent_slots(&Header { chanmap: Some(0x1800), ..dep }), None);
    // ... a pair that has no slot here is skipped but still counts for its two channels ...
    assert_eq!(dependent_slots(&Header { chanmap: Some(0x1000 | 0x0800 | 0x0400 | 0x0100), ..dep }), None);
    assert_eq!(
        dependent_slots(&Header { chanmap: Some(0x0400 | 0x0200), ..dep }),
        Some(vec![(2, SLOT_LRS), (3, SLOT_RRS)])
    );
    // ... and without a map the channels are those of acmod and lfeon.
    assert_eq!(
        dependent_slots(&Header { chanmap: None, acmod: 1, lfe: true, ..dep }),
        Some(vec![(0, SLOT_C), (1, SLOT_LFE)])
    );
    // The stream of the 5.1 alone, and cut short, is no unit with a dependent part.
    let five = read("c51_48_192k.eac3");
    assert_eq!(unit_channels(&five), Some(6));
    assert_eq!(unit_parts(&stream[..parts[0].1.len() + 20]).unwrap().len(), 1);
}

/// Writes, for the frame-based stream of each seed and for the same stream with its SNR offsets sent per block
/// under each placement rule, `s<n>_ref.eac3` and `s<n>_<strategy>_<rule>.eac3` (`EAC3_OUT=<dir>`), to find the
/// rule another decoder follows: the sound is the same under the right one.
#[test]
#[ignore = "writes files; run with EAC3_OUT set"]
fn write_snr_streams() {
    let Ok(dir) = std::env::var("EAC3_OUT") else { return };
    for n in 0..8u64 {
        let base = Plan { aht: false, extras: !(16 | 8), frames: 4, spx_noise: false, ..testgen::plan(n) };
        std::fs::write(format!("{dir}/s{n}_ref.eac3"), testgen::stream(n + 11, &base)).unwrap();
        for strategy in 1..=2 {
            for rule in 0..5 {
                let plan = Plan { snr: (strategy, rule), ..base };
                std::fs::write(format!("{dir}/s{n}_{strategy}_{rule}.eac3"), testgen::stream(n + 11, &plan)).unwrap();
            }
        }
    }
}

/// Streams where coupling (`EAC3_LATE=1`) or spectral extension (2) may turn on after block 0, `l<n>.eac3`
/// (`EAC3_OUT=<dir>`), for comparing decoders on it.
#[test]
#[ignore = "writes files; run with EAC3_OUT set"]
fn write_late_streams() {
    let Ok(dir) = std::env::var("EAC3_OUT") else { return };
    let var = |name: &str, default: u64| std::env::var(name).ok().and_then(|c| c.parse().ok()).unwrap_or(default);
    for n in 0..var("EAC3_COUNT", 40) {
        let mut plan = Plan {
            aht: false,
            extras: !(16 | 8),
            frames: 4,
            spx_noise: false,
            blocks: 6,
            late: var("EAC3_LATE", 3) as u32,
            ..testgen::plan(n)
        };
        let off = var("EAC3_OFF", 0);
        plan.spx &= off & 2 == 0;
        plan.short_blocks &= off & 16 == 0;
        plan.delta &= off & 32 == 0;
        plan.transients &= off & 64 == 0;
        plan.frame_exps &= off & 8 == 0;
        testgen::LATE_LOG.lock().unwrap().clear();
        let s = testgen::stream(n + 3, &plan);
        std::fs::write(format!("{dir}/l{n}.eac3"), &s).unwrap();
        std::fs::write(format!("{dir}/l{n}.late"), testgen::LATE_LOG.lock().unwrap().as_bytes()).unwrap();
        let (_, pcm) = decode_all_lenient(&s);
        std::fs::write(format!("{dir}/l{n}.ours"), pcm.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>())
            .unwrap();
    }
}

/// [`decode_all`] where a frame that cannot be decoded gives a line of `i16::MIN`, so that a comparison shows it.
fn decode_all_lenient(stream: &[u8]) -> (usize, Vec<i16>) {
    let mut d = Eac3Decoder::new();
    let (mut channels, mut out) = (0, Vec::new());
    for f in frames(stream) {
        match d.decode(f) {
            Ok(r) => {
                channels = r.channels;
                for i in 0..r.header.samples() {
                    for c in ffmpeg_order(r.header.acmod, r.channels) {
                        out.push(to_i16(r.pcm[c][i]));
                    }
                }
            }
            Err(e) => {
                eprintln!("frame: {e:?}");
                let h = parse_header(f).unwrap();
                let n = h.samples() * (h.full_channels() + usize::from(h.lfe));
                out.extend(std::iter::repeat_n(i16::MIN, n));
            }
        }
    }
    (channels, out)
}
