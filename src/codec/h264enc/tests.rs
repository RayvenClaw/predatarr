//! Tests of the encoder: its API, content that exercises every coding path, committed fixtures whose
//! bitstream and reconstruction are checked without docker, and the dump that
//! `tests/fixtures/h264enc/gen.sh` feeds to ffmpeg (inside a throwaway container) to prove that a
//! real decoder reproduces the encoder's reconstruction byte for byte.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use sha2::{Digest, Sha256};

use super::*;

#[derive(Clone, Copy, Debug)]
pub enum Content {
    TestSrc,
    Noise,
    Gradient,
    Mandel,
}

impl Content {
    fn name(self) -> &'static str {
        match self {
            Content::TestSrc => "testsrc",
            Content::Noise => "noise",
            Content::Gradient => "gradient",
            Content::Mandel => "mandel",
        }
    }
}

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u8 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as u8
    }
}

/// A deterministic picture of the given kind at time `t`.
pub fn make_frame(kind: Content, w: u32, h: u32, t: u32) -> Frame {
    let (wu, hu) = (w as usize, h as usize);
    let mut f = Frame::grey(w, h).expect("valid size");
    let (cw, ch) = (wu / 2, hu / 2);
    match kind {
        Content::TestSrc => {
            const LY: [u8; 8] = [180, 162, 142, 124, 96, 78, 60, 40];
            const LU: [u8; 8] = [128, 44, 156, 72, 184, 100, 212, 128];
            const LV: [u8; 8] = [128, 142, 44, 58, 198, 212, 114, 128];
            for y in 0..hu {
                for x in 0..wu {
                    let bar = x * 8 / wu;
                    let mut l = i32::from(LY[bar]);
                    if y > hu * 2 / 3 {
                        l = (x * 255 / wu) as i32;
                    }
                    let bx = (t as usize * 3) % wu;
                    if x >= bx && x < bx + wu / 6 + 1 && y >= hu / 4 && y < hu / 4 + hu / 5 + 1 {
                        l = 235 - (((x ^ y) & 7) * 4) as i32;
                    }
                    if y > hu / 3 && y < hu / 2 && ((x + y + 4 * t as usize) / 4).is_multiple_of(2) {
                        l += 20;
                    }
                    f.y[y * wu + x] = l.clamp(16, 235) as u8;
                }
            }
            for y in 0..ch {
                for x in 0..cw {
                    let bar = (x * 8 / cw.max(1)).min(7);
                    f.u[y * cw + x] = LU[bar].wrapping_add(((y + t as usize) % 5) as u8);
                    f.v[y * cw + x] = LV[bar].wrapping_sub(((x + t as usize) % 7) as u8);
                }
            }
        }
        Content::Noise => {
            let mut r = Lcg(u64::from(t) * 7919 + u64::from(w) * 31 + u64::from(h));
            f.y.iter_mut().for_each(|v| *v = r.next());
            f.u.iter_mut().for_each(|v| *v = r.next());
            f.v.iter_mut().for_each(|v| *v = r.next());
        }
        Content::Gradient => {
            for y in 0..hu {
                for x in 0..wu {
                    let p = (x * 2 + y + 3 * t as usize) % 512;
                    f.y[y * wu + x] = (if p < 256 { p } else { 511 - p }) as u8;
                }
            }
            for y in 0..ch {
                for x in 0..cw {
                    f.u[y * cw + x] = (64 + (x * 128 / cw.max(1))) as u8;
                    f.v[y * cw + x] = (192 - (y * 128 / ch.max(1))) as u8;
                }
            }
        }
        Content::Mandel => {
            let zoom = 1.0 + f64::from(t) * 0.15;
            for y in 0..hu {
                for x in 0..wu {
                    let cx = -0.75 + (x as f64 / wu as f64 - 0.5) * 3.0 / zoom;
                    let cy = (y as f64 / hu as f64 - 0.5) * 2.4 / zoom;
                    let (mut zx, mut zy, mut i) = (0.0f64, 0.0f64, 0u32);
                    while zx * zx + zy * zy < 4.0 && i < 40 {
                        let nx = zx * zx - zy * zy + cx;
                        zy = 2.0 * zx * zy + cy;
                        zx = nx;
                        i += 1;
                    }
                    f.y[y * wu + x] = (16 + i * 5) as u8;
                    if x % 2 == 0 && y % 2 == 0 {
                        f.u[(y / 2) * cw + x / 2] = (96 + i * 3) as u8;
                        f.v[(y / 2) * cw + x / 2] = (160 - i * 3) as u8;
                    }
                }
            }
        }
    }
    f
}

