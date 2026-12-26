//! `/api/v1/nzb-library` (docs/specs/nzb-library.md). The chain is real: a mock Newznab indexer, a mock
//! news server behind TLS, the search token, the session, then saving and playing the saved NZB.

use crate::common;

use std::sync::Arc;
use std::time::Duration;

use axum::http::header::CONTENT_DISPOSITION;
use axum::http::{Method, StatusCode};
use common::*;
use predatarr::usenet::mock::{MockServer as News, serve_tls};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const FILM: &[u8] = include_bytes!("fixtures/mkv/h264_aac_ac3_srt.mkv");
const ENC_RAR5: &[u8] = include_bytes!("fixtures/rar-enc/rar5_hp_m3.rar");
const RAR_PASSWORD: &str = "Pässwört-ß1";
const TITLE: &str = "Some.Movie.2020.1080p.WEB.x264-GRP";
const PART: usize = 20_000;

fn post_film(news: &Arc<News>, name: &str, data: &[u8], head: &str) -> String {
    nzb_of(head, &post_file(news, "a", name, data))
}

/// Posts a file under message ids of its own (`prefix`) and returns its element of the NZB.
fn post_file(news: &Arc<News>, prefix: &str, name: &str, data: &[u8]) -> String {
    let total = data.len().div_ceil(PART);
    let mut segs = String::new();
    for n in 1..=total {
        let (start, end) = ((n - 1) * PART, (n * PART).min(data.len()));
        let id = format!("{prefix}-{n}@t");
        news.add_part(&id, name, data.len() as u64, (n as u32, total as u32), start as u64, &data[start..end]);
        segs += &format!(r#"<segment bytes="{}" number="{n}">{id}</segment>"#, end - start);
    }
    format!(
        r#"<file poster="p" date="1" subject="[1/1] - &quot;{name}&quot; yEnc (1/{total})"><groups><group>alt.binaries.x</group></groups><segments>{segs}</segments></file>"#
    )
}

fn nzb_of(head: &str, files: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">{head}{files}</nzb>"#
    )
}

const CAPS: &str = r#"<?xml version="1.0"?><caps><server title="mock"/><limits max="100" default="100"/>
<searching><search available="yes" supportedParams="q"/></searching>
<categories><category id="2000" name="Movies"/></categories></caps>"#;

async fn newznab(nzb: &str, title: &str) -> MockServer {
    let server = MockServer::start().await;
    let xml = |body: String| {
        ResponseTemplate::new(200).insert_header("content-type", "application/xml").set_body_string(body)
    };
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "caps"))
        .respond_with(xml(CAPS.into()))
        .mount(&server)
        .await;
    let host = server.uri();
    let feed = format!(
        r#"<?xml version="1.0"?><rss version="2.0"><channel><title>m</title><item><title>{title}</title><guid>n</guid>
<link>{host}/nzb/0.nzb?apikey=K</link><pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate><size>1500</size><category>2000</category>
<enclosure url="{host}/nzb/0.nzb?apikey=K" length="1500" type="application/x-nzb"/></item></channel></rss>"#
    );
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "search"))
        .respond_with(xml(feed))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/nzb/0\.nzb$"))
        .respond_with(
            ResponseTemplate::new(200).insert_header("content-type", "application/x-nzb").set_body_string(nzb),
        )
        .mount(&server)
        .await;
    server
}

struct Rig {
    app: TestApp,
    cookie: String,
    indexer: i64,
    token: String,
    nzb: String,
    upstream: MockServer,
    _news: Arc<News>,
}

async fn rig_with(name: &str, data: &[u8], head: &str, title: &str) -> Rig {
    rig_env(name, data, head, title, &[]).await
}

async fn rig_env(name: &str, data: &[u8], head: &str, title: &str, env: &[(&str, &str)]) -> Rig {
    let news = News::new();
    let nzb = post_film(&news, name, data, head);
    rig_nzb(news, nzb, title, env).await
}

async fn rig_nzb(news: Arc<News>, nzb: String, title: &str, env: &[(&str, &str)]) -> Rig {
    let (port, ca) = serve_tls(&news).await;
    let upstream = newznab(&nzb, title).await;
    let app = app_with_user(env).await;
    let cookie = app.login().await;
    let created = app
        .send(
            post(
                "/api/v1/indexers",
                json!({ "name": "nzb", "protocol": "usenet", "base_url": upstream.uri(), "allow_http": true, "api_key": "K" }),
            )
            .cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.raw);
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
    let found = run_search(&app, &cookie, json!({ "q": "Some Movie" })).await;
    assert_eq!(found.status, StatusCode::OK, "{}", found.raw);
    let token = found.body["releases"][0]["download"].as_str().unwrap().rsplit('/').next().unwrap().to_owned();
    Rig { app, cookie, indexer: created.body["id"].as_i64().unwrap(), token, nzb, upstream, _news: news }
}

async fn rig() -> Rig {
    rig_with("Film.A.mkv", FILM, "", TITLE).await
}

impl Rig {
    async fn get(&self, path: &str) -> Resp {
        self.app.send(get(path).cookie(&self.cookie)).await
    }

    async fn post(&self, path: &str) -> Resp {
        self.app.send(post(path, json!({})).cookie(&self.cookie)).await
    }

    async fn delete(&self, path: &str) -> Resp {
        self.app.send(req(Method::DELETE, path).cookie(&self.cookie)).await
    }

    async fn send(&self, method: Method, path: &str, body: Value) -> Resp {
        self.app.send(req(method, path).body(body.to_string()).cookie(&self.cookie)).await
    }

    /// A new folder's id.
    async fn folder(&self, name: &str, parent: Option<i64>) -> i64 {
        let r =
            self.send(Method::POST, "/api/v1/nzb-library/folders", json!({ "name": name, "parent_id": parent })).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
        r.body["id"].as_i64().unwrap()
    }

    async fn move_folder(&self, id: i64, parent: Option<i64>) -> Resp {
        self.send(Method::POST, &format!("/api/v1/nzb-library/folders/{id}/move"), json!({ "parent_id": parent })).await
    }

    async fn move_entry(&self, id: i64, folder: i64) -> Resp {
        self.send(Method::POST, &format!("/api/v1/nzb-library/{id}/move"), json!({ "folder_id": folder })).await
    }

    async fn upload(&self, folder: i64, data: &[u8]) -> Resp {
        let hex = predatarr::hex::encode(data);
        self.send(Method::PUT, &format!("/api/v1/nzb-library/folders/{folder}/image"), json!({ "data": hex })).await
    }

    async fn rename(&self, id: i64, name: &str) -> Resp {
        self.app.send(patch(&format!("/api/v1/nzb-library/{id}"), json!({ "name": name })).cookie(&self.cookie)).await
    }

