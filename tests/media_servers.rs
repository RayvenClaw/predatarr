//! Media servers: the settings API and what a refresh asks of Jellyfin, Emby and Plex
//! (docs/specs/media-servers.md).

use crate::common;

use axum::http::{Method, StatusCode};
use common::{get, post, req};
use predatarr::mediaserver::{Server, ServerConfig, ServerKind, Title};
use serde_json::{Value, json};
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "super-secret-key-1234";

fn movie(tmdb: i64) -> Title {
    Title { series: false, tmdb: Some(tmdb), tvdb: None, imdb: None }
}

#[tokio::test]
async fn the_settings_never_come_back_and_every_change_is_audited() {
    let app = common::app_with_user(&[]).await;
    let cookie = app.login().await;
    let body = json!({ "name": "Living room", "kind": "jellyfin", "allow_http": true,
        "config": { "url": "http://10.0.0.5:8096", "token": KEY } });
    let made = app.send(post("/api/v1/media-servers", body.clone()).cookie(&cookie)).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.raw);
    let id = made.body["id"].as_i64().unwrap();
    assert_eq!(made.body["summary"], "10.0.0.5");
    let listed = app.send(get("/api/v1/media-servers").cookie(&cookie)).await;
    for r in [&made, &listed] {
        assert!(!r.raw.contains(KEY) && !common::says(&r.body, "8096"), "the key or the port came back: {}", r.raw);
    }
    let stored: Vec<u8> =
        sqlx::query_scalar("SELECT config_enc FROM media_server").fetch_one(&app.state.db).await.unwrap();
    assert!(!String::from_utf8_lossy(&stored).contains(KEY), "sealed at rest");

    // The name is unique, ignoring case.
    let again = app
        .send(
            post(
                "/api/v1/media-servers",
                json!({ "name": "LIVING ROOM", "kind": "emby",
        "allow_http": true, "config": { "url": "http://10.0.0.6:8096", "token": "k" } }),
            )
            .cookie(&cookie),
        )
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT);

    // Without a config the stored one stays; the kind cannot change.
    let put = |body: Value| {
        app.send(req(Method::PUT, &format!("/api/v1/media-servers/{id}")).cookie(&cookie).body(body.to_string()))
    };
    let renamed = put(json!({ "name": "Den", "kind": "jellyfin", "enabled": false, "allow_http": true })).await;
    assert_eq!(renamed.status, StatusCode::OK, "{}", renamed.raw);
    assert_eq!((renamed.body["name"].as_str(), renamed.body["enabled"].as_bool()), (Some("Den"), Some(false)));
    assert_eq!(renamed.body["summary"], "10.0.0.5");
    assert_eq!(put(json!({ "name": "Den", "kind": "plex", "allow_http": true })).await.status, StatusCode::BAD_REQUEST);
    // Plain http needs the switch, also for a stored address.
    assert_eq!(
        put(json!({ "name": "Den", "kind": "jellyfin", "allow_http": false })).await.status,
        StatusCode::BAD_REQUEST
    );

    let gone = app.send(req(Method::DELETE, &format!("/api/v1/media-servers/{id}")).cookie(&cookie)).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT);
    let actions = app.audit_actions().await;
    for a in ["media_server_created", "media_server_updated", "media_server_deleted"] {
        assert!(actions.contains(&a.to_owned()), "{a} in {actions:?}");
    }
}

