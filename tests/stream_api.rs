//! `/api/v1/stream`: a release found with the manual search plays through predatarr
//! (docs/specs/streaming.md §9.3). The chain is real: a mock Newznab indexer, a mock news server
//! behind TLS, the provider settings, the search token, the session, then the HLS routes.

mod common;

use std::time::Duration;

use axum::http::{Method, StatusCode};
use common::*;
use http_body_util::BodyExt;
use predatarr::usenet::mock::{Fault, MockServer as News, serve_tls};
use serde_json::{Value, json};
use tower::ServiceExt;
use wiremock::matchers::{method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const FILM: &[u8] = include_bytes!("fixtures/mkv/h264_aac_ac3_srt.mkv");
const UPSTREAM_KEY: &str = "UPSTREAMKEY123";
const PART: usize = 20_000;

/// Posts `data` as yEnc parts on the news server and returns the NZB that lists them.
fn post_film(news: &std::sync::Arc<News>, prefix: &str, name: &str, data: &[u8]) -> String {
    let total = data.len().div_ceil(PART);
    let mut segs = String::new();
    for n in 1..=total {
        let (start, end) = ((n - 1) * PART, (n * PART).min(data.len()));
        let id = format!("{prefix}{n}@t");
        news.add_part(&id, name, data.len() as u64, (n as u32, total as u32), start as u64, &data[start..end]);
        segs += &format!(r#"<segment bytes="{}" number="{n}">{id}</segment>"#, end - start);
    }
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE nzb PUBLIC "-//newzBin//DTD NZB 1.1//EN" "http://www.newzbin.com/DTD/nzb/nzb-1.1.dtd">
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"><file poster="p" date="1" subject="[1/1] - &quot;{name}&quot; yEnc (1/{total})"><groups><group>alt.binaries.x</group></groups><segments>{segs}</segments></file></nzb>"#
    )
}

const CAPS: &str = r#"<?xml version="1.0"?><caps><server title="mock"/><limits max="100" default="100"/>
<searching><search available="yes" supportedParams="q"/><movie-search available="yes" supportedParams="q"/></searching>
<categories><category id="2000" name="Movies"><subcat id="2040" name="Movies/HD"/></category></categories></caps>"#;

/// A Newznab indexer with two releases whose NZBs it serves.
async fn newznab(nzbs: [String; 2]) -> MockServer {
    newznab_titled(nzbs, "Some.Movie.2020.1080p.WEB.x264-GRP0").await
}

/// The same, the first release under this title (an indexer may end it with `{{key}}`).
async fn newznab_titled(nzbs: [String; 2], title0: &str) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "caps"))
        .respond_with(ResponseTemplate::new(200).insert_header("content-type", "application/xml").set_body_string(CAPS))
        .mount(&server)
        .await;
    let host = server.uri();
    let items: String = (0..2)
        .map(|i| {
            let title = if i == 0 { title0.to_owned() } else { format!("Some.Movie.2020.1080p.WEB.x264-GRP{i}") };
            format!(
                r#"<item><title>{title}</title><guid>nzb-{i}</guid>
<link>{host}/nzb/{i}.nzb?apikey={UPSTREAM_KEY}</link><pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate><size>{size}</size><category>2040</category>
<enclosure url="{host}/nzb/{i}.nzb?apikey={UPSTREAM_KEY}" length="{size}" type="application/x-nzb"/></item>"#,
                size = 1_500_000_000u64 + i
            )
        })
        .collect();
    let feed = format!(r#"<?xml version="1.0"?><rss version="2.0"><channel><title>m</title>{items}</channel></rss>"#);
    for t in ["search", "movie"] {
        Mock::given(method("GET"))
            .and(path("/api"))
            .and(query_param("t", t))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("content-type", "application/xml")
                    .set_body_string(feed.clone()),
            )
            .mount(&server)
            .await;
    }
    for (i, nzb) in nzbs.into_iter().enumerate() {
        Mock::given(method("GET"))
            .and(path_regex(format!(r"^/nzb/{i}\.nzb$")))
            .respond_with(
                ResponseTemplate::new(200).insert_header("content-type", "application/x-nzb").set_body_string(nzb),
            )
            .mount(&server)
            .await;
    }
    server
}

struct Rig {
    app: TestApp,
    cookie: String,
    indexer: i64,
    tokens: Vec<String>,
    _newznab: MockServer,
    news: std::sync::Arc<News>,
}

