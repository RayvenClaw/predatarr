//! A running predatarr with everything streaming needs mocked, for the browser test
//! (docs/specs/streaming.md §4): the real router on a TCP port, an in-memory database, a mock
//! Newznab indexer with three releases (an AV1/FLAC film that Playwright's Chromium can decode, the
//! same with two audio tracks and a subtitle, and the H.264/AAC/AC-3 film), and a mock news server behind TLS holding both. It seeds an admin user,
//! the indexer and the provider, prints one `READY {json}` line and serves until killed.
//!
//!   DEMO_PORT=0 WEB_DIST=/path/to/web/dist cargo run --example stream_demo

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

use predatarr::arr::HttpClient;
use predatarr::config::Config;
use predatarr::http::{self, AppState};
use predatarr::secrets::SecretKey;
use predatarr::usenet::mock::{MockServer as News, serve_tls};
use predatarr::{db, users};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const AV1: &[u8] = include_bytes!("../tests/fixtures/mkv/av1_flac.mkv");
const H264: &[u8] = include_bytes!("../tests/fixtures/mkv/h264_aac_ac3_srt.mkv");
const AV1_DUAL: &[u8] = include_bytes!("../tests/fixtures/mkv/av1_two_audio_srt.mkv");
const AV1_AC3: &[u8] = include_bytes!("../tests/fixtures/mkv/av1_ac3.mkv");
const XVID: &[u8] = include_bytes!("../tests/fixtures/avi/xvid_mp3.avi");
const PASSWORD: &str = "demo-password-123";
const UPSTREAM_KEY: &str = "UPSTREAMKEY123";
const PART: usize = 20_000;

