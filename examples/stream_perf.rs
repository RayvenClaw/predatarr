//! How long the parts of a stream take that a viewer waits for (docs/specs/streaming.md §45): the
//! real session, fetcher, pools and remuxers against the mock news server behind a simulated line
//! (round trip, speed per connection, speed in all). It asks for segments the way hls.js does and
//! prints one JSON line per release. Real time passes, so run it on an idle machine.
//!
//!   FILM_MP4=film.mp4 FILM_MKV=film.mkv cargo run --release --example stream_perf
//!
//! `ROUND_TRIP_MS`, `CONNECTION_KBPS`, `LINE_KBPS` (kilobytes per second) and `CONNECTIONS` (two
//! providers, `a,b`) change the line, `SLOW_ONE_IN=<n>` makes one connection in n twenty times slower;
//! `ONLY=<part of a release name>` picks releases, and `DECODE=1` times the decoding of articles instead.
//! `SUMS=<film>,<film>` prints checksums of all a film turns into, to compare two versions of the code.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use predatarr::stream::diag::History;
use predatarr::stream::session::{Limits, Session, Sessions};
use predatarr::usenet::crc32::crc32;
use predatarr::usenet::fetch::{FetchConfig, Fetcher, ProviderSlot, SlotPolicy};
use predatarr::usenet::mock::{Line, MockDialer, MockServer};
use predatarr::usenet::nzb::{Nzb, NzbFile, Segment};
use predatarr::usenet::pool::{Pool, PoolConfig};

/// What posters use today.
const PART: usize = 716_800;
const READAHEAD: u32 = 8;
/// What hls.js keeps ahead of the playhead (`maxBufferLength` in Player.tsx), in milliseconds.
const BUFFER_MS: u64 = 60_000;