pub struct Run {
    pub annexb: Vec<u8>,
    /// Y, U, V of every reconstructed picture, cropped, as `ffmpeg -pix_fmt yuv420p` writes them.
    pub recon: Vec<u8>,
    pub psnr: f64,
    pub bytes: usize,
    pub idrs: Vec<bool>,
    pub stats: Stats,
}

fn psnr(a: &[u8], b: &[u8]) -> f64 {
    let mse: f64 =
        a.iter().zip(b.iter()).map(|(x, y)| (f64::from(*x) - f64::from(*y)).powi(2)).sum::<f64>() / a.len() as f64;
    if mse == 0.0 { 99.0 } else { 10.0 * (255.0f64 * 255.0 / mse).log10() }
}

/// Encodes `frames` pictures of `kind`; an IDR picture every `idr_every` pictures (0: only the first).
pub fn run(kind: Content, w: u32, h: u32, qp: u8, frames: u32, idr_every: u32) -> Run {
    let cfg = EncoderConfig { width: w, height: h, fps_num: 25, fps_den: 1, qp };
    let mut enc = H264Encoder::new(&cfg).unwrap();
    let mut annexb = Vec::new();
    for unit in [enc.sps(), enc.pps()] {
        annexb.extend_from_slice(&[0, 0, 0, 1]);
        annexb.extend_from_slice(unit);
    }
    let mut recon = Vec::new();
    let mut idrs = Vec::new();
    let mut total_psnr = 0.0;
    for t in 0..frames {
        let src = make_frame(kind, w, h, t);
        let idr = idr_every > 0 && t > 0 && t % idr_every == 0;
        let e = enc.encode(&src, idr).unwrap();
        // the sample is one length-prefixed NAL unit
        let len = u32::from_be_bytes(e.avcc[..4].try_into().unwrap()) as usize;
        assert_eq!(len + 4, e.avcc.len(), "one NAL unit, length prefix 4 bytes");
        annexb.extend_from_slice(&[0, 0, 0, 1]);
        annexb.extend_from_slice(&e.avcc[4..]);
        idrs.push(e.idr);
        let r = enc.reconstruction();
        assert!(r.is_consistent());
        total_psnr += psnr(&src.y, &r.y);
        recon.extend_from_slice(&r.y);
        recon.extend_from_slice(&r.u);
        recon.extend_from_slice(&r.v);
    }
    let bytes = annexb.len();
    Run { annexb, recon, psnr: total_psnr / f64::from(frames), bytes, idrs, stats: enc.stats().clone() }
}