    /// Starts the search's release and waits until it is prepared.
    async fn watch(&self) -> String {
        let r = self
            .app
            .send(post("/api/v1/stream", json!({ "indexer": self.indexer, "token": self.token })).cookie(&self.cookie))
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        let id = r.body["id"].as_str().unwrap().to_owned();
        assert_eq!(self.until_done(&id).await["phase"], "ready");
        id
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

    async fn saved(&self, stream: &str) -> i64 {
        let r = self.post(&format!("/api/v1/stream/{stream}/save")).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
        r.body["id"].as_i64().unwrap()
    }

    async fn grabs(&self) -> usize {
        let got = self.upstream.received_requests().await.unwrap();
        got.iter().filter(|r| r.url.path().starts_with("/nzb/")).count()
    }
}

#[tokio::test]
async fn a_saved_release_plays_again_without_the_search_or_the_indexer() {
    let r = rig().await;
    let stream = r.watch().await;
    let info = r.get(&format!("/api/v1/stream/{stream}")).await;
    assert_eq!((&info.body["saveable"], &info.body["library_id"]), (&json!(true), &Value::Null));

    let saved = r.post(&format!("/api/v1/stream/{stream}/save")).await;
    assert_eq!(saved.status, StatusCode::CREATED, "{}", saved.raw);
    let id = saved.body["id"].as_i64().unwrap();
    assert_eq!(saved.body["name"], TITLE);
    assert_eq!(saved.body["indexer"], "nzb");
    assert_eq!((&saved.body["files"], &saved.body["nzb_bytes"]), (&json!(1), &json!(r.nzb.len())));
    assert!(saved.body["posted_bytes"].as_i64().unwrap() >= FILM.len() as i64);
    assert_eq!(r.get(&format!("/api/v1/stream/{stream}")).await.body["library_id"], id);

    // The same NZB again is the same entry, and a later rename is not undone by it.
    assert_eq!(r.rename(id, "  My film  ").await.body["name"], "My film");
    let again = r.post(&format!("/api/v1/stream/{stream}/save")).await;
    assert_eq!((again.status, again.body["id"].as_i64()), (StatusCode::OK, Some(id)));
    assert_eq!(again.body["name"], "My film");

    // Byte for byte what the indexer delivered, named after the entry.
    let file = r.get(&format!("/api/v1/nzb-library/{id}/download")).await;
    assert_eq!(file.status, StatusCode::OK);
    assert_eq!(file.bytes, r.nzb.as_bytes());
    assert_eq!(file.headers["content-type"], "application/x-nzb");
    assert_eq!(file.headers["cache-control"], "no-store");
    assert_eq!(file.headers[CONTENT_DISPOSITION], "attachment; filename=\"My_film.nzb\"");

    // The indexer goes away; the entry stays and plays, with no further grab.
    assert_eq!(r.delete(&format!("/api/v1/stream/{stream}")).await.status, StatusCode::NO_CONTENT);
    assert_eq!(r.delete(&format!("/api/v1/indexers/{}", r.indexer)).await.status, StatusCode::NO_CONTENT);
    let grabs = r.grabs().await;
    let started = r.post(&format!("/api/v1/nzb-library/{id}/stream")).await;
    assert_eq!(started.status, StatusCode::OK, "{}", started.raw);
    let replay = started.body["id"].as_str().unwrap().to_owned();
    let info = r.until_done(&replay).await;
    assert_eq!(info["phase"], "ready", "{info}");
    assert_eq!(info["library_id"], id);
    let seg = r.get(&format!("/api/v1/stream/{replay}/seg/0.m4s?audio=0")).await;
    assert_eq!((seg.status, &seg.bytes[4..8]), (StatusCode::OK, &b"moof"[..]));
    assert_eq!(r.grabs().await, grabs, "a saved release does not touch the indexer");

    let listed = r.get("/api/v1/nzb-library").await;
    assert_eq!(listed.body.as_array().unwrap().len(), 1);
    assert_eq!(listed.body[0]["indexer"], "nzb", "the name outlives the indexer");
    assert!(listed.body[0]["last_played_at"].as_i64().unwrap() > 0);

    // Deleted during playback: it plays on and can be saved again from the same page.
    assert_eq!(r.delete(&format!("/api/v1/nzb-library/{id}")).await.status, StatusCode::NO_CONTENT);
    let info = r.get(&format!("/api/v1/stream/{replay}")).await;
    assert_eq!((&info.body["phase"], &info.body["library_id"]), (&json!("ready"), &Value::Null));
    let _ = r.saved(&replay).await;
    assert_eq!(r.get("/api/v1/nzb-library").await.body[0]["name"], "My film");

    let audit = r.app.audit_actions().await;
    for action in ["nzb_library.save", "nzb_library.rename", "nzb_library.delete"] {
        assert!(audit.iter().any(|a| a == action), "{action} in {audit:?}");
    }
}

/// Until the entry's record is written, which happens beside the stream.
async fn start_bytes(rig: &Rig, entry: i64) -> i64 {
    for _ in 0..3000 {
        let row: Option<i64> = sqlx::query_scalar("SELECT bytes FROM nzb_start WHERE entry_id = ?")
            .bind(entry)
            .fetch_optional(&rig.app.state.db)
            .await
            .unwrap();
        if let Some(bytes) = row {
            return bytes;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the record was not written");
}

#[tokio::test]
async fn a_saved_release_starts_the_second_time_without_downloading_anything() {
    let rig = rig().await;
    let stream = rig.watch().await;
    rig.until_done(&stream).await;
    let entry = rig.saved(&stream).await;
    // Saved while it played: Save NZB wrote what the start had learned.
    let stored = start_bytes(&rig, entry).await;
    assert!(stored > 0);
    let sealed: Vec<u8> = sqlx::query_scalar("SELECT facts_enc FROM nzb_start WHERE entry_id = ?")
        .bind(entry)
        .fetch_one(&rig.app.state.db)
        .await
        .unwrap();
    assert!(!sealed.windows(4).any(|w| w == b"film" || w == b"matr"), "sealed");

    // A new start: what the first one fetched must not sit in the article cache.
    let news = Arc::clone(&rig._news);
    rig.app.state.streams.drop_all().await;
    let before = news.stats.bodies.load(std::sync::atomic::Ordering::SeqCst);
    let again = rig.post(&format!("/api/v1/nzb-library/{entry}/stream")).await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.raw);
    let done = rig.until_done(again.body["id"].as_str().unwrap()).await;
    assert_eq!(done["phase"], "ready", "{done}");
    assert_eq!(done["progress"]["remembered"], true);
    let bodies = news.stats.bodies.load(std::sync::atomic::Ordering::SeqCst) - before;
    assert_eq!(bodies, 0, "no article of the film was needed to start it");

    let made = rig.app.send(post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(&rig.cookie)).await;
    let bearer = format!("Bearer {}", made.body["key"].as_str().unwrap());
    let ai = rig.app.send(get("/api/v1/ai/nzb-library").header("authorization", &bearer)).await;
    assert_eq!(ai.body["entries"][0]["start_bytes"], stored);
    let history = rig.app.send(get("/api/v1/ai/streams").header("authorization", &bearer)).await;
    assert_eq!(history.body["sessions"][0]["remembered"], true, "{}", history.raw);

    // It goes with its entry.
    assert_eq!(rig.delete(&format!("/api/v1/nzb-library/{entry}")).await.status, StatusCode::NO_CONTENT);
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM nzb_start").fetch_one(&rig.app.state.db).await.unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn a_record_that_does_not_open_only_costs_the_head_start() {
    let rig = rig().await;
    let stream = rig.watch().await;
    rig.until_done(&stream).await;
    let entry = rig.saved(&stream).await;
    start_bytes(&rig, entry).await;
    rig.app.state.streams.drop_all().await;
    sqlx::query("UPDATE nzb_start SET facts_enc = x'00112233'").execute(&rig.app.state.db).await.unwrap();
    let again = rig.post(&format!("/api/v1/nzb-library/{entry}/stream")).await;
    let id = again.body["id"].as_str().unwrap().to_owned();
    let done = rig.until_done(&id).await;
    assert_eq!((&done["phase"], &done["progress"]["remembered"]), (&json!("ready"), &json!(false)));
    // The start rewrote it.
    for _ in 0..3000 {
        let len: i64 =
            sqlx::query_scalar("SELECT length(facts_enc) FROM nzb_start").fetch_one(&rig.app.state.db).await.unwrap();
        if len > 4 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the record was not rewritten");
}

#[tokio::test]
async fn a_key_is_sealed_and_still_opens_the_release() {
    let title = format!("{TITLE}{{{{{RAR_PASSWORD}}}}}");
    let r = rig_with("Film.rar", ENC_RAR5, "", &title).await;
    let stream = r.watch().await;
    let id = r.saved(&stream).await;
    let listed = r.get("/api/v1/nzb-library").await;
    assert_eq!(listed.body[0]["name"], TITLE, "the key stays out of the name");
    assert!(!listed.raw.contains(RAR_PASSWORD));

    let (password, body): (Option<Vec<u8>>, Vec<u8>) =
        sqlx::query_as("SELECT password_enc, body_enc FROM nzb_library").fetch_one(&r.app.state.db).await.unwrap();
    let password = password.expect("the title's key is kept");
    assert!(!password.windows(RAR_PASSWORD.len()).any(|w| w == RAR_PASSWORD.as_bytes()));
    assert!(!body.windows(4).any(|w| w == b"<nzb"), "the NZB is sealed");

    // This key has characters a file name cannot carry safely.
    let file = r.get(&format!("/api/v1/nzb-library/{id}/download")).await;
    assert_eq!(file.bytes, r.nzb.as_bytes());
    assert!(!file.headers[CONTENT_DISPOSITION].to_str().unwrap().contains("{{"));

    assert_eq!(r.delete(&format!("/api/v1/stream/{stream}")).await.status, StatusCode::NO_CONTENT);
    let replay = r.post(&format!("/api/v1/nzb-library/{id}/stream")).await;
    let info = r.until_done(replay.body["id"].as_str().unwrap()).await;
    assert_eq!(info["phase"], "ready", "the stored key opens the archive: {info}");
}

#[tokio::test]
async fn a_simple_title_key_travels_in_the_download_name_and_an_nzb_key_in_the_file() {
    let r = rig_with("Film.A.mkv", FILM, "", &format!("{TITLE}{{{{s3cr3t}}}}")).await;
    let id = r.saved(&r.watch().await).await;
    let file = r.get(&format!("/api/v1/nzb-library/{id}/download")).await;
    assert_eq!(file.headers[CONTENT_DISPOSITION], format!("attachment; filename=\"{TITLE}{{{{s3cr3t}}}}.nzb\""));

    let head = r#"<head><meta type="password">in-the-nzb</meta></head>"#;
    let r = rig_with("Film.A.mkv", FILM, head, TITLE).await;
    let id = r.saved(&r.watch().await).await;
    let file = r.get(&format!("/api/v1/nzb-library/{id}/download")).await;
    assert!(file.raw.contains("in-the-nzb"));
    let body: Vec<u8> =
        sqlx::query_scalar("SELECT body_enc FROM nzb_library").fetch_one(&r.app.state.db).await.unwrap();
    assert!(!body.windows(10).any(|w| w == b"in-the-nzb"));
}

#[tokio::test]
async fn every_route_needs_a_login_and_checks_its_input() {
    let r = rig().await;
    let stream = r.watch().await;
    let id = r.saved(&stream).await;
    let entry = format!("/api/v1/nzb-library/{id}");

    let anonymous = [
        get("/api/v1/nzb-library"),
        get(&format!("{entry}/download")),
        post(&format!("{entry}/stream"), json!({})),
        post(&format!("/api/v1/stream/{stream}/save"), json!({})),
        patch(&entry, json!({ "name": "x" })),
        req(Method::DELETE, &entry),
    ];
    for call in anonymous {
        assert_eq!(r.app.send(call).await.status, StatusCode::UNAUTHORIZED);
    }

    assert_eq!(r.rename(id, "   ").await.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.rename(id, "a\nb").await.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.rename(id, &"x".repeat(256)).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.rename(id, &"ä".repeat(255)).await.status, StatusCode::OK);
    let extra = patch(&entry, json!({ "name": "x", "body_enc": "y" })).cookie(&r.cookie);
    assert_eq!(r.app.send(extra).await.status, StatusCode::BAD_REQUEST);

    assert_eq!(r.rename(id + 1, "x").await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.get("/api/v1/nzb-library/999/download").await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.post("/api/v1/nzb-library/999/stream").await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.delete("/api/v1/nzb-library/999").await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.post("/api/v1/stream/nosuchstream/save").await.status, StatusCode::NOT_FOUND);

    // A stream is private: another user cannot save it, though the library is shared.
    r.app.add_user("other", PASSWORD).await;
    let other = r.app.login_as("other", PASSWORD).await;
    let foreign = post(&format!("/api/v1/stream/{stream}/save"), json!({})).cookie(&other);
    assert_eq!(r.app.send(foreign).await.status, StatusCode::NOT_FOUND);
    let shared = r.app.send(get("/api/v1/nzb-library").cookie(&other)).await;
    assert_eq!(shared.body.as_array().unwrap().len(), 1);
}

fn code(r: &Resp) -> (StatusCode, Option<&str>) {
    (r.status, r.body["error"]["code"].as_str())
}

#[tokio::test]
async fn a_saved_nzb_lands_in_unsorted_and_moves_between_folders() {
    let r = rig().await;
    let id = r.saved(&r.watch().await).await;
    let folders = r.get("/api/v1/nzb-library/folders").await;
    assert_eq!(folders.body.as_array().unwrap().len(), 1, "{}", folders.raw);
    assert_eq!(folders.body[0]["name"], "Unsorted");
    assert_eq!(folders.body[0]["is_default"], true);
    let unsorted = folders.body[0]["id"].as_i64().unwrap();
    assert_eq!(r.get("/api/v1/nzb-library").await.body[0]["folder_id"], unsorted);

    let films = r.folder("Films", None).await;
    let moved = r.move_entry(id, films).await;
    assert_eq!((moved.status, &moved.body["folder_id"]), (StatusCode::OK, &json!(films)), "{}", moved.raw);
    // Up the hierarchy again, and a second save leaves it where it was put.
    let sub = r.folder("Sub", Some(films)).await;
    assert_eq!(r.move_entry(id, sub).await.body["folder_id"], sub);
    assert_eq!(r.move_entry(id, films).await.body["folder_id"], films);
    assert_eq!(r.move_entry(id, 999).await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.move_entry(999, films).await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.get("/api/v1/nzb-library").await.body[0]["folder_id"], films);
}

#[tokio::test]
async fn folders_go_four_levels_deep_and_a_move_counts_what_it_carries() {
    let r = rig().await;
    let a = r.folder("a", None).await;
    let b = r.folder("b", Some(a)).await;
    let c = r.folder("c", Some(b)).await;
    let d = r.folder("d", Some(c)).await;
    let path = "/api/v1/nzb-library/folders";
    let fifth = r.send(Method::POST, path, json!({ "name": "e", "parent_id": d })).await;
    assert_eq!(code(&fifth), (StatusCode::CONFLICT, Some("folder_too_deep")));
    let orphan = r.send(Method::POST, path, json!({ "name": "e", "parent_id": 999 })).await;
    assert_eq!(orphan.status, StatusCode::NOT_FOUND);

    let x = r.folder("x", None).await;
    let y = r.folder("y", Some(x)).await;
    assert_eq!(r.move_folder(x, Some(b)).await.status, StatusCode::OK, "x and y end on levels 3 and 4");
    assert_eq!(code(&r.move_folder(x, Some(c)).await), (StatusCode::CONFLICT, Some("folder_too_deep")));
    assert_eq!(code(&r.move_folder(a, Some(d)).await), (StatusCode::CONFLICT, Some("folder_into_itself")));
    assert_eq!(code(&r.move_folder(y, Some(y)).await), (StatusCode::CONFLICT, Some("folder_into_itself")));
    assert_eq!(r.move_folder(999, None).await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.move_folder(b, Some(999)).await.status, StatusCode::NOT_FOUND);
    let top = r.move_folder(x, None).await;
    assert_eq!((top.status, &top.body["parent_id"]), (StatusCode::OK, &Value::Null), "{}", top.raw);
    // Unsorted holds folders like any other, but cannot go anywhere.
    assert_eq!(r.move_folder(y, Some(1)).await.body["parent_id"], 1);
    assert_eq!(code(&r.move_folder(1, Some(a)).await), (StatusCode::CONFLICT, Some("folder_unsorted")));
}

#[tokio::test]
async fn a_deleted_folder_takes_its_folders_and_leaves_the_nzbs_in_unsorted() {
    let r = rig().await;
    let id = r.saved(&r.watch().await).await;
    let keep = r.folder("keep", None).await;
    let gone = r.folder("gone", None).await;
    let inner = r.folder("inner", Some(gone)).await;
    let inmost = r.folder("inmost", Some(inner)).await;
    assert_eq!(r.move_entry(id, inmost).await.status, StatusCode::OK);

    assert_eq!(r.delete(&format!("/api/v1/nzb-library/folders/{gone}")).await.status, StatusCode::NO_CONTENT);
    let left = r.get("/api/v1/nzb-library/folders").await;
    let ids: Vec<_> = left.body.as_array().unwrap().iter().map(|f| f["id"].as_i64().unwrap()).collect();
    assert_eq!(ids, [keep, 1], "by name: {}", left.raw);
    assert_eq!(r.get("/api/v1/nzb-library").await.body[0]["folder_id"], 1);

    assert_eq!(r.delete(&format!("/api/v1/nzb-library/folders/{gone}")).await.status, StatusCode::NOT_FOUND);
    assert_eq!(code(&r.delete("/api/v1/nzb-library/folders/1").await), (StatusCode::CONFLICT, Some("folder_unsorted")));
}

/// Entries with nothing behind them, for what only moves or deletes rows.
async fn bare_entries(r: &Rig, n: i64) -> Vec<i64> {
    sqlx::query_scalar(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?)
         INSERT INTO nzb_library (name, digest, files, posted_bytes, nzb_bytes, created_at, body_enc)
         SELECT 'x', randomblob(32), 1, 1, 1, 1, x'00' FROM n RETURNING id",
    )
    .bind(n)
    .fetch_all(&r.app.state.db)
    .await
    .unwrap()
}

/// Where each entry sits, by id.
async fn places(r: &Rig) -> std::collections::BTreeMap<i64, i64> {
    let list = r.get("/api/v1/nzb-library").await;
    let of = |e: &Value, key: &str| e[key].as_i64().unwrap();
    list.body.as_array().unwrap().iter().map(|e| (of(e, "id"), of(e, "folder_id"))).collect()
}

async fn folder_ids(r: &Rig) -> Vec<i64> {
    let list = r.get("/api/v1/nzb-library/folders").await;
    let mut ids: Vec<i64> = list.body.as_array().unwrap().iter().map(|f| f["id"].as_i64().unwrap()).collect();
    ids.sort_unstable();
    ids
}

#[tokio::test]
async fn a_selection_moves_as_a_whole_or_not_at_all() {
    let r = rig().await;
    let ids = bare_entries(&r, 3).await;
    let a = r.folder("a", None).await;
    let b = r.folder("b", Some(a)).await;
    let c = r.folder("c", Some(b)).await;
    let x = r.folder("x", None).await;
    let y = r.folder("y", Some(x)).await;
    let path = "/api/v1/nzb-library/move";
    let moving = async |entries: &[i64], folders: &[i64], target: Option<i64>| {
        r.send(Method::POST, path, json!({ "entries": entries, "folders": folders, "target": target })).await
    };

    assert_eq!(moving(&ids[..2], &[x], Some(b)).await.status, StatusCode::NO_CONTENT);
    let at = places(&r).await;
    assert_eq!((at[&ids[0]], at[&ids[1]], at[&ids[2]]), (b, b, 1));
    let folders = r.get("/api/v1/nzb-library/folders").await;
    let parent =
        |id: i64| folders.body.as_array().unwrap().iter().find(|f| f["id"] == id).unwrap()["parent_id"].clone();
    assert_eq!((parent(x), parent(y)), (json!(b), json!(x)), "y stays inside x");

    // One that cannot go keeps the others where they are.
    for (entries, folders, target, status, why) in [
        (vec![ids[2], 999], vec![], Some(a), StatusCode::NOT_FOUND, "a missing entry"),
        (vec![ids[2]], vec![999], Some(a), StatusCode::NOT_FOUND, "a missing folder"),
        (vec![ids[2]], vec![], Some(999), StatusCode::NOT_FOUND, "a missing target"),
        (vec![ids[2]], vec![x], Some(c), StatusCode::CONFLICT, "a fifth level"),
        (vec![ids[2]], vec![a], Some(c), StatusCode::CONFLICT, "into itself"),
        (vec![ids[2]], vec![1], Some(a), StatusCode::CONFLICT, "Unsorted"),
        (vec![ids[2]], vec![x], None, StatusCode::BAD_REQUEST, "an entry at the top"),
        (vec![], vec![], Some(a), StatusCode::BAD_REQUEST, "nothing"),
        (vec![-1], vec![], Some(a), StatusCode::NOT_FOUND, "no id"),
    ] {
        assert_eq!(moving(&entries, &folders, target).await.status, status, "{why}");
        assert_eq!(places(&r).await, at, "{why}");
    }

    assert_eq!(moving(&[], &[x, b], None).await.status, StatusCode::NO_CONTENT, "folders go to the top together");
    let audit: Vec<(Option<String>, String)> =
        sqlx::query_as("SELECT target, detail_json FROM audit WHERE action = 'nzb_library.move_many' ORDER BY id")
            .fetch_all(&r.app.state.db)
            .await
            .unwrap();
    assert_eq!(audit.len(), 2, "one line for each selection that moved");
    assert_eq!(audit[0].0, None);
    assert_eq!(serde_json::from_str::<Value>(&audit[0].1).unwrap(), json!({ "entries": 2, "folders": 1 }));
}

#[tokio::test]
async fn a_selection_is_deleted_in_one_step_and_its_folders_leave_their_nzbs() {
    let r = rig().await;
    let ids = bare_entries(&r, 3).await;
    let gone = r.folder("gone", None).await;
    let inner = r.folder("inner", Some(gone)).await;
    let keep = r.folder("keep", None).await;
    r.move_entry(ids[0], inner).await;
    let path = "/api/v1/nzb-library/delete";

    let refused = r.send(Method::POST, path, json!({ "entries": [ids[1]], "folders": [keep, 1] })).await;
    assert_eq!(code(&refused), (StatusCode::CONFLICT, Some("folder_unsorted")));
    assert_eq!((places(&r).await.len(), folder_ids(&r).await), (3, vec![1, gone, inner, keep]), "nothing went");
    let none = r.send(Method::POST, path, json!({ "entries": [], "folders": [] })).await;
    assert_eq!(none.status, StatusCode::BAD_REQUEST);

    // What another tab deleted already is no reason to keep the rest; `inner` goes with `gone`.
    let body = json!({ "entries": [ids[1], 999], "folders": [gone, inner] });
    assert_eq!(r.send(Method::POST, path, body).await.status, StatusCode::NO_CONTENT);
    assert_eq!(places(&r).await, [(ids[0], 1), (ids[2], 1)].into(), "the NZB of a deleted folder is in Unsorted");
    assert_eq!(folder_ids(&r).await, [1, keep]);
}

#[tokio::test]
async fn a_whole_library_moves_in_one_request() {
    let r = rig().await;
    let ids = bare_entries(&r, 5000).await;
    let films = r.folder("Films", None).await;
    let body = json!({ "entries": ids, "folders": [], "target": films });
    let moved = r.send(Method::POST, "/api/v1/nzb-library/move", body).await;
    assert_eq!(moved.status, StatusCode::NO_CONTENT, "{}", moved.raw);
    assert!(places(&r).await.values().all(|f| *f == films));
}

#[tokio::test]
async fn every_folder_can_be_renamed_and_get_an_icon_or_an_image() {
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n a very small picture";
    let r = rig().await;
    let f = r.folder("  Films ", None).await;
    let path = format!("/api/v1/nzb-library/folders/{f}");
    let named = r.send(Method::PATCH, &path, json!({ "name": " Kino " })).await;
    assert_eq!(named.body["name"], "Kino", "{}", named.raw);
    let unsorted = r.send(Method::PATCH, "/api/v1/nzb-library/folders/1", json!({ "name": "Inbox" })).await;
    assert_eq!((unsorted.status, &unsorted.body["is_default"]), (StatusCode::OK, &json!(true)));
    assert_eq!(r.send(Method::PATCH, &path, json!({ "name": "a\nb" })).await.status, StatusCode::BAD_REQUEST);

    let icon = format!("{path}/icon");
    let picked = r.send(Method::PUT, &icon, json!({ "icon": "Clapperboard" })).await;
    assert_eq!((picked.status, &picked.body["icon"]), (StatusCode::OK, &json!("Clapperboard")), "{}", picked.raw);
    assert_eq!(r.send(Method::PUT, &icon, json!({ "icon": "<svg>" })).await.status, StatusCode::BAD_REQUEST);

    // An image replaces the icon, and the other way round.
    let image = format!("{path}/image");
    assert_eq!(r.get(&image).await.status, StatusCode::NOT_FOUND);
    let up = r.upload(f, PNG).await;
    assert_eq!((up.status, &up.body["icon"]), (StatusCode::OK, &Value::Null), "{}", up.raw);
    let version = up.body["image_version"].as_str().unwrap().to_owned();
    let shown = r.get(&format!("{image}?v={version}")).await;
    assert_eq!((shown.status, shown.bytes.as_slice()), (StatusCode::OK, PNG));
    assert_eq!(shown.headers["content-type"], "image/png");
    assert_eq!(shown.headers["x-content-type-options"], "nosniff");
    assert!(shown.headers["cache-control"].to_str().unwrap().contains("immutable"));
    assert_eq!(r.get(&format!("{image}?v=old")).await.headers["cache-control"], "private, no-cache");
    assert_eq!(r.get(&format!("{image}?v={}", "a".repeat(33))).await.status, StatusCode::NOT_FOUND);

    let back = r.send(Method::PUT, &icon, json!({ "icon": "Film" })).await;
    assert_eq!((&back.body["icon"], &back.body["image_version"]), (&json!("Film"), &Value::Null));
    assert_eq!(r.get(&image).await.status, StatusCode::NOT_FOUND);
    let _ = r.upload(f, PNG).await;
    let plain = r.send(Method::DELETE, &icon, json!({})).await;
    assert_eq!(
        (plain.status, &plain.body["icon"], &plain.body["image_version"]),
        (StatusCode::OK, &Value::Null, &Value::Null)
    );

    // Only what the bytes prove is an image comes in. A script in an SVG never does.
    let svg = r.upload(f, b"<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>").await;
    assert_eq!(svg.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.upload(f, b"").await.status, StatusCode::BAD_REQUEST);
    let not_hex = r.send(Method::PUT, &image, json!({ "data": "zz" })).await;
    assert_eq!(not_hex.status, StatusCode::BAD_REQUEST);

    let mut large = PNG.to_vec();
    large.resize(1024 * 1024, 0);
    assert_eq!(r.upload(f, &large).await.status, StatusCode::OK, "1 MiB fits");
    large.push(0);
    assert_eq!(r.upload(f, &large).await.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(r.upload(999, PNG).await.status, StatusCode::NOT_FOUND);

    let audit = r.app.audit_actions().await;
    for action in ["nzb_library.folder_create", "nzb_library.folder_rename", "nzb_library.folder_icon"] {
        assert!(audit.iter().any(|a| a == action), "{action} in {audit:?}");
    }
}

#[tokio::test]
async fn the_folder_limit_holds_and_every_folder_route_needs_a_login() {
    let r = rig().await;
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 999)
         INSERT INTO nzb_folder (name, created_at) SELECT 'x', 1 FROM n",
    )
    .execute(&r.app.state.db)
    .await
    .unwrap();
    let full =
        r.send(Method::POST, "/api/v1/nzb-library/folders", json!({ "name": "one more", "parent_id": null })).await;
    assert_eq!(code(&full), (StatusCode::CONFLICT, Some("folders_full")));

    let anonymous = [
        get("/api/v1/nzb-library/folders"),
        post("/api/v1/nzb-library/folders", json!({ "name": "x", "parent_id": null })),
        patch("/api/v1/nzb-library/folders/1", json!({ "name": "x" })),
        req(Method::DELETE, "/api/v1/nzb-library/folders/2"),
        post("/api/v1/nzb-library/folders/2/move", json!({ "parent_id": null })),
        post("/api/v1/nzb-library/1/move", json!({ "folder_id": 1 })),
        post("/api/v1/nzb-library/move", json!({ "entries": [1], "folders": [], "target": 1 })),
        post("/api/v1/nzb-library/delete", json!({ "entries": [1], "folders": [] })),
        req(Method::PUT, "/api/v1/nzb-library/folders/1/icon").body(json!({ "icon": "Film" }).to_string()),
        req(Method::DELETE, "/api/v1/nzb-library/folders/1/icon"),
        req(Method::PUT, "/api/v1/nzb-library/folders/1/image").body(json!({ "data": "00" }).to_string()),
        get("/api/v1/nzb-library/folders/1/image"),
        req(Method::PUT, "/api/v1/nzb-library/1/poster").body(json!({ "data": "00" }).to_string()),
        req(Method::DELETE, "/api/v1/nzb-library/1/poster"),
        get("/api/v1/nzb-library/1/poster"),
    ];
    for call in anonymous {
        assert_eq!(r.app.send(call).await.status, StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
async fn a_full_library_refuses_a_new_entry_but_not_a_known_one() {
    let r = rig().await;
    let stream = r.watch().await;
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 5000)
         INSERT INTO nzb_library (name, digest, files, posted_bytes, nzb_bytes, created_at, body_enc)
         SELECT 'x', randomblob(32), 1, 1, 1, 1, x'00' FROM n",
    )
    .execute(&r.app.state.db)
    .await
    .unwrap();
    let full = r.post(&format!("/api/v1/stream/{stream}/save")).await;
    assert_eq!(
        (full.status, full.body["error"]["code"].as_str()),
        (StatusCode::CONFLICT, Some("library_full")),
        "{}",
        full.raw
    );

    sqlx::query("DELETE FROM nzb_library WHERE id = 1").execute(&r.app.state.db).await.unwrap();
    let _ = r.saved(&stream).await;
    // Full again, with this very NZB in it.
    assert_eq!(r.post(&format!("/api/v1/stream/{stream}/save")).await.status, StatusCode::OK);
}

#[tokio::test]
async fn an_entry_that_does_not_open_fails_with_a_code_and_no_detail() {
    let r = rig().await;
    let stream = r.watch().await;
    let id = r.saved(&stream).await;
    assert_eq!(r.delete(&format!("/api/v1/stream/{stream}")).await.status, StatusCode::NO_CONTENT);
    sqlx::query("UPDATE nzb_library SET body_enc = x'0011'").execute(&r.app.state.db).await.unwrap();

    let file = r.get(&format!("/api/v1/nzb-library/{id}/download")).await;
    assert_eq!(file.status, StatusCode::INTERNAL_SERVER_ERROR);
    let started = r.post(&format!("/api/v1/nzb-library/{id}/stream")).await;
    let info = r.until_done(started.body["id"].as_str().unwrap()).await;
    assert_eq!((&info["phase"], &info["failure"]["code"]), (&json!("failed"), &json!("library_unreadable")));
    assert_eq!(info["saveable"], false);
}

#[tokio::test]
async fn the_ai_api_shows_sizes_and_no_name_or_key() {
    let r = rig_with("Film.A.mkv", FILM, "", &format!("{TITLE}{{{{s3cr3t}}}}")).await;
    let _ = r.saved(&r.watch().await).await;
    let _ = r.folder("Secret Film Collection", None).await;
    let made = r.app.send(post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(&r.cookie)).await;
    let key = made.body["key"].as_str().unwrap();
    let answer = r.app.send(get("/api/v1/ai/nzb-library").header("authorization", &format!("Bearer {key}"))).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.raw);
    assert_eq!(answer.body["count"], 1);
    assert_eq!(answer.body["entries"][0]["indexer"], "nzb");
    assert_eq!(answer.body["entries"][0]["folder_id"], 1);
    assert_eq!(answer.body["folders"].as_array().unwrap().len(), 2);
    assert!(!answer.raw.contains("Some.Movie") && !answer.raw.contains("s3cr3t"), "{}", answer.raw);
    assert!(!answer.raw.contains("Secret Film") && !answer.raw.contains("Unsorted"), "{}", answer.raw);
}

#[tokio::test]
async fn an_entry_gets_a_poster_that_the_list_and_the_stream_know_about() {
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n a very small picture";
    const WEBP: &[u8] = b"RIFF\0\0\0\0WEBPVP8 another picture";
    let r = rig().await;
    let stream = r.watch().await;
    let id = r.saved(&stream).await;
    let path = format!("/api/v1/nzb-library/{id}/poster");
    let up = |data: &[u8]| json!({ "data": predatarr::hex::encode(data) });
    let on_stream = || async { r.get(&format!("/api/v1/stream/{stream}")).await.body["library_poster"].clone() };

    assert_eq!(r.get(&path).await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.get("/api/v1/nzb-library").await.body[0]["poster_version"], Value::Null);
    assert_eq!(on_stream().await, json!(false));

    let set = r.send(Method::PUT, &path, up(PNG)).await;
    assert_eq!(set.status, StatusCode::OK, "{}", set.raw);
    let first = set.body["poster_version"].as_str().unwrap().to_owned();
    assert_eq!(r.get("/api/v1/nzb-library").await.body[0]["poster_version"], json!(first));
    assert_eq!(on_stream().await, json!(true));
    let shown = r.get(&format!("{path}?v={first}")).await;
    assert_eq!((shown.status, shown.bytes.as_slice()), (StatusCode::OK, PNG));
    assert_eq!(shown.headers["content-type"], "image/png");
    assert_eq!(shown.headers["x-content-type-options"], "nosniff");
    assert!(shown.headers["cache-control"].to_str().unwrap().contains("immutable"));
    assert_eq!(r.get(&format!("{path}?v=old")).await.headers["cache-control"], "private, no-cache");
    assert_eq!(r.get(&format!("{path}?v={}", "a".repeat(33))).await.status, StatusCode::NOT_FOUND);

    // A second one replaces the first, under a URL of its own, so no browser keeps the old picture.
    let swapped = r.send(Method::PUT, &path, up(WEBP)).await;
    assert_ne!(swapped.body["poster_version"], json!(first));
    assert_eq!(r.get(&path).await.headers["content-type"], "image/webp");

    assert!(r.app.audit_actions().await.iter().any(|a| a == "nzb_library.poster"));

    // Only what the bytes prove is an image comes in, up to 1 MiB.
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>";
    assert_eq!(r.send(Method::PUT, &path, up(svg)).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.send(Method::PUT, &path, json!({ "data": "zz" })).await.status, StatusCode::BAD_REQUEST);
    let mut large = PNG.to_vec();
    large.resize(1024 * 1024, 0);
    assert_eq!(r.send(Method::PUT, &path, up(&large)).await.status, StatusCode::OK, "1 MiB fits");
    large.push(0);
    assert_eq!(r.send(Method::PUT, &path, up(&large)).await.status, StatusCode::PAYLOAD_TOO_LARGE);
    let gone = "/api/v1/nzb-library/999/poster";
    assert_eq!(r.send(Method::PUT, gone, up(PNG)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.send(Method::DELETE, gone, json!({})).await.status, StatusCode::NOT_FOUND);

    let cleared = r.send(Method::DELETE, &path, json!({})).await;
    assert_eq!((cleared.status, &cleared.body["poster_version"]), (StatusCode::OK, &Value::Null));
    assert_eq!(r.get(&path).await.status, StatusCode::NOT_FOUND);
    assert_eq!(on_stream().await, json!(false));

    // It goes with its entry.
    assert_eq!(r.send(Method::PUT, &path, up(PNG)).await.status, StatusCode::OK);
    assert_eq!(r.delete(&format!("/api/v1/nzb-library/{id}")).await.status, StatusCode::NO_CONTENT);
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM nzb_poster").fetch_one(&r.app.state.db).await.unwrap();
    assert_eq!(left, 0);
}

/// Until the stream shows its files (or ends some other way).
async fn until_browse(r: &Rig, id: &str) -> Value {
    for _ in 0..1200 {
        let info = r.get(&format!("/api/v1/stream/{id}")).await;
        assert_eq!(info.status, StatusCode::OK, "{}", info.raw);
        if matches!(info.body["phase"].as_str(), Some("browse" | "ready" | "failed")) {
            return info.body;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the stream did not finish preparing");
}

#[tokio::test]
async fn a_release_without_video_is_saved_and_shows_its_files_when_opened_again() {
    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
    let r = rig_with("cover.png", PNG, "", TITLE).await;
    let started =
        r.app.send(post("/api/v1/stream", json!({ "indexer": r.indexer, "token": r.token })).cookie(&r.cookie)).await;
    let stream = started.body["id"].as_str().unwrap().to_owned();
    let info = until_browse(&r, &stream).await;
    assert_eq!((&info["phase"], &info["saveable"], &info["browsable"]), (&json!("browse"), &json!(true), &json!(true)));

    // Saving needs no video.
    let id = r.saved(&stream).await;
    assert_eq!(r.get(&format!("/api/v1/stream/{stream}")).await.body["library_id"], id);
    assert_eq!(r.delete(&format!("/api/v1/stream/{stream}")).await.status, StatusCode::NO_CONTENT);
    assert_eq!(r.delete(&format!("/api/v1/indexers/{}", r.indexer)).await.status, StatusCode::NO_CONTENT);

    // Opened from the library: the files again, with what can be done with them, and no indexer.
    let grabs = r.grabs().await;
    let again = r.post(&format!("/api/v1/nzb-library/{id}/stream")).await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.raw);
    let replay = again.body["id"].as_str().unwrap().to_owned();
    let info = until_browse(&r, &replay).await;
    assert_eq!((&info["phase"], &info["library_id"]), (&json!("browse"), &json!(id)), "{info}");
    let list = r.get(&format!("/api/v1/stream/{replay}/files")).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.raw);
    assert_eq!(
        (&list.body["entries"][0]["name"], &list.body["entries"][0]["kind"]),
        (&json!("cover.png"), &json!("image"))
    );
    let picture = r.get(&format!("/api/v1/stream/{replay}/files/0/image")).await;
    assert_eq!((picture.status, picture.bytes.as_slice()), (StatusCode::OK, PNG));
    assert_eq!(r.grabs().await, grabs, "a saved release does not touch the indexer");
}

/// Waits until the stream says that much of it is read from this server; it is found out beside it.
async fn until_on_disk(r: &Rig, stream: &str, expected: &str) {
    let mut last = Value::Null;
    for _ in 0..3000 {
        last = r.get(&format!("/api/v1/stream/{stream}")).await.body["progress"]["on_disk"].clone();
        if last == expected {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("on_disk is {last}, not {expected}");
}

/// The entry's `offline` once its download is over.
async fn offline_done(r: &Rig) -> Value {
    for _ in 0..1200 {
        let listed = r.get("/api/v1/nzb-library").await;
        let copy = listed.body[0]["offline"].clone();
        if matches!(copy["state"].as_str(), Some("done" | "failed")) {
            return copy;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the offline copy did not finish");
}

#[tokio::test]
async fn an_offline_copy_plays_without_the_providers_having_anything() {
    let dir = predatarr::testutil::tempdir().unwrap();
    let env = [("PREDATARR_OFFLINE_DIR", dir.path().to_str().unwrap())];
    let r = rig_env("Film.A.mkv", FILM, "", TITLE, &env).await;
    let news = Arc::clone(&r._news);
    let articles = FILM.len().div_ceil(PART);
    let stream = r.watch().await;
    let id = r.saved(&stream).await;
    r.app.state.streams.drop_all().await;
    assert!(r.get("/api/v1/nzb-library").await.body[0]["offline"].is_null());
    let path = format!("/api/v1/nzb-library/{id}/offline");
    assert_eq!(r.app.send(req(Method::PUT, &path)).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.send(Method::PUT, "/api/v1/nzb-library/999/offline", json!({})).await.status, StatusCode::NOT_FOUND);

    // A disk without room: nothing is downloaded, and the entry says why.
    r.app.state.offline.set_min_free(u64::MAX);
    predatarr::http::routes::nzb_offline::spawn_worker(r.app.state.clone());
    r.send(Method::PUT, &path, json!({})).await;
    let copy = offline_done(&r).await;
    assert_eq!((&copy["state"], &copy["error"], &copy["done"]), (&json!("failed"), &json!("disk_full"), &json!(0)));
    r.app.state.offline.set_min_free(0);

    // One article is gone: the rest is kept, and it can be asked for again.
    news.fault("a-3@t", predatarr::usenet::mock::Fault::Missing);
    let queued = r.send(Method::PUT, &path, json!({})).await;
    assert_eq!(queued.status, StatusCode::OK, "{}", queued.raw);
    let copy = offline_done(&r).await;
    assert_eq!((&copy["state"], &copy["total"], &copy["missing"]), (&json!("done"), &json!(articles), &json!(1)));
    let started = r.post(&format!("/api/v1/nzb-library/{id}/stream")).await;
    let partly = started.body["id"].as_str().unwrap().to_owned();
    r.until_done(&partly).await;
    until_on_disk(&r, &partly, "part").await;
    r.app.state.streams.drop_all().await;
    news.clear_fault("a-3@t");
    let before = news.stats.bodies.load(std::sync::atomic::Ordering::SeqCst);
    r.send(Method::PUT, &path, json!({})).await;
    let copy = offline_done(&r).await;
    assert_eq!((&copy["state"], &copy["done"], &copy["missing"]), (&json!("done"), &json!(articles), &json!(0)));
    assert_eq!(news.stats.bodies.load(std::sync::atomic::Ordering::SeqCst) - before, 1, "only what was lacking");
    assert!(copy["bytes"].as_i64().unwrap() > FILM.len() as i64);

    // Sealed: neither the film's bytes nor its name are on the disk.
    let entry = std::fs::read_dir(dir.path()).unwrap().next().unwrap().unwrap().path();
    let files: Vec<_> = std::fs::read_dir(&entry).unwrap().map(|f| f.unwrap().path()).collect();
    assert_eq!(files.len(), articles);
    for file in &files {
        let on_disk = std::fs::read(file).unwrap();
        for plain in [&FILM[..16], &b"Film.A"[..]] {
            assert!(!on_disk.windows(plain.len()).any(|w| w == plain), "sealed");
        }
    }

    // The providers lose everything: the entry still plays, asking them for nothing.
    for n in 1..=articles {
        news.fault(&format!("a-{n}@t"), predatarr::usenet::mock::Fault::Missing);
    }
    r.app.state.streams.drop_all().await;
    let before = news.stats.bodies.load(std::sync::atomic::Ordering::SeqCst);
    let started = r.post(&format!("/api/v1/nzb-library/{id}/stream")).await;
    assert_eq!(started.status, StatusCode::OK, "{}", started.raw);
    let replay = started.body["id"].as_str().unwrap().to_owned();
    assert_eq!(r.until_done(&replay).await["phase"], "ready");
    until_on_disk(&r, &replay, "all").await;
    assert_eq!(r.get("/api/v1/usenet/status").await.body["running"][0]["on_disk"], "all");
    let file = r.get(&format!("/api/v1/stream/{replay}/download")).await;
    assert_eq!((file.status, file.bytes.as_slice()), (StatusCode::OK, FILM));
    assert_eq!(news.stats.bodies.load(std::sync::atomic::Ordering::SeqCst), before);

    // The first start of an entry nothing is remembered of, without a provider set up: it plays, and
    // no connection is opened, not even to ask whether the articles are there.
    r.app.state.streams.drop_all().await;
    sqlx::query("DELETE FROM nzb_start").execute(&r.app.state.db).await.unwrap();
    let listed = r.get("/api/v1/usenet/providers").await;
    let provider = listed.body[0]["id"].as_i64().unwrap();
    let stream = format!("/api/v1/nzb-library/{id}/stream");
    let dialled = || {
        let n = |c: &std::sync::atomic::AtomicUsize| c.load(std::sync::atomic::Ordering::SeqCst);
        (n(&news.stats.accepted), n(&news.stats.bodies))
    };
    let before = dialled();
    assert!(before.0 > 0, "connections are counted");
    let enable = async |on: bool| {
        let path = format!("/api/v1/usenet/providers/{provider}");
        let set = r.send(Method::PATCH, &path, json!({ "enabled": on })).await;
        assert_eq!(set.status, StatusCode::OK, "{}", set.raw);
    };
    for without in [false, true] {
        if without {
            enable(false).await;
            sqlx::query("DELETE FROM nzb_start").execute(&r.app.state.db).await.unwrap();
        }
        let started = r.post(&stream).await;
        assert_eq!(started.status, StatusCode::OK, "{}", started.raw);
        let saved = started.body["id"].as_str().unwrap().to_owned();
        assert_eq!(r.until_done(&saved).await["phase"], "ready");
        until_on_disk(&r, &saved, "all").await;
        let file = r.get(&format!("/api/v1/stream/{saved}/download")).await;
        assert_eq!((file.status, file.bytes.as_slice()), (StatusCode::OK, FILM));
    }
    // The rest of the health check runs a moment after the start.
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(dialled(), before, "nothing was asked of Usenet");
    r.app.state.streams.drop_all().await;

    // Removing the copy removes its files; removing it twice is a 404.
    assert_eq!(r.delete(&path).await.status, StatusCode::NO_CONTENT);
    assert!(!entry.exists());
    assert_eq!(r.delete(&path).await.status, StatusCode::NOT_FOUND);
    // Without a copy a provider is needed again.
    assert_eq!(r.post(&stream).await.status, StatusCode::BAD_REQUEST);
    enable(true).await;

    // A copy whose files are gone says so after a start, and one deleted with its entry leaves nothing.
    for n in 1..=articles {
        news.clear_fault(&format!("a-{n}@t"));
    }
    r.send(Method::PUT, &path, json!({})).await;
    assert_eq!(offline_done(&r).await["state"], "done");
    std::fs::remove_dir_all(&entry).unwrap();
    predatarr::http::routes::nzb_offline::spawn_worker(r.app.state.clone());
    for _ in 0..3000 {
        if r.get("/api/v1/nzb-library").await.body[0]["offline"]["state"] == "failed" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(r.get("/api/v1/nzb-library").await.body[0]["offline"]["error"], "files_missing");
    r.send(Method::PUT, &path, json!({})).await;
    assert_eq!(offline_done(&r).await["state"], "done");
    assert_eq!(r.delete(&format!("/api/v1/nzb-library/{id}")).await.status, StatusCode::NO_CONTENT);
    assert!(!entry.exists());

    let audit = r.app.audit_actions().await;
    for action in ["nzb_library.offline", "nzb_library.offline_remove"] {
        assert!(audit.iter().any(|a| a == action), "{action} in {audit:?}");
    }
}

#[tokio::test]
async fn a_viewer_plays_a_saved_film_and_takes_nothing_else() {
    let rig = rig().await;
    let entry = rig.saved(&rig.watch().await).await;
    let new = json!({ "username": "kid", "password": PASSWORD, "role": "viewer" });
    assert_eq!(rig.app.send(post("/api/v1/users", new).cookie(&rig.cookie)).await.status, StatusCode::CREATED);
    let kid = rig.app.login_as("kid", PASSWORD).await;
    let send = async |m: Method, path: String, body: Value| {
        rig.app.send(req(m, &path).body(body.to_string()).cookie(&kid)).await
    };
    let started = send(Method::POST, format!("/api/v1/nzb-library/{entry}/stream"), json!({})).await;
    assert!(started.status.is_success(), "{}", started.raw);
    let id = started.body["id"].as_str().unwrap().to_owned();
    let mut info = started.body;
    for _ in 0..600 {
        if info["phase"] == "ready" || info["phase"] == "failed" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        info = rig.app.send(get(&format!("/api/v1/stream/{id}")).cookie(&kid)).await.body;
    }
    assert_eq!(info["phase"], "ready", "{info}");
    assert_eq!(info["progress"]["providers"], json!([]), "the providers' names stay with the admins");
    let playlist = rig.app.send(get(&format!("/api/v1/stream/{id}/master.m3u8")).cookie(&kid)).await;
    assert_eq!(playlist.status, StatusCode::OK, "{}", playlist.raw);
    let spot = json!({ "seconds": 3, "duration": 10 });
    let key = info["ready"]["resume_key"].as_str().unwrap();
    let kept = send(Method::PUT, format!("/api/v1/positions/{key}"), spot).await;
    assert!(kept.status.is_success(), "{}", kept.raw);
    for (m, path) in [
        (Method::GET, format!("/api/v1/stream/{id}/download")),
        (Method::POST, format!("/api/v1/stream/{id}/save")),
        (Method::GET, format!("/api/v1/nzb-library/{entry}/download")),
        (Method::DELETE, format!("/api/v1/nzb-library/{entry}")),
        (Method::POST, "/api/v1/nzb-library/move".to_owned()),
        (Method::POST, "/api/v1/nzb-library/delete".to_owned()),
        (Method::PUT, format!("/api/v1/nzb-library/{entry}/offline")),
    ] {
        let r = send(m.clone(), path.clone(), json!({})).await;
        assert_eq!((r.status, &r.body["error"]["code"]), (StatusCode::FORBIDDEN, &json!("viewer_role")), "{m} {path}");
    }
    assert_eq!(send(Method::DELETE, format!("/api/v1/stream/{id}"), json!({})).await.status, StatusCode::NO_CONTENT);
}

/// Moments (docs/specs/moments.md): saved from the player, listed, changed, and each person's own.
#[tokio::test]
async fn moments_are_saved_from_the_player_and_belong_to_who_saved_them() {
    let r = rig().await;
    let stream = r.watch().await;
    let here = format!("/api/v1/stream/{stream}/moments");
    let add = |at: i64, note: &str| r.send(Method::POST, &here, json!({ "at_ms": at, "note": note }));
    // Nothing to come back to until the release is saved.
    assert_eq!(r.get(&here).await.body, json!([]));
    let early = add(500, "x").await;
    assert_eq!((early.status, &early.body["error"]["code"]), (StatusCode::CONFLICT, &json!("not_saved")));

    let entry = r.saved(&stream).await;
    let late = add(900, "  The twist  ").await;
    assert_eq!((late.status, &late.body["note"]), (StatusCode::CREATED, &json!("The twist")), "{}", late.raw);
    let first = add(100, "").await;
    assert_eq!(first.status, StatusCode::CREATED);
    let (late, first) = (late.body["id"].as_i64().unwrap(), first.body["id"].as_i64().unwrap());
    let ats = |b: &Value| b.as_array().unwrap().iter().map(|m| m["at_ms"].as_i64().unwrap()).collect::<Vec<_>>();
    assert_eq!(ats(&r.get(&here).await.body), [100, 900], "in playing order");

    let length = r.get(&format!("/api/v1/stream/{stream}")).await.body["ready"]["duration_ms"].as_i64().unwrap();
    assert_eq!(add(length + 1001, "").await.status, StatusCode::BAD_REQUEST);
    assert_eq!(add(-1, "").await.status, StatusCode::BAD_REQUEST);
    assert_eq!(add(1, "two\nlines").await.status, StatusCode::BAD_REQUEST);
    assert_eq!(add(1, &"ä".repeat(201)).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(add(1, &"ä".repeat(200)).await.status, StatusCode::CREATED);

    let all = r.get("/api/v1/moments").await.body;
    let one = all.as_array().unwrap().iter().find(|m| m["id"] == late).unwrap();
    assert_eq!((&one["name"], &one["library_id"], &one["video"]), (&json!(TITLE), &json!(entry), &Value::Null));
    let place = r.get(&format!("/api/v1/moments/{late}")).await.body;
    assert_eq!(
        (&place["library_id"], &place["at_ms"], &place["only_video"]),
        (&json!(entry), &json!(900), &json!(true))
    );

    // Another account sees none of them and can touch none.
    r.app.add_user("other", PASSWORD).await;
    let other = r.app.login_as("other", PASSWORD).await;
    assert_eq!(r.app.send(get("/api/v1/moments").cookie(&other)).await.body, json!([]));
    let path = format!("/api/v1/moments/{late}");
    assert_eq!(r.app.send(get(&path).cookie(&other)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.app.send(patch(&path, json!({ "note": "y" })).cookie(&other)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.app.send(req(Method::DELETE, &path).cookie(&other)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(r.app.send(get("/api/v1/moments")).await.status, StatusCode::UNAUTHORIZED);

    assert_eq!(r.send(Method::PATCH, &path, json!({ "note": "Better" })).await.status, StatusCode::NO_CONTENT);
    assert_eq!(r.delete(&format!("/api/v1/moments/{first}")).await.status, StatusCode::NO_CONTENT);
    let notes = r.get(&here).await.body;
    assert_eq!(notes.as_array().unwrap().len(), 2);
    assert!(notes.as_array().unwrap().iter().any(|m| m["note"] == "Better"));

    // A new name keeps them, a deleted entry takes them along.
    let db = &r.app.state.db;
    let admin: i64 =
        sqlx::query_scalar(r#"SELECT id FROM "user" WHERE username = 'admin'"#).fetch_one(db).await.unwrap();
    predatarr::db::auth::rename_user(db, admin, "boss").await.unwrap();
    assert_eq!(predatarr::db::moments::list(db, "user:boss").await.unwrap().len(), 2);
    assert!(predatarr::db::nzb_library::delete(db, entry).await.unwrap());
    assert!(predatarr::db::moments::list(db, "user:boss").await.unwrap().is_empty());
}

#[tokio::test]
async fn a_moment_in_a_season_pack_belongs_to_its_episode() {
    let news = News::new();
    let files = post_file(&news, "a", "Some.Show.S01E01.1080p.WEB.x264-GRP.mkv", FILM)
        + &post_file(&news, "b", "Some.Show.S01E02.1080p.WEB.x264-GRP.mkv", FILM);
    let nzb = nzb_of("", &files);
    let r = rig_nzb(news, nzb, "Some.Show.S01.1080p.WEB.x264-GRP", &[]).await;
    let stream = r.watch().await;
    let entry = r.saved(&stream).await;
    let here = format!("/api/v1/stream/{stream}/moments");
    let list = r.get(&format!("/api/v1/stream/{stream}/files")).await.body;
    let key_of = |part: &str| {
        let all = list["entries"].as_array().unwrap();
        let e = all.iter().find(|e| e["name"].as_str().unwrap().contains(part)).unwrap();
        (e["id"].as_i64().unwrap(), e["resume_key"].clone())
    };
    let play = async |part: &str| {
        assert_eq!(r.post(&format!("/api/v1/stream/{stream}/browse")).await.status, StatusCode::OK);
        let n = key_of(part).0;
        assert_eq!(r.post(&format!("/api/v1/stream/{stream}/files/{n}/play")).await.status, StatusCode::OK);
        assert_eq!(r.until_done(&stream).await["phase"], "ready");
    };
    play("S01E02").await;
    let made = r.send(Method::POST, &here, json!({ "at_ms": 700, "note": "e2" })).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.raw);
    play("S01E01").await;
    assert_eq!(r.get(&here).await.body, json!([]), "not in the other episode");
    let place = r.get(&format!("/api/v1/moments/{}", made.body["id"])).await.body;
    assert_eq!((&place["resume_key"], &place["only_video"]), (&key_of("S01E02").1, &json!(false)));
    let all = r.get("/api/v1/moments").await.body;
    assert!(all[0]["video"].as_str().unwrap().contains("S01E02"), "{all}");

    // A viewer keeps their own in what they watch.
    sqlx::query("INSERT INTO moment (owner, library_id, video, only_video, at_ms, note, created_at) VALUES ('user:kid', ?, 'v', 1, 5, '', 1)")
        .bind(entry)
        .execute(&r.app.state.db)
        .await
        .unwrap();
    r.app.add_user("kid", PASSWORD).await;
    sqlx::query("UPDATE \"user\" SET role = 'viewer' WHERE username = 'kid'").execute(&r.app.state.db).await.unwrap();
    let kid = r.app.login_as("kid", PASSWORD).await;
    let theirs = r.app.send(get("/api/v1/moments").cookie(&kid)).await;
    assert_eq!((theirs.status, theirs.body.as_array().map(Vec::len)), (StatusCode::OK, Some(1)), "{}", theirs.raw);
}
