//! `/api/v1/stream`: a release found with the manual search plays through predatarr
//! (docs/specs/streaming.md §9.3). The chain is real: a mock Newznab indexer, a mock news server
//! behind TLS, the provider settings, the search token, the session, then the HLS routes.

use crate::common;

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
        for _ in 0..1200 {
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

#[tokio::test]
async fn a_provider_that_says_try_later_is_waited_out_and_the_stream_still_starts() {
    let r = rig(true).await;
    // The provider turns the first request away with its connection-limit status, then recovers.
    r.news.limit_next(1, 502);
    let started = r.start(&r.tokens[0]).await;
    let id = started.body["id"].as_str().unwrap().to_owned();
    let info = r.until_done(&id).await;
    assert_eq!(info["phase"], "ready", "{info}");

    // The AI API says what happened: a limit was met and waited out, and why.
    let made = r.app.send(post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(&r.cookie)).await;
    let rt = ai(&r, made.body["key"].as_str().unwrap(), "/usenet/runtime").await;
    let fetch = &rt.body["fetch"];
    assert!(fetch["waits"].as_u64().unwrap() >= 1, "{fetch}");
    let pool = &fetch["providers"][0];
    assert!(pool["throttled"].as_u64().unwrap() >= 1 && pool["breaker"] == "closed", "{pool}");
    assert!(pool["last_error"]["error"].as_str().unwrap().contains("502"), "{pool}");
    // The person watching sees neither the status text nor any error.
    let seen = r.get(&format!("/api/v1/stream/{id}")).await;
    assert!(seen.body["progress"]["providers"][0].get("last_error").is_none(), "{}", seen.raw);
}

#[tokio::test]
async fn the_streams_page_shows_streams_and_providers_without_names_or_error_texts() {
    let r = rig(true).await;
    let idle = r.get("/api/v1/usenet/status").await;
    assert_eq!(idle.status, StatusCode::OK, "{}", idle.raw);
    assert_eq!((&idle.body["built"], &idle.body["fetch"]), (&json!(false), &Value::Null), "{}", idle.raw);

    r.news.limit_next(1, 502);
    let started = r.start(&r.tokens[0]).await;
    let id = started.body["id"].as_str().unwrap().to_owned();
    let info = r.until_done(&id).await;
    assert_eq!(info["phase"], "ready", "{info}");

    let s = r.get("/api/v1/usenet/status").await;
    assert_eq!((&s.body["built"], &s.body["matches_settings"]), (&json!(true), &json!(true)), "{}", s.raw);
    let live = &s.body["running"][0];
    assert_eq!((live["id"].as_str(), live["phase"].as_str()), (Some(id.as_str()), Some("ready")), "{live}");
    assert_eq!(live["ended_at"], Value::Null, "{live}");
    // Only its owner can open it in the player; the page links only those.
    assert_eq!(live["mine"], json!(true), "{live}");
    let made = r.app.send(post("/api/v1/api-keys", json!({ "name": "script" })).cookie(&r.cookie)).await;
    let other = r.app.send(get("/api/v1/usenet/status").header("x-api-key", made.body["key"].as_str().unwrap())).await;
    assert_eq!(other.body["running"][0]["mine"], json!(false), "{}", other.raw);
    let provider = &s.body["providers"][0];
    assert!(provider["throttled"].as_u64().unwrap() >= 1, "{provider}");
    assert!(provider["last_error_at"].is_i64(), "{provider}");
    assert!(s.body["fetch"]["waits"].as_u64().unwrap() >= 1, "{}", s.raw);
    // The text of the error stays with the AI API (a status code in a string, not a digit run inside a
    // number such as a byte count or a timestamp), and no row names what was watched.
    assert!(provider.get("last_error").is_none() && !s.raw.contains("\"502") && !s.raw.contains("502 "), "{}", s.raw);
    assert!(!s.raw.contains("Film."), "{}", s.raw);

    let stop = r.app.send(req(Method::DELETE, &format!("/api/v1/stream/{id}")).cookie(&r.cookie)).await;
    assert!(stop.status.is_success(), "{}", stop.raw);
    let after = r.get("/api/v1/usenet/status").await;
    let ended = &after.body["ended"][0];
    assert_eq!((ended["id"].as_str(), ended["ended_by"].as_str()), (Some(id.as_str()), Some("stopped")), "{ended}");
    assert!(ended["ended_at"].is_i64(), "{ended}");
    assert_eq!(after.body["running"], json!([]), "{}", after.raw);
    assert_eq!(r.app.send(get("/api/v1/usenet/status")).await.status, StatusCode::UNAUTHORIZED);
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
    assert_eq!(progress["providers"][0]["hold_ms"], Value::Null, "{}", seen.raw);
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
    rig_nzbs_env(news, nzbs, title0, &[]).await
}

async fn rig_nzbs_env(news: std::sync::Arc<News>, nzbs: [String; 2], title0: &str, env: &[(&str, &str)]) -> Rig {
    let (port, ca) = serve_tls(&news).await;
    let indexer_server = newznab_titled(nzbs, title0).await;
    let app = app_with_user(env).await;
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
        (Some("avc1.64000c"), Some(3), Some(3))
    );
    assert_eq!(ready["audio"][1]["language"], "deu");
    // The E-AC-3 track has a FLAC copy beside it, for browsers that cannot decode it.
    assert_eq!(ready["audio"][2]["converted_from"], 1, "{ready}");
    assert_eq!(ready["audio"][2]["codec"], "flac", "{ready}");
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

#[tokio::test]
async fn a_typed_password_opens_an_encrypted_release_after_a_wrong_one() {
    let r = encrypted_rig("Film.7z", ENC_7Z_LZMA2, None, "Some.Movie.2020.1080p.WEB.x264-GRP0").await;
    let id = r.start(&r.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    let unlock = format!("/api/v1/stream/{id}/password");
    let failed = r.until_done(&id).await;
    assert_eq!(
        (&failed["failure"]["code"], &failed["unlockable"]),
        (&json!("needs_password"), &json!(true)),
        "{failed}"
    );

    let empty = r.app.send(post(&unlock, json!({ "password": "  " })).cookie(&r.cookie)).await;
    assert_eq!(empty.status, StatusCode::BAD_REQUEST, "{}", empty.raw);
    let long = r.app.send(post(&unlock, json!({ "password": "x".repeat(257) })).cookie(&r.cookie)).await;
    assert_eq!(long.status, StatusCode::BAD_REQUEST, "{}", long.raw);
    let extra = r.app.send(post(&unlock, json!({ "password": "a", "x": 1 })).cookie(&r.cookie)).await;
    assert!(extra.status.is_client_error(), "{}", extra.raw);

    let tried = r.app.send(post(&unlock, json!({ "password": "not-the-key" })).cookie(&r.cookie)).await;
    assert_eq!(tried.status, StatusCode::OK, "{}", tried.raw);
    assert_ne!(tried.body["phase"], "failed", "{}", tried.raw);
    let wrong = r.until_done(&id).await;
    assert_eq!(wrong["failure"]["code"], "wrong_password", "{wrong}");
    assert_eq!(wrong["failure"]["message"], "That password does not open the release.", "{wrong}");
    assert_eq!(wrong["unlockable"], true, "{wrong}");

    let right = r.app.send(post(&unlock, json!({ "password": SEVENZ_PASSWORD })).cookie(&r.cookie)).await;
    assert_eq!(right.status, StatusCode::OK, "{}", right.raw);
    let info = r.until_done(&id).await;
    assert_eq!((&info["phase"], &info["unlockable"]), (&json!("ready"), &json!(false)), "{info}");
    let seg = r.get(&format!("/api/v1/stream/{id}/seg/0.m4s?audio=0")).await;
    assert_eq!(seg.status, StatusCode::OK);
    let again = r.app.send(post(&unlock, json!({ "password": "x" })).cookie(&r.cookie)).await;
    assert_eq!((again.status, again.body["error"]["code"].as_str()), (StatusCode::CONFLICT, Some("not_locked")));

    // Nobody else's stream, and the password shows nowhere.
    r.app.add_user("other", "other-password-1").await;
    let other = r.app.login_as("other", "other-password-1").await;
    let foreign = r.app.send(post(&unlock, json!({ "password": "x" })).cookie(&other)).await;
    assert_eq!(foreign.status, StatusCode::NOT_FOUND, "{}", foreign.raw);
    let made = r.app.send(post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(&r.cookie)).await;
    let key = made.body["key"].as_str().unwrap().to_owned();
    for path in [format!("/streams/{id}"), "/streams".to_owned(), "/logs".to_owned()] {
        let answer = ai(&r, &key, &path).await;
        assert!(!answer.raw.contains("s3cret") && !answer.raw.contains("not-the-key"), "{path} leaks it");
    }

    // Saved, the entry plays without being asked again.
    let saved = r.app.send(post(&format!("/api/v1/stream/{id}/save"), json!({})).cookie(&r.cookie)).await;
    assert!(saved.status.is_success(), "{}", saved.raw);
    let stop = r.app.send(req(Method::DELETE, &format!("/api/v1/stream/{id}")).cookie(&r.cookie)).await;
    assert!(stop.status.is_success(), "{}", stop.raw);
    let info = play_entry(&r, saved.body["id"].as_i64().unwrap()).await;
    assert_eq!(info["phase"], "ready", "{info}");
}

/// Starts a saved entry and waits for the outcome.
async fn play_entry(r: &Rig, entry: i64) -> Value {
    let path = format!("/api/v1/nzb-library/{entry}/stream");
    let started = r.app.send(post(&path, json!({})).cookie(&r.cookie)).await;
    assert_eq!(started.status, StatusCode::OK, "{}", started.raw);
    r.until_done(started.body["id"].as_str().unwrap()).await
}

async fn sealed_password(r: &Rig) -> Option<Vec<u8>> {
    sqlx::query_scalar("SELECT password_enc FROM nzb_library").fetch_one(&r.app.state.db).await.unwrap()
}

#[tokio::test]
async fn an_entry_saved_before_the_password_gets_it_once_it_worked() {
    let r = encrypted_rig("Film.7z", ENC_7Z_LZMA2, None, "Some.Movie.2020.1080p.WEB.x264-GRP0").await;
    let id = r.start(&r.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    r.until_done(&id).await;
    let unlock = format!("/api/v1/stream/{id}/password");
    let saved = r.app.send(post(&format!("/api/v1/stream/{id}/save"), json!({})).cookie(&r.cookie)).await;
    assert!(saved.status.is_success(), "{}", saved.raw);

    // A wrong guess is not stored: the entry still asks.
    r.app.send(post(&unlock, json!({ "password": "not-the-key" })).cookie(&r.cookie)).await;
    assert_eq!(r.until_done(&id).await["failure"]["code"], "wrong_password");
    assert!(sealed_password(&r).await.is_none(), "a wrong password was stored");

    // The right one reaches the entry, sealed, and it plays without asking.
    r.app.send(post(&unlock, json!({ "password": SEVENZ_PASSWORD })).cookie(&r.cookie)).await;
    assert_eq!(r.until_done(&id).await["phase"], "ready");
    let mut sealed = None;
    for _ in 0..3000 {
        sealed = sealed_password(&r).await;
        if sealed.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let sealed = sealed.expect("the password reaches the entry");
    assert!(!sealed.windows(6).any(|w| w == b"s3cret"), "it is sealed");
    let stop = r.app.send(req(Method::DELETE, &format!("/api/v1/stream/{id}")).cookie(&r.cookie)).await;
    assert!(stop.status.is_success(), "{}", stop.raw);
    let info = play_entry(&r, saved.body["id"].as_i64().unwrap()).await;
    assert_eq!(info["phase"], "ready", "{info}");
}

#[tokio::test]
async fn a_wrong_password_never_goes_into_a_save() {
    let r = encrypted_rig("Film.7z", ENC_7Z_LZMA2, None, "Some.Movie.2020.1080p.WEB.x264-GRP0").await;
    let id = r.start(&r.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    r.until_done(&id).await;
    let unlock = format!("/api/v1/stream/{id}/password");
    r.app.send(post(&unlock, json!({ "password": "not-the-key" })).cookie(&r.cookie)).await;
    r.until_done(&id).await;
    let saved = r.app.send(post(&format!("/api/v1/stream/{id}/save"), json!({})).cookie(&r.cookie)).await;
    assert!(saved.status.is_success(), "{}", saved.raw);
    assert!(sealed_password(&r).await.is_none(), "a guess that failed was saved with the NZB");
}

#[tokio::test]
async fn a_stream_stops_taking_passwords_after_ten() {
    let r = encrypted_rig("Film.7z", ENC_7Z_LZMA2, None, "Some.Movie.2020.1080p.WEB.x264-GRP0").await;
    let id = r.start(&r.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    let unlock = format!("/api/v1/stream/{id}/password");
    r.until_done(&id).await;
    for n in 0..10 {
        let tried = r.app.send(post(&unlock, json!({ "password": format!("guess-{n}") })).cookie(&r.cookie)).await;
        assert_eq!(tried.status, StatusCode::OK, "{}", tried.raw);
        r.until_done(&id).await;
    }
    let info = r.get(&format!("/api/v1/stream/{id}")).await;
    assert_eq!(info.body["unlockable"], false, "{}", info.raw);
    let more = r.app.send(post(&unlock, json!({ "password": "guess" })).cookie(&r.cookie)).await;
    assert_eq!(
        (more.status, more.body["error"]["code"].as_str()),
        (StatusCode::TOO_MANY_REQUESTS, Some("too_many_tries"))
    );
}

// ---- the files of a release: a list to pick from, pictures and books (docs/specs/streaming.md §22) ----

/// An NZB listing several files, each posted under its own prefix.
fn post_many(news: &std::sync::Arc<News>, prefix: &str, files: &[(&str, &[u8])]) -> String {
    let mut elements = String::new();
    for (k, (name, data)) in files.iter().enumerate() {
        let total = data.len().div_ceil(PART).max(1);
        let mut segs = String::new();
        for n in 1..=total {
            let (start, end) = ((n - 1) * PART, (n * PART).min(data.len()));
            let id = format!("{prefix}{k}-{n}@t");
            news.add_part(&id, name, data.len() as u64, (n as u32, total as u32), start as u64, &data[start..end]);
            segs += &format!(r#"<segment bytes="{}" number="{n}">{id}</segment>"#, end - start);
        }
        elements += &format!(
            r#"<file poster="p" date="1" subject="[{k}/9] - &quot;{name}&quot; yEnc (1/{total})"><groups><group>alt.binaries.x</group></groups><segments>{segs}</segments></file>"#
        );
    }
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">{elements}</nzb>"#
    )
}

/// A ZIP with stored entries, enough for a book.
fn stored_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    use predatarr::usenet::crc32::crc32;
    let (mut out, mut dir) = (Vec::new(), Vec::new());
    for (name, data) in files {
        let offset = out.len() as u32;
        let crc = crc32(data);
        out.extend(0x0403_4b50u32.to_le_bytes());
        out.extend([20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend(crc.to_le_bytes());
        out.extend((data.len() as u32).to_le_bytes());
        out.extend((data.len() as u32).to_le_bytes());
        out.extend((name.len() as u16).to_le_bytes());
        out.extend([0, 0]);
        out.extend(name.as_bytes());
        out.extend(*data);
        dir.extend(0x0201_4b50u32.to_le_bytes());
        dir.extend([20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        dir.extend(crc.to_le_bytes());
        dir.extend((data.len() as u32).to_le_bytes());
        dir.extend((data.len() as u32).to_le_bytes());
        dir.extend((name.len() as u16).to_le_bytes());
        dir.extend([0u8; 12]);
        dir.extend(offset.to_le_bytes());
        dir.extend(name.as_bytes());
    }
    let dir_at = out.len() as u32;
    out.extend(&dir);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0, 0, 0, 0]);
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((dir.len() as u32).to_le_bytes());
    out.extend(dir_at.to_le_bytes());
    out.extend([0, 0]);
    out
}

const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];

fn book() -> Vec<u8> {
    stored_zip(&[
        ("mimetype", b"application/epub+zip"),
        (
            "META-INF/container.xml",
            br#"<container><rootfiles><rootfile full-path="c.opf"/></rootfiles></container>"#,
        ),
        (
            "c.opf",
            br#"<package><metadata xmlns:dc="x"><dc:title>Tale</dc:title><dc:creator>Someone</dc:creator></metadata>
<manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/><item id="p" href="p.png" media-type="image/png"/></manifest>
<spine><itemref idref="a"/></spine></package>"#,
        ),
        ("a.xhtml", b"<html><body><h1>One</h1><p>Hello <b>reader</b></p><img src=\"p.png\"/><script>x()</script></body></html>"),
        ("p.png", PNG),
    ])
}

#[tokio::test]
async fn any_file_of_a_release_can_be_downloaded_even_one_that_cannot_be_played() {
    // Sorenson H.263 opens as a container and plays in no browser: the stream fails.
    let r = rig_for([("Film.A.flv", FLV_SORENSON), ("Film.B.flv", FLV_SORENSON)]).await;
    let id = r.start(&r.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    let base = format!("/api/v1/stream/{id}");
    let failed = r.until_done(&id).await;
    assert_eq!((&failed["failure"]["code"], &failed["browsable"]), (&json!("unsupported"), &json!(true)), "{failed}");
    let listed = r.app.send(post(&format!("{base}/browse"), json!({})).cookie(&r.cookie)).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.raw);

    let file = r.get(&format!("{base}/files/0/download")).await;
    assert_eq!(file.status, StatusCode::OK, "{}", file.raw);
    assert_eq!(file.bytes, FLV_SORENSON, "the file as it was posted");
    let shown = file.headers["content-disposition"].to_str().unwrap();
    assert_eq!(shown, "attachment; filename=\"Film.A.flv\"");
    assert_eq!(file.headers["content-type"], "application/octet-stream");

    let part =
        r.app.send(get(&format!("{base}/files/0/download")).cookie(&r.cookie).header("range", "bytes=4-9")).await;
    assert_eq!((part.status, &part.bytes[..]), (StatusCode::PARTIAL_CONTENT, &FLV_SORENSON[4..10]));
    assert_eq!(r.get(&format!("{base}/files/9/download")).await.status, StatusCode::NOT_FOUND);

    r.app.add_user("other", "other-password-1").await;
    let other = r.app.login_as("other", "other-password-1").await;
    let foreign = r.app.send(get(&format!("{base}/files/0/download")).cookie(&other)).await;
    assert_eq!(foreign.status, StatusCode::NOT_FOUND);

    // The name stays out of what the AI API sees of it.
    let made = r.app.send(post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(&r.cookie)).await;
    let shown = ai(&r, made.body["key"].as_str().unwrap(), "/streams").await;
    assert!(!shown.raw.contains("Film."), "{}", shown.raw);
}

#[tokio::test]
async fn sound_the_server_cannot_decode_is_reported_as_silent_frames_while_the_rest_plays() {
    // A DTS film in which every fourth frame after the first few says an encoder revision the standard tells decoders to mute.
    let mut film = include_bytes!("fixtures/mkv/av1_dts.mkv").to_vec();
    let frames: Vec<usize> =
        film.windows(4).enumerate().filter(|(_, w)| *w == [0x7F, 0xFE, 0x80, 0x01]).map(|(at, _)| at).collect();
    for at in frames[8..].iter().step_by(4) {
        film[at + 11] |= 0x78; // VERNUM
    }
    let r = rig_for([("Film.A.mkv", &film[..]), ("Film.B.mkv", FILM)]).await;
    let id = r.start(&r.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    let info = r.until_done(&id).await;
    assert_eq!(info["phase"], "ready", "{info}");
    let audio = info["ready"]["audio"].as_array().unwrap();
    let copy = audio.iter().position(|a| a["converted_from"].is_number()).expect("a converted copy");
    assert_eq!(info["ready"]["silent_audio_frames"], 0, "nothing converted yet: {info}");

    // Playing the copy makes the silent stretches known, and the video is not touched.
    let base = format!("/api/v1/stream/{id}");
    let seg = r.get(&format!("{base}/seg/0.m4s?audio={copy}")).await;
    assert_eq!((seg.status, &seg.bytes[4..8]), (StatusCode::OK, &b"moof"[..]));
    let after = r.get(&base).await;
    let silent = after.body["ready"]["silent_audio_frames"].as_u64().unwrap();
    assert!(silent > 0, "{}", after.raw);
    // The count names nothing: the AI API's copy of the stream has none of the release either.
    let made = r.app.send(post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(&r.cookie)).await;
    let shown = ai(&r, made.body["key"].as_str().unwrap(), "/streams").await;
    assert!(!shown.raw.contains("Film."), "{}", shown.raw);
}

#[tokio::test]
async fn a_release_without_video_is_a_list_of_files_with_pictures_and_books_to_open() {
    let news = News::new();
    let lib = post_many(
        &news,
        "l",
        &[("Shelf/tale.epub", &book()), ("cover.png", PNG), ("readme.txt", b"words words"), ("blob.bin", &[9u8; 500])],
    );
    let other = post_film(&news, "o-", "Film.mkv", FILM);
    let r = rig_nzbs(news, [lib, other], "Some.Movie.2020.1080p.WEB.x264-GRP0").await;
    let started = r.start(&r.tokens[0]).await;
    let id = started.body["id"].as_str().unwrap().to_owned();
    let base = format!("/api/v1/stream/{id}");

    let mut info = Value::Null;
    for _ in 0..1200 {
        info = r.get(&base).await.body;
        if matches!(info["phase"].as_str(), Some("browse" | "failed" | "ready")) {
            break;
        }
        // Until the release is read there is no list; it may be read between the two requests.
        let early = r.get(&format!("{base}/files")).await.status;
        assert!(matches!(early, StatusCode::CONFLICT | StatusCode::OK), "{early}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!((info["phase"].as_str(), info["browsable"].as_bool()), (Some("browse"), Some(true)), "{info}");
    assert!(info["failure"].is_null() && info["notice"].is_null());

    let list = r.get(&format!("{base}/files")).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.raw);
    let rows: Vec<(&str, &str)> = list.body["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["name"].as_str().unwrap(), e["kind"].as_str().unwrap()))
        .collect();
    assert_eq!(
        rows,
        [("blob.bin", "other"), ("cover.png", "image"), ("readme.txt", "other"), ("Shelf/tale.epub", "epub")]
    );
    assert_eq!(list.body["truncated"], false);

    // The picture comes with the type its bytes show, ranges work, and the list's other rows do not open.
    let picture = r.get(&format!("{base}/files/1/image")).await;
    assert_eq!((picture.status, picture.headers["content-type"].to_str().unwrap()), (StatusCode::OK, "image/png"));
    assert_eq!(picture.bytes, PNG);
    assert_eq!(picture.headers["x-content-type-options"], "nosniff");
    let part = r.app.send(get(&format!("{base}/files/1/image")).cookie(&r.cookie).header("range", "bytes=1-3")).await;
    assert_eq!((part.status, part.bytes.as_slice()), (StatusCode::PARTIAL_CONTENT, &PNG[1..4]));
    assert_eq!(r.get(&format!("{base}/files/2/image")).await.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(r.get(&format!("{base}/files/9/image")).await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.get(&format!("{base}/files/x/image")).await.status, StatusCode::BAD_REQUEST);

    // The book.
    let epub = r.get(&format!("{base}/files/3/epub")).await;
    assert_eq!(epub.status, StatusCode::OK, "{}", epub.raw);
    assert_eq!((epub.body["title"].as_str(), epub.body["authors"][0].as_str()), (Some("Tale"), Some("Someone")));
    assert_eq!(epub.body["chapters"].as_array().unwrap().len(), 1);
    let chapter = r.get(&format!("{base}/files/3/epub/chapters/0")).await;
    assert_eq!(chapter.status, StatusCode::OK, "{}", chapter.raw);
    let kinds: Vec<&str> =
        chapter.body["blocks"].as_array().unwrap().iter().map(|b| b["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["h1", "p", "image"]);
    assert!(!chapter.raw.contains("script") && !chapter.raw.contains("x()"), "{}", chapter.raw);
    let resource = chapter.body["blocks"][2]["resource"].as_u64().unwrap();
    let pic = r.get(&format!("{base}/files/3/epub/resources/{resource}")).await;
    assert_eq!((pic.status, pic.bytes.as_slice()), (StatusCode::OK, PNG));
    assert_eq!(r.get(&format!("{base}/files/3/epub/chapters/5")).await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.get(&format!("{base}/files/0/epub")).await.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);

    // Nothing in the list plays, and the stream is not ready for the media routes.
    let play = r.app.send(post(&format!("{base}/files/1/play"), json!({})).cookie(&r.cookie)).await;
    assert_eq!(play.status, StatusCode::BAD_REQUEST, "{}", play.raw);
    assert_eq!(r.get(&format!("{base}/index.m3u8")).await.status, StatusCode::CONFLICT);

    // Another user sees none of it, and the AI API sees counts, never names.
    r.app.add_user("eve", "eve-password-1").await;
    let eve = r.app.login_as("eve", "eve-password-1").await;
    assert_eq!(r.app.send(get(&format!("{base}/files")).cookie(&eve)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.app.send(get(&format!("{base}/files/1/image")).cookie(&eve)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.app.send(get(&format!("{base}/files"))).await.status, StatusCode::UNAUTHORIZED);
    let d = ai_streams(&r, &id).await;
    let d = &d["session"];
    assert_eq!(d["phase"], "browse", "{d}");
    assert_eq!(
        (d["browse"]["images"].as_u64(), d["browse"]["books"].as_u64(), d["browse"]["others"].as_u64()),
        (Some(1), Some(1), Some(2))
    );
    let shown = d.to_string();
    for name in ["cover", "tale", "Shelf", "readme", "blob"] {
        assert!(!shown.contains(name), "{name} in the AI API: {shown}");
    }
}

#[tokio::test]
async fn the_user_picks_the_video_and_a_failed_pick_goes_back_to_the_list() {
    let news = News::new();
    let two = post_many(&news, "t", &[("Film.A.mkv", FILM), ("Film.B.mkv", FILM), ("notes.txt", b"hi")]);
    let other = post_film(&news, "o-", "Film.mkv", FILM);
    let r = rig_nzbs(news, [two, other], "Some.Movie.2020.1080p.WEB.x264-GRP0").await;
    let started = r.start(&r.tokens[0]).await;
    let id = started.body["id"].as_str().unwrap().to_owned();
    let base = format!("/api/v1/stream/{id}");
    let info = r.until_done(&id).await;
    assert_eq!((info["phase"].as_str(), info["browsable"].as_bool()), (Some("ready"), Some(true)), "{info}");

    // Playing needs the list first.
    let early = r.app.send(post(&format!("{base}/files/1/play"), json!({})).cookie(&r.cookie)).await;
    assert_eq!(early.status, StatusCode::CONFLICT, "{}", early.raw);
    let back = r.app.send(post(&format!("{base}/browse"), json!({})).cookie(&r.cookie)).await;
    assert_eq!((back.status, back.body["phase"].as_str()), (StatusCode::OK, Some("browse")), "{}", back.raw);
    assert_eq!(r.get(&format!("{base}/index.m3u8")).await.status, StatusCode::CONFLICT, "the player has nothing now");

    let kinds: Vec<String> = r.get(&format!("{base}/files")).await.body["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(kinds, ["video", "video", "other"]);
    let not_video = r.app.send(post(&format!("{base}/files/2/play"), json!({})).cookie(&r.cookie)).await;
    assert_eq!(not_video.status, StatusCode::BAD_REQUEST);
    let missing = r.app.send(post(&format!("{base}/files/99/play"), json!({})).cookie(&r.cookie)).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    let play = r.app.send(post(&format!("{base}/files/1/play"), json!({})).cookie(&r.cookie)).await;
    assert_eq!(play.status, StatusCode::OK, "{}", play.raw);
    let info = r.until_done(&id).await;
    assert_eq!((info["phase"].as_str(), info["file_name"].as_str()), (Some("ready"), Some("Film.B.mkv")), "{info}");
    assert_eq!(r.get(&format!("{base}/index.m3u8?audio=0")).await.status, StatusCode::OK);
}

#[tokio::test]
async fn every_picture_format_a_browser_shows_is_listed_and_served_with_its_own_type() {
    let formats: [(&str, &[u8], &str); 7] = [
        ("a.png", include_bytes!("fixtures/images/sample.png"), "image/png"),
        ("b.jpg", include_bytes!("fixtures/images/sample.jpg"), "image/jpeg"),
        ("c.gif", include_bytes!("fixtures/images/sample.gif"), "image/gif"),
        ("d.webp", include_bytes!("fixtures/images/sample.webp"), "image/webp"),
        ("e.bmp", include_bytes!("fixtures/images/sample.bmp"), "image/bmp"),
        ("f.avif", include_bytes!("fixtures/images/sample.avif"), "image/avif"),
        ("g.svg", include_bytes!("fixtures/images/sample.svg"), "image/svg+xml"),
    ];
    let news = News::new();
    // The names lie in two files: a JPEG called .png and a text called .jpg.
    let mut files: Vec<(&str, &[u8])> = formats.iter().map(|(n, d, _)| (*n, *d)).collect();
    files.push(("liar.png", formats[1].1));
    files.push(("words.jpg", b"not a picture at all"));
    let lib = post_many(&news, "p", &files);
    let other = post_film(&news, "o-", "Film.mkv", FILM);
    let r = rig_nzbs(news, [lib, other], "Some.Movie.2020.1080p.WEB.x264-GRP0").await;
    let id = r.start(&r.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    let base = format!("/api/v1/stream/{id}");
    let mut info = Value::Null;
    for _ in 0..1200 {
        info = r.get(&base).await.body;
        if info["phase"] != "probing" && info["phase"] != "fetching_nzb" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(info["phase"], "browse", "{info}");
    let list = r.get(&format!("{base}/files")).await;
    let entries = list.body["entries"].as_array().unwrap();
    for (name, data, mime) in formats {
        let e = entries.iter().find(|e| e["name"] == name).unwrap_or_else(|| panic!("{name} in {}", list.raw));
        assert_eq!(e["kind"], "image", "{name}");
        let got = r.get(&format!("{base}/files/{}/image", e["id"])).await;
        assert_eq!((got.status, got.bytes.as_slice()), (StatusCode::OK, data), "{name}");
        assert_eq!(got.headers["content-type"], mime, "{name}");
        assert_eq!(got.headers["x-content-type-options"], "nosniff");
        // Text a browser would run as a page is a download; the rest shows inline.
        assert_eq!(got.headers.get("content-disposition").is_some(), name.ends_with(".svg"), "{name}");
    }
    // A name is no proof: the JPEG called .png is served as a JPEG, the text called .jpg is refused.
    let liar = entries.iter().find(|e| e["name"] == "liar.png").unwrap();
    let got = r.get(&format!("{base}/files/{}/image", liar["id"])).await;
    assert_eq!((got.status, got.headers["content-type"].to_str().unwrap()), (StatusCode::OK, "image/jpeg"));
    let words = entries.iter().find(|e| e["name"] == "words.jpg").unwrap();
    assert_eq!(r.get(&format!("{base}/files/{}/image", words["id"])).await.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
}

#[tokio::test]
async fn a_book_written_by_a_real_tool_is_read_through_the_routes() {
    let news = News::new();
    let lib = post_many(
        &news,
        "q",
        &[
            ("three.epub", include_bytes!("fixtures/epub/pandoc.epub")),
            ("two.epub", include_bytes!("fixtures/epub/pandoc2.epub")),
        ],
    );
    let other = post_film(&news, "o-", "Film.mkv", FILM);
    let r = rig_nzbs(news, [lib, other], "Some.Movie.2020.1080p.WEB.x264-GRP0").await;
    let id = r.start(&r.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    let base = format!("/api/v1/stream/{id}");
    for _ in 0..1200 {
        if r.get(&base).await.body["phase"] == "browse" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let list = r.get(&format!("{base}/files")).await;
    for e in list.body["entries"].as_array().unwrap() {
        assert_eq!(e["kind"], "epub");
        let n = e["id"].as_u64().unwrap();
        let book = r.get(&format!("{base}/files/{n}/epub")).await;
        assert_eq!(book.status, StatusCode::OK, "{}", book.raw);
        assert_eq!(book.body["title"], "The Pandoc Tale");
        let mut pictures = 0;
        for c in book.body["chapters"].as_array().unwrap() {
            let ch = r.get(&format!("{base}/files/{n}/epub/chapters/{}", c["index"])).await;
            assert_eq!(ch.status, StatusCode::OK, "{}", ch.raw);
            for b in ch.body["blocks"].as_array().unwrap() {
                if let Some(res) = b["resource"].as_u64() {
                    let pic = r.get(&format!("{base}/files/{n}/epub/resources/{res}")).await;
                    assert_eq!(pic.status, StatusCode::OK, "{}", pic.raw);
                    assert!(pic.headers["content-type"].to_str().unwrap().starts_with("image/"));
                    pictures += 1;
                }
            }
        }
        assert!(pictures >= 2, "{pictures}");
    }
}

const PGS_FILM: &[u8] = include_bytes!("fixtures/mkv/h264_aac_ac3_pgs.mkv");

/// docs/specs/streaming.md §25: a PGS track (written by mkvmerge) is not an HLS subtitle but a list
/// of pictures the player lays over the film, asked for around a time.
#[tokio::test]
async fn picture_subtitles_are_listed_and_served_as_placed_pngs() {
    let r = rig_for([("Film.A.mkv", PGS_FILM), ("Film.B.mkv", PGS_FILM)]).await;
    let id = r.start(&r.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    let info = r.until_done(&id).await;
    assert_eq!(info["phase"], "ready", "{info}");
    let ready = &info["ready"];
    assert_eq!(ready["subtitles"].as_array().unwrap().len(), 0, "a picture track is not a WebVTT track");
    assert_eq!(ready["image_subtitles"][0]["language"], "en");
    assert_eq!(ready["image_subtitles"][0]["name"], "English");
    let base = format!("/api/v1/stream/{id}");
    assert!(!r.get(&format!("{base}/master.m3u8?audio=0")).await.raw.contains("SUBTITLES"));

    let seg = r.get(&format!("{base}/pictures/0?at=1500")).await;
    assert_eq!(seg.status, StatusCode::OK, "{}", seg.raw);
    assert_eq!(seg.headers["content-type"], "application/json");
    assert_eq!(seg.body["complete"], true);
    let span = (seg.body["from_ms"].as_u64().unwrap(), seg.body["to_ms"].as_u64().unwrap());
    assert!(span.0 <= 1500 && 1500 < span.1, "{span:?}");
    // The cue may sit in a neighbouring segment: ask along the film.
    let mut shown = None;
    for at in [500, 1500, 2500, 3500, 4500, 5500] {
        let s = r.get(&format!("{base}/pictures/0?at={at}")).await;
        for c in s.body["cues"].as_array().unwrap() {
            if !c["pictures"].as_array().unwrap().is_empty() {
                shown = Some(c.clone());
            }
        }
    }
    let cue = shown.expect("the picture is in one of the segments");
    assert_eq!((cue["frame_width"].as_u64(), cue["frame_height"].as_u64()), (Some(1920), Some(1080)));
    let p = &cue["pictures"][0];
    assert_eq!(
        (p["x"].as_u64(), p["y"].as_u64(), p["width"].as_u64(), p["height"].as_u64()),
        (Some(100), Some(900), Some(4), Some(2))
    );
    assert!(p["src"].as_str().unwrap().starts_with("data:image/png;base64,iVBOR"));

    // Not a track, not a time, not a session, not a login.
    assert_eq!(r.get(&format!("{base}/pictures/1?at=0")).await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.get(&format!("{base}/pictures/0?at=99999999")).await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.get(&format!("{base}/pictures/0?at=9999999999999")).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.get(&format!("{base}/pictures/0")).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.get("/api/v1/stream/nope/pictures/0?at=0").await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.app.send(get(&format!("{base}/pictures/0?at=0"))).await.status, StatusCode::UNAUTHORIZED);
}

/// docs/specs/streaming.md §27: a link made for one stream lets a TV or a player app, which has no
/// session cookie, fetch the HLS; it dies with the stream, expires, and is throttled when guessed.
#[tokio::test]
async fn a_cast_link_plays_one_stream_without_a_session() {
    let r = rig(true).await;
    let id = r.start(&r.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    assert_eq!(r.until_done(&id).await["phase"], "ready");

    let cast = |body: Value| r.app.send(post(&format!("/api/v1/stream/{id}/cast"), body).cookie(&r.cookie));
    let link = cast(json!({ "audio": 0 })).await;
    assert_eq!(link.status, StatusCode::OK, "{}", link.raw);
    let url = link.body["url"].as_str().unwrap().to_owned();
    assert!(url.starts_with("https://predatarr.test/cast/") && url.ends_with("/master.m3u8?audio=0"), "{url}");
    assert!(link.body["http_url"].is_null(), "plain http is off by default");
    let expires = link.body["expires_at"].as_i64().unwrap();
    assert!((expires - predatarr::now() - 12 * 3600).abs() < 60);
    let path = url.strip_prefix("https://predatarr.test").unwrap().to_owned();
    let dir = path.rsplit_once('/').unwrap().0.to_owned();
    assert!(!link.raw.contains(&r.cookie) && !path.contains("Some.Movie"), "the link names no release");

    // No cookie, no key: the link is the credential.
    let anon = |p: &str| r.app.send(get(p));
    let master = anon(&path).await;
    assert_eq!(master.status, StatusCode::OK, "{}", master.raw);
    assert_eq!(master.headers["content-type"], "application/vnd.apple.mpegurl");
    assert_eq!(master.headers["access-control-allow-origin"], "*", "a TV's player reads it cross-origin");
    assert!(master.raw.contains("index.m3u8?audio=0") && master.raw.contains("subs/0.m3u8"), "{}", master.raw);
    // The playlists use relative addresses, so everything stays under the link.
    assert!(!master.raw.contains("/api/v1/"), "{}", master.raw);
    let index = anon(&format!("{dir}/index.m3u8?audio=0")).await;
    assert!(index.raw.contains("init.mp4?audio=0") && index.raw.contains("seg/1.m4s?audio=0"), "{}", index.raw);
    let init = anon(&format!("{dir}/init.mp4?audio=0")).await;
    assert_eq!(&init.bytes[4..8], b"ftyp");
    let seg = anon(&format!("{dir}/seg/1.m4s?audio=0")).await;
    assert_eq!((seg.status, &seg.bytes[4..8]), (StatusCode::OK, &b"moof"[..]));
    let ranged = r.app.send(get(&format!("{dir}/seg/1.m4s?audio=0")).header("range", "bytes=0-7")).await;
    assert_eq!(ranged.status, StatusCode::PARTIAL_CONTENT);
    assert!(anon(&format!("{dir}/subs/0-0.vtt")).await.raw.contains("Hello <i>world</i>"));
    let pre = r.app.send(req(Method::OPTIONS, &path).without("content-type")).await;
    assert_eq!(
        (pre.status, pre.headers["access-control-allow-headers"].to_str().unwrap()),
        (StatusCode::NO_CONTENT, "Range")
    );

    // It opens the media routes and nothing else.
    for bad in [format!("{dir}/download"), format!("{dir}/../../api/v1/stream/{id}"), format!("{dir}/pictures/0?at=0")]
    {
        assert_eq!(anon(&bad).await.status, StatusCode::NOT_FOUND, "{bad}");
    }
    assert_eq!(anon(&format!("/api/v1/stream/{id}/master.m3u8")).await.status, StatusCode::UNAUTHORIZED);

    // Not this stream's, not this expiry, not a link at all.
    let parts: Vec<&str> = path.trim_start_matches("/cast/").splitn(4, '/').collect();
    let (sid, exp, tag) = (parts[0], parts[1], parts[2]);
    let forged = [
        format!("/cast/{sid}/{}/{tag}/master.m3u8", expires + 1),
        format!(
            "/cast/{sid}/{exp}/{}/master.m3u8",
            tag.replace(&tag[..1], if tag.starts_with('0') { "1" } else { "0" })
        ),
        format!("/cast/otherstream/{exp}/{tag}/master.m3u8"),
        format!("/cast/{sid}/{}/{tag}/master.m3u8", predatarr::now() - 5),
        format!("/cast/{sid}/{exp}/short/master.m3u8"),
    ];
    // Each from its own address: five wrong links from one would lock it out (below).
    for (i, p) in forged.iter().enumerate() {
        let status = r.app.send(get(p).peer(&format!("10.8.8.{i}:4000"))).await.status;
        assert_eq!(status, StatusCode::NOT_FOUND, "{p}");
    }
    // A client that keeps guessing is shut out, with the right link too.
    for _ in 0..8 {
        r.app.send(get(&forged[0]).peer("10.9.9.9:4000")).await;
    }
    assert_eq!(r.app.send(get(&path).peer("10.9.9.9:4000")).await.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(anon(&path).await.status, StatusCode::OK, "another address is not affected");

    // Only the stream's owner can make a link, and it dies with the stream.
    assert_eq!(
        r.app.send(post(&format!("/api/v1/stream/{id}/cast"), json!({}))).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(cast(json!({ "audio": 999 })).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(cast(json!({ "volume": 3 })).await.status, StatusCode::BAD_REQUEST);
    let gone = r.app.send(req(Method::DELETE, &format!("/api/v1/stream/{id}")).cookie(&r.cookie)).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT);
    assert_eq!(anon(&path).await.status, StatusCode::NOT_FOUND, "the link died with the stream");
}

#[tokio::test]
async fn plain_http_casting_is_off_until_the_setting_allows_it() {
    let r = rig(true).await;
    let id = r.start(&r.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    assert_eq!(r.until_done(&id).await["phase"], "ready");
    let link = || r.app.send(post(&format!("/api/v1/stream/{id}/cast"), json!({})).cookie(&r.cookie));
    let path = link().await.body["url"].as_str().unwrap().strip_prefix("https://predatarr.test").unwrap().to_owned();

    // A request that arrived in clear.
    let clear = "10.1.1.1:5000";
    r.app.state.plain_conns.insert_for_test(clear.parse().unwrap());
    assert_eq!(r.app.send(get(&path).peer(clear)).await.status, StatusCode::NOT_FOUND, "off by default");
    // Nothing else is served in clear, whatever the setting.
    let patched = r.app.send(patch("/api/v1/usenet/settings", json!({ "cast_http": true })).cookie(&r.cookie)).await;
    assert_eq!(patched.body["cast_http"], true, "{}", patched.raw);
    assert_ne!(r.app.send(get(&format!("/api/v1/stream/{id}/master.m3u8")).peer(clear)).await.status, StatusCode::OK);
    let allowed = r.app.send(get(&path).peer(clear)).await;
    assert_eq!(allowed.status, StatusCode::OK, "{}", allowed.raw);

    let both = link().await;
    let http = both.body["http_url"].as_str().unwrap();
    assert!(
        http.starts_with("http://predatarr.test/cast/") && both.body["url"].as_str().unwrap().starts_with("https://")
    );
    let audit = r.get("/api/v1/audit").await;
    assert!(audit.raw.contains("stream_settings_updated"), "{}", audit.raw);
    let off = r.app.send(patch("/api/v1/usenet/settings", json!({ "cast_http": false })).cookie(&r.cookie)).await;
    assert_eq!(off.body["cast_http"], false);
    assert_eq!(r.app.send(get(&path).peer(clear)).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_nzb_given_as_text_plays_joins_itself_and_can_be_saved() {
    let r = rig(true).await;
    let nzb = post_film(&r.news, "own-", "Own.Film.mkv", FILM);
    let start = |body: Value| r.app.send(post("/api/v1/stream/nzb", body).cookie(&r.cookie));
    let started = start(json!({ "text": nzb })).await;
    assert_eq!(started.status, StatusCode::OK, "{}", started.raw);
    let id = started.body["id"].as_str().unwrap().to_owned();
    let again = start(json!({ "text": nzb })).await;
    assert_eq!(again.body["id"], started.body["id"], "the same file joins the running stream");

    let info = r.until_done(&id).await;
    assert_eq!(info["phase"], "ready", "{info}");
    assert_eq!(info["saveable"], true);
    let master = r.get(&format!("/api/v1/stream/{id}/master.m3u8?audio=0")).await;
    assert_eq!(master.status, StatusCode::OK, "{}", master.raw);

    // The name defaults to the first file's, and saving works as for any stream.
    let saved = r.app.send(post(&format!("/api/v1/stream/{id}/save"), json!({})).cookie(&r.cookie)).await;
    assert_eq!(saved.status, StatusCode::CREATED, "{}", saved.raw);
    assert_eq!(saved.body["name"], "Own.Film.mkv");

    // The per-user limit counts it like any other stream.
    let other = post_film(&r.news, "own2-", "Other.mkv", FILM);
    let limited = start(json!({ "text": other })).await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS, "{}", limited.raw);
    assert_eq!(limited.code(), "stream_limit");
}

#[tokio::test]
async fn an_nzb_start_is_checked_before_anything_is_fetched_or_played() {
    let r = rig(true).await;
    let start = |body: Value| r.app.send(post("/api/v1/stream/nzb", body).cookie(&r.cookie));
    // Needs a login.
    let anon = r.app.send(post("/api/v1/stream/nzb", json!({ "text": "<nzb/>" }))).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
    // Exactly one of text and address.
    for body in [json!({}), json!({ "text": "<nzb/>", "url": "https://example.org/a.nzb" }), json!({ "text": "  " })] {
        assert_eq!(start(body).await.status, StatusCode::BAD_REQUEST);
    }
    // Addresses that may not be fetched: clear text, credentials, local and link-local literals.
    for url in [
        "http://example.org/a.nzb",
        "https://u:p@example.org/a.nzb",
        "https://127.0.0.1/a.nzb",
        "https://192.168.0.9:8989/a.nzb",
        "https://169.254.169.254/latest/meta-data",
        "https://[::1]/a.nzb",
        "file:///etc/passwd",
    ] {
        let refused = start(json!({ "url": url })).await;
        assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{url}: {}", refused.raw);
        assert!(!refused.raw.contains(url), "the address is not echoed");
    }
    assert_eq!(
        start(json!({ "url": "https://example.org/a.nzb", "proxy": 9999 })).await.status,
        StatusCode::BAD_REQUEST
    );
    // Unknown fields and bad names.
    assert_eq!(start(json!({ "text": "<nzb/>", "x": 1 })).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(start(json!({ "text": "<nzb/>", "name": "a\nb" })).await.status, StatusCode::BAD_REQUEST);
    // Text that is not an NZB starts a stream that fails with a fixed text.
    let junk = start(json!({ "text": "<html>not an nzb</html>" })).await;
    assert_eq!(junk.status, StatusCode::OK, "{}", junk.raw);
    let info = r.until_done(junk.body["id"].as_str().unwrap()).await;
    assert_eq!((info["phase"].as_str(), info["failure"]["code"].as_str()), (Some("failed"), Some("bad_nzb")), "{info}");
    assert!(!info.to_string().contains("not an nzb"), "{info}");
    // A text over the limit is refused unread.
    let huge = "x".repeat(16 * 1024 * 1024 + 1);
    assert_eq!(start(json!({ "text": huge })).await.status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn a_closed_page_detaches_its_stream_which_the_owner_can_still_reach() {
    let r = rig(true).await;
    let id = r.start(&r.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    assert_eq!(r.until_done(&id).await["phase"], "ready");
    let detach = |cookie: Option<&str>| {
        let mut q = post(&format!("/api/v1/stream/{id}/detach"), json!({}));
        if let Some(c) = cookie {
            q = q.cookie(c);
        }
        r.app.send(q)
    };
    assert_eq!(detach(None).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(detach(Some(&r.cookie)).await.status, StatusCode::NO_CONTENT);
    // Detached, the stream is still there for the same user, and asking for it takes the detach back.
    assert_eq!(r.get(&format!("/api/v1/stream/{id}")).await.status, StatusCode::OK);
    let gone = r.app.send(post("/api/v1/stream/nope/detach", json!({})).cookie(&r.cookie)).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn stream_limits_and_caps_are_settings_with_ranges_that_take_effect_at_once() {
    let r = rig(true).await;
    let settings = r.get("/api/v1/usenet/settings").await;
    assert_eq!(
        (
            settings.body["stream_per_user"].as_i64(),
            settings.body["stream_total"].as_i64(),
            settings.body["stream_idle_s"].as_i64(),
            settings.body["stream_detach_s"].as_i64(),
            settings.body["download_limit_mbps"].as_i64(),
            settings.body["serve_limit_mbps"].as_i64()
        ),
        (Some(1), Some(3), Some(120), Some(30), Some(0), Some(0)),
        "what was compiled in before is the default"
    );
    let patch = |body: Value| r.app.send(patch("/api/v1/usenet/settings", body).cookie(&r.cookie));
    for bad in [
        json!({ "stream_per_user": 0 }),
        json!({ "stream_per_user": 11 }),
        json!({ "stream_total": 33 }),
        json!({ "stream_idle_s": 29 }),
        json!({ "stream_detach_s": 301 }),
        json!({ "download_limit_mbps": -1 }),
        json!({ "serve_limit_mbps": 100001 }),
        json!({ "stream_per_user": 5 }), // more than the 3 in all
    ] {
        assert_eq!(patch(bad.clone()).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    // Two streams for one user once the setting says so, and the AI API shows the limits in force.
    let ok = patch(json!({ "stream_per_user": 2, "download_limit_mbps": 50, "serve_limit_mbps": 80 })).await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.raw);
    assert_eq!(r.start(&r.tokens[0]).await.status, StatusCode::OK);
    assert_eq!(r.start(&r.tokens[1]).await.status, StatusCode::OK, "the second is allowed now");
    let made = r.app.send(post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(&r.cookie)).await;
    let key = made.body["key"].as_str().unwrap().to_owned();
    let live = ai(&r, &key, "/streams").await;
    assert_eq!(
        (
            live.body["limits"]["per_user"].as_u64(),
            live.body["limits"]["download_bytes_per_s"].as_u64(),
            live.body["limits"]["serve_bytes_per_s"].as_u64()
        ),
        (Some(2), Some(6_250_000), Some(10_000_000)),
        "{}",
        live.raw
    );
    let after = r.get("/api/v1/usenet/settings").await;
    assert_eq!(
        (after.body["stream_per_user"].as_i64(), after.body["download_limit_mbps"].as_i64()),
        (Some(2), Some(50))
    );
    // The server-wide limit refuses a third and names where to change it.
    assert_eq!(patch(json!({ "stream_total": 2 })).await.status, StatusCode::OK);
    let third = r
        .app
        .send(post("/api/v1/stream/nzb", json!({ "text": post_film(&r.news, "z-", "Z.mkv", FILM) })).cookie(&r.cookie))
        .await;
    assert_eq!(third.status, StatusCode::TOO_MANY_REQUESTS, "{}", third.raw);
    assert!(third.raw.contains("Settings, Usenet") || third.code() == "stream_limit", "{}", third.raw);
}

#[tokio::test]
async fn a_saved_nzb_is_checked_against_the_providers_and_says_ok_partly_or_expired() {
    let r = rig(true).await;
    let nzb = post_film(&r.news, "chk-", "Chk.mkv", FILM);
    let started = r.app.send(post("/api/v1/stream/nzb", json!({ "text": nzb })).cookie(&r.cookie)).await;
    let id = started.body["id"].as_str().unwrap().to_owned();
    assert_eq!(r.until_done(&id).await["phase"], "ready");
    let saved = r.app.send(post(&format!("/api/v1/stream/{id}/save"), json!({})).cookie(&r.cookie)).await;
    assert_eq!(saved.status, StatusCode::CREATED, "{}", saved.raw);
    let entry = saved.body["id"].as_i64().unwrap();
    assert_eq!(saved.body["availability"], serde_json::Value::Null, "never checked");
    let check = || r.app.send(post(&format!("/api/v1/nzb-library/{entry}/check"), json!({})).cookie(&r.cookie));

    let ok = check().await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.raw);
    assert_eq!(ok.body["availability"], "ok");
    assert!(ok.body["checked_articles"].as_i64().unwrap() >= 2 && ok.body["checked_at"].as_i64().unwrap() > 0);
    // The fixture's articles carry date="1": too old to be real, so no age is claimed.
    assert_eq!(ok.body["posted_at"], serde_json::Value::Null);

    // One of the two ends gone: partly. Both gone: expired. Even though the stream cached them.
    r.news.fault("chk-1@t", Fault::Missing);
    assert_eq!(check().await.body["availability"], "partial");
    let last = (FILM.len()).div_ceil(PART);
    r.news.fault(&format!("chk-{last}@t"), Fault::Missing);
    let gone = check().await;
    assert_eq!(gone.body["availability"], "expired", "{}", gone.raw);
    assert_eq!(gone.body["missing_articles"], gone.body["checked_articles"]);
    let list = r.get("/api/v1/nzb-library").await;
    assert_eq!(list.body[0]["availability"], "expired");

    // The NZB's own date gives an age, and a provider's stated retention turns it into a hint.
    r.app.send(req(Method::DELETE, &format!("/api/v1/stream/{id}")).cookie(&r.cookie)).await;
    let old_day = predatarr::now() - 4000 * 86_400;
    let old = post_film(&r.news, "old-", "Old.mkv", FILM).replace("date=\"1\"", &format!("date=\"{old_day}\""));
    let started = r.app.send(post("/api/v1/stream/nzb", json!({ "text": old })).cookie(&r.cookie)).await;
    let sid = started.body["id"].as_str().unwrap().to_owned();
    assert_eq!(r.until_done(&sid).await["phase"], "ready");
    let saved = r.app.send(post(&format!("/api/v1/stream/{sid}/save"), json!({})).cookie(&r.cookie)).await;
    assert_eq!((saved.body["posted_at"].as_i64(), saved.body["age_days"].as_i64()), (Some(old_day), Some(4000)));
    assert_eq!(saved.body["beyond_retention"], false, "no provider states a retention yet");
    let provider = r.get("/api/v1/usenet/providers").await.body[0]["id"].as_i64().unwrap();
    let quota = |body: Value| {
        r.app.send(
            req(Method::PUT, &format!("/api/v1/usenet/providers/{provider}/quota"))
                .body(body.to_string())
                .cookie(&r.cookie),
        )
    };
    assert_eq!(quota(json!({ "gb": 0, "days": 30, "retention_days": 20001 })).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(quota(json!({ "gb": 0, "days": 30, "retention_days": 3000 })).await.body["retention_days"], 3000);
    let list = r.get("/api/v1/nzb-library").await;
    let beyond: Vec<_> =
        list.body.as_array().unwrap().iter().map(|e| e["beyond_retention"].as_bool().unwrap()).collect();
    assert_eq!(beyond.iter().filter(|b| **b).count(), 1, "only the 4000-day-old entry is past 3000 days: {beyond:?}");
    // Every answer that hands back the entry carries the same hint as the list.
    let old_entry = saved.body["id"].as_i64().unwrap();
    let again = r.app.send(post(&format!("/api/v1/stream/{sid}/save"), json!({})).cookie(&r.cookie)).await;
    assert_eq!((again.status, again.body["beyond_retention"].clone()), (StatusCode::OK, json!(true)), "{}", again.raw);
    let renamed = r
        .app
        .send(patch(&format!("/api/v1/nzb-library/{old_entry}"), json!({ "name": "Renamed" })).cookie(&r.cookie))
        .await;
    assert_eq!(
        (renamed.status, renamed.body["beyond_retention"].clone()),
        (StatusCode::OK, json!(true)),
        "{}",
        renamed.raw
    );
    assert_eq!(renamed.body["age_days"], 4000);

    assert_eq!(
        r.app.send(post("/api/v1/nzb-library/999/check", json!({})).cookie(&r.cookie)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        r.app.send(post(&format!("/api/v1/nzb-library/{entry}/check"), json!({}))).await.status,
        StatusCode::UNAUTHORIZED
    );
}

// ---- subtitle files from the viewer (docs/specs/streaming.md §38.2) ----

#[tokio::test]
async fn subtitle_files_are_uploaded_converted_saved_listed_and_forgotten() {
    let r = rig(true).await;
    let nzb = post_many(&r.news, "own-", &[("Film.2020.mkv", FILM)]);
    let started = r.app.send(post("/api/v1/stream/nzb", json!({ "text": nzb })).cookie(&r.cookie)).await;
    let sid = started.body["id"].as_str().unwrap().to_owned();
    assert_eq!(r.until_done(&sid).await["phase"], "ready");
    let path = format!("/api/v1/stream/{sid}/subtitle-file");
    let srt = "1\n00:00:01,000 --> 00:00:02,500\n<font color=red>Hallo</font> <i>Welt</i> & Co\n";
    let up = |name: &str, bytes: &[u8], save: bool| {
        let data = predatarr::hex::encode(bytes);
        r.app.send(post(&path, json!({ "name": name, "data": data, "save": save })).cookie(&r.cookie))
    };

    // Converted for the page, not kept.
    let ok = up("Film.2020.de.srt", srt.as_bytes(), false).await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.raw);
    assert_eq!((ok.body["language"].as_str(), ok.body["name"].as_str()), (Some("deu"), Some("German (added)")));
    assert_eq!(ok.body["id"], Value::Null);
    let cue = &ok.body["cues"][0];
    assert_eq!(cue["text"], "Hallo <i>Welt</i> &amp; Co");
    assert!(cue["start_ms"].as_u64().unwrap() >= 1000 && cue["end_ms"].as_u64() > cue["start_ms"].as_u64());
    let kept: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM nzb_subtitle").fetch_one(&r.app.state.db).await.unwrap();
    assert_eq!(kept, 0, "a session-only file is never stored");

    // Refused: no cue, an unknown kind, a bad name, bad hex, too large; nothing without a login.
    assert_eq!(up("a.srt", b"nothing here", false).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(up("a.sub", b"\x00\x01", false).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(up(&"n".repeat(300), srt.as_bytes(), false).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(up("a\nb.srt", srt.as_bytes(), false).await.status, StatusCode::BAD_REQUEST);
    let bad_hex = r.app.send(post(&path, json!({ "name": "a.srt", "data": "zz" })).cookie(&r.cookie)).await;
    assert_eq!(bad_hex.status, StatusCode::BAD_REQUEST);
    assert_eq!(up("a.srt", &vec![b'a'; (1 << 20) + 1], false).await.status, StatusCode::PAYLOAD_TOO_LARGE);
    let anon = r.app.send(post(&path, json!({ "name": "a.srt", "data": "00" }))).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
    let nothing = r
        .app
        .send(post("/api/v1/stream/nope/subtitle-file", json!({ "name": "a.srt", "data": "00" })).cookie(&r.cookie))
        .await;
    assert_eq!(nothing.status, StatusCode::NOT_FOUND);

    // Keeping it needs the NZB in the library.
    let early = up("Film.2020.de.srt", srt.as_bytes(), true).await;
    assert_eq!((early.status, early.code()), (StatusCode::CONFLICT, "not_saved"));
    let saved = r.app.send(post(&format!("/api/v1/stream/{sid}/save"), json!({})).cookie(&r.cookie)).await;
    assert!(saved.status.is_success(), "{}", saved.raw);
    let kept = up("Film.2020.de.srt", srt.as_bytes(), true).await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.raw);
    let sub_id = kept.body["id"].as_i64().unwrap();

    // Sealed, nameless, and back on the next ask.
    let (language, body): (String, Vec<u8>) =
        sqlx::query_as("SELECT language, body_enc FROM nzb_subtitle").fetch_one(&r.app.state.db).await.unwrap();
    assert_eq!(language, "deu");
    assert!(!body.windows(5).any(|w| w == b"Hallo"), "the stored file is sealed");
    let list = r.get(&format!("/api/v1/stream/{sid}/saved-subtitles")).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.raw);
    assert_eq!(list.body["subtitles"][0]["id"], sub_id);
    assert_eq!(list.body["subtitles"][0]["cues"][0]["text"], "Hallo <i>Welt</i> &amp; Co");

    // An SDH file comes back marked SDH, under the name it was added with.
    let sdh = up("Film.2020.en.SDH.srt", srt.as_bytes(), true).await;
    assert_eq!(sdh.status, StatusCode::OK, "{}", sdh.raw);
    assert!(sdh.body["name"].as_str().unwrap().contains("SDH"), "{}", sdh.raw);
    let list = r.get(&format!("/api/v1/stream/{sid}/saved-subtitles")).await;
    let back = list.body["subtitles"].as_array().unwrap().iter().find(|f| f["id"] == sdh.body["id"]).unwrap();
    assert_eq!(back["name"], sdh.body["name"]);

    // At most eight per entry.
    for _ in 0..6 {
        assert_eq!(up("x.de.srt", srt.as_bytes(), true).await.status, StatusCode::OK);
    }
    let full = up("x.de.srt", srt.as_bytes(), true).await;
    assert_eq!((full.status, full.code()), (StatusCode::CONFLICT, "subtitles_full"));

    // Forgotten one at a time.
    let del = |id: i64| {
        r.app.send(req(Method::DELETE, &format!("/api/v1/stream/{sid}/saved-subtitles/{id}")).cookie(&r.cookie))
    };
    assert_eq!(del(sub_id).await.status, StatusCode::NO_CONTENT);
    assert_eq!(del(sub_id).await.status, StatusCode::NOT_FOUND);
    assert_eq!(
        r.get(&format!("/api/v1/stream/{sid}/saved-subtitles")).await.body["subtitles"].as_array().unwrap().len(),
        7
    );

    // They go with the entry, and the AI API sees no text of them.
    let entry = saved.body["id"].as_i64().unwrap();
    let gone = r.app.send(req(Method::DELETE, &format!("/api/v1/nzb-library/{entry}")).cookie(&r.cookie)).await;
    assert!(gone.status.is_success(), "{}", gone.raw);
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM nzb_subtitle").fetch_one(&r.app.state.db).await.unwrap();
    assert_eq!(left, 0);
}

/// A search of the rig's indexer, with its id and the rows of its two releases by title ending.
async fn search_rows(r: &Rig) -> (String, Vec<(u64, String, String)>) {
    let start = r.app.send(post("/api/v1/search", json!({ "q": "Some Movie" })).cookie(&r.cookie)).await;
    assert_eq!(start.status, StatusCode::ACCEPTED, "{}", start.raw);
    let id = start.body["id"].as_str().unwrap().to_owned();
    wait_search(&r.app, &r.cookie, &id).await;
    let page =
        r.app.send(post(&format!("/api/v1/search/{id}/releases"), json!({ "merge": true })).cookie(&r.cookie)).await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.raw);
    let rows = page.body["releases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            assert_eq!(x["copies"], json!([]), "one indexer: nothing to merge");
            let token = x["download"].as_str().unwrap().rsplit('/').next().unwrap().to_owned();
            (x["id"].as_u64().unwrap(), x["title"].as_str().unwrap().to_owned(), token)
        })
        .collect();
    (id, rows)
}

#[tokio::test]
async fn try_another_copy_moves_a_failed_stream_to_another_release_of_the_film() {
    let news = News::new();
    // The first release's articles were never posted to the provider: it cannot play.
    let ghost = News::new();
    let a = post_film(&ghost, "a-", "Film.A.mkv", FILM);
    let b = post_film(&news, "b-", "Film.B.mkv", FILM);
    let r = rig_nzbs(news, [a, b], "Some.Movie.2020.1080p.WEB.x264-GRP0").await;
    let (search, rows) = search_rows(&r).await;
    let by = |end: &str| rows.iter().find(|(_, t, _)| t.ends_with(end)).cloned().unwrap();
    let (row0, _, token0) = by("GRP0");
    let (row1, _, _) = by("GRP1");

    let started = r.start(&token0).await;
    let id = started.body["id"].as_str().unwrap().to_owned();
    let info = r.until_done(&id).await;
    assert_eq!(info["phase"], "failed", "{info}");

    let another = |stream: String, row: u64, tried: Vec<u64>| {
        let body = json!({ "search": search, "row": row, "tried": tried });
        let cookie = r.cookie.clone();
        let app = &r.app;
        async move { app.send(post(&format!("/api/v1/stream/{stream}/another"), body).cookie(&cookie)).await }
    };
    let moved = another(id.clone(), row0, vec![]).await;
    assert_eq!(moved.status, StatusCode::OK, "{}", moved.raw);
    assert_eq!(moved.body["row"].as_u64(), Some(row1));
    let new_id = moved.body["stream"]["id"].as_str().unwrap().to_owned();
    assert_ne!(new_id, id);
    assert_eq!(r.until_done(&new_id).await["phase"], "ready");
    assert_eq!(r.get(&format!("/api/v1/stream/{id}")).await.status, StatusCode::NOT_FOUND, "the old one stopped");

    // Nothing else is left; the playing stream stays.
    let none = another(new_id.clone(), row1, vec![row0]).await;
    assert_eq!((none.status, none.body["error"]["code"].as_str()), (StatusCode::NOT_FOUND, Some("no_other_copy")));
    assert_eq!(r.get(&format!("/api/v1/stream/{new_id}")).await.status, StatusCode::OK);
    // A search that is gone, and a body that is not one.
    let gone = r
        .app
        .send(
            post(&format!("/api/v1/stream/{new_id}/another"), json!({ "search": "0".repeat(32), "row": 0 }))
                .cookie(&r.cookie),
        )
        .await;
    assert_eq!(gone.body["error"]["code"], "search_gone", "{}", gone.raw);
    let bad = r
        .app
        .send(post(&format!("/api/v1/stream/{new_id}/another"), json!({ "search": "x", "row": 0 })).cookie(&r.cookie))
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_start_falls_back_to_another_indexers_copy_when_the_first_file_is_no_nzb() {
    let news = News::new();
    let b = post_film(&news, "b-", "Film.B.mkv", FILM);
    let r = rig_nzbs(news, ["not an nzb".to_owned(), b], "Some.Movie.2020.1080p.WEB.x264-GRP0").await;
    let (_, rows) = search_rows(&r).await;
    let token = |end: &str| rows.iter().find(|(_, t, _)| t.ends_with(end)).unwrap().2.clone();
    let alone = r.start(&token("GRP0")).await;
    let failed = r.until_done(alone.body["id"].as_str().unwrap()).await;
    assert_eq!(failed["phase"], "failed", "{failed}");
    r.app
        .send(req(Method::DELETE, &format!("/api/v1/stream/{}", failed["id"].as_str().unwrap())).cookie(&r.cookie))
        .await;

    let body = json!({ "indexer": r.indexer, "token": token("GRP0"),
        "alternates": [{ "indexer": r.indexer, "token": token("GRP1") }] });
    let started = r.app.send(post("/api/v1/stream", body).cookie(&r.cookie)).await;
    assert_eq!(started.status, StatusCode::OK, "{}", started.raw);
    assert_eq!(r.until_done(started.body["id"].as_str().unwrap()).await["phase"], "ready");
    let many =
        json!({ "indexer": r.indexer, "token": "t", "alternates": vec![json!({ "indexer": 1, "token": "t" }); 5] });
    assert_eq!(r.app.send(post("/api/v1/stream", many).cookie(&r.cookie)).await.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_place_and_the_watched_mark_belong_to_the_film_not_the_release() {
    // The player names a release by its video file: two releases of one film.
    let r = rig_for([("Some.Movie.2020.1080p.WEB.x264-GRP0.mkv", FILM), ("Some.Movie.2020.720p.HDTV-GRP1.mkv", FILM)])
        .await;
    let (search, rows) = search_rows(&r).await;
    let token = |end: &str| rows.iter().find(|(_, t, _)| t.ends_with(end)).unwrap().2.clone();

    // A place saved under the release's own key, as before places were kept per film.
    let legacy = r.app.state.key.tag("stream-resume", b"Some.Movie.2020.1080p.WEB.x264-GRP0.mkv");
    let put = r
        .app
        .send(
            req(Method::PUT, &format!("/api/v1/positions/{legacy}"))
                .cookie(&r.cookie)
                .body(json!({ "seconds": 600, "duration": 7200 }).to_string()),
        )
        .await;
    assert_eq!(put.status, StatusCode::NO_CONTENT, "{}", put.raw);

    // Opening that release again moves the place to the film's key.
    let first = r.start(&token("GRP0")).await;
    let id0 = first.body["id"].as_str().unwrap().to_owned();
    let ready0 = r.until_done(&id0).await["ready"].clone();
    let (film, own) =
        (ready0["resume_key"].as_str().unwrap().to_owned(), ready0["copy_key"].as_str().unwrap().to_owned());
    assert_ne!(film, own, "the name says which film it is");
    assert_eq!(own, legacy, "the release's own key is the old one");
    assert_eq!(r.get(&format!("/api/v1/positions/{film}")).await.body["seconds"], 600);
    assert_eq!(r.get(&format!("/api/v1/positions/{legacy}")).await.body["seconds"], 0, "moved, not copied");
    r.app.send(req(Method::DELETE, &format!("/api/v1/stream/{id0}")).cookie(&r.cookie)).await;

    // Another release of the same film shares the place and, once marked, the watched mark.
    let other = r.start(&token("GRP1")).await;
    let id1 = other.body["id"].as_str().unwrap().to_owned();
    let ready1 = r.until_done(&id1).await["ready"].clone();
    assert_eq!(ready1["resume_key"], film);
    assert_ne!(ready1["copy_key"].as_str().unwrap(), own);
    let mark = r
        .app
        .send(
            req(Method::PUT, &format!("/api/v1/positions/{film}"))
                .cookie(&r.cookie)
                .body(json!({ "watched": true }).to_string()),
        )
        .await;
    assert_eq!(mark.status, StatusCode::NO_CONTENT);
    let page = r.app.send(post(&format!("/api/v1/search/{search}/releases"), json!({})).cookie(&r.cookie)).await;
    let watched: Vec<bool> =
        page.body["releases"].as_array().unwrap().iter().map(|x| x["watched"].as_bool().unwrap()).collect();
    assert_eq!(watched, [true, true], "{}", page.raw);
}

/// The first library entry's `offline` once its download is over.
async fn offline_done(r: &Rig) -> Value {
    for _ in 0..1200 {
        let copy = r.get("/api/v1/nzb-library").await.body[0]["offline"].clone();
        if matches!(copy["state"].as_str(), Some("done" | "failed")) {
            return copy;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the offline copy did not finish");
}

#[tokio::test]
async fn a_saved_nzb_whose_articles_are_gone_is_replaced_by_another_release_of_the_film() {
    let news = News::new();
    // The saved release's articles are gone from the provider; the other release is there.
    let ghost = News::new();
    let a = post_film(&ghost, "a-", "Some.Movie.2020.1080p.WEB.x264-GRP0.mkv", FILM);
    let b = post_film(&news, "b-", "Some.Movie.2020.720p.HDTV-GRP1.mkv", FILM);
    let dir = predatarr::testutil::tempdir().unwrap();
    let env = [("PREDATARR_OFFLINE_DIR", dir.path().to_str().unwrap())];
    let r = rig_nzbs_env(news, [a, b], "Some.Movie.2020.1080p.WEB.x264-GRP0", &env).await;
    let started = r.start(&r.tokens[0]).await;
    let sid = started.body["id"].as_str().unwrap().to_owned();
    r.until_done(&sid).await;
    let saved = r.app.send(post(&format!("/api/v1/stream/{sid}/save"), json!({})).cookie(&r.cookie)).await;
    assert_eq!(saved.status, StatusCode::CREATED, "{}", saved.raw);
    let entry = saved.body["id"].as_i64().unwrap();
    let name = saved.body["name"].clone();
    r.app.send(req(Method::DELETE, &format!("/api/v1/stream/{sid}")).cookie(&r.cookie)).await;
    let before = r.get(&format!("/api/v1/nzb-library/{entry}/download")).await.bytes;

    // It is kept on this server, as far as there was anything to download: nothing.
    r.app.state.offline.set_min_free(0); // CI's /tmp is smaller than what the server keeps free
    predatarr::http::routes::nzb_offline::spawn_worker(r.app.state.clone());
    let keep = req(Method::PUT, &format!("/api/v1/nzb-library/{entry}/offline")).cookie(&r.cookie);
    assert_eq!(r.app.send(keep).await.status, StatusCode::OK);
    let copy = offline_done(&r).await;
    assert!(copy["total"].as_i64().unwrap() > 0 && copy["missing"] == copy["total"], "{copy}");
    let old_digest = predatarr::db::nzb_library::digest(&r.app.state.db, entry).await.unwrap().unwrap();
    let old_files = dir.path().join(r.app.state.offline.entry_name(&old_digest));
    assert!(old_files.exists());

    let begun =
        r.app.send(post(&format!("/api/v1/nzb-library/{entry}/replacement-search"), json!({})).cookie(&r.cookie)).await;
    assert_eq!(begun.status, StatusCode::ACCEPTED, "{}", begun.raw);
    let search = begun.body["id"].as_str().unwrap().to_owned();
    wait_search(&r.app, &r.cookie, &search).await;
    let found = r
        .app
        .send(post(&format!("/api/v1/nzb-library/{entry}/replacements"), json!({ "search": search })).cookie(&r.cookie))
        .await;
    assert_eq!(found.status, StatusCode::OK, "{}", found.raw);
    let list = found.body.as_array().unwrap();
    assert_eq!(list.len(), 2, "both releases are of the film: {}", found.raw);
    let row = |end: &str| list.iter().find(|c| c["title"].as_str().unwrap().ends_with(end)).unwrap()["row"].clone();

    let replace = |row: Value| {
        let body = json!({ "search": search, "row": row });
        let (app, cookie) = (&r.app, r.cookie.clone());
        async move { app.send(post(&format!("/api/v1/nzb-library/{entry}/replace"), body).cookie(&cookie)).await }
    };
    let same = replace(row("GRP0")).await;
    assert_eq!((same.status, same.body["error"]["code"].as_str()), (StatusCode::CONFLICT, Some("incomplete")));
    let done = replace(row("GRP1")).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.raw);
    assert_eq!((done.body["id"].as_i64(), &done.body["name"]), (Some(entry), &name), "the entry stays itself");
    assert_ne!(r.get(&format!("/api/v1/nzb-library/{entry}/download")).await.bytes, before, "a new NZB");
    // The copy on this server is of the new NZB now, and the old one's files are gone.
    let copy = offline_done(&r).await;
    assert_eq!(
        (&copy["state"], &copy["missing"], &copy["done"]),
        (&json!("done"), &json!(0), &copy["total"]),
        "{copy}"
    );
    assert!(copy["bytes"].as_i64().unwrap() > FILM.len() as i64);
    assert!(!old_files.exists());
    let digest = predatarr::db::nzb_library::digest(&r.app.state.db, entry).await.unwrap().unwrap();
    assert!(dir.path().join(r.app.state.offline.entry_name(&digest)).exists());
    // A download of the old NZB still running then has no say over the new copy.
    use predatarr::db::nzb_offline::{Progress, update};
    let late = |digest: Vec<u8>| {
        let db = r.app.state.db.clone();
        async move { update(&db, entry, &digest, "done", Progress::default(), None).await.unwrap() }
    };
    assert!(!late(old_digest).await && late(digest).await);
    // It plays from the new NZB.
    let play = r.app.send(post(&format!("/api/v1/nzb-library/{entry}/stream"), json!({})).cookie(&r.cookie)).await;
    assert_eq!(play.status, StatusCode::OK, "{}", play.raw);
    assert_eq!(r.until_done(play.body["id"].as_str().unwrap()).await["phase"], "ready");
    // Nothing named in the audit or the logs' structured fields.
    let audit = r.get("/api/v1/audit").await;
    assert!(!audit.raw.contains("Some.Movie"), "{}", audit.raw);
}

// ---- the picture over the seek bar (docs/specs/streaming.md §44) ----

/// The samples of the first track fragment of a media segment: (count, size of the first).
fn first_traf(seg: &[u8]) -> (u32, u32) {
    let trun = seg.windows(4).position(|w| w == b"trun").expect("a trun box");
    let at = |o: usize| u32::from_be_bytes(seg[trun + o..trun + o + 4].try_into().unwrap());
    // After the name: version and flags, sample count, data offset, then (duration, size, …) per sample.
    (at(8), at(20))
}

#[tokio::test]
async fn a_seek_preview_is_one_picture_for_its_owner_and_no_part_of_the_playing() {
    let r = rig(true).await;
    let id = r.start(&r.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    let info = r.until_done(&id).await;
    assert_eq!(info["ready"]["previews"], true, "{info}");
    let base = format!("/api/v1/stream/{id}");

    // The film plays its first segment; the pointer is over the second.
    let seg = r.get(&format!("{base}/seg/1.m4s")).await;
    let preview = r.get(&format!("{base}/preview/1.m4s")).await;
    assert_eq!(preview.status, StatusCode::OK, "{}", preview.raw);
    assert_eq!(preview.headers["content-type"], "video/mp4");
    assert!(preview.headers["cache-control"].to_str().unwrap().starts_with("private"));
    assert!(preview.headers.get("content-encoding").is_none(), "media is never gzipped");
    assert_eq!(&preview.bytes[4..8], b"moof");
    assert_eq!(preview.bytes.windows(4).filter(|w| w == b"traf").count(), 1, "video and no sound");
    let (count, size) = first_traf(&preview.bytes);
    assert_eq!(count, 1, "one picture");
    let (whole_count, whole_size) = first_traf(&seg.bytes);
    assert!(whole_count > 1 && size == whole_size, "the picture the segment starts with");
    let picture = &preview.bytes[preview.bytes.len() - size as usize..];
    assert!(seg.bytes.windows(picture.len()).any(|w| w == picture), "byte for byte");
    assert!(preview.bytes.len() < seg.bytes.len());
    // A range, as a browser's cache may ask.
    let part = r.app.send(get(&format!("{base}/preview/1.m4s")).cookie(&r.cookie).header("range", "bytes=0-7")).await;
    assert_eq!((part.status, &part.bytes[..]), (StatusCode::PARTIAL_CONTENT, &preview.bytes[..8]));

    // Only names a segment has, and only segments the film has.
    for bad in ["9.m4s", "x.m4s", "+1.m4s", "-1.m4s", "1", ".m4s", "1.m4s.m4s", "99999999999999999999.m4s", "1.mp4"] {
        assert_eq!(r.get(&format!("{base}/preview/{bad}")).await.status, StatusCode::NOT_FOUND, "{bad}");
    }
    // Nobody else's, and nobody's without a login.
    r.app.add_user("eve", "eve-password-1").await;
    let eve = r.app.login_as("eve", "eve-password-1").await;
    assert_eq!(r.app.send(get(&format!("{base}/preview/1.m4s")).cookie(&eve)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.app.send(get(&format!("{base}/preview/1.m4s"))).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.get("/api/v1/stream/nope/preview/1.m4s").await.status, StatusCode::NOT_FOUND);

    // The previews are counted on their own: the film was served one segment, no gap appeared.
    let d = ai_streams(&r, &id).await;
    let c = &d["session"]["counters"];
    assert_eq!((c["segments_served"].as_u64(), c["previews_served"].as_u64()), (Some(1), Some(2)), "{c}");
    let after = r.get(&base).await;
    assert_eq!(after.body["progress"]["segments_built"], 1, "{}", after.raw);
    assert_eq!(after.body["ready"]["missing_articles"], 0);
}

#[tokio::test]
async fn previews_are_not_offered_where_one_picture_costs_too_much() {
    // A film unpacked in sequence: a picture far ahead would unpack everything before it.
    let packed: &[u8] = include_bytes!("fixtures/7z/streamfilm_lzma2.7z");
    let r = rig_for([("Film.A.7z", packed), ("Film.B.7z", packed)]).await;
    let id = r.start(&r.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    let info = r.until_done(&id).await;
    assert_eq!((info["phase"].as_str(), info["ready"]["previews"].as_bool()), (Some("ready"), Some(false)), "{info}");
    assert_eq!(r.get(&format!("/api/v1/stream/{id}/preview/0.m4s")).await.status, StatusCode::NOT_FOUND);

    // Video the server converts: one picture would cost the conversion of its segment.
    let x = rig_for([("Film.A.avi", AVI_XVID), ("Film.B.avi", AVI_XVID)]).await;
    let xid = x.start(&x.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    let conv = x.until_done(&xid).await;
    assert_eq!((conv["phase"].as_str(), conv["ready"]["previews"].as_bool()), (Some("ready"), Some(false)), "{conv}");
    assert_eq!(x.get(&format!("/api/v1/stream/{xid}/preview/0.m4s")).await.status, StatusCode::NOT_FOUND);

    // The same archive stored without compression is read at any place: previews are on.
    let stored: &[u8] = include_bytes!("fixtures/7z/streamfilm_copy.7z");
    let s = rig_for([("Film.A.7z", stored), ("Film.B.7z", stored)]).await;
    let sid = s.start(&s.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    let info = s.until_done(&sid).await;
    assert_eq!(info["ready"]["previews"], true, "{info}");
    let p = s.get(&format!("/api/v1/stream/{sid}/preview/0.m4s")).await;
    assert_eq!((p.status, &p.bytes[4..8]), (StatusCode::OK, &b"moof"[..]));
}

/// Whoever loses their access loses their streams, and with them the cast links made for them:
/// a link carries its own credential, so nothing else would end it for twelve hours.
#[tokio::test]
async fn a_cast_link_ends_with_the_key_or_user_it_was_made_by() {
    let r = rig(true).await;
    let path_of = |url: &str| url.strip_prefix("https://predatarr.test").unwrap().to_owned();

    // An API key's stream.
    let key = r.app.send(post("/api/v1/api-keys", json!({ "name": "tv" })).cookie(&r.cookie)).await;
    let secret = key.body["key"].as_str().unwrap().to_owned();
    let body = json!({ "indexer": r.indexer, "token": r.tokens[0] });
    let started = r.app.send(post("/api/v1/stream", body).header("x-api-key", &secret)).await;
    assert_eq!(started.status, StatusCode::OK, "{}", started.raw);
    let id = started.body["id"].as_str().unwrap().to_owned();
    let mut link = None;
    for _ in 0..1200 {
        let l = r.app.send(post(&format!("/api/v1/stream/{id}/cast"), json!({})).header("x-api-key", &secret)).await;
        if l.status == StatusCode::OK {
            link = Some(path_of(l.body["url"].as_str().unwrap()));
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let link = link.expect("the stream got ready");
    let app = &r.app;
    let play = |p: String| async move { app.send(get(&p)).await.status };
    assert_eq!(play(link.clone()).await, StatusCode::OK);
    let revoke = req(Method::DELETE, &format!("/api/v1/api-keys/{}", key.body["id"])).cookie(&r.cookie);
    assert_eq!(app.send(revoke).await.status, StatusCode::NO_CONTENT);
    assert_eq!(play(link).await, StatusCode::NOT_FOUND, "the key is gone, and its stream with it");

    // A user's stream: gone when their role changes, and when they are deleted while it runs.
    let made = app.send(post("/api/v1/users", json!({ "username": "guest", "password": PASSWORD })).cookie(&r.cookie));
    let guest_id = made.await.body["id"].as_i64().unwrap();
    for change in ["role", "delete"] {
        let guest = app.login_as("guest", PASSWORD).await;
        let body = json!({ "indexer": r.indexer, "token": r.tokens[1] });
        let started = app.send(post("/api/v1/stream", body).cookie(&guest)).await;
        // A viewer may not start one from a search, so the second round begins as an admin again.
        assert_eq!(started.status, StatusCode::OK, "{change}: {}", started.raw);
        let id = started.body["id"].as_str().unwrap().to_owned();
        let mut link = None;
        for _ in 0..1200 {
            let l = app.send(post(&format!("/api/v1/stream/{id}/cast"), json!({})).cookie(&guest)).await;
            if l.status == StatusCode::OK {
                link = Some(path_of(l.body["url"].as_str().unwrap()));
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let link = link.expect("the stream got ready");
        assert_eq!(play(link.clone()).await, StatusCode::OK);
        let user = format!("/api/v1/users/{guest_id}");
        let role = |role: &str| patch(&user, json!({ "role": role })).cookie(&r.cookie);
        if change == "role" {
            assert_eq!(app.send(role("viewer")).await.status, StatusCode::NO_CONTENT);
            assert_eq!(play(link).await, StatusCode::NOT_FOUND, "{change}");
            assert_eq!(app.send(role("admin")).await.status, StatusCode::NO_CONTENT);
        } else {
            assert_eq!(app.send(req(Method::DELETE, &user).cookie(&r.cookie)).await.status, StatusCode::NO_CONTENT);
            assert_eq!(play(link).await, StatusCode::NOT_FOUND, "{change}");
        }
    }
}

/// `predatarr user delete` runs beside the server and cannot reach its streams: the link itself
/// asks whether the person it was made by is still there.
#[tokio::test]
async fn a_cast_link_asks_whether_its_maker_still_exists() {
    let r = rig(true).await;
    let id = r.start(&r.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    assert_eq!(r.until_done(&id).await["phase"], "ready");
    let link = r.app.send(post(&format!("/api/v1/stream/{id}/cast"), json!({})).cookie(&r.cookie)).await;
    let path = link.body["url"].as_str().unwrap().strip_prefix("https://predatarr.test").unwrap().to_owned();
    assert_eq!(r.app.send(get(&path)).await.status, StatusCode::OK);
    sqlx::query("DELETE FROM \"user\"").execute(&r.app.state.db).await.unwrap();
    // However often the TV asks: a genuine link is no guess, so its address is not locked out.
    for _ in 0..8 {
        assert_eq!(r.app.send(get(&path)).await.status, StatusCode::NOT_FOUND);
    }
}

/// Shutting a device out ends what it may still play; signing out of a page leaves the TV alone.
#[tokio::test]
async fn revoking_a_session_ends_the_users_streams_and_signing_out_does_not() {
    let r = rig(true).await;
    let id = r.start(&r.tokens[0]).await.body["id"].as_str().unwrap().to_owned();
    assert_eq!(r.until_done(&id).await["phase"], "ready");
    let link = r.app.send(post(&format!("/api/v1/stream/{id}/cast"), json!({})).cookie(&r.cookie)).await;
    let path = link.body["url"].as_str().unwrap().strip_prefix("https://predatarr.test").unwrap().to_owned();
    let other = r.app.login().await;
    let out = r.app.send(post("/api/v1/auth/logout", json!({})).cookie(&other)).await;
    assert_eq!(out.status, StatusCode::NO_CONTENT);
    assert_eq!(r.app.send(get(&path)).await.status, StatusCode::OK, "signed out elsewhere");
    r.app.login().await;
    let sessions = r.get("/api/v1/sessions").await.body;
    let lost = sessions.as_array().unwrap().iter().find(|s| s["current"] == false).unwrap()["id"].clone();
    let gone = r.app.send(req(Method::DELETE, &format!("/api/v1/sessions/{lost}")).cookie(&r.cookie)).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT);
    assert_eq!(r.app.send(get(&path)).await.status, StatusCode::NOT_FOUND);
}