#[tokio::test]
async fn bad_input_and_a_missing_session_are_refused() {
    let app = common::app_with_user(&[]).await;
    let cookie = app.login().await;
    assert_eq!(app.send(get("/api/v1/media-servers")).await.status, StatusCode::UNAUTHORIZED);
    let cfg = |url: &str, token: &str| json!({ "url": url, "token": token });
    for (name, config) in [
        ("", cfg("https://x.example", "k")),
        ("ok", cfg("http://x.example", "k")),
        ("ok", cfg("https://u:p@x.example", "k")),
        ("ok", cfg("https://x.example/?api_key=1", "k")),
        ("ok", cfg("http://169.254.169.254", "k")),
        ("ok", cfg("https://x.example", "")),
        ("ok", cfg("https://x.example", "has space")),
    ] {
        let r = app
            .send(
                post("/api/v1/media-servers", json!({ "name": name, "kind": "plex", "config": config }))
                    .cookie(&cookie),
            )
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{name} {config}: {}", r.raw);
    }
    let unknown = app
        .send(
            post(
                "/api/v1/media-servers",
                json!({ "name": "x", "kind": "kodi",
        "config": cfg("https://x.example", "k") }),
            )
            .cookie(&cookie),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST);
    for n in 0..10 {
        let r = app
            .send(
                post(
                    "/api/v1/media-servers",
                    json!({ "name": format!("s{n}"), "kind": "emby",
            "config": cfg("https://x.example", "k") }),
                )
                .cookie(&cookie),
            )
            .await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
    }
    let full = app
        .send(
            post(
                "/api/v1/media-servers",
                json!({ "name": "s11", "kind": "emby",
        "config": cfg("https://x.example", "k") }),
            )
            .cookie(&cookie),
        )
        .await;
    assert_eq!(full.status, StatusCode::BAD_REQUEST, "at most 10");
}

#[tokio::test]
async fn the_test_button_checks_the_key_and_says_why_not_in_fixed_words() {
    let app = common::app_with_user(&[]).await;
    let cookie = app.login().await;
    let jelly = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/System/Info"))
        .and(header("X-Emby-Token", KEY))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "Version": "10.9.0" })))
        .mount(&jelly)
        .await;
    let add = |name: &str, token: &str| {
        post(
            "/api/v1/media-servers",
            json!({ "name": name, "kind": "jellyfin", "allow_http": true,
            "config": { "url": jelly.uri(), "token": token } }),
        )
        .cookie(&cookie)
    };
    let good = app.send(add("good", KEY)).await.body["id"].as_i64().unwrap();
    let bad = app.send(add("bad", "wrong-key")).await.body["id"].as_i64().unwrap();
    let ok = app.send(post(&format!("/api/v1/media-servers/{good}/test"), json!({})).cookie(&cookie)).await;
    assert_eq!((ok.status, ok.body["ok"].clone()), (StatusCode::OK, json!(true)), "{}", ok.raw);
    // The wrong key gets a 404 from the mock (no matching route): a fixed code, never its text.
    let no = app.send(post(&format!("/api/v1/media-servers/{bad}/test"), json!({})).cookie(&cookie)).await;
    assert_eq!(no.body["ok"], false);
    assert!(no.body["code"].is_string() && !no.raw.contains("wrong-key"), "{}", no.raw);
    let row = app.send(get("/api/v1/media-servers").cookie(&cookie)).await;
    let by_name = |n: &str| row.body.as_array().unwrap().iter().find(|s| s["name"] == n).unwrap().clone();
    assert!(by_name("good")["last_ok_at"].is_i64() && by_name("good")["last_error"].is_null());
    assert!(by_name("bad")["last_error"].is_string());
}

#[tokio::test]
async fn jellyfin_and_emby_refresh_the_item_whose_provider_id_matches() {
    for kind in [ServerKind::Jellyfin, ServerKind::Emby] {
        let server = MockServer::start().await;
        // The library as the server lists it: other titles first, and a series that must not count.
        Mock::given(method("GET"))
            .and(path("/Items"))
            .and(query_param("IncludeItemTypes", "Movie"))
            .and(header("X-Emby-Token", KEY))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "Items": [
                { "Id": "other", "ProviderIds": { "Tmdb": "604", "Imdb": "tt1" } },
                { "Id": "match1", "ProviderIds": { "tmdb": "603" } },
            ], "TotalRecordCount": 2 })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/Items/match1/Refresh"))
            .and(query_param("Recursive", "true"))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;
        let config = ServerConfig { url: server.uri(), token: KEY.into() };
        let http = predatarr::arr::HttpClient::new(None).unwrap();
        let s = Server { kind, config: &config, http: &http };
        assert_eq!(
            s.refresh(&[movie(603), movie(999), Title { series: false, tmdb: None, tvdb: None, imdb: None }]).await,
            Ok((1, 1))
        );
        let posts: Vec<_> =
            server.received_requests().await.unwrap().into_iter().filter(|r| r.method.as_str() == "POST").collect();
        assert_eq!(posts.len(), 1, "{kind:?}: the other item is left alone");
    }
}

