//! `/api/v1/nzb-library` (docs/specs/nzb-library.md). The chain is real: a mock Newznab indexer, a mock
//! news server behind TLS, the search token, the session, then saving and playing the saved NZB.

mod common;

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
    let total = data.len().div_ceil(PART);
    let mut segs = String::new();
    for n in 1..=total {
        let (start, end) = ((n - 1) * PART, (n * PART).min(data.len()));
        let id = format!("a-{n}@t");
        news.add_part(&id, name, data.len() as u64, (n as u32, total as u32), start as u64, &data[start..end]);
        segs += &format!(r#"<segment bytes="{}" number="{n}">{id}</segment>"#, end - start);
    }
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">{head}<file poster="p" date="1" subject="[1/1] - &quot;{name}&quot; yEnc (1/{total})"><groups><group>alt.binaries.x</group></groups><segments>{segs}</segments></file></nzb>"#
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
    let news = News::new();
    let nzb = post_film(&news, name, data, head);
    let (port, ca) = serve_tls(&news).await;
    let upstream = newznab(&nzb, title).await;
    let app = app_with_user(&[]).await;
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
    let made = r.app.send(post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(&r.cookie)).await;
    let key = made.body["key"].as_str().unwrap();
    let answer = r.app.send(get("/api/v1/ai/nzb-library").header("authorization", &format!("Bearer {key}"))).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.raw);
    assert_eq!(answer.body["count"], 1);
    assert_eq!(answer.body["entries"][0]["indexer"], "nzb");
    assert!(!answer.raw.contains("Some.Movie") && !answer.raw.contains("s3cr3t"), "{}", answer.raw);
}