fn env(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn vint(mut v: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while v >= 0x80 {
        out.push((v & 0x7F) as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
    out
}

/// A RAR 5 block without extra area; `flags` gets the data bit when there is data.
fn block(typ: u64, flags: u64, data_len: u64, fields: &[u8]) -> Vec<u8> {
    let mut body = vint(typ);
    body.extend(vint(flags | if data_len > 0 { 2 } else { 0 }));
    if data_len > 0 {
        body.extend(vint(data_len));
    }
    body.extend_from_slice(fields);
    let mut header = vint(body.len() as u64);
    header.extend(body);
    let mut out = crc32(&header).to_le_bytes().to_vec();
    out.extend(header);
    out
}

/// Volume `i` of a stored RAR 5 set of `n`.
fn volume(film_len: u64, piece: &[u8], i: usize, n: usize) -> Vec<u8> {
    let mut out = b"Rar!\x1a\x07\x01\x00".to_vec();
    let mut main = vint(if i > 0 { 3 } else { 1 });
    if i > 0 {
        main.extend(vint(i as u64));
    }
    out.extend(block(1, 0, 0, &main));
    let name = b"Film.2020.bin";
    let mut f = vint(4);
    for v in [film_len, 0] {
        f.extend(vint(v));
    }
    f.extend([0u8; 4]);
    for v in [0, 0, name.len() as u64] {
        f.extend(vint(v));
    }
    f.extend_from_slice(name);
    let flags = if i > 0 { 8 } else { 0 } | if i + 1 < n { 0x10 } else { 0 };
    out.extend(block(2, flags, piece.len() as u64, &f));
    out.extend_from_slice(piece);
    out.extend(block(5, 0, 0, &vint(u64::from(i + 1 < n))));
    out
}

fn post(news: &[Arc<MockServer>], prefix: &str, name: &str, data: &[u8]) -> NzbFile {
    let total = data.len().div_ceil(PART);
    let mut segments = Vec::new();
    for n in 1..=total {
        let start = (n - 1) * PART;
        let piece = &data[start..(start + PART).min(data.len())];
        let id = format!("{prefix}{n}@perf");
        for s in news {
            s.add_part(&id, name, data.len() as u64, (n as u32, total as u32), start as u64, piece);
        }
        segments.push(Segment { number: n as u32, bytes: piece.len() as u64, id });
    }
    NzbFile { subject: format!("[1/1] - \"{name}\" yEnc (1/{total})"), poster: "p@t".into(), groups: vec![], segments }
}

struct Rig {
    news: Vec<Arc<MockServer>>,
    sessions: Arc<Sessions<MockDialer>>,
}

fn rig(line: Line, connections: &[usize]) -> Rig {
    let news: Vec<_> = connections.iter().map(|_| MockServer::new()).collect();
    let slots = news
        .iter()
        .zip(connections)
        .map(|(s, n)| {
            // Each provider gets its share of the line.
            let all: usize = connections.iter().sum();
            s.set_line(Line { shared: line.shared * *n as u64 / all as u64, ..line });
            let mut dialer = MockDialer::new(s);
            dialer.timeouts = Default::default();
            // TCP, TLS 1.3; the greeting and the login pay their own round trips.
            *dialer.delay.lock().unwrap() = line.round_trip * 2;
            dialer.auth = Some(("u".into(), "p".into()));
            s.require_auth("u", "p");
            ProviderSlot { name: "p".into(), pool: Pool::new(dialer, PoolConfig::new(*n)) }
        })
        .collect();
    let fetcher = Fetcher::new(slots, FetchConfig::default());
    fetcher.set_policy(connections.iter().map(|_| SlotPolicy { backup: false, quota: None }).collect());
    let sessions = Sessions::new(fetcher, Limits::default(), READAHEAD, Arc::new(History::default()));
    Rig { news, sessions }
}

fn ms(t: Instant) -> u64 {
    t.elapsed().as_millis() as u64
}

fn wire(news: &[Arc<MockServer>]) -> u64 {
    news.iter().map(|s| s.stats.body_bytes.load(Ordering::SeqCst)).sum()
}

/// (median, largest)
fn spread(mut v: Vec<u64>) -> (u64, u64) {
    v.sort_unstable();
    (v[v.len() / 2], v[v.len() - 1])
}

async fn segment(s: &Session, n: usize) -> u64 {
    let t = Instant::now();
    s.segment(n, Some(0)).await.expect("ready").expect("segment");
    ms(t)
}

async fn measure(name: &str, line: Line, connections: &[usize], post_release: impl Fn(&[Arc<MockServer>]) -> Nzb) {
    let rig = rig(line, connections);
    let nzb = post_release(&rig.news);
    let began = Instant::now();
    let s = rig.sessions.create("viewer", 1, name, async move { Ok(nzb) }).expect("create");
    let info = loop {
        let info = s.info();
        match info.phase {
            "ready" => break info,
            "failed" => panic!("{name}: {:?}", info.failure),
            _ => tokio::time::sleep(Duration::from_millis(1)).await,
        }
    };
    let ready_ms = ms(began);
    let ready_bytes = wire(&rig.news);
    let timeline: Vec<String> = info.progress.timeline.iter().map(|t| format!("\"{}\":{}", t.phase, t.at_ms)).collect();
    let segments = info.ready.as_ref().expect("ready").segments;
    let length = info.ready.as_ref().expect("ready").duration_ms / segments as u64;

    // The first picture, then the buffer filling up behind it.
    let first_ms = segment(&s, 0).await;
    let picture_ms = ms(began);
    let mut n = 1;
    let fill = Instant::now();
    while n as u64 * length < BUFFER_MS {
        segment(&s, n).await;
        n += 1;
    }
    let fill_ms = ms(fill);
    // The full health check runs beside it; what follows is measured without it.
    tokio::time::sleep(Duration::from_secs(3)).await;

    // Seeks to places not seen before, each followed by the segment after it.
    let (mut seeks, mut nexts) = (Vec::new(), Vec::new());
    let spots = 10;
    for k in 0..spots {
        let to = segments * (k * 7 % spots) / spots * 7 / 8 + segments / 8;
        seeks.push(segment(&s, to).await);
        nexts.push(segment(&s, to + 1).await);
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
    // Dragging the slider: three places are given up before the one the viewer wants.
    let mut drags = Vec::new();
    for k in 0..5 {
        let at = |j: usize| segments / 8 + (k * 11 + j * 17 + 5) * 53 % (segments * 7 / 8 - 1);
        for j in 0..3 {
            let _ = tokio::time::timeout(Duration::from_millis(120), s.segment(at(j), Some(0))).await;
        }
        drags.push(segment(&s, at(3)).await);
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
    // Paused for longer than it takes for idle connections to be given up, then a seek.
    tokio::time::sleep(Duration::from_secs(35)).await;
    let paused_ms = segment(&s, segments - 3).await;
    let built = s.diag(true);
    let read = built.bytes_read;
    let dials: usize = rig.news.iter().map(|x| x.stats.accepted.load(Ordering::SeqCst)).sum();
    let (seek, seek_max) = spread(seeks);
    let (next, next_max) = spread(nexts);
    let (drag, drag_max) = spread(drags);
    println!(
        "{{\"release\":\"{name}\",\"ready_ms\":{ready_ms},\"ready_mb\":{:.1},\"timeline\":{{{}}},\"first_segment_ms\":{first_ms},\"picture_ms\":{picture_ms},\"fill_60s_ms\":{fill_ms},\"seek_ms\":{seek},\"seek_max_ms\":{seek_max},\"next_ms\":{next},\"next_max_ms\":{next_max},\"drag_ms\":{drag},\"drag_max_ms\":{drag_max},\"after_pause_ms\":{paused_ms},\"wire_mb\":{:.0},\"read_mb\":{:.0},\"dials\":{dials},\"building_left\":{}}}",
        ready_bytes as f64 / 1e6,
        timeline.join(","),
        wire(&rig.news) as f64 / 1e6,
        read as f64 / 1e6,
        built.counters.segments_building,
    );
    rig.sessions.stop_all("done");
}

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
    if std::env::var("DECODE").is_ok() {
        return decode_speed();
    }
    let line = Line {
        round_trip: Duration::from_millis(env("ROUND_TRIP_MS", 30)),
        per_connection: env("CONNECTION_KBPS", 2_500) * 1000,
        shared: env("LINE_KBPS", 40_000) * 1000,
        slow_one_in: env("SLOW_ONE_IN", 0) as usize,
    };
    let connections: Vec<usize> = std::env::var("CONNECTIONS")
        .unwrap_or_else(|_| "20,10".into())
        .split(',')
        .map(|n| n.trim().parse().expect("CONNECTIONS"))
        .collect();
    let only = std::env::var("ONLY").unwrap_or_default();
    let film = |name: &str| std::env::var(name).ok().map(|p| std::fs::read(p).expect("film"));
    let split = |film: &[u8], news: &[Arc<MockServer>], n: usize| {
        let cut = film.len().div_ceil(n);
        Nzb::new(
            film.chunks(cut)
                .enumerate()
                .map(|(i, piece)| {
                    let v = volume(film.len() as u64, piece, i, n);
                    post(news, &format!("v{i}-"), &format!("film.part{:03}.rar", i + 1), &v)
                })
                .collect(),
        )
    };
    let (mp4, mkv, big) = (film("FILM_MP4"), film("FILM_MKV"), film("FILM_BIG"));
    if let Some(f) = mp4.filter(|_| "rar-mp4".contains(&only)) {
        measure("rar-mp4", line, &connections, |news| split(&f, news, 32)).await;
    }
    for (name, f) in [("mkv", mkv), ("big-mkv", big)] {
        if let Some(f) = f.filter(|_| name.contains(&only)) {
            measure(name, line, &connections, |news| Nzb::new(vec![post(news, "m-", "Film.mkv", &f)])).await;
        }
    }
}