fn sha(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

#[test]
fn configurations_that_cannot_be_encoded_are_refused() {
    let ok = EncoderConfig { width: 64, height: 48, fps_num: 25, fps_den: 1, qp: 26 };
    assert!(H264Encoder::new(&ok).is_ok());
    for bad in [
        EncoderConfig { width: 63, ..ok.clone() },
        EncoderConfig { height: 47, ..ok.clone() },
        EncoderConfig { width: 0, ..ok.clone() },
        EncoderConfig { qp: 52, ..ok.clone() },
        EncoderConfig { fps_num: 0, ..ok.clone() },
        EncoderConfig { fps_den: 0, ..ok.clone() },
        EncoderConfig { width: 4096, height: 4096, ..ok.clone() },
    ] {
        assert!(matches!(H264Encoder::new(&bad), Err(EncodeError::BadConfig(_))), "{bad:?}");
    }
    let mut enc = H264Encoder::new(&ok).unwrap();
    let wrong = Frame::grey(32, 48).unwrap();
    assert!(matches!(enc.encode(&wrong, true), Err(EncodeError::BadFrame(_))));
    let mut broken = Frame::grey(64, 48).unwrap();
    broken.u.pop();
    assert!(matches!(enc.encode(&broken, true), Err(EncodeError::BadFrame(_))));
}

#[test]
fn parameter_sets_and_pictures_have_the_expected_shape() {
    let r = run(Content::TestSrc, 64, 48, 26, 3, 0);
    // SPS (type 7, ref_idc 3), PPS (type 8), IDR slice (5) then two non-IDR slices (1)
    let types: Vec<u8> = r.annexb.windows(5).filter(|w| w[..4] == [0, 0, 0, 1]).map(|w| w[4] & 31).collect();
    assert_eq!(types, vec![7, 8, 5, 1, 1]);
    assert_eq!(r.idrs, vec![true, false, false]);
    let cfg = EncoderConfig { width: 64, height: 48, fps_num: 25, fps_den: 1, qp: 26 };
    let enc = H264Encoder::new(&cfg).unwrap();
    assert_eq!(enc.sps()[0], 0x67);
    assert_eq!(enc.sps()[1], 66, "Baseline");
    assert_eq!(enc.sps()[2], 0x40, "constraint_set1: Constrained Baseline");
    assert_eq!(enc.pps()[0], 0x68);
}

#[test]
fn the_first_picture_is_an_idr_even_when_not_asked() {
    let cfg = EncoderConfig { width: 32, height: 32, fps_num: 25, fps_den: 1, qp: 26 };
    let mut enc = H264Encoder::new(&cfg).unwrap();
    let e = enc.encode(&make_frame(Content::Gradient, 32, 32, 0), false).unwrap();
    assert!(e.idr);
    let e = enc.encode(&make_frame(Content::Gradient, 32, 32, 1), false).unwrap();
    assert!(!e.idr);
    let e = enc.encode(&make_frame(Content::Gradient, 32, 32, 2), true).unwrap();
    assert!(e.idr);
}

#[test]
fn the_reconstruction_is_close_to_the_source_and_better_at_a_lower_qp() {
    let hi = run(Content::TestSrc, 96, 64, 18, 4, 0);
    let lo = run(Content::TestSrc, 96, 64, 36, 4, 0);
    assert!(hi.psnr > 37.0, "qp 18: {}", hi.psnr);
    assert!(lo.psnr > 28.0, "qp 36: {}", lo.psnr);
    assert!(hi.psnr > lo.psnr + 3.0 && hi.bytes > lo.bytes);
}

#[test]
fn static_content_costs_almost_nothing_after_the_first_picture() {
    // the same picture twice: the second one is all P_Skip
    let cfg = EncoderConfig { width: 64, height: 48, fps_num: 25, fps_den: 1, qp: 26 };
    let mut enc = H264Encoder::new(&cfg).unwrap();
    let f = make_frame(Content::TestSrc, 64, 48, 0);
    let first = enc.encode(&f, true).unwrap();
    let second = enc.encode(&f, false).unwrap();
    assert!(second.avcc.len() < 100, "{} bytes", second.avcc.len());
    assert!(first.avcc.len() > 5 * second.avcc.len(), "{} vs {}", first.avcc.len(), second.avcc.len());
}

#[test]
fn the_cbp_tables_are_permutations_of_0_to_47() {
    for t in [&INTRA_CBP, &INTER_CBP] {
        let mut seen = [false; 48];
        for &c in t {
            assert!(!seen[usize::from(c)]);
            seen[usize::from(c)] = true;
        }
        assert!(seen.iter().all(|s| *s));
    }
    assert_eq!(cbp_code(&INTRA_CBP, 47), 0);
    assert_eq!(cbp_code(&INTER_CBP, 0), 0);
    assert_eq!(cbp_code(&INTER_CBP, 47), 12);
}

#[test]
fn it_never_panics_on_any_size_qp_content_and_idr_pattern() {
    let sizes =
        [(2, 2), (2, 16), (16, 2), (4, 6), (18, 18), (30, 34), (34, 30), (48, 16), (66, 34), (98, 50), (130, 18)];
    let contents = [Content::TestSrc, Content::Noise, Content::Gradient, Content::Mandel];
    let mut n = 0u32;
    for &(w, h) in &sizes {
        for qp in [0u8, 1, 7, 13, 22, 26, 33, 40, 47, 51] {
            let kind = contents[(n % 4) as usize];
            let r = run(kind, w, h, qp, 4, [0, 1, 2, 3][(n % 4) as usize]);
            assert_eq!(r.recon.len(), 4 * (w * h * 3 / 2) as usize);
            n += 1;
        }
    }
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(24))]
    #[test]
    fn random_pictures_of_random_sizes_encode_and_reconstruct(
        w in 1u32..40, h in 1u32..40, qp in 0u8..=51, seed in 0u64..1000, idr_every in 0u32..4,
    ) {
        let (w, h) = (w * 2, h * 2);
        let cfg = EncoderConfig { width: w, height: h, fps_num: 30, fps_den: 1, qp };
        let mut enc = H264Encoder::new(&cfg).unwrap();
        let mut r = Lcg(seed);
        for t in 0..5u32 {
            let mut f = Frame::grey(w, h).unwrap();
            // a smooth base with random patches: both flat and busy blocks in one picture
            for (i, v) in f.y.iter_mut().enumerate() {
                *v = if r.next() < 40 { r.next() } else { ((i as u32 + t * 3) % 200) as u8 };
            }
            f.u.iter_mut().for_each(|v| *v = r.next());
            f.v.iter_mut().for_each(|v| *v = 128u8.wrapping_add(r.next() / 8));
            let e = enc.encode(&f, idr_every > 0 && t % idr_every == 0).unwrap();
            proptest::prop_assert!(e.avcc.len() > 5);
            proptest::prop_assert!(enc.reconstruction().is_consistent());
        }
    }
}

