#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
//! The decoder against ffmpeg: every fixture stream is decoded and each picture must hash exactly
//! like the one `ffmpeg -idct xvid -flags +bitexact` produced (tests/fixtures/mpeg4/README.md).

use std::path::PathBuf;

use sha2::{Digest, Sha256};

use super::{Frame, Mpeg4Decoder};
use crate::remux::avi;
use crate::vfs::read::MemFile;

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mpeg4")
}

fn read(name: &str) -> Vec<u8> {
    std::fs::read(dir().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// The video packets of an AVI file, in file order.
fn avi_packets(bytes: &[u8]) -> Vec<Vec<u8>> {
    let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
    let file = rt.block_on(avi::open(&MemFile(bytes.to_vec()))).unwrap();
    let track = file.tracks.iter().find(|t| t.kind == avi::Kind::Video).unwrap();
    track
        .chunks
        .iter()
        .map(|c| {
            let start = c.offset as usize;
            bytes[start..start + c.size as usize].to_vec()
        })
        .collect()
}

/// (CodecPrivate, frames) of the first video track of a Matroska file, by a walk of the EBML tree.
fn mkv_packets(b: &[u8]) -> (Vec<u8>, Vec<Vec<u8>>) {
    fn vint(b: &[u8], at: usize, keep_marker: bool) -> (u64, usize) {
        let first = b[at];
        let len = first.leading_zeros() as usize + 1;
        let mut v = if keep_marker { u64::from(first) } else { u64::from(first) & ((1u64 << (8 - len)) - 1) };
        for i in 1..len {
            v = (v << 8) | u64::from(b[at + i]);
        }
        (v, len)
    }
    fn walk(b: &[u8], start: usize, end: usize, private: &mut Vec<u8>, out: &mut Vec<Vec<u8>>) {
        let mut pos = start;
        while pos < end {
            let (id, il) = vint(b, pos, true);
            let (size, sl) = vint(b, pos + il, false);
            let body = pos + il + sl;
            let stop = (body + size as usize).min(end);
            match id {
                // Segment, Tracks, TrackEntry, Cluster, BlockGroup: containers
                0x18538067 | 0x1654AE6B | 0xAE | 0x1F43B675 | 0xA0 => walk(b, body, stop, private, out),
                0x63A2 => *private = b[body..stop].to_vec(),
                // SimpleBlock, Block: track number, 16-bit time, flags, then the frame
                0xA3 | 0xA1 => {
                    let (_, tl) = vint(b, body, false);
                    out.push(b[body + tl + 3..stop].to_vec());
                }
                _ => {}
            }
            pos = stop;
        }
    }
    let (mut private, mut frames) = (Vec::new(), Vec::new());
    walk(b, 0, b.len(), &mut private, &mut frames);
    (private, frames)
}

/// The packets of a raw MPEG-4 elementary stream (`.m4v`): split in front of every VOP start code,
/// the headers before the first VOP riding with it.
fn m4v_packets(b: &[u8]) -> Vec<Vec<u8>> {
    let starts: Vec<usize> = (0..b.len().saturating_sub(3)).filter(|&i| b[i..i + 4] == [0, 0, 1, 0xB6]).collect();
    let mut out = Vec::new();
    for (k, s) in starts.iter().enumerate() {
        let from = if k == 0 { 0 } else { *s };
        let to = starts.get(k + 1).copied().unwrap_or(b.len());
        out.push(b[from..to].to_vec());
    }
    out
}

fn hash(f: &Frame) -> String {
    let mut h = Sha256::new();
    h.update(&f.y);
    h.update(&f.u);
    h.update(&f.v);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn run(packets: &[Vec<u8>], config: &[u8]) -> Vec<Frame> {
    let mut d = if config.is_empty() { Mpeg4Decoder::new() } else { Mpeg4Decoder::with_config(config).unwrap() };
    let mut frames = Vec::new();
    for p in packets {
        frames.extend(d.decode(p).unwrap());
    }
    frames.extend(d.flush());
    frames
}

/// Writes the pictures out for comparison with ffmpeg's raw output when `MPEG4_DUMP` names a
/// directory (debugging a mismatch); returns nothing.
fn dump(name: &str, frames: &[Frame]) {
    if let Ok(d) = std::env::var("MPEG4_DUMP") {
        let mut raw = Vec::new();
        for f in frames {
            raw.extend_from_slice(&f.y);
            raw.extend_from_slice(&f.u);
            raw.extend_from_slice(&f.v);
        }
        std::fs::write(PathBuf::from(d).join(format!("{name}.yuv")), raw).unwrap();
    }
}

fn check(name: &str) {
    let bytes = read(name);
    let (packets, config) = if name.ends_with(".m4v") {
        (m4v_packets(&bytes), Vec::new())
    } else if name.ends_with(".mkv") {
        let (private, frames) = mkv_packets(&bytes);
        (frames, private)
    } else {
        (avi_packets(&bytes), Vec::new())
    };
    let frames = run(&packets, &config);
    dump(name, &frames);
    let want: Vec<String> =
        String::from_utf8(read(&format!("{name}.framehash"))).unwrap().lines().map(str::to_owned).collect();
    assert_eq!(frames.len(), want.len(), "{name}: number of pictures");
    for (i, (f, w)) in frames.iter().zip(&want).enumerate() {
        assert!(f.is_consistent());
        assert_eq!(&hash(f), w, "{name}: picture {i} differs from ffmpeg's");
    }
}

macro_rules! fixture {
    ($test:ident, $file:expr) => {
        #[test]
        fn $test() {
            check($file);
        }
    };
}

fixture!(p_pictures_only_match_ffmpeg, "p_only.avi");
fixture!(b_pictures_match_ffmpeg, "bframes.avi");
fixture!(quarter_pel_with_b_pictures_matches_ffmpeg, "qpel_bf.avi");
fixture!(four_vectors_per_macroblock_match_ffmpeg, "mv4_qpel.avi");
fixture!(mpeg_quantisation_matches_ffmpeg, "mpegquant.avi");
fixture!(custom_quantisation_matrices_match_ffmpeg, "matrices.avi");
fixture!(a_size_off_the_macroblock_grid_matches_ffmpeg, "odd_size.avi");
fixture!(video_packets_with_resync_markers_match_ffmpeg, "resync.avi");
fixture!(intra_only_streams_match_ffmpeg, "intra_only.avi");
fixture!(macroblock_quantiser_changes_match_ffmpeg, "dquant.avi");
fixture!(a_noisy_fmp4_stream_matches_ffmpeg, "noisy_fmp4.avi");
fixture!(matroska_with_codec_private_matches_ffmpeg, "bframes.mkv");
fixture!(intra_dc_coded_with_the_coefficient_code_matches_ffmpeg, "synth_intra.m4v");

/// What the fixture streams exercise: every path of the decoder that matters has to be reached by
/// at least one stream that matches ffmpeg, or "matches ffmpeg" would prove nothing about it.
#[test]
fn the_streams_exercise_the_decoder_paths_that_matter() {
    use super::cov::{self, count};
    for f in [
        "p_only.avi",
        "bframes.avi",
        "qpel_bf.avi",
        "mv4_qpel.avi",
        "mpegquant.avi",
        "matrices.avi",
        "odd_size.avi",
        "resync.avi",
        "intra_only.avi",
        "dquant.avi",
        "noisy_fmp4.avi",
        "synth_intra.m4v",
    ] {
        check(f);
    }
    let mut missing = Vec::new();
    let mut report = String::new();
    for (name, i) in cov::NAMES {
        report.push_str(&format!("{:>7}  {name}\n", count(i)));
        // concealment needs damaged input: the robustness tests below check it directly
        if count(i) == 0 && i != cov::CONCEALED {
            missing.push(name);
        }
    }
    let grid = |base: usize, n: usize| (0..n).map(|k| count(base + k)).collect::<Vec<_>>();
    report.push_str(&format!("qpel 16x16 [fy*4+fx]: {:?}\nqpel 8x8:             {:?}\nhpel 16x16 [fy*2+fx]: {:?}\nhpel 8x8:             {:?}\nchroma hpel:          {:?}\n",
        grid(cov::QPEL_LUMA, 16), grid(cov::QPEL_LUMA8, 16), grid(cov::HPEL_LUMA, 4), grid(cov::HPEL_LUMA8, 4), grid(cov::HPEL_CHROMA, 4)));
    println!("{report}");
    assert!(missing.is_empty(), "paths never exercised: {missing:?}\n{report}");
}

// ---- behaviour the oracle cannot judge ----------------------------------------------------------

use super::Mpeg4Error;
use super::synth::{self, VolOpts, W};

fn first_vop(p: &[u8]) -> Option<usize> {
    (0..p.len().saturating_sub(3)).find(|&i| p[i..i + 4] == [0, 0, 1, 0xB6])
}

/// 0 = I, 1 = P, 2 = B, 3 = S of the first VOP in a packet.
fn vop_type(p: &[u8]) -> Option<u8> {
    first_vop(p).and_then(|i| p.get(i + 4)).map(|b| b >> 6)
}

/// The vop_time_increment of the first VOP of a packet.
fn time_increment(p: &[u8], bits: u32) -> u32 {
    let at = first_vop(p).unwrap() + 4;
    let mut b = super::bits::Bits::new(&p[at..]);
    b.skip(2);
    while b.bit() {}
    b.skip(1);
    b.get(bits)
}

fn decode_all(packets: &[Vec<u8>]) -> Vec<Frame> {
    run(packets, &[])
}

#[test]
fn a_vop_with_no_header_before_it_asks_for_one() {
    let packets = avi_packets(&read("p_only.avi"));
    let p = packets.iter().find(|p| vop_type(p) == Some(1)).unwrap();
    let start = first_vop(p).unwrap();
    assert_eq!(Mpeg4Decoder::new().decode(&p[start..]), Err(Mpeg4Error::NoConfig));
    assert_eq!(Mpeg4Decoder::new().size(), None);
}

#[test]
fn the_size_is_known_once_the_header_was_read() {
    let packets = avi_packets(&read("odd_size.avi"));
    let mut d = Mpeg4Decoder::new();
    d.decode(&packets[0]).unwrap();
    assert_eq!(d.size(), Some((100, 76)));
    // the pictures come out at that size, planes included
    let f = decode_all(&packets).remove(0);
    assert_eq!((f.width, f.height, f.y.len(), f.u.len()), (100, 76, 100 * 76, 50 * 38));
}

#[test]
fn what_it_does_not_decode_is_refused_by_name() {
    let refused = |o: VolOpts| {
        let mut w = W::new();
        synth::vol_with(&mut w, 64, 48, o);
        Mpeg4Decoder::with_config(&w.bytes).err()
    };
    let name = |e: Option<Mpeg4Error>| match e {
        Some(Mpeg4Error::Unsupported(n)) => n,
        other => panic!("expected a refusal, got {other:?}"),
    };
    assert_eq!(name(refused(VolOpts { interlaced: true, ..Default::default() })), "interlaced coding");
    assert!(name(refused(VolOpts { sprite: true, ..Default::default() })).contains("GMC"));
    assert_eq!(name(refused(VolOpts { data_partitioning: true, ..Default::default() })), "data partitioning");
    assert_eq!(name(refused(VolOpts { scalability: true, ..Default::default() })), "scalability");
    assert_eq!(name(refused(VolOpts { shape: 1, ..Default::default() })), "binary or gray shape");
    assert_eq!(name(refused(VolOpts { studio: true, ..Default::default() })), "studio profile");
    // and a plain header is fine
    assert!(refused(VolOpts::default()).is_none());
}

#[test]
fn sizes_the_converter_would_not_take_are_refused_before_anything_is_allocated() {
    let try_size = |w: u32, h: u32| {
        let mut b = W::new();
        synth::vol(&mut b, w, h);
        Mpeg4Decoder::with_config(&b.bytes).err()
    };
    assert!(matches!(try_size(8191, 8191), Some(Mpeg4Error::Unsupported(_))));
    assert!(matches!(try_size(1920, 1089), Some(Mpeg4Error::Unsupported(_))));
    assert!(matches!(try_size(0, 48), Some(Mpeg4Error::Corrupt(_))));
    assert!(try_size(1920, 1088).is_none());
}

#[test]
fn damaged_input_never_panics_and_never_changes_the_picture_size() {
    let mut rng = synth::Rng::new(99);
    for name in ["bframes.avi", "mv4_qpel.avi", "resync.avi", "mpegquant.avi", "odd_size.avi"] {
        let packets = avi_packets(&read(name));
        let (w, h) = {
            let f = &decode_all(&packets)[0];
            (f.width, f.height)
        };
        // 1. every packet cut short at several places
        for cut in [0usize, 1, 3, 7, 20, 60, 150] {
            let cut_packets: Vec<Vec<u8>> = packets.iter().map(|p| p[..p.len().min(cut)].to_vec()).collect();
            let mut d = Mpeg4Decoder::with_config(&packets[0]).unwrap_or_else(|_| Mpeg4Decoder::new());
            for p in packets.iter().take(1).chain(cut_packets.iter()) {
                if let Ok(frames) = d.decode(p) {
                    for f in frames {
                        assert!(f.is_consistent() && (f.width, f.height) == (w, h), "{name} cut at {cut}");
                    }
                }
            }
        }
        // 2. bits flipped in every packet but the first (which carries the header)
        for round in 0..6 {
            let mut d = Mpeg4Decoder::new();
            for (i, p) in packets.iter().enumerate() {
                let mut p = p.clone();
                if i > 0 {
                    for _ in 0..1 + round {
                        let at = rng.next(p.len() as u32) as usize;
                        p[at] ^= 1 << rng.next(8);
                    }
                }
                if let Ok(frames) = d.decode(&p) {
                    for f in frames {
                        assert!(f.is_consistent() && (f.width, f.height) == (w, h), "{name} flipped round {round}");
                    }
                }
            }
            for f in d.flush() {
                assert!(f.is_consistent());
            }
        }
    }
}

#[test]
fn random_bytes_after_a_valid_header_take_bounded_time_and_make_no_noise() {
    let started = std::time::Instant::now();
    let mut head = W::new();
    synth::vol(&mut head, 640, 480);
    let mut rng = synth::Rng::new(5);
    for round in 0..40 {
        let mut d = Mpeg4Decoder::with_config(&head.bytes).unwrap();
        let mut p = vec![0, 0, 1, 0xB6];
        // a plausible VOP header, then noise
        p.extend((0..30_000).map(|_| rng.next(256) as u8));
        if let Some(b) = p.get_mut(4) {
            *b = [0x00, 0x40, 0x80][round % 3] | 0x08; // I, P or B, with a time increment
        }
        if let Ok(frames) = d.decode(&p) {
            for f in frames {
                assert!(f.is_consistent());
            }
        }
    }
    assert!(started.elapsed().as_secs() < 60, "took {:?}", started.elapsed());
}

#[test]
fn a_picture_cut_off_halfway_is_finished_from_the_previous_one() {
    let packets = avi_packets(&read("p_only.avi"));
    let full = decode_all(&packets);
    let mut d = Mpeg4Decoder::new();
    let first = d.decode(&packets[0]).unwrap().remove(0);
    let p = &packets[1];
    let cut = &p[..p.len() / 2];
    let second = d.decode(cut).unwrap().remove(0);
    assert!(second.is_consistent());
    assert_ne!(second, full[1], "the cut picture is not the whole one");
    // the macroblocks after the damage are the previous picture's: look at the last macroblock row
    let (w, h) = (first.width as usize, first.height as usize);
    let last_row = (h - 16) * w..h * w;
    assert_eq!(
        &second.y[last_row.clone()],
        &first.y[last_row],
        "the bottom row was concealed from the previous picture"
    );
}

#[test]
fn packed_b_pictures_decode_like_unpacked_ones() {
    let packets = avi_packets(&read("bframes.avi"));
    let plain = decode_all(&packets);
    // DivX 5 style: each B-picture rides behind the P (or I) picture before it, and a one-VOP "not
    // coded" packet takes the B-picture's place in the file
    let bits = {
        let mut d = Mpeg4Decoder::new();
        d.decode(&packets[0]).unwrap();
        d.vol.as_ref().unwrap().time_increment_bits
    };
    // the stub carries the time of the picture before it, as DivX 5 and XviD write it
    let stub_at = |increment: u32| {
        let mut stub = W::new();
        stub.put(32, 0x0000_01B6);
        stub.put(2, 1); // P
        stub.put(1, 0);
        stub.put(1, 1);
        stub.put(bits, increment);
        stub.put(1, 1);
        stub.put(1, 0); // vop_coded = 0
        stub.stuff();
        stub.bytes
    };
    let mut packed: Vec<Vec<u8>> = Vec::new();
    let mut i = 0;
    let mut merged = 0;
    while i < packets.len() {
        let mut p = packets[i].clone();
        i += 1;
        if vop_type(&p) != Some(2) && i < packets.len() && vop_type(&packets[i]) == Some(2) {
            // every B-picture that follows goes into this packet, and each leaves a stub behind
            let at = time_increment(&p, bits);
            let mut stubs = 0;
            while i < packets.len() && vop_type(&packets[i]) == Some(2) {
                p.extend_from_slice(&packets[i]);
                i += 1;
                stubs += 1;
                merged += 1;
            }
            packed.push(p);
            for _ in 0..stubs {
                packed.push(stub_at(at));
            }
        } else {
            packed.push(p);
        }
    }
    assert!(merged > 3, "the stream has B-pictures to pack");
    let got = decode_all(&packed);
    assert_eq!(got.len(), plain.len(), "one picture per displayed slot");
    for (i, (a, b)) in got.iter().zip(&plain).enumerate() {
        assert_eq!(hash(a), hash(b), "picture {i}");
    }
}

#[test]
fn a_dropped_frame_repeats_the_previous_picture_when_the_stream_is_not_packed() {
    let packets = avi_packets(&read("p_only.avi"));
    let mut d = Mpeg4Decoder::new();
    let a = d.decode(&packets[0]).unwrap().remove(0);
    let bits = d.vol.as_ref().unwrap().time_increment_bits;
    let mut stub = W::new();
    stub.put(32, 0x0000_01B6);
    stub.put(2, 1);
    stub.put(1, 0);
    stub.put(1, 1);
    stub.put(bits, 1);
    stub.put(1, 1);
    stub.put(1, 0);
    stub.stuff();
    let frames = d.decode(&stub.bytes).unwrap();
    assert_eq!(frames, vec![a]);
}

/// `MPEG4_BENCH=<avi> cargo test --release --lib bench -- --ignored --nocapture`: decoding speed.
#[test]
#[ignore = "a speed measurement"]
fn bench_decode_speed() {
    let Ok(path) = std::env::var("MPEG4_BENCH") else { return };
    let bytes = std::fs::read(path).unwrap();
    let packets = avi_packets(&bytes);
    let started = std::time::Instant::now();
    let mut n = 0;
    let rounds = 3;
    for _ in 0..rounds {
        n += run(&packets, &[]).len();
    }
    let secs = started.elapsed().as_secs_f64();
    println!("{n} pictures in {secs:.2} s: {:.1} pictures/s", n as f64 / secs);
}

#[test]
fn the_decoder_can_move_to_another_thread() {
    fn is_send<T: Send>() {}
    is_send::<Mpeg4Decoder>();
    is_send::<Frame>();
}

/// A long random-corruption run over every fixture: `cargo test --release --lib fuzz -- --ignored`.
#[test]
#[ignore = "a long run"]
fn fuzz_longer() {
    let mut rng = synth::Rng::new(2024);
    let names = [
        "p_only.avi",
        "bframes.avi",
        "qpel_bf.avi",
        "mv4_qpel.avi",
        "mpegquant.avi",
        "matrices.avi",
        "odd_size.avi",
        "resync.avi",
        "intra_only.avi",
        "dquant.avi",
        "noisy_fmp4.avi",
    ];
    let mut pictures = 0usize;
    let mut errors = 0usize;
    for round in 0..3000 {
        let name = names[round % names.len()];
        let packets = avi_packets(&read(name));
        let mut d = Mpeg4Decoder::new();
        for (i, p) in packets.iter().enumerate() {
            let mut p = p.clone();
            if i > 0 && !p.is_empty() {
                for _ in 0..1 + rng.next(12) {
                    let at = rng.next(p.len() as u32) as usize;
                    match rng.next(3) {
                        0 => p[at] ^= 1 << rng.next(8),
                        1 => p[at] = rng.next(256) as u8,
                        _ => p.truncate(at.max(1)),
                    }
                    if p.is_empty() {
                        break;
                    }
                }
            }
            match d.decode(&p) {
                Ok(frames) => {
                    for f in frames {
                        assert!(f.is_consistent());
                        pictures += 1;
                    }
                }
                Err(_) => errors += 1,
            }
        }
        pictures += d.flush().len();
    }
    println!("{pictures} pictures and {errors} refused packets from 3000 corrupted streams, no panic");
}