fn post_film(news: &Arc<News>, prefix: &str, name: &str, data: &[u8]) -> String {
    let total = data.len().div_ceil(PART);
    let mut segs = String::new();
    for n in 1..=total {
        let (start, end) = ((n - 1) * PART, (n * PART).min(data.len()));
        let id = format!("{prefix}{n}@demo");
        news.add_part(&id, name, data.len() as u64, (n as u32, total as u32), start as u64, &data[start..end]);
        segs += &format!(r#"<segment bytes="{}" number="{n}">{id}</segment>"#, end - start);
    }
    format!(
        r#"<?xml version="1.0"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"><file poster="p" date="1" subject="[1/1] - &quot;{name}&quot; yEnc (1/{total})"><groups><group>alt.binaries.demo</group></groups><segments>{segs}</segments></file></nzb>"#
    )
}

const CAPS: &str = r#"<?xml version="1.0"?><caps><server title="demo"/><limits max="100" default="100"/>
<searching><search available="yes" supportedParams="q"/><movie-search available="yes" supportedParams="q"/></searching>
<categories><category id="2000" name="Movies"><subcat id="2040" name="Movies/HD"/></category></categories></caps>"#;

/// The synthetic releases the demo indexer adds to the real ones: enough to need several pages.
const EXTRA_RELEASES: usize = 340;

/// A page of the demo feed, honouring `offset` and `limit` and reporting the total, like a real indexer.
struct Feed {
    items: Vec<String>,
}

impl wiremock::Respond for Feed {
    fn respond(&self, req: &wiremock::Request) -> ResponseTemplate {
        let num = |k: &str| req.url.query_pairs().find(|(a, _)| a == k).and_then(|(_, v)| v.parse::<usize>().ok());
        let offset = num("offset").unwrap_or(0);
        let limit = num("limit").unwrap_or(100).clamp(1, 500);
        let page: String = self.items.iter().skip(offset).take(limit).cloned().collect();
        let total = self.items.len();
        ResponseTemplate::new(200).insert_header("content-type", "application/xml").set_body_string(format!(
            r#"<?xml version="1.0"?><rss version="2.0" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/"><channel><title>demo</title><newznab:response offset="{offset}" total="{total}"/>{page}</channel></rss>"#
        ))
    }
}

/// The feed items: the playable releases first (their NZBs are served), then synthetic ones with
/// every combination of resolution, source, codec and group the table can filter by.
fn feed_items(host: &str, releases: &[(&str, String)]) -> Vec<String> {
    let item = |i: usize, title: &str, size: u64, age_days: u64, cat: u32, grabs: u64| {
        let published = 1_792_400_000u64.saturating_sub(age_days * 86_400);
        format!(
            r#"<item><title>{title}</title><guid>demo-{i}</guid><link>{host}/nzb/{i}.nzb?apikey={UPSTREAM_KEY}</link>
<pubDate>{date}</pubDate><size>{size}</size><category>{cat}</category>
<enclosure url="{host}/nzb/{i}.nzb?apikey={UPSTREAM_KEY}" length="{size}" type="application/x-nzb"/>
<newznab:attr name="category" value="{cat}"/><newznab:attr name="size" value="{size}"/><newznab:attr name="grabs" value="{grabs}"/><newznab:attr name="files" value="{files}"/><newznab:attr name="password" value="{pw}"/></item>"#,
            date = httpdate(published),
            files = 3 + i % 40,
            pw = u8::from(i.is_multiple_of(17)),
        )
    };
    let mut items: Vec<String> = releases
        .iter()
        .enumerate()
        .map(|(i, (title, _))| item(i, title, 1_500_000_000 + i as u64, 2 + i as u64, 2040, 40 + i as u64))
        .collect();
    let (res, src, codec) = (
        ["480p", "720p", "1080p", "2160p"],
        ["WEB-DL", "BluRay", "HDTV", "WEBRip", "REMUX"],
        ["x264", "x265", "AV1", "XviD"],
    );
    for k in 0..EXTRA_RELEASES {
        let i = releases.len() + k;
        let title = format!(
            "Demo.Film.2020.{}.{}.{}-GRP{}",
            res[k % res.len()],
            src[(k / 2) % src.len()],
            codec[(k / 3) % codec.len()],
            k % 9
        );
        items.push(item(
            i,
            &title,
            300_000_000 + (k as u64 * 37_000_000) % 9_000_000_000,
            1 + (k as u64 * 3) % 400,
            if k.is_multiple_of(5) { 5040 } else { 2040 },
            (k as u64 * 7) % 900,
        ));
    }
    items
}

/// RFC 2822 date of a Unix time (the feed's `pubDate`).
fn httpdate(secs: u64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{}, {day:02} {} {year} {:02}:{:02}:{:02} +0000",
        DAYS[(days % 7) as usize],
        MONTHS[(month - 1) as usize],
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

async fn newznab(releases: &[(&str, String)]) -> MockServer {
    let server = MockServer::start().await;
    let xml =
        |b: String| ResponseTemplate::new(200).insert_header("content-type", "application/xml").set_body_string(b);
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "caps"))
        .respond_with(xml(CAPS.to_owned()))
        .mount(&server)
        .await;
    let host = server.uri();
    for t in ["search", "movie"] {
        Mock::given(method("GET"))
            .and(path("/api"))
            .and(query_param("t", t))
            .respond_with(Feed { items: feed_items(&host, releases) })
            .mount(&server)
            .await;
    }
    for (i, (_, nzb)) in releases.iter().enumerate() {
        Mock::given(method("GET"))
            .and(path_regex(format!(r"^/nzb/{i}\.nzb$")))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("content-type", "application/x-nzb")
                    .set_body_string(nzb.clone()),
            )
            .mount(&server)
            .await;
    }
    server
}

/// A tiny HTTP client for seeding: one cookie, always the right Origin.
struct Seeder {
    client: reqwest::Client,
    base: String,
    cookie: Option<String>,
}

impl Seeder {
    async fn post(&mut self, path: &str, body: Value) -> Value {
        let mut req = self.client.post(format!("{}{path}", self.base)).header("origin", &self.base).json(&body);
        if let Some(c) = &self.cookie {
            req = req.header("cookie", c);
        }
        let resp = req.send().await.expect("request");
        if let Some(set) = resp.headers().get("set-cookie").and_then(|v| v.to_str().ok()) {
            self.cookie = set.split(';').next().map(str::to_owned);
        }
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        assert!(status.is_success(), "POST {path}: {status} {text}");
        serde_json::from_str(&text).unwrap_or(Value::Null)
    }
}

