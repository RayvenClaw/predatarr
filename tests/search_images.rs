//! Kept NZBs and release pictures of the manual search (docs/specs/indexer-proxy.md §8.8). The chain
//! is real: a mock Newznab indexer, a mock news server behind TLS, the search token, the background
//! loader, the sealed files on disk and the routes that show them.

use crate::common;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::http::StatusCode;
use common::*;
use predatarr::usenet::mock::{MockServer as News, serve_tls};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const UPSTREAM_KEY: &str = "UPSTREAMKEY123";
const PART: usize = 20_000;

/// A PNG's first bytes and enough after them to take two articles. It does not decode, so it is kept
/// as posted.
fn png() -> Vec<u8> {
    let mut b = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    b.extend((0..30_000u32).map(|i| (i % 251) as u8));
    b
}

fn jpeg() -> Vec<u8> {
    let mut b = vec![0xFF, 0xD8, 0xFF, 0xE0];
    b.extend((0..5_000u32).map(|i| (i % 13) as u8));
    b
}

/// Posts `data` as yEnc parts and returns the NZB's `<file>` for it, under `subject`.
fn post_file(news: &News, prefix: &str, subject: &str, name: &str, data: &[u8]) -> String {
    let total = data.len().div_ceil(PART);
    let mut segs = String::new();
    for n in 1..=total {
        let (start, end) = ((n - 1) * PART, (n * PART).min(data.len()));
        let id = format!("{prefix}{n}@t");
        news.add_part(&id, name, data.len() as u64, (n as u32, total as u32), start as u64, &data[start..end]);
        segs += &format!(r#"<segment bytes="{}" number="{n}">{id}</segment>"#, end - start);
    }
    let subject = subject.replace('"', "&quot;");
    format!(
        r#"<file poster="p" date="1" subject="{subject} yEnc (1/{total})"><groups><group>alt.binaries.x</group></groups><segments>{segs}</segments></file>"#
    )
}

fn nzb(files: &[String]) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">{}</nzb>"#,
        files.concat()
    )
}

const CAPS: &str = r#"<?xml version="1.0"?><caps><server title="mock"/><limits max="100" default="100"/>
<searching><search available="yes" supportedParams="q"/></searching>
<categories><category id="2000" name="Movies"/></categories></caps>"#;

/// A Newznab indexer with one release per NZB, titled `Some.Movie.2020.1080p.WEB.x264-GRP<n>`.
async fn newznab(nzbs: Vec<String>) -> MockServer {
    let titled = nzbs.into_iter().enumerate().map(|(i, n)| (format!("Some.Movie.2020.1080p.WEB.x264-GRP{i}"), n));
    newznab_titled(titled.collect()).await
}