/// The committed oracles: (name, content, width, height, qp, pictures, idr_every).
const FIXTURES: [(&str, Content, u32, u32, u8, u32, u32); 5] = [
    ("testsrc_64x48_q26", Content::TestSrc, 64, 48, 26, 8, 0),
    ("noise_34x18_q18", Content::Noise, 34, 18, 18, 4, 2),
    ("gradient_96x64_q30", Content::Gradient, 96, 64, 30, 12, 6),
    ("mandel_66x50_q10", Content::Mandel, 66, 50, 10, 6, 0),
    ("testsrc_48x32_q40", Content::TestSrc, 48, 32, 40, 8, 4),
];

fn fixture_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/h264enc")
}

/// The bitstreams and reconstruction hashes committed under tests/fixtures/h264enc were checked
/// against ffmpeg's H.264 decoder by gen.sh (every decoded picture equals the reconstruction byte
/// for byte); this test makes sure the encoder still produces exactly those bytes.
#[test]
fn the_committed_fixtures_are_reproduced_exactly() {
    for (name, kind, w, h, qp, frames, idr) in FIXTURES {
        let r = run(kind, w, h, qp, frames, idr);
        let dir = fixture_dir();
        let stream = std::fs::read(dir.join(format!("{name}.h264")))
            .unwrap_or_else(|_| panic!("{name}.h264 missing: run gen.sh"));
        assert!(stream == r.annexb, "{name}: the bitstream changed ({} vs {} bytes)", stream.len(), r.annexb.len());
        let want = std::fs::read_to_string(dir.join(format!("{name}.sha256"))).unwrap();
        assert_eq!(want.trim(), sha(&r.recon), "{name}: the reconstruction changed");
    }
}