#[tokio::main]
async fn main() {
    predatarr::tls::install_provider();
    let news = News::new();
    let av1 = post_film(&news, "av1-", "Demo.Film.AV1.FLAC.mkv", AV1);
    let h264 = post_film(&news, "h264-", "Demo.Film.H264.AAC.mkv", H264);
    let dual = post_film(&news, "dual-", "Demo.Film.AV1.Dual.mkv", AV1_DUAL);
    let xvid = post_film(&news, "xvid-", "Demo.Film.XviD.avi", XVID);
    let ac3 = post_film(&news, "ac3-", "Demo.Film.AV1.AC3.mkv", AV1_AC3);
    // A slow provider: every article takes this long.
    if let Some(ms) = std::env::var("DEMO_ARTICLE_MS").ok().and_then(|m| m.parse().ok()) {
        *news.body_delay.lock().unwrap() = std::time::Duration::from_millis(ms);
    }
    let (news_port, ca) = serve_tls(&news).await;
    let mut releases = vec![
        ("Demo.Film.2020.1080p.WEB.AV1-FLAC", av1),
        ("Demo.Film.2020.1080p.WEB.H264-AAC", h264),
        ("Demo.Film.2020.1080p.WEB.AV1-DUAL", dual),
        ("Demo.Film.2020.DVDRip.XviD-MP3", xvid),
        ("Demo.Film.2020.1080p.WEB.AV1-AC3", ac3),
    ];
    // A longer film from outside the repository (docs/specs/streaming-probe/subs_film.sh).
    if let Ok(path) = std::env::var("DEMO_FILM") {
        let film = std::fs::read(path).expect("DEMO_FILM");
        releases
            .push(("Demo.Film.2020.1080p.WEB.AV1-LONG", post_film(&news, "long-", "Demo.Film.AV1.Long.mkv", &film)));
    }
    let indexer = newznab(&releases).await;

    let port: u16 = std::env::var("DEMO_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(0);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let base = format!("http://{addr}");

    let data_dir = std::env::var("DEMO_DATA").unwrap_or_else(|_| "/tmp/stream-demo".to_owned());
    std::fs::create_dir_all(&data_dir).expect("data dir");
    let env: HashMap<String, String> =
        [("PREDATARR_SECRET_KEY_FILE", "/unused".to_owned()), ("PREDATARR_DATA_DIR", data_dir)]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
    let cfg = Config::from_lookup(|k| env.get(k).cloned()).expect("config");
    let pool = db::open_memory().await.expect("db");
    let state = AppState::new(pool, cfg, SecretKey::from_bytes([0; 32]), HttpClient::new(None).expect("client"));
    db::auth::insert_user(&state.db, "admin", &users::hash_password(PASSWORD), predatarr::now())
        .await
        .expect("user")
        .expect("new user");
    let web = std::env::var("WEB_DIST").ok().map(std::path::PathBuf::from);
    let app = http::router(state, web.as_deref());
    tokio::spawn(async move {
        axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await.expect("serve");
    });

    let mut s = Seeder { client: reqwest::Client::new(), base: base.clone(), cookie: None };
    s.post("/api/v1/auth/login", json!({ "username": "admin", "password": PASSWORD })).await;
    s.post(
        "/api/v1/indexers",
        json!({ "name": "demo-nzb", "protocol": "usenet", "base_url": indexer.uri(), "allow_http": true, "api_key": UPSTREAM_KEY }),
    )
    .await;
    s.post(
        "/api/v1/usenet/providers",
        json!({ "name": "demo-news", "host": "localhost", "port": news_port, "username": "u", "password": "pw", "ca_pem": ca, "max_connections": 8 }),
    )
    .await;
    println!("READY {}", json!({ "base": base, "username": "admin", "password": PASSWORD }));
    std::future::pending::<()>().await;
}
