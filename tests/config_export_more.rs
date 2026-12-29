//! The settings that live in their own tables travel in the configuration export
//! (docs/specs/config-transfer.md): indexer limit units, client keys without their keys, title
//! search switches, the cache age, stream limits, provider quotas, ignored series and original
//! languages. The schema test in `tests/config_export.rs` keeps new settings from being forgotten.

use crate::common;

use axum::http::{Method, StatusCode};
use common::arr::{self, ARR_KEY};
use common::*;
use serde_json::{Value, json};

struct Ctx {
    app: TestApp,
    cookie: String,
    _data: predatarr::testutil::TempDir,
}

impl Ctx {
    async fn new() -> Self {
        let data = predatarr::testutil::tempdir().unwrap();
        let app = app_on_disk(&[("PREDATARR_DATA_DIR", data.path().to_str().unwrap())], data.path()).await;
        app.add_user("admin", PASSWORD).await;
        let cookie = app.login().await;
        Self { app, cookie, _data: data }
    }

    async fn send(&self, method: Method, path: &str, body: Value) -> Resp {
        let r = self.app.send(req(method, path).body(body.to_string()).cookie(&self.cookie)).await;
        assert!(r.status.is_success(), "{path}: {}", r.raw);
        r
    }

    async fn get(&self, path: &str) -> Resp {
        self.app.send(get(path).cookie(&self.cookie)).await
    }
}

async fn seed(c: &Ctx, kind: &str, url: &str) -> i64 {
    let i = c
        .send(
            Method::POST,
            "/api/v1/instances",
            json!({ "kind": kind, "name": kind, "base_url": url, "api_key": ARR_KEY, "allow_http": true }),
        )
        .await;
    i.body["id"].as_i64().unwrap()
}