async fn rig(with_provider: bool) -> Rig {
    let news = News::new();
    let a = post_film(&news, "a-", "Film.A.mkv", FILM);
    let b = post_film(&news, "b-", "Film.B.mkv", FILM);
    let (port, ca) = serve_tls(&news).await;
    let indexer_server = newznab([a, b]).await;
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let created = app
        .send(
            post(
                "/api/v1/indexers",
                json!({ "name": "nzb", "protocol": "usenet", "base_url": indexer_server.uri(), "allow_http": true, "api_key": UPSTREAM_KEY }),
            )
            .cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.raw);
    let indexer = created.body["id"].as_i64().unwrap();
    if with_provider {
        let p = app
            .send(
                post(
                    "/api/v1/usenet/providers",
                    json!({ "name": "local", "host": "localhost", "port": port, "username": "u", "password": "pw", "ca_pem": ca, "max_connections": 8 }),
                )
                .cookie(&cookie),
            )
            .await;
        assert_eq!(p.status, StatusCode::CREATED, "{}", p.raw);
    }
    let found = run_search(&app, &cookie, json!({ "q": "Some Movie" })).await;
    assert_eq!(found.status, StatusCode::OK, "{}", found.raw);
    let tokens = found.body["releases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["download"].as_str().unwrap().rsplit('/').next().unwrap().to_owned())
        .collect();
    Rig { app, cookie, indexer, tokens, _newznab: indexer_server, news }
}

impl Rig {
    async fn start(&self, token: &str) -> Resp {
        self.app
            .send(post("/api/v1/stream", json!({ "indexer": self.indexer, "token": token })).cookie(&self.cookie))
            .await
    }

    async fn get(&self, path: &str) -> Resp {
        self.app.send(get(path).cookie(&self.cookie)).await
    }

    async fn until_done(&self, id: &str) -> Value {
        for _ in 0..600 {
            let r = self.get(&format!("/api/v1/stream/{id}")).await;
            assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
            if matches!(r.body["phase"].as_str(), Some("ready" | "failed")) {
                return r.body;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the stream did not finish preparing");
    }
}

#[tokio::test]
async fn a_release_from_the_search_plays_through_the_hls_routes() {
    let r = rig(true).await;
    let started = r.start(&r.tokens[0]).await;
    assert_eq!(started.status, StatusCode::OK, "{}", started.raw);
    let id = started.body["id"].as_str().unwrap().to_owned();
    assert!(!started.raw.contains(UPSTREAM_KEY) && !started.raw.contains("apikey"), "no key in the answer");

    let info = r.until_done(&id).await;
    assert_eq!(info["phase"], "ready", "{info}");
    let ready = &info["ready"];
    assert_eq!(
        (ready["segments"].as_u64(), ready["width"].as_u64(), ready["video_codec"].as_str()),
        (Some(2), Some(320), Some("avc1.64000c"))
    );
    assert_eq!(ready["audio"].as_array().unwrap().len(), 3, "two tracks and the converted AC-3");
    assert_eq!(
        (ready["audio"][2]["codec"].as_str(), ready["audio"][2]["converted_from"].as_u64()),
        (Some("flac"), Some(1))
    );
    assert_eq!(ready["subtitles"].as_array().unwrap().len(), 1);
    assert_eq!(ready["health"]["verdict"], "ok");

    let base = format!("/api/v1/stream/{id}");
    let master = r.get(&format!("{base}/master.m3u8?audio=0")).await;
    assert_eq!(master.status, StatusCode::OK, "{}", master.raw);
    assert_eq!(master.headers["content-type"], "application/vnd.apple.mpegurl");
    assert!(
        master.raw.contains("CODECS=\"avc1.64000c,mp4a.40.2\"") && master.raw.contains("subs/0.m3u8"),
        "{}",
        master.raw
    );

    let media = r.get(&format!("{base}/index.m3u8?audio=0")).await;
    assert_eq!(media.raw.matches("#EXTINF").count(), 2, "{}", media.raw);
    assert!(media.raw.contains("init.mp4?audio=0") && media.raw.contains("seg/1.m4s?audio=0"));

    let init = r.get(&format!("{base}/init.mp4?audio=0")).await;
    assert_eq!((init.status, init.headers["content-type"].to_str().unwrap()), (StatusCode::OK, "video/mp4"));
    assert_eq!(&init.bytes[4..8], b"ftyp");
    assert!(init.headers.get("content-encoding").is_none(), "media is never gzipped");

    let seg = r.get(&format!("{base}/seg/1.m4s?audio=0")).await;
    assert_eq!(seg.status, StatusCode::OK);
    assert_eq!(&seg.bytes[4..8], b"moof");
    assert!(seg.headers["cache-control"].to_str().unwrap().starts_with("private"));
    // A range inside a segment, as a seeking player sends it.
    assert_eq!(seg.headers["accept-ranges"], "bytes");
    let part =
        r.app.send(get(&format!("{base}/seg/1.m4s?audio=0")).cookie(&r.cookie).header("range", "bytes=8-39")).await;
    assert_eq!(part.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(part.bytes, seg.bytes[8..40]);
    assert_eq!(part.headers["content-range"].to_str().unwrap(), format!("bytes 8-39/{}", seg.bytes.len()));
    let past = r
        .app
        .send(get(&format!("{base}/seg/1.m4s?audio=0")).cookie(&r.cookie).header("range", "bytes=99999999-"))
        .await;
    assert_eq!(past.status, StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(r.get(&format!("{base}/seg/9.m4s?audio=0")).await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.get(&format!("{base}/seg/x.m4s")).await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.get(&format!("{base}/seg/0.m4s?audio=999")).await.status, StatusCode::BAD_REQUEST);

    let subs = r.get(&format!("{base}/subs/0-0.vtt")).await;
    assert_eq!(subs.headers["content-type"], "text/vtt; charset=utf-8");
    assert!(subs.raw.starts_with("WEBVTT") && subs.raw.contains("Hello <i>world</i>"), "{}", subs.raw);
    assert!(r.get(&format!("{base}/subs/0.m3u8")).await.raw.contains("0-0.vtt"));
    assert_eq!(r.get(&format!("{base}/subs/4-0.vtt")).await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.get(&format!("{base}/subs/0-9999.vtt")).await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.get(&format!("{base}/subs/0.vtt")).await.status, StatusCode::NOT_FOUND);

    // The grab went through the indexer's budget and the request log, as a manual download.
    let log = r.get("/api/v1/indexers/requests?source=manual&kind=grab").await;
    assert_eq!(log.body["requests"].as_array().unwrap().len(), 1, "{}", log.raw);

    // Stopping ends it.
    let gone = r.app.send(req(Method::DELETE, &base).cookie(&r.cookie)).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT);
    assert_eq!(r.get(&base).await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.get(&format!("{base}/index.m3u8")).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_video_downloads_whole_and_in_ranges_under_the_release_title() {
    let r = rig(true).await;
    let started = r.start(&r.tokens[0]).await;
    let id = started.body["id"].as_str().unwrap().to_owned();
    assert_eq!(r.until_done(&id).await["phase"], "ready");
    let url = format!("/api/v1/stream/{id}/download");

    let file = r.get(&url).await;
    assert_eq!(file.status, StatusCode::OK);
    assert_eq!(file.bytes, FILM);
    assert_eq!(file.headers["content-type"], "application/octet-stream");
    assert_eq!(file.headers["content-length"].to_str().unwrap(), FILM.len().to_string());
    assert_eq!(file.headers["content-disposition"], "attachment; filename=\"Some.Movie.2020.1080p.WEB.x264-GRP0.mkv\"");
    assert_eq!(file.headers["accept-ranges"], "bytes");
    assert!(file.headers.get("content-encoding").is_none());

    let etag = file.headers["etag"].to_str().unwrap().to_owned();
    let ranged = |range: &'static str, if_range: &str| {
        let mut q = get(&url).cookie(&r.cookie).header("range", range);
        if !if_range.is_empty() {
            q = q.header("if-range", if_range);
        }
        r.app.send(q)
    };
    let part = ranged("bytes=100-199", "").await;
    assert_eq!(part.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(part.bytes, FILM[100..200]);
    assert_eq!(part.headers["content-range"].to_str().unwrap(), format!("bytes 100-199/{}", FILM.len()));
    assert_eq!(part.headers["content-length"], "100");
    let tail = ranged("bytes=150000-", &etag).await;
    assert_eq!((tail.status, tail.bytes.as_slice()), (StatusCode::PARTIAL_CONTENT, &FILM[150_000..]));
    let other = ranged("bytes=100-199", "\"another\"").await;
    assert_eq!((other.status, other.bytes.len()), (StatusCode::OK, FILM.len()), "another file is sent whole");
    let past = ranged("bytes=99999999-", "").await;
    assert_eq!(past.status, StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(past.headers["content-range"].to_str().unwrap(), format!("bytes */{}", FILM.len()));

    // It stays with its owner, and the name stays in that one header.
    r.app.add_user("other", "other-password-1").await;
    let other = r.app.login_as("other", "other-password-1").await;
    assert_eq!(r.app.send(get(&url)).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.app.send(get(&url).cookie(&other)).await.status, StatusCode::NOT_FOUND);
    let diag = ai_streams(&r, &id).await;
    assert_eq!(diag["session"]["counters"]["downloads"], 0, "{diag}");
    assert!(!diag.to_string().contains("Some.Movie"), "{diag}");
}

#[tokio::test]
async fn a_download_is_cut_where_the_provider_has_nothing_and_the_page_can_tell() {
    // Padding after the film's end: nothing plays it, so no article of it is cached before the download.
    let mut padded = FILM.to_vec();
    padded.resize(FILM.len() + 20 * PART, 7);
    let r = rig_for([("Film.A.mkv", &padded), ("Film.B.mkv", FILM)]).await;
    let started = r.start(&r.tokens[0]).await;
    let id = started.body["id"].as_str().unwrap().to_owned();
    assert_eq!(r.until_done(&id).await["phase"], "ready");
    for n in 15..=25 {
        r.news.fault(&format!("a-{n}@t"), Fault::Missing);
    }

    let request = axum::http::Request::get(format!("/api/v1/stream/{id}/download"))
        .header("cookie", &r.cookie)
        .extension(axum::extract::ConnectInfo("127.0.0.1:1".parse::<std::net::SocketAddr>().unwrap()))
        .body(axum::body::Body::empty())
        .unwrap();
    let resp = r.app.router.clone().oneshot(request).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "the head is out before the gap is known");
    assert!(resp.into_body().collect().await.is_err(), "a body that errors never reaches its length");

    let info = r.get(&format!("/api/v1/stream/{id}")).await;
    assert_eq!(info.body["download_stopped"], true, "{}", info.raw);
}

#[tokio::test]
async fn starting_the_same_release_again_joins_it_and_a_second_one_is_limited() {
    let r = rig(true).await;
    let first = r.start(&r.tokens[0]).await;
    let again = r.start(&r.tokens[0]).await;
    assert_eq!(first.body["id"], again.body["id"], "same release, same stream");
    let other = r.start(&r.tokens[1]).await;
    assert_eq!(other.status, StatusCode::TOO_MANY_REQUESTS, "{}", other.raw);
    assert_eq!(other.code(), "stream_limit");
    // Stopping the first frees the slot.
    let id = first.body["id"].as_str().unwrap();
    assert_eq!(
        r.app.send(req(Method::DELETE, &format!("/api/v1/stream/{id}")).cookie(&r.cookie)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(r.start(&r.tokens[1]).await.status, StatusCode::OK);
}

#[tokio::test]
async fn it_needs_a_login_a_provider_and_a_usenet_release() {
    let r = rig(false).await;
    let anon = r.app.send(post("/api/v1/stream", json!({ "indexer": r.indexer, "token": r.tokens[0] }))).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
    for p in [
        "/api/v1/stream/abc",
        "/api/v1/stream/abc/index.m3u8",
        "/api/v1/stream/abc/seg/0.m4s",
        "/api/v1/stream/abc/subs/0-0.vtt",
    ] {
        assert_eq!(r.app.send(get(p)).await.status, StatusCode::UNAUTHORIZED, "{p}");
    }
    assert_eq!(r.app.send(req(Method::DELETE, "/api/v1/stream/abc")).await.status, StatusCode::UNAUTHORIZED);

    let none = r.start(&r.tokens[0]).await;
    assert_eq!(none.status, StatusCode::BAD_REQUEST, "{}", none.raw);
    assert!(none.raw.contains("provider"), "{}", none.raw);

    for bad in [
        json!({ "indexer": r.indexer, "token": "" }),
        json!({ "indexer": r.indexer, "token": "x".repeat(5000) }),
        json!({ "indexer": r.indexer, "token": "ab", "extra": 1 }),
    ] {
        assert_eq!(
            r.app.send(post("/api/v1/stream", bad.clone()).cookie(&r.cookie)).await.status,
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }
    assert_eq!(r.start("00ff").await.status, StatusCode::NOT_FOUND, "a forged token");
    let zero = r.app.send(post("/api/v1/stream", json!({ "indexer": 0, "token": "ab" })).cookie(&r.cookie)).await;
    assert_eq!(zero.status, StatusCode::NOT_FOUND, "an id that cannot exist");

    // Unknown or malformed ids are 404, never an error that tells more.
    for id in ["nope", &"a".repeat(200), "x%2Fy"] {
        assert_eq!(r.get(&format!("/api/v1/stream/{id}")).await.status, StatusCode::NOT_FOUND, "{id}");
    }
}

#[tokio::test]
async fn an_unusable_release_fails_with_a_code_and_no_internal_detail() {
    let r = rig(true).await;
    // Nothing on the news server behind the second release's articles.
    for n in 1..=FILM.len().div_ceil(PART) {
        r.news.fault(&format!("b-{n}@t"), predatarr::usenet::mock::Fault::Missing);
    }
    let started = r.start(&r.tokens[1]).await;
    let info = r.until_done(started.body["id"].as_str().unwrap()).await;
    assert_eq!(info["phase"], "failed", "{info}");
    assert_eq!(info["failure"]["code"], "incomplete");
    let text = info.to_string();
    assert!(!text.contains("b-1@t") && !text.contains("Film.B"), "no message ids or file names: {text}");
    // The media routes of a stream that is not ready say so.
    let id = started.body["id"].as_str().unwrap();
    assert_eq!(r.get(&format!("/api/v1/stream/{id}/index.m3u8")).await.status, StatusCode::CONFLICT);
}

// ---- the read-only AI API's view of the streaming flow (docs/specs/streaming.md §13) ----

/// The AI API's view of one stream.
async fn ai_streams(r: &Rig, id: &str) -> Value {
    let key = r.app.send(post("/api/v1/ai-keys", json!({ "name": "t" })).cookie(&r.cookie)).await;
    assert_eq!(key.status, StatusCode::CREATED, "{}", key.raw);
    ai(r, key.body["key"].as_str().unwrap(), &format!("/streams/{id}")).await.body
}

async fn ai(r: &Rig, key: &str, path: &str) -> Resp {
    r.app.send(get(&format!("/api/v1/ai{path}")).header("authorization", &format!("Bearer {key}"))).await
}

#[tokio::test]
async fn the_ai_api_shows_the_whole_streaming_flow_without_secrets() {
    let r = rig(true).await;
    let made = r.app.send(post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(&r.cookie)).await;
    let key = made.body["key"].as_str().unwrap().to_owned();

    // Before anything was started there is no registry, and the settings are visible.
    let idle = ai(&r, &key, "/streams").await;
    assert_eq!(idle.status, StatusCode::OK, "{}", idle.raw);
    assert_eq!((idle.body["built"].as_bool(), idle.body["sessions"].as_array().map(Vec::len)), (Some(false), Some(0)));
    let rt = ai(&r, &key, "/usenet/runtime").await;
    assert_eq!(rt.body["registry_built"], false);
    assert_eq!(rt.body["configured"][0]["name"], "local");
    assert_eq!(rt.body["configured"][0]["has_ca"], true);
    assert_eq!(ai(&r, &key, "/streams/nope").await.status, StatusCode::NOT_FOUND);

    // A stream that works.
    let ok = r.start(&r.tokens[0]).await;
    let ok_id = ok.body["id"].as_str().unwrap().to_owned();
    assert_eq!(r.until_done(&ok_id).await["phase"], "ready");
    r.get(&format!("/api/v1/stream/{ok_id}/seg/0.m4s?audio=0")).await;
    // The owner sees how it went, and the providers without their error text.
    let seen = r.get(&format!("/api/v1/stream/{ok_id}")).await;
    assert!(seen.body["file_name"].as_str().unwrap().contains("Film.A"), "{}", seen.raw);
    let progress = &seen.body["progress"];
    assert_eq!(progress["file"]["container"], "ebml");
    assert_eq!(progress["file"]["packing"], "file");
    assert_eq!(progress["segments_built"], 1);
    assert_eq!(progress["providers"][0]["name"], "local");
    assert_eq!(progress["providers"][0]["breaker"], "closed");
    assert!(progress["providers"][0].get("last_error").is_none(), "{}", seen.raw);
    let live = ai(&r, &key, "/streams").await;
    assert_eq!((live.body["built"].as_bool(), live.body["providers"][0].as_str()), (Some(true), Some("local")));
    let s = &live.body["sessions"][0];
    assert_eq!(
        (s["id"].as_str(), s["owner"].as_str(), s["phase"].as_str()),
        (Some(ok_id.as_str()), Some("user:admin"), Some("ready"))
    );
    assert_eq!(s["indexer_id"], r.indexer);
    let phases: Vec<&str> = s["timeline"].as_array().unwrap().iter().map(|p| p["phase"].as_str().unwrap()).collect();
    assert_eq!(phases, ["fetching_nzb", "probing", "checking", "opening", "ready"]);
    assert_eq!(s["nzb"]["files"], 1);
    assert!(s["nzb"]["listed"].as_array().unwrap().is_empty(), "the list view is short");
    assert_eq!(s["counters"]["segments_served"], 1);
    let pool = &live.body["fetch"]["providers"][0];
    assert_eq!(pool["name"], "local");
    assert!(pool["dials_ok"].as_u64().unwrap() >= 1 && pool["breaker"] == "closed", "{pool}");
    assert!(live.body["fetch"]["fetched"].as_u64().unwrap() > 0);

    let one = ai(&r, &key, &format!("/streams/{ok_id}")).await;
    assert_eq!(one.body["running"], true);
    let d = &one.body["session"];
    assert!(d["nzb"]["listed"][0]["parts"].as_u64().unwrap() > 0);
    assert_eq!(d["release"]["kind"], "ebml");
    assert!(d["release"]["media_files"][0]["size"].as_u64().unwrap() > 0);
    // A stream comes from a manual search: nothing the AI API shows names what was watched.
    for shown in [&one.raw, &live.raw] {
        assert!(!shown.contains("Film.A"), "{shown}");
        assert!(!shown.contains("release_key"), "{shown}");
    }
    assert_eq!(d["health"]["verdict"], "ok");
    assert_eq!(d["plan_ms"].as_array().unwrap().len(), 2);
    assert_eq!(d["ready"]["video_codec"], "avc1.64000c");

    // Stopping it moves it to the history; the failing one is then explained, not just refused.
    assert_eq!(
        r.app.send(req(Method::DELETE, &format!("/api/v1/stream/{ok_id}")).cookie(&r.cookie)).await.status,
        StatusCode::NO_CONTENT
    );
    for n in 1..=FILM.len().div_ceil(PART) {
        r.news.fault(&format!("b-{n}@t"), predatarr::usenet::mock::Fault::Missing);
    }
    let bad = r.start(&r.tokens[1]).await;
    let bad_id = bad.body["id"].as_str().unwrap().to_owned();
    assert_eq!(r.until_done(&bad_id).await["failure"]["code"], "incomplete");
    let failed = ai(&r, &key, &format!("/streams/{bad_id}")).await;
    let f = &failed.body["session"];
    assert_eq!(f["failure"]["code"], "incomplete");
    assert!(f["failure"]["message"].as_str().unwrap().contains("Try another result"));
    let detail = f["failure"]["detail"].as_str().unwrap_or("");
    assert!(!detail.is_empty(), "the internal detail is there: {f}");
    assert_eq!(f["nzb"]["files"], 1);
    // The normal API never shows that detail.
    assert!(!r.get(&format!("/api/v1/stream/{bad_id}")).await.raw.contains(detail));

    let hist = ai(&r, &key, "/streams/history").await;
    assert_eq!(hist.body["count"], 1, "{}", hist.raw);
    for shown in [&failed.raw, &hist.raw] {
        assert!(!shown.contains("Film."), "{shown}");
    }
    // Neither does the log, which the release's failed health check reached, nor the request log.
    let logs = ai(&r, &key, "/logs?level=debug&limit=1000").await;
    assert!(!logs.raw.contains("Film."), "{}", logs.raw);
    r.app.state.indexers.flush().await;
    let grabs = r.app.send(get("/api/v1/indexers/requests?source=manual&kind=grab").cookie(&r.cookie)).await;
    let rows = grabs.body["requests"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{}", grabs.raw);
    assert!(rows.iter().all(|row| row["title"].is_null() && row["query"].is_null()), "{}", grabs.raw);
    assert_eq!(
        (hist.body["history"][0]["id"].as_str(), hist.body["history"][0]["ended_by"].as_str()),
        (Some(ok_id.as_str()), Some("stopped"))
    );
    let ended = ai(&r, &key, &format!("/streams/{ok_id}")).await;
    assert_eq!(
        (ended.body["running"].as_bool(), ended.body["session"]["ended_by"].as_str()),
        (Some(false), Some("stopped"))
    );

    // Retrying the failed release after it was repaired starts afresh instead of returning the failure.
    for n in 1..=FILM.len().div_ceil(PART) {
        r.news.clear_fault(&format!("b-{n}@t"));
    }
    let again = r.start(&r.tokens[1]).await;
    assert_ne!(again.body["id"], bad.body["id"]);
    assert_eq!(r.until_done(again.body["id"].as_str().unwrap()).await["phase"], "ready");
    let hist = ai(&r, &key, "/streams/history").await;
    assert_eq!(hist.body["history"][0]["ended_by"], "retried");

    // The runtime view, the settings and the guide; none holds a secret.
    let rt = ai(&r, &key, "/usenet/runtime").await;
    assert_eq!(
        (rt.body["registry_built"].as_bool(), rt.body["registry_matches_settings"].as_bool()),
        (Some(true), Some(true))
    );
    assert_eq!(ai(&r, &key, "/usenet/providers").await.body[0]["has_password"], true);
    assert_eq!(ai(&r, &key, "/usenet/guide").await.status, StatusCode::OK);
    for path in ["/streams", "/streams/history", "/usenet/runtime", "/usenet/providers", "/usenet/guide"] {
        let resp = ai(&r, &key, path).await;
        for secret in [UPSTREAM_KEY, key.as_str(), r.tokens[0].as_str(), r.tokens[1].as_str(), "BEGIN CERTIFICATE"] {
            assert!(!resp.raw.contains(secret), "{path} leaks {secret}");
        }
    }

    // Read-only like the rest of the AI API, and closed to everything but an AI key.
    for p in ["/streams", "/streams/history", "/usenet/runtime"] {
        assert_eq!(
            r.app
                .send(req(Method::POST, &format!("/api/v1/ai{p}")).header("authorization", &format!("Bearer {key}")))
                .await
                .status,
            StatusCode::METHOD_NOT_ALLOWED
        );
        assert_eq!(r.app.send(get(&format!("/api/v1/ai{p}")).cookie(&r.cookie)).await.status, StatusCode::UNAUTHORIZED);
    }
    let index = ai(&r, &key, "").await;
    let paths: Vec<&str> =
        index.body["endpoints"].as_array().unwrap().iter().map(|e| e["path"].as_str().unwrap()).collect();
    for p in [
        "/api/v1/ai/streams",
        "/api/v1/ai/streams/{id}",
        "/api/v1/ai/streams/history",
        "/api/v1/ai/usenet/runtime",
        "/api/v1/ai/usenet/providers",
        "/api/v1/ai/usenet/guide",
    ] {
        assert!(paths.contains(&p), "{p} is listed in the index");
    }

    // The AI view of the settings omits the account name.
    assert!(ai(&r, &key, "/usenet/providers").await.body[0].get("username").is_none());

    // Deleting the provider ends the stream that runs on it.
    let gone = r.app.send(req(Method::DELETE, "/api/v1/usenet/providers/1").cookie(&r.cookie)).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.raw);
    let hist = ai(&r, &key, "/streams/history").await;
    assert_eq!(hist.body["history"][0]["ended_by"], "settings_changed");
}

// ---- an MP4 release plays through the same chain (docs/specs/streaming.md §14) ----

const MP4_FILM: &[u8] = include_bytes!("fixtures/mp4/h264_aac_ac3_moovend.mp4");

#[tokio::test]
async fn an_mp4_release_plays_through_the_hls_routes_and_shows_in_the_ai_api() {
    let news = News::new();
    let a = post_film(&news, "a-", "Film.A.mp4", MP4_FILM);
    let b = post_film(&news, "b-", "Film.B.mp4", MP4_FILM);
    let (port, ca) = serve_tls(&news).await;
    let indexer_server = newznab([a, b]).await;
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let created = app
        .send(
            post(
                "/api/v1/indexers",
                json!({ "name": "nzb", "protocol": "usenet", "base_url": indexer_server.uri(), "allow_http": true, "api_key": UPSTREAM_KEY }),
            )
            .cookie(&cookie),
        )
        .await;
    let indexer = created.body["id"].as_i64().unwrap();
    let p = app
        .send(
            post(
                "/api/v1/usenet/providers",
                json!({ "name": "local", "host": "localhost", "port": port, "username": "u", "password": "pw", "ca_pem": ca }),
            )
            .cookie(&cookie),
        )
        .await;
    assert_eq!(p.status, StatusCode::CREATED, "{}", p.raw);
    let found = run_search(&app, &cookie, json!({ "q": "Some Movie" })).await;
    let token = found.body["releases"][0]["download"].as_str().unwrap().rsplit('/').next().unwrap().to_owned();
    let r = Rig { app, cookie, indexer, tokens: vec![token.clone()], _newznab: indexer_server, news };

    let id = r.start(&token).await.body["id"].as_str().unwrap().to_owned();
    let info = r.until_done(&id).await;
    assert_eq!(info["phase"], "ready", "{info}");
    let ready = &info["ready"];
    assert_eq!(
        (ready["video_codec"].as_str(), ready["segments"].as_u64(), ready["audio"].as_array().map(Vec::len)),
        (Some("avc1.64000c"), Some(2), Some(3))
    );
    assert_eq!(ready["audio"][1]["language"], "deu");
    assert_eq!(ready["subtitles"].as_array().unwrap().len(), 0);

    let base = format!("/api/v1/stream/{id}");
    assert!(r.get(&format!("{base}/master.m3u8?audio=1")).await.raw.contains("CODECS=\"avc1.64000c,ac-3\""));
    let init = r.get(&format!("{base}/init.mp4?audio=0")).await;
    assert_eq!(&init.bytes[4..8], b"ftyp");
    let seg = r.get(&format!("{base}/seg/1.m4s?audio=1")).await;
    assert_eq!((seg.status, &seg.bytes[4..8]), (StatusCode::OK, &b"moof"[..]));

    let made = r.app.send(post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(&r.cookie)).await;
    let key = made.body["key"].as_str().unwrap().to_owned();
    let one = ai(&r, &key, &format!("/streams/{id}")).await;
    let d = &one.body["session"];
    assert_eq!(d["release"]["kind"], "mp4");
    assert_eq!(d["health"]["verdict"], "ok");
}

// ---- a film inside a 7z archive plays through the same chain (docs/specs/streaming.md §15.4) ----

async fn rig_for(files: [(&str, &[u8]); 2]) -> Rig {
    let news = News::new();
    let a = post_film(&news, "a-", files[0].0, files[0].1);
    let b = post_film(&news, "b-", files[1].0, files[1].1);
    rig_nzbs(news, [a, b], "Some.Movie.2020.1080p.WEB.x264-GRP0").await
}

/// A rig over ready-made NZBs (so a test can give one a password) and a title for the first release.
async fn rig_nzbs(news: std::sync::Arc<News>, nzbs: [String; 2], title0: &str) -> Rig {
    let (port, ca) = serve_tls(&news).await;
    let indexer_server = newznab_titled(nzbs, title0).await;
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let created = app
        .send(
            post(
                "/api/v1/indexers",
                json!({ "name": "nzb", "protocol": "usenet", "base_url": indexer_server.uri(), "allow_http": true, "api_key": UPSTREAM_KEY }),
            )
            .cookie(&cookie),
        )
        .await;
    let indexer = created.body["id"].as_i64().unwrap();
    let p = app
        .send(
            post(
                "/api/v1/usenet/providers",
                json!({ "name": "local", "host": "localhost", "port": port, "username": "u", "password": "pw", "ca_pem": ca }),
            )
            .cookie(&cookie),
        )
        .await;
    assert_eq!(p.status, StatusCode::CREATED, "{}", p.raw);
    let found = run_search(&app, &cookie, json!({ "q": "Some Movie" })).await;
    let token = found.body["releases"][0]["download"].as_str().unwrap().rsplit('/').next().unwrap().to_owned();
    Rig { app, cookie, indexer, tokens: vec![token], _newznab: indexer_server, news }
}

#[tokio::test]
async fn a_film_in_a_7z_archive_plays_stored_and_lzma2_compressed() {
    let stored: &[u8] = include_bytes!("fixtures/7z/streamfilm_copy.7z");
    let packed: &[u8] = include_bytes!("fixtures/7z/streamfilm_lzma2.7z");
    assert!(packed.len() < stored.len(), "the fixture is really compressed");
    for (label, archive) in [("stored", stored), ("lzma2", packed)] {
        let r = rig_for([("Film.A.7z", archive), ("Film.B.7z", archive)]).await;
        let token = r.tokens[0].clone();
        let id = r.start(&token).await.body["id"].as_str().unwrap().to_owned();
        let info = r.until_done(&id).await;
        assert_eq!(info["phase"], "ready", "{label}: {info}");
        assert_eq!(info["ready"]["video_codec"], "avc1.64000c", "{label}");
        let base = format!("/api/v1/stream/{id}");
        let init = r.get(&format!("{base}/init.mp4?audio=0")).await;
        assert_eq!(&init.bytes[4..8], b"ftyp", "{label}");
        let seg = r.get(&format!("{base}/seg/1.m4s?audio=0")).await;
        assert_eq!((seg.status, &seg.bytes[4..8]), (StatusCode::OK, &b"moof"[..]), "{label}");
        // a later segment too, which after a restart-free forward skip must decode the same
        let last = info["ready"]["segments"].as_u64().unwrap() - 1;
        let seg = r.get(&format!("{base}/seg/{last}.m4s?audio=0")).await;
        assert_eq!((seg.status, &seg.bytes[4..8]), (StatusCode::OK, &b"moof"[..]), "{label} last segment");

        let made = r.app.send(post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(&r.cookie)).await;
        let key = made.body["key"].as_str().unwrap().to_owned();
        let one = ai(&r, &key, &format!("/streams/{id}")).await;
        let d = &one.body["session"];
        assert_eq!(d["release"]["kind"], "ebml");
        assert_eq!(d["health"]["verdict"], "ok", "{label}");
    }
}

// ---- an MPEG-TS release plays through the same chain (docs/specs/streaming.md §15.2) ----

const TS_FILM: &[u8] = include_bytes!("fixtures/ts/h264_aac_eac3.ts");

#[tokio::test]
async fn an_mpeg_ts_release_plays_through_the_hls_routes_and_shows_in_the_ai_api() {
    let news = News::new();
    let a = post_film(&news, "a-", "Film.A.ts", TS_FILM);
    let b = post_film(&news, "b-", "Film.B.ts", TS_FILM);
    let (port, ca) = serve_tls(&news).await;
    let indexer_server = newznab([a, b]).await;
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let created = app
        .send(
            post(
                "/api/v1/indexers",
                json!({ "name": "nzb", "protocol": "usenet", "base_url": indexer_server.uri(), "allow_http": true, "api_key": UPSTREAM_KEY }),
            )
            .cookie(&cookie),
        )
        .await;
    let indexer = created.body["id"].as_i64().unwrap();
    let p = app
        .send(
            post(
                "/api/v1/usenet/providers",
                json!({ "name": "local", "host": "localhost", "port": port, "username": "u", "password": "pw", "ca_pem": ca }),
            )
            .cookie(&cookie),
        )
        .await;
    assert_eq!(p.status, StatusCode::CREATED, "{}", p.raw);
    let found = run_search(&app, &cookie, json!({ "q": "Some Movie" })).await;
    let token = found.body["releases"][0]["download"].as_str().unwrap().rsplit('/').next().unwrap().to_owned();
    let r = Rig { app, cookie, indexer, tokens: vec![token.clone()], _newznab: indexer_server, news };

    let id = r.start(&token).await.body["id"].as_str().unwrap().to_owned();
    let info = r.until_done(&id).await;
    assert_eq!(info["phase"], "ready", "{info}");
    let ready = &info["ready"];
    assert_eq!(
        (ready["video_codec"].as_str(), ready["segments"].as_u64(), ready["audio"].as_array().map(Vec::len)),
        (Some("avc1.64000c"), Some(3), Some(2))
    );
    assert_eq!(ready["audio"][1]["language"], "deu");
    assert_eq!(ready["subtitles"].as_array().unwrap().len(), 0);

    let base = format!("/api/v1/stream/{id}");
    assert!(r.get(&format!("{base}/master.m3u8?audio=1")).await.raw.contains("CODECS=\"avc1.64000c,ec-3\""));
    let init = r.get(&format!("{base}/init.mp4?audio=0")).await;
    assert_eq!(&init.bytes[4..8], b"ftyp");
    let seg = r.get(&format!("{base}/seg/1.m4s?audio=1")).await;
    assert_eq!((seg.status, &seg.bytes[4..8]), (StatusCode::OK, &b"moof"[..]));

    let made = r.app.send(post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(&r.cookie)).await;
    let key = made.body["key"].as_str().unwrap().to_owned();
    let one = ai(&r, &key, &format!("/streams/{id}")).await;
    let d = &one.body["session"];
    assert_eq!(d["release"]["kind"], "ts");
    assert_eq!(d["health"]["verdict"], "ok");
}

// ---- AVI and FLV releases play through the same chain (docs/specs/streaming.md §15.3) ----

const AVI_FILM: &[u8] = include_bytes!("fixtures/avi/h264_aac_ac3.avi");
const AVI_XVID: &[u8] = include_bytes!("fixtures/avi/xvid_mp3.avi");
const FLV_FILM: &[u8] = include_bytes!("fixtures/flv/h264_aac.flv");
const FLV_SORENSON: &[u8] = include_bytes!("fixtures/flv/sorenson_mp3.flv");

#[tokio::test]
async fn an_avi_release_plays_and_one_with_xvid_is_converted_unless_the_setting_is_off() {
    let r = rig_for([("Film.A.avi", AVI_FILM), ("Film.B.avi", AVI_FILM)]).await;
    let id = r.start(&r.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    let info = r.until_done(&id).await;
    assert_eq!(info["phase"], "ready", "{info}");
    let ready = &info["ready"];
    assert_eq!((ready["segments"].as_u64(), ready["audio"].as_array().map(Vec::len)), (Some(2), Some(3)));
    assert!(ready["video_codec"].as_str().unwrap().starts_with("avc1.64"));
    let base = format!("/api/v1/stream/{id}");
    assert!(r.get(&format!("{base}/master.m3u8?audio=1")).await.raw.contains("ac-3"));
    let init = r.get(&format!("{base}/init.mp4?audio=0")).await;
    assert_eq!(&init.bytes[4..8], b"ftyp");
    let seg = r.get(&format!("{base}/seg/1.m4s?audio=1")).await;
    assert_eq!((seg.status, &seg.bytes[4..8]), (StatusCode::OK, &b"moof"[..]));

    // XviD is converted to H.264 on the server (docs/specs/streaming.md §17) ...
    let x = rig_for([("Film.A.avi", AVI_XVID), ("Film.B.avi", AVI_XVID)]).await;
    let xid = x.start(&x.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    let conv = x.until_done(&xid).await;
    assert_eq!(conv["phase"], "ready", "{conv}");
    assert!(conv["ready"]["video_codec"].as_str().unwrap().starts_with("avc1.42"), "{conv}");
    assert_eq!(conv["ready"]["video_converted"], true);
    let xbase = format!("/api/v1/stream/{xid}");
    let xinit = x.get(&format!("{xbase}/init.mp4?audio=0")).await;
    assert!(xinit.bytes.windows(4).any(|w| w == b"avcC"), "the init segment describes H.264");
    let xseg = x.get(&format!("{xbase}/seg/0.m4s?audio=0")).await;
    assert_eq!((xseg.status, &xseg.bytes[4..8]), (StatusCode::OK, &b"moof"[..]));
    // ... and the plain H.264 film is not flagged as converted.
    assert_eq!(info["ready"]["video_converted"], false);

    // The setting turns the conversion off: the file is refused by name again.
    let off = x.app.send(patch("/api/v1/usenet/settings", json!({ "convert_video": false })).cookie(&x.cookie)).await;
    assert_eq!((off.status, off.body["convert_video"].clone()), (StatusCode::OK, json!(false)), "{}", off.raw);
    let stop = x.app.send(req(Method::DELETE, &xbase).cookie(&x.cookie)).await;
    assert_eq!(stop.status, StatusCode::NO_CONTENT);
    let again = x.start(&x.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    let failed = x.until_done(&again).await;
    assert_eq!(failed["phase"], "failed", "{failed}");
    assert_eq!(failed["failure"]["code"], "unsupported");
    assert!(failed["failure"]["message"].as_str().unwrap().contains("MPEG-4 part 2"), "{failed}");
    let got = x.app.send(get("/api/v1/usenet/settings").cookie(&x.cookie)).await;
    assert_eq!(got.body["convert_video"], false);
}

#[tokio::test]
async fn an_flv_release_plays_and_one_with_sorenson_video_is_refused_by_name() {
    let r = rig_for([("Film.A.flv", FLV_FILM), ("Film.B.flv", FLV_FILM)]).await;
    let id = r.start(&r.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    let info = r.until_done(&id).await;
    assert_eq!(info["phase"], "ready", "{info}");
    let ready = &info["ready"];
    assert_eq!(ready["video_codec"], "avc1.64000c");
    assert_eq!((ready["segments"].as_u64(), ready["audio"].as_array().map(Vec::len)), (Some(2), Some(1)));
    let base = format!("/api/v1/stream/{id}");
    let init = r.get(&format!("{base}/init.mp4?audio=0")).await;
    assert_eq!(&init.bytes[4..8], b"ftyp");
    let seg = r.get(&format!("{base}/seg/0.m4s?audio=0")).await;
    assert_eq!((seg.status, &seg.bytes[4..8]), (StatusCode::OK, &b"moof"[..]));

    let x = rig_for([("Film.A.flv", FLV_SORENSON), ("Film.B.flv", FLV_SORENSON)]).await;
    let xid = x.start(&x.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    let failed = x.until_done(&xid).await;
    assert_eq!(failed["phase"], "failed", "{failed}");
    assert_eq!(failed["failure"]["code"], "unsupported");
    assert!(failed["failure"]["message"].as_str().unwrap().contains("Sorenson H.263"), "{failed}");

    let made = r.app.send(post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(&r.cookie)).await;
    let key = made.body["key"].as_str().unwrap().to_owned();
    let one = ai(&r, &key, &format!("/streams/{id}")).await;
    assert_eq!(one.body["session"]["release"]["kind"], "flv");
}

// ---- encrypted archives play when the indexer offers the key (docs/specs/streaming.md §18) ----

const ENC_7Z_LZMA2: &[u8] = include_bytes!("fixtures/7z-enc/film_lzma2_aes.7z");
const ENC_RAR5: &[u8] = include_bytes!("fixtures/rar-enc/rar5_hp_m3.rar");
const SEVENZ_PASSWORD: &str = "s3cret-ü";
const RAR_PASSWORD: &str = "Pässwört-ß1";

/// `post_film`'s NZB with the head the indexer's tool writes.
fn with_password(nzb: String, password: &str) -> String {
    nzb.replacen(
        "<nzb xmlns=\"http://www.newzbin.com/DTD/2003/nzb\">",
        &format!(
            "<nzb xmlns=\"http://www.newzbin.com/DTD/2003/nzb\"><head><meta type=\"password\">{password}</meta></head>"
        ),
        1,
    )
}

async fn encrypted_rig(archive: &str, data: &[u8], head_password: Option<&str>, title: &str) -> Rig {
    let news = News::new();
    let a = post_film(&news, "a-", archive, data);
    let a = head_password.map_or(a.clone(), |p| with_password(a, p));
    let b = post_film(&news, "b-", "Other.mkv", FILM);
    rig_nzbs(news, [a, b], title).await
}

#[tokio::test]
async fn encrypted_releases_play_with_the_key_from_the_nzb_or_the_title_and_say_why_when_they_cannot() {
    // The key is in the NZB head: a 7z archive with AES, LZMA2 compressed.
    let r = encrypted_rig("Film.7z", ENC_7Z_LZMA2, Some(SEVENZ_PASSWORD), "Some.Movie.2020.1080p.WEB.x264-GRP0").await;
    let id = r.start(&r.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    let info = r.until_done(&id).await;
    assert_eq!(info["phase"], "ready", "{info}");
    let base = format!("/api/v1/stream/{id}");
    let init = r.get(&format!("{base}/init.mp4?audio=0")).await;
    assert_eq!(&init.bytes[4..8], b"ftyp");
    let seg = r.get(&format!("{base}/seg/0.m4s?audio=0")).await;
    assert_eq!((seg.status, &seg.bytes[4..8]), (StatusCode::OK, &b"moof"[..]));

    // The key never shows in what the AI API tells a debugging agent.
    let made = r.app.send(post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(&r.cookie)).await;
    let key = made.body["key"].as_str().unwrap().to_owned();
    for path in [format!("/streams/{id}"), "/streams".to_owned(), "/usenet/runtime".to_owned()] {
        let answer = ai(&r, &key, &path).await;
        assert!(!answer.raw.contains(SEVENZ_PASSWORD) && !answer.raw.contains("s3cret"), "{path} leaks the key");
    }

    // The key is only at the end of the release title: RAR 5, compressed, headers encrypted too.
    let title = format!("Some.Movie.2020.1080p.WEB.x264-GRP0{{{{{RAR_PASSWORD}}}}}");
    let t = encrypted_rig("Film.rar", ENC_RAR5, None, &title).await;
    let tid = t.start(&t.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    let info = t.until_done(&tid).await;
    assert_eq!(info["phase"], "ready", "{info}");
    assert_eq!(t.get(&format!("/api/v1/stream/{tid}/seg/0.m4s?audio=0")).await.status, StatusCode::OK);
    // ... and the grab in the request log does not hold it.
    t.app.state.indexers.flush().await;
    let logged: Vec<(Option<String>,)> = sqlx::query_as("SELECT title FROM indexer_request WHERE kind = 'grab'")
        .fetch_all(&t.app.state.db)
        .await
        .unwrap();
    assert!(!logged.is_empty(), "the grab was logged, so the check below is not empty");
    assert!(logged.iter().all(|(t,)| t.as_deref().is_none_or(|t| !t.contains(RAR_PASSWORD))), "{logged:?}");

    // A key that does not fit, and no key at all, say so and fail without playing.
    let wrong =
        encrypted_rig("Film.7z", ENC_7Z_LZMA2, Some("not-the-key"), "Some.Movie.2020.1080p.WEB.x264-GRP0").await;
    let wid = wrong.start(&wrong.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    let failed = wrong.until_done(&wid).await;
    assert_eq!(failed["phase"], "failed", "{failed}");
    assert_eq!(failed["failure"]["code"], "wrong_password");
    assert!(failed["failure"]["message"].as_str().unwrap().contains("does not open it"), "{failed}");
    assert!(!failed.to_string().contains("not-the-key"), "{failed}");

    let none = encrypted_rig("Film.7z", ENC_7Z_LZMA2, None, "Some.Movie.2020.1080p.WEB.x264-GRP0").await;
    let nid = none.start(&none.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    let failed = none.until_done(&nid).await;
    assert_eq!(failed["failure"]["code"], "needs_password");
    assert!(failed["failure"]["message"].as_str().unwrap().contains("offered no password"), "{failed}");
}