#[tokio::test]
async fn a_series_is_matched_as_a_series_and_by_any_id_it_has() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("IncludeItemTypes", "Series"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "Items": [
            { "Id": "s1", "ProviderIds": { "Tvdb": "81189" } } ] })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/Items/s1/Refresh"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let config = ServerConfig { url: server.uri(), token: KEY.into() };
    let http = predatarr::arr::HttpClient::new(None).unwrap();
    let s = Server { kind: ServerKind::Jellyfin, config: &config, http: &http };
    let t = Title { series: true, tmdb: Some(1396), tvdb: Some(81189), imdb: Some("tt0903747".into()) };
    assert_eq!(s.refresh(&[t]).await, Ok((1, 0)));
}

#[tokio::test]
async fn plex_scans_the_libraries_of_the_kind_and_only_those() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/library/sections"))
        .and(header("X-Plex-Token", KEY))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "MediaContainer": { "Directory": [
            { "key": "1", "type": "movie", "title": "Films" },
            { "key": "2", "type": "show", "title": "Shows" },
            { "key": "3", "type": "artist", "title": "Music" },
            { "key": "4/../x", "type": "movie", "title": "Odd" },
        ] } })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/library/sections/1/refresh"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/library/sections/2/refresh"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let config = ServerConfig { url: server.uri(), token: KEY.into() };
    let http = predatarr::arr::HttpClient::new(None).unwrap();
    let s = Server { kind: ServerKind::Plex, config: &config, http: &http };
    assert_eq!(s.refresh(&[movie(1), movie(2)]).await, Ok((2, 0)));
    let scans: Vec<_> =
        server.received_requests().await.unwrap().into_iter().filter(|r| r.url.path().ends_with("/refresh")).collect();
    assert_eq!(scans.len(), 1, "a key that is not digits is never put in a path");
}

#[tokio::test]
async fn failures_are_fixed_codes() {
    let http = predatarr::arr::HttpClient::new(None).unwrap();
    for (status, code) in [
        (401, "auth_failed"),
        (403, "auth_failed"),
        (429, "busy"),
        (404, "rejected"),
        (500, "server_error"),
        (302, "redirected"),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(status).set_body_string(format!("echo {KEY}")))
            .mount(&server)
            .await;
        let config = ServerConfig { url: server.uri(), token: KEY.into() };
        let s = Server { kind: ServerKind::Jellyfin, config: &config, http: &http };
        // The shared client follows no redirect, and the answer is never passed on.
        assert_eq!(s.check().await, Err(code), "{status}");
    }
    let down = ServerConfig { url: "http://127.0.0.1:9".into(), token: KEY.into() };
    let s = Server { kind: ServerKind::Emby, config: &down, http: &http };
    assert_eq!(s.check().await, Err("unreachable"));
    let junk = MockServer::start().await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_string("<html>")).mount(&junk).await;
    let config = ServerConfig { url: junk.uri(), token: KEY.into() };
    let s = Server { kind: ServerKind::Jellyfin, config: &config, http: &http };
    assert_eq!(s.check().await, Err("protocol"));
}