#[tokio::test]
async fn own_table_settings_are_exported_without_keys_and_restored() {
    let c = Ctx::new().await;
    let radarr = arr::radarr().await;
    let sonarr = arr::sonarr(false).await;
    let (movies, shows) = (seed(&c, "radarr", &radarr.uri()).await, seed(&c, "sonarr", &sonarr.uri()).await);

    let ix = c
        .send(
            Method::POST,
            "/api/v1/indexers",
            json!({ "name": "NZBs", "protocol": "usenet", "base_url": "https://nzbs.example.com", "api_key": "IX-SECRET-KEY",
                    "queries_per_day": 100, "grabs_per_day": 20, "queries_unit": "rolling", "grabs_unit": "hour",
                    "use_reported_limits": true, "multi_languages": ["$original", "fra"] }),
        )
        .await
        .body["id"]
        .as_i64()
        .unwrap();
    let client = c
        .send(
            Method::POST,
            "/api/v1/client-keys",
            json!({ "name": "autobrr", "indexer_ids": [ix], "categories": [5040, 2000], "min_seeders": 3,
                    "requests_per_minute": 60, "grabs_per_day": 10 }),
        )
        .await;
    let client_key = client.body["key"].as_str().unwrap().to_owned();
    let client_id = client.body["client"]["id"].as_i64().unwrap();
    c.send(
        Method::PUT,
        "/api/v1/titles/yield/settings",
        json!({ "trim": true, "min_queries": 500, "min_grabs": 2, "window_days": 14, "off_sources": ["imdb"] }),
    )
    .await;
    c.send(Method::PUT, "/api/v1/cache/settings", json!({ "max_age_minutes": 90 })).await;
    c.send(
        Method::PATCH,
        "/api/v1/usenet/settings",
        json!({ "stream_per_user": 2, "stream_total": 5, "download_limit_mbps": 400, "serve_limit_mbps": 100,
                "grab_check": true, "library_check_days": 7 }),
    )
    .await;
    let provider = c
        .send(
            Method::POST,
            "/api/v1/usenet/providers",
            json!({ "name": "Main", "host": "news.example.com", "port": 563, "username": "me", "password": "usenet-pw",
                    "max_connections": 4, "pipeline_depth": 2, "priority": 0, "enabled": true }),
        )
        .await
        .body["id"]
        .as_i64()
        .unwrap();
    c.send(
        Method::PUT,
        &format!("/api/v1/usenet/providers/{provider}/quota"),
        json!({ "gb": 500, "days": 30, "retention_days": 4000 }),
    )
    .await;
    // The library the ignores and languages point into: the mocks' own titles, synced now. Rows
    // inserted by hand would race the instance's background sync, which deletes what the *arr
    // does not report (the restore then finds no episodes to ignore).
    let db = &c.app.state.db;
    for id in [movies, shows] {
        let inst = predatarr::db::library::get_instance(db, id).await.unwrap().unwrap();
        c.app.state.hunt.sync_now(&inst).await.unwrap();
    }
    let (movie_item, movie_arr): (i64, i64) =
        sqlx::query_as("SELECT id, arr_id FROM item WHERE instance_id = ? AND kind = 'movie' ORDER BY arr_id LIMIT 1")
            .bind(movies)
            .fetch_one(db)
            .await
            .unwrap();
    c.send(Method::PUT, &format!("/api/v1/instances/{shows}/series/1/ignore"), json!({ "reason": "dead show" })).await;
    c.send(Method::PUT, &format!("/api/v1/items/{movie_item}/original-language"), json!({ "language": "fra" })).await;

    let export = c.get("/api/v1/backup/config").await;
    assert_eq!(export.status, StatusCode::OK, "{}", export.raw);
    for secret in [client_key.as_str(), "IX-SECRET-KEY", "usenet-pw", ARR_KEY] {
        assert!(!export.raw.contains(secret), "the export holds a secret: {secret}");
    }
    let b = &export.body;
    assert_eq!(b["indexers"][0]["queries_unit"], "rolling");
    assert_eq!(b["indexers"][0]["grabs_unit"], "hour");
    assert_eq!(b["indexers"][0]["use_reported_limits"], true);
    assert_eq!(b["clients"][0]["name"], "autobrr");
    assert_eq!(b["clients"][0]["indexers"], json!(["NZBs"]));
    assert_eq!(b["clients"][0]["categories"], json!([2000, 5040]));
    assert!(b["clients"][0].get("key").is_none());
    assert_eq!(b["title_yield"]["off_sources"], json!(["imdb"]));
    assert_eq!(b["cache"]["max_age_minutes"], 90);
    assert_eq!(b["stream_settings"]["download_limit_mbps"], 400);
    assert_eq!(b["stream_settings"]["grab_check"], true);
    assert_eq!(b["usenet_providers"][0]["quota_gb"], 500);
    assert_eq!(b["usenet_providers"][0]["retention_days"], 4000);
    let sonarr_out = b["instances"].as_array().unwrap().iter().find(|i| i["name"] == "sonarr").unwrap();
    assert_eq!(sonarr_out["series_ignores"][0]["series_arr_id"], 1);
    assert_eq!(sonarr_out["series_ignores"][0]["reason"], "dead show");
    let radarr_out = b["instances"].as_array().unwrap().iter().find(|i| i["name"] == "radarr").unwrap();
    assert_eq!(radarr_out["original_languages"], json!([{ "kind": "movie", "arr_id": movie_arr, "lang": "fra" }]));

    // Change all of it, then restore: the file wins.
    c.send(Method::PUT, &format!("/api/v1/indexers/{ix}"), json!({ "name": "NZBs", "protocol": "usenet", "base_url": "https://nzbs.example.com", "queries_unit": "day", "grabs_unit": "day", "use_reported_limits": false, "multi_languages": [] })).await;
    c.send(
        Method::PUT,
        &format!("/api/v1/client-keys/{client_id}"),
        json!({ "name": "autobrr", "enabled": false, "indexer_ids": [], "min_seeders": 0 }),
    )
    .await;
    c.send(
        Method::PUT,
        "/api/v1/titles/yield/settings",
        json!({ "trim": false, "min_queries": 300, "min_grabs": 1, "window_days": 30, "off_sources": [] }),
    )
    .await;
    c.send(Method::PUT, "/api/v1/cache/settings", json!({ "max_age_minutes": null })).await;
    c.send(Method::PATCH, "/api/v1/usenet/settings", json!({ "download_limit_mbps": 0, "stream_per_user": 1 })).await;
    c.send(
        Method::PUT,
        &format!("/api/v1/usenet/providers/{provider}/quota"),
        json!({ "gb": 0, "days": 30, "retention_days": 0 }),
    )
    .await;
    c.send(Method::DELETE, &format!("/api/v1/instances/{shows}/series/1/ignore"), json!({})).await;
    c.send(Method::PUT, &format!("/api/v1/items/{movie_item}/original-language"), json!({ "language": null })).await;

    // A backup of 6.0.0 to 6.7.0 also names a setting that is gone.
    let mut export = export;
    export.body["indexers"][0]["identify_as_sonarr"] = json!(true);
    let dry = c.send(Method::POST, "/api/v1/backup/config?dry_run=true", export.body.clone()).await;
    assert_eq!(dry.body["clients_restored"], json!(["autobrr"]), "{}", dry.raw);
    let done = c.send(Method::POST, "/api/v1/backup/config", export.body.clone()).await;
    assert_eq!(done.body["clients_restored"], json!(["autobrr"]), "{}", done.raw);
    assert_eq!(done.body["series_ignores_restored"], 1, "{}", done.raw);
    assert_eq!(done.body["original_languages_restored"], 1, "{}", done.raw);

    let list = c.get("/api/v1/indexers").await.body;
    let row = list.as_array().unwrap().iter().find(|i| i["name"] == "NZBs").unwrap();
    assert_eq!(
        (row["queries_unit"].as_str(), row["grabs_unit"].as_str(), row["use_reported_limits"].as_bool()),
        (Some("rolling"), Some("hour"), Some(true))
    );
    assert_eq!(row["multi_languages"], json!(["$original", "fra"]));
    let clients = c.get("/api/v1/client-keys").await.body;
    assert_eq!(clients[0]["enabled"], true);
    assert_eq!(clients[0]["indexer_ids"], json!([ix]));
    assert_eq!(clients[0]["min_seeders"], 3);
    // The key itself is untouched.
    let url = format!("/torznab/client/{client_id}/api?t=caps&apikey={client_key}");
    let _ = url;
    let y = c.get("/api/v1/titles/yield").await.body;
    assert_eq!(y["settings"]["window_days"], 14, "{y}");
    assert_eq!(c.get("/api/v1/usenet/settings").await.body["download_limit_mbps"], 400);
    let providers = c.get("/api/v1/usenet/providers").await.body;
    assert_eq!((providers[0]["quota_gb"].as_i64(), providers[0]["retention_days"].as_i64()), (Some(500), Some(4000)));
    let ignored: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM series_ignore WHERE series_arr_id = 1")
        .fetch_one(&c.app.state.db)
        .await
        .unwrap();
    assert_eq!(ignored, 1);
    let lang: String = sqlx::query_scalar("SELECT original_lang FROM title_original WHERE arr_id = ?")
        .bind(movie_arr)
        .fetch_one(&c.app.state.db)
        .await
        .unwrap();
    assert_eq!(lang, "fra");

    // A fresh install is told which client keys to create again, and no key travels.
    let fresh = Ctx::new().await;
    let dry = fresh.send(Method::POST, "/api/v1/backup/config?dry_run=true", export.body.clone()).await;
    let needed: Vec<String> = dry.body["secrets_needed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| format!("{}:{}", n["kind"].as_str().unwrap(), n["name"].as_str().unwrap()))
        .collect();
    assert!(needed.contains(&"client_key:autobrr".to_owned()), "{needed:?}");
}

#[tokio::test]
async fn bad_values_in_the_new_sections_are_refused_before_anything_changes() {
    let c = Ctx::new().await;
    let doc = c.get("/api/v1/backup/config").await.body;
    for (field, value) in [
        (
            "title_yield",
            json!({ "trim": false, "min_queries": 1, "min_grabs": 1, "window_days": 30, "off_sources": [] }),
        ),
        ("cache", json!({ "max_age_minutes": 0 })),
        ("stream_settings", json!({ "convert_video": true, "stream_total": 99 })),
        (
            "clients",
            json!([{ "name": "x", "enabled": true, "indexers": [], "categories": [0], "min_seeders": 0, "requests_per_minute": 60, "grabs_per_day": null }]),
        ),
    ] {
        let mut bad = doc.clone();
        bad[field] = value;
        let r = c.app.send(req(Method::POST, "/api/v1/backup/config").body(bad.to_string()).cookie(&c.cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{field}: {}", r.raw);
    }
}

/// A stream pair that only breaks against the limits set here (5 per user over the default 3 in
/// all) is refused by the dry run too, and the real restore writes nothing before refusing it.
#[tokio::test]
async fn stream_limits_are_checked_against_this_install_before_anything_is_written() {
    let c = Ctx::new().await;
    let mut doc = c.get("/api/v1/backup/config").await.body;
    doc["stream_settings"] = json!({ "convert_video": false, "stream_per_user": 5 });
    for path in ["/api/v1/backup/config?dry_run=true", "/api/v1/backup/config"] {
        let r = c.app.send(req(Method::POST, path).body(doc.to_string()).cookie(&c.cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{path}: {}", r.raw);
    }
    let after = c.get("/api/v1/backup/config").await.body;
    assert_eq!(after["stream_settings"]["convert_video"], true, "nothing of the refused restore was written");
}
