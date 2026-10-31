//! Property tests for the streaming parsers and mappings (docs/specs/streaming.md §4): round trips,
//! invariance under chunking, exact coverage, and "never panics" on arbitrary and mutated input.

use std::sync::Arc;

use bytes::Bytes;
use predatarr::remux::{blocks, ebml, mkv};
use predatarr::usenet::nntp::{Fed, MultiLine};
use predatarr::usenet::nzb::{self, Segment};
use predatarr::usenet::yenc;
use predatarr::vfs::layout::FileLayout;
use predatarr::vfs::rar;
use predatarr::vfs::read::{Composite, MemFile, ReadAt};
use proptest::collection::vec;
use proptest::prelude::*;

const H264: &[u8] = include_bytes!("fixtures/mkv/h264_aac_ac3_srt.mkv");

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime").block_on(f)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    #[test]
    fn yenc_round_trips_single_and_multi_part(
        data in vec(any::<u8>(), 1..5000),
        line in 16usize..=300,
        part in 1u32..50,
        extra in 0u64..1_000_000,
    ) {
        let single = yenc::encode("f.bin", data.len() as u64, 1, None, 0, &data, line);
        let got = yenc::decode(&single).expect("single part decodes");
        prop_assert_eq!(&got.data, &data);
        prop_assert!(got.crc_verified);

        let begin = extra;
        let total = part.saturating_add(3);
        let multi = yenc::encode("f.bin", begin + data.len() as u64 + extra, part, Some(total), begin, &data, line);
        let got = yenc::decode(&multi).expect("multi part decodes");
        prop_assert_eq!((&got.data, got.begin, got.part), (&data, begin, part));
    }

    #[test]
    fn yenc_decode_never_panics(body in vec(any::<u8>(), 0..800), cut in 0usize..800) {
        let _ = yenc::decode(&body);
        let mut framed = b"=ybegin part=1 total=2 line=128 size=1000 name=x\r\n=ypart begin=1 end=500\r\n".to_vec();
        framed.extend_from_slice(&body);
        framed.extend_from_slice(b"\r\n=yend size=500 part=1 pcrc32=0\r\n");
        let _ = yenc::decode(&framed);
        let _ = yenc::decode(framed.get(..cut.min(framed.len())).unwrap_or_default());
    }

    #[test]
    fn dot_stuffing_is_undone_whatever_the_chunking(
        lines in vec(vec(any::<u8>().prop_filter("no line breaks", |b| *b != b'\r' && *b != b'\n'), 0..40), 0..20),
        cuts in vec(1usize..64, 1..10),
    ) {
        let mut original = Vec::new();
        let mut wire = Vec::new();
        for l in &lines {
            original.extend_from_slice(l);
            original.extend_from_slice(b"\r\n");
            if l.first() == Some(&b'.') { wire.push(b'.'); }
            wire.extend_from_slice(l);
            wire.extend_from_slice(b"\r\n");
        }
        wire.extend_from_slice(b".\r\n");
        let mut m = MultiLine::new(1 << 20);
        let mut at = 0usize;
        let mut done = false;
        for c in cuts.iter().cycle() {
            if at >= wire.len() { break; }
            let end = (at + c).min(wire.len());
            match m.feed(&wire[at..end]).expect("valid") {
                Fed::Done(used) => { prop_assert_eq!(at + used, wire.len()); done = true; break; }
                Fed::More => at = end,
            }
        }
        prop_assert!(done);
        prop_assert_eq!(m.into_body(), original);
    }

    #[test]
    fn a_layout_plan_covers_every_byte_exactly_once(
        size in 1u64..200_000, part in 2u64..6000, off in 0u64..220_000, len in 0u64..30_000, gaps in vec(1u32..400, 0..10),
    ) {
        let parts = size.div_ceil(part) as u32;
        let segs: Vec<Segment> = (1..=parts).filter(|n| !gaps.contains(n)).map(|n| Segment { number: n, bytes: 1, id: format!("s{n}@t") }).collect();
        let l = FileLayout::new(size, part, &segs).expect("layout");
        let spans = l.plan(off, len);
        let want = len.min(size.saturating_sub(off));
        prop_assert_eq!(spans.iter().map(|s| s.len).sum::<u64>(), want);
        let mut pos = off;
        let mut dest = 0usize;
        for s in &spans {
            let (start, plen) = l.part_range(s.part).expect("part");
            prop_assert_eq!(start + s.part_off, pos);
            prop_assert!(s.part_off + s.len <= plen);
            prop_assert_eq!(s.dest, dest);
            prop_assert_eq!(s.id.is_some(), !gaps.contains(&s.part));
            pos += s.len;
            dest += s.len as usize;
        }
    }

    #[test]
    fn a_composite_reads_like_the_concatenation(
        parts in vec(vec(any::<u8>(), 0..300), 1..8), reads in vec((0u64..2500, 0usize..400), 1..12),
    ) {
        let all: Vec<u8> = parts.concat();
        let sources: Vec<Arc<dyn ReadAt>> = parts.iter().map(|p| Arc::new(MemFile(p.clone())) as Arc<dyn ReadAt>).collect();
        let c = Composite::concat(sources).expect("composite");
        prop_assert_eq!(c.len(), all.len() as u64);
        for (off, n) in reads {
            let mut buf = vec![0u8; n];
            let got = block_on(c.read_at(off, &mut buf)).expect("read");
            let start = (off as usize).min(all.len());
            let end = (start + n).min(all.len());
            prop_assert_eq!(&buf[..got], &all[start..end]);
        }
    }

    #[test]
    fn the_nzb_parser_never_panics(bytes in vec(any::<u8>(), 0..600)) {
        let _ = nzb::parse(&bytes);
        let mut framed = b"<nzb><file subject=\"s\"><segments><segment bytes=\"5\" number=\"1\">".to_vec();
        framed.extend_from_slice(&bytes);
        framed.extend_from_slice(b"</segment></segments></file></nzb>");
        let _ = nzb::parse(&framed);
    }

    #[test]
    fn rar_headers_never_panic(body in vec(any::<u8>(), 0..400), v5 in any::<bool>()) {
        let mut vol = if v5 { b"Rar!\x1a\x07\x01\x00".to_vec() } else { b"Rar!\x1a\x07\x00".to_vec() };
        vol.extend_from_slice(&body);
        let _ = block_on(rar::read_volume(&MemFile(vol)));
    }

    #[test]
    fn ebml_and_cluster_parsers_never_panic(bytes in vec(any::<u8>(), 0..400)) {
        let _ = ebml::read_head(&bytes);
        for e in ebml::children(&bytes) { let _ = e; }
        let rules = [blocks::TrackRule { number: 1, strip: None, frame_units: Some(20) }];
        let _ = blocks::parse_cluster(&Bytes::from(bytes.clone()), &rules);
        // A cluster header in front, so the block code is actually reached.
        let mut c = vec![0x1F, 0x43, 0xB6, 0x75, 0x80 | (bytes.len() as u8).min(120)];
        c.extend_from_slice(&bytes[..bytes.len().min(120)]);
        let _ = blocks::parse_cluster(&Bytes::from(c), &rules);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(60))]

    /// Flip bytes anywhere in the header region and in the first clusters of a real file: opening and
    /// building segments may fail, never panic or hang.
    #[test]
    fn a_damaged_matroska_file_never_panics(flips in vec((0usize..60_000, 1u8..=255), 1..8)) {
        let mut bytes = H264.to_vec();
        for (at, x) in flips { let i = at % bytes.len(); bytes[i] ^= x; }
        block_on(async {
            let src = Arc::new(MemFile(bytes));
            if let Ok(s) = predatarr::remux::segmenter::Stream::open(src as Arc<dyn ReadAt>).await {
                for n in 0..s.segment_count().min(3) {
                    let _ = s.segment(n, Some(0)).await;
                }
            }
            let _ = mkv::MkvError::NoCues;
        });
    }
}
