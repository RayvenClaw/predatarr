//! Two checks of the code behind the player (docs/specs/streaming.md §45), run by hand:
//!
//!   DECODE=1 cargo run --release --example stream_perf
//!   SUMS=<film>,<film> cargo run --release --example stream_perf
//!
//! `DECODE` times the decoding of an article. `SUMS` prints checksums of all a film turns into, to compare two
//! versions of the code.

use std::sync::Arc;
use std::time::{Duration, Instant};

use predatarr::usenet::crc32::crc32;

/// What posters use today.
const PART: usize = 716_800;

/// Megabytes per second one core gets from an article's wire form to checked bytes.
fn decode_speed() {
    use predatarr::usenet::{nntp::MultiLine, yenc};
    let data: Vec<u8> = (0..PART as u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    let mut wire = yenc::encode("f", PART as u64, 1, Some(1), 0, &data, 128);
    wire.extend_from_slice(b".\r\n");
    let (rounds, mut unstuff, mut decode) = (300u32, Duration::ZERO, Duration::ZERO);
    for _ in 0..rounds {
        let t = Instant::now();
        let mut m = MultiLine::new(20 << 20);
        for chunk in wire.chunks(16 << 10) {
            m.feed(chunk).expect("feed");
        }
        let body = m.into_body();
        unstuff += t.elapsed();
        let t = Instant::now();
        assert_eq!(yenc::decode(&body).expect("decode").data.len(), PART);
        decode += t.elapsed();
    }
    let speed = |d: Duration| f64::from(rounds) * PART as f64 / 1e6 / d.as_secs_f64();
    println!(
        "{{\"unstuff_mb_s\":{:.0},\"decode_mb_s\":{:.0},\"article_us\":{:.0}}}",
        speed(unstuff),
        speed(decode),
        (unstuff + decode).as_micros() as f64 / f64::from(rounds)
    );
}

/// A checksum of everything a film turns into, for comparing two versions of the code: every segment
/// with and without sound, every preview and every subtitle document.
async fn sums(path: &str) {
    use predatarr::{remux::segmenter::Stream, vfs::read::MemFile};
    let film = std::fs::read(path).expect("film");
    let s = Stream::open(Arc::new(MemFile(film))).await.expect("open");
    let mut kinds = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    for n in 0..s.segment_count() {
        kinds[0].push(crc32(&s.segment(n, None).await.expect("video")));
        for a in 0..s.audio().len() {
            kinds[1].push(crc32(&s.segment(n, Some(a)).await.expect("sound")));
        }
        kinds[2].push(crc32(&s.preview(n).await.expect("preview")));
        for t in s.subtitle_tracks() {
            kinds[3].push(crc32(s.subtitle_segment(&t, n).await.expect("subtitles").as_bytes()));
        }
    }
    let all = kinds.map(|k| (k.len(), crc32(&k.iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>())));
    println!("{path}: shift {} segments {all:x?}", s.shift_ticks());
}

#[tokio::main]
async fn main() {
    if let Ok(films) = std::env::var("SUMS") {
        for path in films.split(',') {
            sums(path).await;
        }
        return;
    }
    decode_speed();
}