/// A Newznab indexer with one release per (title, NZB).
async fn newznab_titled(nzbs: Vec<(String, String)>) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "caps"))
        .respond_with(ResponseTemplate::new(200).insert_header("content-type", "application/xml").set_body_string(CAPS))
        .mount(&server)
        .await;
    let host = server.uri();
    let items: String = nzbs
        .iter()
        .enumerate()
        .map(|(i, (title, _))| {
            format!(
                r#"<item><title>{title}</title><guid>nzb-{i}</guid>
<link>{host}/nzb/{i}.nzb?apikey={UPSTREAM_KEY}</link><pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate><size>{size}</size><category>2000</category>
<enclosure url="{host}/nzb/{i}.nzb?apikey={UPSTREAM_KEY}" length="{size}" type="application/x-nzb"/></item>"#,
                size = 1_500_000_000u64 + i as u64
            )
        })
        .collect();
    let feed = format!(r#"<?xml version="1.0"?><rss version="2.0"><channel><title>m</title>{items}</channel></rss>"#);
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "search"))
        .respond_with(ResponseTemplate::new(200).insert_header("content-type", "application/xml").set_body_string(feed))
        .mount(&server)
        .await;
    for (i, (_, body)) in nzbs.into_iter().enumerate() {
        Mock::given(method("GET"))
            .and(path_regex(format!(r"^/nzb/{i}\.nzb$")))
            .respond_with(
                ResponseTemplate::new(200).insert_header("content-type", "application/x-nzb").set_body_string(body),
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
    upstream: MockServer,
    news: Arc<News>,
    dir: predatarr::testutil::TempDir,
}

/// Release 0 holds a named PNG (two articles), an obfuscated JPEG, a file named `.png` that is no
/// picture, an NFO and a RAR volume; release 1 holds no picture.
async fn rig(with_provider: bool) -> Rig {
    let news = News::new();
    let rar = vec![b'R'; 50_000];
    let first = nzb(&[
        post_file(&news, "rar-", r#"[1/5] "Some.Movie.part01.rar""#, "Some.Movie.part01.rar", &rar),
        post_file(&news, "png-", r#"[2/5] "cover.png""#, "cover.png", &png()),
        post_file(&news, "obf-", "a8f7d6e5c4b3a2f1", "a8f7d6e5c4b3a2f1", &jpeg()),
        post_file(&news, "fake-", r#"[4/5] "fake.png""#, "fake.png", b"not a picture at all"),
        post_file(&news, "nfo-", r#"[5/5] "Some.Movie.nfo""#, "Some.Movie.nfo", b"info"),
    ]);
    let second = nzb(&[post_file(&news, "only-", r#"[1/1] "Other.mkv.part01.rar""#, "Other.part01.rar", &rar)]);
    let upstream = newznab(vec![first, second]).await;
    rig_on(news, upstream, with_provider).await
}

/// The app with the indexer `upstream` and, if asked, `news` as its Usenet provider.
async fn rig_on(news: Arc<News>, upstream: MockServer, with_provider: bool) -> Rig {
    let (port, ca) = serve_tls(&news).await;
    let dir = predatarr::testutil::tempdir().unwrap();
    let app = app_with_user(&[("PREDATARR_DATA_DIR", dir.path().to_str().unwrap())]).await;
    let cookie = app.login().await;
    let created = app
        .send(
            post(
                "/api/v1/indexers",
                json!({ "name": "nzb", "protocol": "usenet", "base_url": upstream.uri(), "allow_http": true, "api_key": UPSTREAM_KEY }),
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
                    json!({ "name": "local", "host": "localhost", "port": port, "username": "u", "password": "pw", "ca_pem": ca, "max_connections": 4 }),
                )
                .cookie(&cookie),
            )
            .await;
        assert_eq!(p.status, StatusCode::CREATED, "{}", p.raw);
    }
    Rig { app, cookie, indexer, upstream, news, dir }
}

impl Rig {
    /// A fresh search; its releases by title, newest tokens.
    async fn search(&self) -> Vec<Value> {
        let found = run_search(&self.app, &self.cookie, json!({ "q": "Some Movie" })).await;
        assert_eq!(found.status, StatusCode::OK, "{}", found.raw);
        let mut releases = found.body["releases"].as_array().unwrap().clone();
        releases.sort_by_key(|r| r["title"].as_str().unwrap().to_owned());
        releases
    }

    async fn post(&self, path: &str, body: Value) -> Resp {
        self.app.send(post(path, body).cookie(&self.cookie)).await
    }

    async fn load(&self, releases: &[&Value]) -> Resp {
        let asked: Vec<Value> =
            releases.iter().map(|r| json!({ "indexer": self.indexer, "token": token(r) })).collect();
        self.post("/api/v1/search/images", json!({ "releases": asked })).await
    }

    /// Polls until every key is done or failed.
    async fn settle(&self, keys: &[String]) -> Vec<Value> {
        for _ in 0..1200 {
            let r = self.post("/api/v1/search/images/state", json!({ "keys": keys })).await;
            assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
            let all = r.body["releases"].as_array().unwrap().clone();
            if all.iter().all(|s| matches!(s["state"].as_str(), Some("done" | "failed"))) {
                return all;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the pictures did not finish loading");
    }

    async fn nzb_downloads(&self, n: usize) -> usize {
        let wanted = format!("/nzb/{n}.nzb");
        self.upstream.received_requests().await.unwrap().iter().filter(|r| r.url.path() == wanted).count()
    }
}

fn token(r: &Value) -> String {
    r["download"].as_str().unwrap().rsplit('/').next().unwrap().to_owned()
}

#[tokio::test]
async fn only_the_pictures_of_the_nzb_are_downloaded_kept_and_shown_again() {
    let r = rig(true).await;
    let found = r.search().await;
    assert!(found.iter().all(|f| f["images"].is_null()), "nothing asked for yet");
    let loaded = r.load(&[&found[0], &found[1]]).await;
    assert_eq!(loaded.status, StatusCode::OK, "{}", loaded.raw);
    let keys: Vec<String> =
        loaded.body["releases"].as_array().unwrap().iter().map(|s| s["key"].as_str().unwrap().to_owned()).collect();
    assert_eq!(keys.len(), 2);
    assert!(keys.iter().all(|k| k.len() == 64) && keys[0] != keys[1]);
    assert!(!loaded.raw.contains(UPSTREAM_KEY) && !loaded.raw.contains("apikey"), "no link in the answer");

    let done = r.settle(&keys).await;
    assert_eq!(done[0]["state"], "done", "{done:?}");
    let images = done[0]["images"].as_array().unwrap();
    assert_eq!(images.len(), 2, "the named PNG and the obfuscated JPEG, not the fake: {done:?}");
    assert_eq!((done[1]["state"].as_str(), done[1]["images"].as_array().unwrap().len()), (Some("done"), 0));
    // Six articles: two of the PNG, the JPEG, the fake's one, and the first article of each release's
    // RAR volume to look inside (it is no RAR); never the rest of a volume or the NFO.
    assert_eq!(r.news.stats.bodies.load(Ordering::SeqCst), 6);

    let first = r.app.send(get(images[0]["url"].as_str().unwrap()).cookie(&r.cookie)).await;
    assert_eq!(first.status, StatusCode::OK);
    assert_eq!(first.headers["content-type"], "image/png");
    assert!(first.headers["cache-control"].to_str().unwrap().contains("immutable"));
    assert_eq!(first.bytes, png());
    let second = r.app.send(get(images[1]["url"].as_str().unwrap()).cookie(&r.cookie)).await;
    assert_eq!((second.headers["content-type"].to_str().unwrap(), second.bytes), ("image/jpeg", jpeg()));

    // Sealed on disk: the picture's bytes are nowhere in the files.
    let files: Vec<_> = std::fs::read_dir(r.dir.path().join("search-images")).unwrap().flatten().collect();
    assert_eq!(files.len(), 2);
    for f in files {
        let on_disk = std::fs::read(f.path()).unwrap();
        assert!(!on_disk.windows(8).any(|w| w == &png()[..8]) && !on_disk.windows(4).any(|w| w == &jpeg()[..4]));
    }

    // A later search shows them with the release, and asking again downloads nothing.
    let again = r.search().await;
    assert_eq!(again[0]["images"]["state"], "done");
    assert_eq!(again[0]["images"]["images"].as_array().unwrap().len(), 2);
    assert_eq!(again[1]["images"]["state"], "done");
    let reload = r.load(&[&again[0]]).await;
    assert_eq!(reload.body["releases"][0]["state"], "done", "{}", reload.raw);
    assert_eq!(r.news.stats.bodies.load(Ordering::SeqCst), 6);

    // The NZBs were kept: a download from either search does not ask the indexer again.
    assert_eq!((r.nzb_downloads(0).await, r.nzb_downloads(1).await), (1, 1));
    let file = r.app.send(get(again[0]["download"].as_str().unwrap()).cookie(&r.cookie)).await;
    assert_eq!(file.status, StatusCode::OK, "{}", file.raw);
    assert!(file.raw.contains("cover.png"));
    assert_eq!(r.nzb_downloads(0).await, 1, "served from the kept copy");

    // Nothing names the release in the request log.
    r.app.state.indexers.flush().await;
    let logged: Vec<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT query, title FROM indexer_request WHERE kind = 'grab'")
            .fetch_all(&r.app.state.db)
            .await
            .unwrap();
    assert_eq!(logged.len(), 2, "one grab per release, none for the kept copy");
    assert!(logged.iter().all(|(q, t)| q.is_none() && t.is_none()));
}

#[tokio::test]
async fn a_lost_picture_drops_its_release_so_it_can_load_again() {
    let r = rig(true).await;
    let found = r.search().await;
    let loaded = r.load(&[&found[0]]).await;
    let key = loaded.body["releases"][0]["key"].as_str().unwrap().to_owned();
    let done = r.settle(std::slice::from_ref(&key)).await;
    let url = done[0]["images"][0]["url"].as_str().unwrap().to_owned();
    for f in std::fs::read_dir(r.dir.path().join("search-images")).unwrap().flatten() {
        std::fs::remove_file(f.path()).unwrap();
    }
    let gone = r.app.send(get(&url).cookie(&r.cookie)).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
    let state = r.post("/api/v1/search/images/state", json!({ "keys": [key] })).await;
    assert_eq!(state.body["releases"][0]["state"], "none", "{}", state.raw);
    // Loaded again from the kept NZB: the indexer is not asked a second time.
    r.load(&[&found[0]]).await;
    let again = r.settle(std::slice::from_ref(&key)).await;
    assert_eq!(again[0]["images"].as_array().unwrap().len(), 2);
    assert_eq!(r.nzb_downloads(0).await, 1);
}

#[tokio::test]
async fn without_a_provider_the_release_fails_with_a_code_and_can_be_asked_again() {
    let r = rig(false).await;
    let found = r.search().await;
    let loaded = r.load(&[&found[0]]).await;
    let key = loaded.body["releases"][0]["key"].as_str().unwrap().to_owned();
    let failed = r.settle(std::slice::from_ref(&key)).await;
    assert_eq!((failed[0]["state"].as_str(), failed[0]["error"].as_str()), (Some("failed"), Some("no_provider")));
    // Its page shows the failure, and asking again queues it again.
    let again = r.search().await;
    assert_eq!(again[0]["images"]["error"], "no_provider");
    let retried = r.load(&[&again[0]]).await;
    assert!(matches!(retried.body["releases"][0]["state"].as_str(), Some("queued" | "loading" | "failed")));
}

#[tokio::test]
async fn bad_requests_are_refused_and_expired_links_named() {
    let r = rig(true).await;
    for body in [
        json!({ "releases": [] }),
        json!({ "releases": [{ "indexer": 0, "token": "x" }] }),
        json!({ "releases": [{ "indexer": r.indexer, "token": "" }] }),
        json!({ "releases": [{ "indexer": r.indexer, "token": "x", "extra": 1 }] }),
        json!({ "releases": (0..101).map(|_| json!({ "indexer": r.indexer, "token": "x" })).collect::<Vec<_>>() }),
    ] {
        let resp = r.post("/api/v1/search/images", body.clone()).await;
        assert_eq!(resp.status, StatusCode::BAD_REQUEST, "{body}: {}", resp.raw);
    }
    for keys in [json!([]), json!(["ABC"]), json!(["g".repeat(64)])] {
        let resp = r.post("/api/v1/search/images/state", json!({ "keys": keys })).await;
        assert_eq!(resp.status, StatusCode::BAD_REQUEST, "{keys}");
    }
    let forged =
        r.post("/api/v1/search/images", json!({ "releases": [{ "indexer": r.indexer, "token": "forged" }] })).await;
    assert_eq!(forged.status, StatusCode::OK);
    assert_eq!(
        (forged.body["releases"][0]["state"].as_str(), forged.body["releases"][0]["error"].as_str()),
        (Some("failed"), Some("link_expired"))
    );
    for path in ["/api/v1/search/images/0", "/api/v1/search/images/999"] {
        assert_eq!(r.app.send(get(path).cookie(&r.cookie)).await.status, StatusCode::NOT_FOUND, "{path}");
    }
    // Signed out: nothing.
    assert_eq!(r.app.send(get("/api/v1/search/images/1")).await.status, StatusCode::UNAUTHORIZED);
    let anon = r.app.send(post("/api/v1/search/images/state", json!({ "keys": ["a".repeat(64)] }))).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_posted_picture_is_kept_as_a_smaller_avif() {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_fn(640, 360, |x, y| image::Rgb([(x / 3) as u8, (y / 2) as u8, ((x ^ y) % 61) as u8]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let png = png.into_inner();
    let news = News::new();
    let upstream = newznab(vec![nzb(&[post_file(&news, "shot-", r#"[1/1] "shot.png""#, "shot.png", &png)])]).await;
    let r = rig_on(news, upstream, true).await;
    let found = r.search().await;
    let loaded = r.load(&[&found[0]]).await;
    let key = loaded.body["releases"][0]["key"].as_str().unwrap().to_owned();
    let done = r.settle(std::slice::from_ref(&key)).await;
    let kept = pictures(&r, &done[0]).await;
    assert_eq!(kept.len(), 1, "{done:?}");
    assert_eq!(kept[0].0, "image/avif");
    assert!(kept[0].1.len() < png.len());
    assert!(done[0]["images"][0]["bytes"].as_i64().unwrap() < i64::try_from(png.len()).unwrap());
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// What the cache holds of a posted picture: (content type, bytes).
fn cached(mime: &str, posted: Vec<u8>) -> (String, Vec<u8>) {
    match predatarr::http::picture::shrink(&posted) {
        Some(small) => ("image/avif".to_owned(), small),
        None => (mime.to_owned(), posted),
    }
}

/// The pictures of a `done` release, fetched: (content type, bytes) in the order given.
async fn pictures(r: &Rig, state: &Value) -> Vec<(String, Vec<u8>)> {
    assert_eq!(state["state"], "done", "{state}");
    let mut out = Vec::new();
    for image in state["images"].as_array().unwrap() {
        let got = r.app.send(get(image["url"].as_str().unwrap()).cookie(&r.cookie)).await;
        assert_eq!(got.status, StatusCode::OK);
        out.push((got.headers["content-type"].to_str().unwrap().to_owned(), got.bytes));
    }
    out
}

/// Pictures packed in archives made by RARLAB rar, 7-Zip and Info-ZIP (tests/fixtures/release-pictures,
/// gen.sh): an encrypted, compressed RAR 5 set over three obfuscated volumes opened by the `{{key}}` of
/// the title; an encrypted 7z opened by the NZB's password next to a loose picture; a deflated ZIP whose
/// SVG is left out; and the same RAR set without a key, which fails `needs_password`.
#[tokio::test]
async fn pictures_packed_in_archives_are_read_with_the_indexers_passwords() {
    let news = News::new();
    let rar: Vec<String> = (1..=3)
        .map(|n| {
            let data = fixture(&format!("release-pictures/pics_rar5.part{n}.rar"));
            let obfuscated = format!("{n}c0ffee5eed{n}a1b2c3d4e5");
            post_file(&news, &format!("rar{n}-"), &obfuscated, &obfuscated, &data)
        })
        .collect();
    let locked: Vec<String> = (1..=3)
        .map(|n| {
            let data = fixture(&format!("release-pictures/pics_rar5.part{n}.rar"));
            let name = format!("Locked.part{n}.rar");
            post_file(&news, &format!("lock{n}-"), &format!(r#""{name}""#), &name, &data)
        })
        .collect();
    let sevenz = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"><head><meta type="password">s7-pics</meta></head>{}{}</nzb>"#,
        post_file(&news, "7z-", r#"[1/2] "Pics.7z""#, "Pics.7z", &fixture("release-pictures/pics_aes.7z")),
        post_file(&news, "fold-", r#"[2/2] "folder.jpg""#, "folder.jpg", &jpeg()),
    );
    let zip = nzb(&[post_file(&news, "zip-", r#""Pics.zip""#, "Pics.zip", &fixture("release-pictures/pics.zip"))]);
    let upstream = newznab_titled(vec![
        ("Some.Movie.2020.1080p.WEB.x264-A{{bilder-ß1}}".into(), nzb(&rar)),
        ("Some.Movie.2020.1080p.WEB.x264-B".into(), sevenz),
        ("Some.Movie.2020.1080p.WEB.x264-C".into(), zip),
        ("Some.Movie.2020.1080p.WEB.x264-D".into(), nzb(&locked)),
    ])
    .await;
    let r = rig_on(news, upstream, true).await;
    let found = r.search().await;
    assert_eq!(found.len(), 4, "{found:?}");
    let loaded = r.load(&found.iter().collect::<Vec<_>>()).await;
    assert_eq!(loaded.status, StatusCode::OK, "{}", loaded.raw);
    let keys: Vec<String> =
        loaded.body["releases"].as_array().unwrap().iter().map(|s| s["key"].as_str().unwrap().to_owned()).collect();
    let done = r.settle(&keys).await;

    let rar_pictures = pictures(&r, &done[0]).await;
    assert_eq!(
        rar_pictures,
        [cached("image/png", fixture("images/demo.png")), cached("image/jpeg", fixture("images/sample.jpg"))],
        "both screenshots, in name order, and nothing else of the set"
    );
    assert_eq!(
        pictures(&r, &done[1]).await,
        [
            cached("image/jpeg", jpeg()),
            cached("image/webp", fixture("images/sample.webp")),
            cached("image/gif", fixture("images/sample.gif"))
        ],
        "the posted picture first, then the archive's"
    );
    assert_eq!(pictures(&r, &done[2]).await, [cached("image/bmp", fixture("images/sample.bmp"))], "no SVG");
    assert_eq!(
        (done[3]["state"].as_str(), done[3]["error"].as_str()),
        (Some("failed"), Some("needs_password")),
        "{done:?}"
    );

    // The key never reaches the request log, nor does any name.
    r.app.state.indexers.flush().await;
    let logged: Vec<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT query, title FROM indexer_request WHERE kind = 'grab'")
            .fetch_all(&r.app.state.db)
            .await
            .unwrap();
    assert_eq!(logged.len(), 4);
    assert!(logged.iter().all(|(q, t)| q.is_none() && t.is_none()));
}

/// What `GET /kept-nzbs` lists, by name.
async fn kept_list(r: &Rig) -> Vec<Value> {
    let listed = r.app.send(get("/api/v1/kept-nzbs").cookie(&r.cookie)).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.raw);
    assert!(!listed.raw.contains(UPSTREAM_KEY) && !listed.raw.contains("apikey"), "no link in the answer");
    let mut all = listed.body.as_array().unwrap().clone();
    all.sort_by_key(|k| k["name"].as_str().unwrap().to_owned());
    all
}

#[tokio::test]
async fn a_kept_nzb_with_pictures_is_listed_with_them_even_when_it_was_never_described() {
    let r = rig(true).await;
    let found = r.search().await;
    let loaded = r.load(&[&found[0], &found[1]]).await;
    let keys: Vec<String> =
        loaded.body["releases"].as_array().unwrap().iter().map(|s| s["key"].as_str().unwrap().to_owned()).collect();
    let done = r.settle(&keys).await;
    let ids: Vec<i64> = done[0]["images"].as_array().unwrap().iter().map(|i| i["id"].as_i64().unwrap()).collect();
    assert_eq!(ids.len(), 2);

    let listed = kept_list(&r).await;
    let with: Vec<&Value> = listed.iter().filter(|k| k["key"] == keys[0].as_str()).collect();
    assert_eq!(with.len(), 1, "{listed:?}");
    let shown: Vec<i64> = with[0]["images"].as_array().unwrap().iter().map(|i| i["id"].as_i64().unwrap()).collect();
    assert_eq!(shown, ids, "the cached pictures, in order");
    assert!(with[0]["images"][0]["url"].as_str().unwrap().starts_with("/api/v1/search/images/"));
    let other = listed.iter().find(|k| k["key"] == keys[1].as_str()).unwrap();
    assert!(other["images"].as_array().unwrap().is_empty(), "a release without pictures lists none");

    // Kept before descriptions existed: the list describes what has pictures, and only that.
    sqlx::query("DELETE FROM search_nzb_info").execute(&r.app.state.db).await.unwrap();
    let listed = kept_list(&r).await;
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["key"], keys[0].as_str());
    assert_eq!(listed[0]["images"].as_array().unwrap().len(), 2);
    assert_eq!(r.nzb_downloads(0).await, 1, "described from the kept copy, the indexer is not asked");
}

#[tokio::test]
async fn kept_nzbs_are_listed_by_name_played_and_handed_out_without_the_indexer() {
    let news = News::new();
    let rar = vec![b'R'; 50_000];
    let first = nzb(&[post_file(&news, "a-", r#"[1/1] "A.part01.rar""#, "A.part01.rar", &rar)]);
    let second = nzb(&[post_file(&news, "b-", r#"[1/1] "B.part01.rar""#, "B.part01.rar", &rar)]);
    let upstream = newznab_titled(vec![
        ("Some.Movie.2020.1080p.WEB.x264-A{{s3cret-1}}".into(), first),
        ("Some.Movie.2020.1080p.WEB.x264-B".into(), second),
    ])
    .await;
    let r = rig_on(news, upstream, true).await;
    assert!(kept_list(&r).await.is_empty(), "nothing fetched yet");
    assert_eq!(r.app.send(get("/api/v1/kept-nzbs")).await.status, StatusCode::UNAUTHORIZED);

    let found = r.search().await;
    for f in &found {
        let file = r.app.send(get(f["download"].as_str().unwrap()).cookie(&r.cookie)).await;
        assert_eq!(file.status, StatusCode::OK, "{}", file.raw);
    }
    let kept = kept_list(&r).await;
    assert_eq!(kept.len(), 2, "{kept:?}");
    assert_eq!(kept[0]["name"], "Some.Movie.2020.1080p.WEB.x264-A", "the key is no part of the name");
    assert_eq!(kept[1]["name"], "Some.Movie.2020.1080p.WEB.x264-B");
    for k in &kept {
        assert_eq!((k["indexer"].as_str(), k["indexer_id"].as_i64()), (Some("nzb"), Some(r.indexer)));
        assert_eq!((k["files"].as_i64(), k["posted_bytes"].as_i64()), (Some(1), Some(50_000)));
        assert!(k["nzb_bytes"].as_i64().unwrap() > 0 && k["kept_at"].as_i64().unwrap() > 0);
        assert!(k["library_id"].is_null());
    }
    let key = kept[0]["key"].as_str().unwrap().to_owned();
    assert_eq!(key.len(), 64);

    // Neither the title nor its key lies in the database in the clear.
    let sealed: Vec<(Vec<u8>, Option<Vec<u8>>)> =
        sqlx::query_as("SELECT name_enc, password_enc FROM search_nzb_info ORDER BY link_key")
            .fetch_all(&r.app.state.db)
            .await
            .unwrap();
    assert_eq!(sealed.iter().filter(|(_, p)| p.is_some()).count(), 1, "only the first title carries a key");
    for (name, password) in &sealed {
        assert!(!name.windows(10).any(|w| w == b"Some.Movie"));
        assert!(
            !password.iter().flatten().collect::<Vec<_>>().windows(6).any(|w| w.iter().map(|b| **b).eq(*b"s3cret"))
        );
    }

    // Handed out again under its title, with the key where downloaders read it; the indexer is not asked.
    let file = r.app.send(get(&format!("/api/v1/kept-nzbs/{key}/download")).cookie(&r.cookie)).await;
    assert_eq!(file.status, StatusCode::OK, "{}", file.raw);
    assert!(file.raw.contains("A.part01.rar"));
    let named = file.headers["content-disposition"].to_str().unwrap();
    assert!(named.contains("{{s3cret-1}}.nzb") && named.contains("x264-A"), "{named}");

    // Played from the kept copy: the stream carries the title, and can be saved to the library.
    let started = r.post(&format!("/api/v1/kept-nzbs/{key}/stream"), json!({})).await;
    assert_eq!(started.status, StatusCode::OK, "{}", started.raw);
    let stream = started.body["id"].as_str().unwrap().to_owned();
    let joined = r.post(&format!("/api/v1/kept-nzbs/{key}/stream"), json!({})).await;
    assert_eq!(joined.body["id"].as_str(), Some(stream.as_str()), "the same release again joins the stream");
    let mut saved = None;
    for _ in 0..1200 {
        let s = r.post(&format!("/api/v1/stream/{stream}/save"), json!({})).await;
        if s.status != StatusCode::CONFLICT {
            saved = Some(s);
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let saved = saved.expect("the kept NZB never reached the stream");
    assert_eq!(saved.status, StatusCode::CREATED, "{}", saved.raw);
    assert_eq!(saved.body["name"], "Some.Movie.2020.1080p.WEB.x264-A");
    let kept = kept_list(&r).await;
    assert_eq!(kept[0]["library_id"], saved.body["id"], "the list says which entry holds the same NZB");
    assert!(kept[1]["library_id"].is_null());
    assert_eq!((r.nzb_downloads(0).await, r.nzb_downloads(1).await), (1, 1), "one download each, ever");

    // Saved without a stream: from the kept copy, the indexer is not asked, and saving again finds it.
    let key_b = kept[1]["key"].as_str().unwrap().to_owned();
    let direct = r.post(&format!("/api/v1/kept-nzbs/{key_b}/save"), json!({})).await;
    assert_eq!(direct.status, StatusCode::CREATED, "{}", direct.raw);
    assert_eq!(direct.body["name"], "Some.Movie.2020.1080p.WEB.x264-B");
    assert_eq!(direct.body["indexer"], "nzb");
    let again = r.post(&format!("/api/v1/kept-nzbs/{key_b}/save"), json!({})).await;
    assert_eq!((again.status, &again.body["id"]), (StatusCode::OK, &direct.body["id"]), "{}", again.raw);
    let one_more = r.post(&format!("/api/v1/kept-nzbs/{key}/save"), json!({})).await;
    assert_eq!((one_more.status, &one_more.body["id"]), (StatusCode::OK, &saved.body["id"]));
    assert_eq!(kept_list(&r).await[1]["library_id"], direct.body["id"]);
    assert_eq!((r.nzb_downloads(0).await, r.nzb_downloads(1).await), (1, 1), "still one download each");
    let nope = r.post(&format!("/api/v1/kept-nzbs/{}/save", "0".repeat(64)), json!({})).await;
    assert_eq!(nope.status, StatusCode::NOT_FOUND);

    // Only the key of a kept NZB is one.
    for bad in ["x", &"g".repeat(64), &"0".repeat(64), &key.to_uppercase()] {
        let got = r.app.send(get(&format!("/api/v1/kept-nzbs/{bad}/download")).cookie(&r.cookie)).await;
        assert_eq!(got.status, StatusCode::NOT_FOUND, "{bad}");
        let play = r.post(&format!("/api/v1/kept-nzbs/{bad}/stream"), json!({})).await;
        assert_eq!(play.status, StatusCode::NOT_FOUND, "{bad}");
    }

    // One kept before kept NZBs were described is listed once it is used again.
    sqlx::query("DELETE FROM search_nzb_info").execute(&r.app.state.db).await.unwrap();
    assert!(kept_list(&r).await.is_empty());
    let again = r.search().await;
    let file = r.app.send(get(again[1]["download"].as_str().unwrap()).cookie(&r.cookie)).await;
    assert_eq!(file.status, StatusCode::OK, "{}", file.raw);
    let kept = kept_list(&r).await;
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0]["name"], "Some.Movie.2020.1080p.WEB.x264-B");
    assert_eq!(r.nzb_downloads(1).await, 1);

    // They go with their indexer.
    let gone =
        r.app.send(req(axum::http::Method::DELETE, &format!("/api/v1/indexers/{}", r.indexer)).cookie(&r.cookie)).await;
    assert!(gone.status.is_success(), "{}", gone.raw);
    assert!(kept_list(&r).await.is_empty());
}