#[tokio::test]
async fn titles_come_from_the_ids_of_the_items_once_each() {
    let app = common::app_with_user(&[]).await;
    let inst = common::arr::add_instance(&app.state, "sonarr", "http://127.0.0.1:9").await;
    for (id, kind, arr_id, tmdb, tvdb, imdb) in [
        (9001, "episode", 1, Some(1396), Some(81189), Some("tt0903747")),
        (9002, "episode", 2, Some(1396), Some(81189), Some("tt0903747")),
        (9003, "movie", 3, Some(603), None, Some("not-an-id")),
        (9004, "movie", 4, None, None, None),
    ] {
        sqlx::query("INSERT INTO item (id, instance_id, kind, arr_id, title, sort_title, monitored, available, synced_at, tmdb_id, tvdb_id, imdb_id) VALUES (?, ?, ?, ?, 'T', 't', 1, 1, 1, ?, ?, ?)")
            .bind(id).bind(inst).bind(kind).bind(arr_id).bind(tmdb).bind(tvdb).bind(imdb)
            .execute(&app.state.db).await.unwrap();
    }
    let mut titles = predatarr::db::mediaserver::titles_of(&app.state.db, &[9001, 9002, 9003, 9004]).await.unwrap();
    titles.sort_by_key(|t| t.series);
    assert_eq!(titles.len(), 3, "two episodes of one series are one title");
    assert_eq!(titles[0].imdb, None, "an id that is no IMDb id is dropped");
    assert!(titles[2].series && titles[2].tvdb == Some(81189));
}

#[tokio::test]
async fn the_library_is_read_in_pages_and_a_movie_does_not_match_a_series() {
    let server = MockServer::start().await;
    let filler: Vec<Value> = (0..1000)
        .map(|n| json!({ "Id": format!("f{n}"), "ProviderIds": { "Tmdb": format!("{}", 10_000 + n) } }))
        .collect();
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("IncludeItemTypes", "Movie"))
        .and(query_param("StartIndex", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "Items": filler, "TotalRecordCount": 1001 })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("IncludeItemTypes", "Movie"))
        .and(query_param("StartIndex", "1000"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "Items": [ { "Id": "last-one", "ProviderIds": { "Tmdb": "603" } } ], "TotalRecordCount": 1001 })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/Items/last-one/Refresh"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let config = ServerConfig { url: server.uri(), token: KEY.into() };
    let http = predatarr::arr::HttpClient::new(None).unwrap();
    let s = Server { kind: ServerKind::Jellyfin, config: &config, http: &http };
    // 603 is a movie of page two; as a series it is nowhere (no series were asked for the server).
    assert_eq!(s.refresh(&[movie(603)]).await, Ok((1, 0)));
    let series = Title { series: true, tmdb: Some(603), tvdb: None, imdb: None };
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("IncludeItemTypes", "Series"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "Items": [], "TotalRecordCount": 0 })))
        .mount(&server)
        .await;
    assert_eq!(s.refresh(&[series]).await, Ok((0, 1)));
}

/// An answer without a length is cut off at the limit, not read to its end first.
#[tokio::test]
async fn an_endless_answer_is_refused_at_the_limit() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let sent = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&sent);
    tokio::spawn(async move {
        let (mut tcp, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 4096];
        let _ = tcp.read(&mut buf).await;
        let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n";
        tcp.write_all(head.as_bytes()).await.unwrap();
        let mut chunk = b"100000\r\n".to_vec();
        chunk.resize(chunk.len() + (1 << 20), b' ');
        chunk.extend_from_slice(b"\r\n");
        // 200 MiB, then a proper end.
        for _ in 0..200 {
            if tcp.write_all(&chunk).await.is_err() {
                return;
            }
            counter.fetch_add(1 << 20, Ordering::Relaxed);
        }
        let _ = tcp.write_all(b"0\r\n\r\n").await;
    });
    let config = ServerConfig { url, token: KEY.into() };
    let http = predatarr::arr::HttpClient::new(None).unwrap();
    let s = Server { kind: ServerKind::Jellyfin, config: &config, http: &http };
    assert_eq!(s.check().await, Err("protocol"));
    let sent = sent.load(Ordering::Relaxed);
    assert!(sent < 32 << 20, "{sent} bytes were taken");
}