/// Writes the oracle inputs: `H264ENC_OUT=/out cargo test --lib dump_for_ffmpeg -- --ignored`.
/// With `H264ENC_MATRIX=1` also a large matrix of sizes, quantisers and contents (not committed).
#[test]
#[ignore = "writes files for gen.sh"]
fn dump_for_ffmpeg() {
    let out = std::path::PathBuf::from(std::env::var("H264ENC_OUT").expect("H264ENC_OUT"));
    std::fs::create_dir_all(&out).unwrap();
    let write = |name: &str, r: &Run| {
        std::fs::write(out.join(format!("{name}.h264")), &r.annexb).unwrap();
        std::fs::write(out.join(format!("{name}.yuv")), &r.recon).unwrap();
        std::fs::write(out.join(format!("{name}.sha256")), format!("{}\n", sha(&r.recon))).unwrap();
        println!("{name}: {} bytes, {:.2} dB", r.bytes, r.psnr);
    };
    for (name, kind, w, h, qp, frames, idr) in FIXTURES {
        write(name, &run(kind, w, h, qp, frames, idr));
    }
    let mut total = Stats::default();
    let mut add = |s: &Stats| {
        total.pictures += s.pictures;
        total.idr_pictures += s.idr_pictures;
        total.mb_skip += s.mb_skip;
        total.mb_inter += s.mb_inter;
        total.mb_intra16 += s.mb_intra16;
        total.mb_intra4 += s.mb_intra4;
        total.mb_intra_in_p += s.mb_intra_in_p;
        total.mv_outside += s.mv_outside;
        for i in 0..4 {
            total.intra16_modes[i] += s.intra16_modes[i];
            total.chroma_modes[i] += s.chroma_modes[i];
        }
        for i in 0..9 {
            total.intra4_modes[i] += s.intra4_modes[i];
        }
        for i in 0..16 {
            total.mv_fraction[i] += s.mv_fraction[i];
        }
    };
    for (_, kind, w, h, qp, frames, idr) in FIXTURES {
        add(&run(kind, w, h, qp, frames, idr).stats);
    }
    if std::env::var("H264ENC_MATRIX").is_ok() {
        let sizes =
            [(16, 16), (32, 32), (48, 32), (64, 48), (34, 18), (66, 34), (98, 50), (130, 66), (176, 144), (320, 240)];
        for (si, &(w, h)) in sizes.iter().enumerate() {
            for kind in [Content::TestSrc, Content::Noise, Content::Gradient, Content::Mandel] {
                for qp in [0u8, 4, 10, 16, 20, 22, 26, 29, 30, 34, 38, 42, 46, 51] {
                    let frames = if w * h > 20_000 { 6 } else { 12 };
                    let idr = [0, 5, 0, 3][(si + usize::from(qp)) % 4];
                    let r = run(kind, w, h, qp, frames, idr);
                    add(&r.stats);
                    write(&format!("m_{}_{w}x{h}_q{qp}", kind.name()), &r);
                }
            }
        }
        println!("COVERAGE {total:?}");
        println!("MISSING TABLE ENTRIES {:?}", super::cavlc::missing_coverage());
    }
}

/// Speed and quality numbers for the report: `cargo test --release --lib measure -- --ignored --nocapture`.
#[test]
#[ignore = "benchmark"]
fn measure_speed_and_quality() {
    for kind in [Content::TestSrc, Content::Mandel, Content::Gradient, Content::Noise] {
        for qp in [22u8, 26, 30] {
            let (w, h, n) = (640u32, 480u32, 60u32);
            let frames: Vec<Frame> = (0..n).map(|t| make_frame(kind, w, h, t)).collect();
            let cfg = EncoderConfig { width: w, height: h, fps_num: 25, fps_den: 1, qp };
            let mut enc = H264Encoder::new(&cfg).unwrap();
            let start = std::time::Instant::now();
            let mut bytes = 0usize;
            let mut p = 0.0;
            for (t, f) in frames.iter().enumerate() {
                bytes += enc.encode(f, t % 30 == 0).unwrap().avcc.len();
                p += psnr(&f.y, &enc.reconstruction().y);
            }
            let secs = start.elapsed().as_secs_f64();
            println!(
                "{} 640x480 qp {qp}: {:.1} frames/s (with the PSNR pass), {:.0} kb/s at 25 fps, {:.2} dB",
                kind.name(),
                f64::from(n) / secs,
                bytes as f64 * 8.0 / 1000.0 / (f64::from(n) / 25.0),
                p / f64::from(n)
            );
        }
    }
}
