//! `/backup`: the secret-free configuration export and restore, and the database snapshot.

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

    async fn get(&self, path: &str) -> Resp {
        self.app.send(get(path).cookie(&self.cookie)).await
    }

    async fn send(&self, method: Method, path: &str, body: Value) -> Resp {
        self.app.send(req(method, path).body(body.to_string()).cookie(&self.cookie)).await
    }

    async fn seed(&self, url: &str) -> i64 {
        let french = json!({ "name": "French", "accept": [{ "audio": { "any_of": ["fra"] } }] });
        let t = self.send(Method::POST, "/api/v1/targets", french).await;
        assert_eq!(t.status, StatusCode::CREATED, "{}", t.raw);
        let i = self
            .send(
                Method::POST,
                "/api/v1/instances",
                json!({ "kind": "radarr", "name": "Radarr", "base_url": url, "api_key": ARR_KEY, "allow_http": true }),
            )
            .await;
        assert_eq!(i.status, StatusCode::CREATED, "{}", i.raw);
        let id = i.body["id"].as_i64().unwrap();
        let a = self
            .send(
                Method::PUT,
                &format!("/api/v1/instances/{id}/assignments"),
                json!({ "default_target_id": t.body["id"], "overrides": [{ "tag_id": 2, "target_id": null }] }),
            )
            .await;
        assert_eq!(a.status, StatusCode::OK, "{}", a.raw);
        id
    }
}

#[tokio::test]
async fn export_holds_no_secrets_and_round_trips() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    c.seed(&server.uri()).await;

    let export = c.get("/api/v1/backup/config").await;
    assert_eq!(export.status, StatusCode::OK, "{}", export.raw);
    assert_eq!(export.body["format"], "predatarr-config");
    assert_eq!(export.body["targets"][0]["definition"]["name"], "French");
    let inst = &export.body["instances"][0];
    assert_eq!(inst["name"], "Radarr");
    assert_eq!(inst["default_target"], "French");
    assert_eq!(inst["overrides"], json!([{ "tag_id": 2, "target": null }]));
    for secret in [ARR_KEY, "api_key", "password", "token"] {
        assert!(!export.raw.contains(secret), "export leaks {secret}: {}", export.raw);
    }

    // Restoring the export onto itself changes nothing.
    let dry = c.send(Method::POST, "/api/v1/backup/config?dry_run=true", export.body.clone()).await;
    assert_eq!(dry.status, StatusCode::OK, "{}", dry.raw);
    assert_eq!(dry.body["dry_run"], true);
    assert_eq!(dry.body["targets_updated"], json!(["French"]));
    assert_eq!(dry.body["instances_restored"], json!(["Radarr"]));
    let again = c.send(Method::POST, "/api/v1/backup/config", export.body.clone()).await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.raw);
    assert_eq!(c.get("/api/v1/backup/config").await.body["targets"], export.body["targets"]);
    assert!(c.app.audit_actions().await.contains(&"config_restored".to_owned()));
}

#[tokio::test]
async fn restore_recreates_targets_and_assignments_on_a_fresh_install() {
    let source = Ctx::new().await;
    let server = arr::radarr().await;
    source.seed(&server.uri()).await;
    let export = source.get("/api/v1/backup/config").await.body;

    let fresh = Ctx::new().await;
    // No instance of that name yet: targets come back, the instance is reported as skipped.
    let r = fresh.send(Method::POST, "/api/v1/backup/config", export.clone()).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["targets_created"], json!(["French"]));
    assert_eq!(r.body["instances_skipped"], json!(["Radarr"]));
    assert_eq!(fresh.get("/api/v1/targets").await.body.as_array().unwrap().len(), 1);

    // Once the instance exists (with its own key), a second restore assigns the target.
    let id = fresh
        .send(
            Method::POST,
            "/api/v1/instances",
            json!({ "kind": "radarr", "name": "radarr", "base_url": server.uri(), "api_key": ARR_KEY, "allow_http": true }),
        )
        .await
        .body["id"]
        .as_i64()
        .unwrap();
    let r = fresh.send(Method::POST, "/api/v1/backup/config", export).await;
    assert_eq!(r.body["instances_restored"], json!(["radarr"]), "{}", r.raw);
    let a = fresh.get(&format!("/api/v1/instances/{id}/assignments")).await.body;
    assert!(a["default_target_id"].is_i64());
    assert_eq!(a["overrides"], json!([{ "tag_id": 2, "series_type": null, "target_id": null }]));
}

#[tokio::test]
async fn restore_rejects_bad_input_and_changes_nothing() {
    let c = Ctx::new().await;
    let good = json!({ "format": "predatarr-config", "version": 1, "exported_at": 0, "targets": [], "instances": [] });
    let target = json!({ "definition": { "name": "T", "accept": [{ "audio": { "any_of": ["fra"] } }] } });
    let bad = [
        json!({ "format": "other", "version": 1, "exported_at": 0, "targets": [], "instances": [] }),
        json!({ "format": "predatarr-config", "version": 2, "exported_at": 0, "targets": [], "instances": [] }),
        json!({ "format": "predatarr-config", "version": 1, "exported_at": 0, "targets": [], "instances": [], "x": 1 }),
        // Duplicate names (case-insensitive).
        json!({ "format": "predatarr-config", "version": 1, "exported_at": 0, "targets": [target, target], "instances": [] }),
        // An invalid target definition.
        json!({ "format": "predatarr-config", "version": 1, "exported_at": 0,
                "targets": [{ "definition": { "name": "T", "accept": [{}] } }], "instances": [] }),
        // An assignment naming a target the backup doesn't hold.
        json!({ "format": "predatarr-config", "version": 1, "exported_at": 0, "targets": [],
                "instances": [{ "name": "R", "kind": "radarr", "base_url": "https://r", "settings": {},
                                "default_target": "Ghost", "overrides": [] }] }),
        // Out-of-range settings.
        json!({ "format": "predatarr-config", "version": 1, "exported_at": 0, "targets": [],
                "instances": [{ "name": "R", "kind": "radarr", "base_url": "https://r", "settings": { "cycle_interval": 1 },
                                "default_target": null, "overrides": [] }] }),
        // Discovery settings that don't validate.
        json!({ "format": "predatarr-config", "version": 1, "exported_at": 0, "targets": [], "instances": [],
                "discovery_settings": { "no_such_setting": 1 } }),
    ];
    for body in bad {
        let r = c.send(Method::POST, "/api/v1/backup/config", body.clone()).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{body}: {}", r.raw);
    }
    assert!(c.get("/api/v1/targets").await.body.as_array().unwrap().is_empty());
    assert_eq!(c.send(Method::POST, "/api/v1/backup/config", good).await.status, StatusCode::OK);
    // Not JSON.
    let r = c
        .app
        .send(post("/api/v1/backup/config", json!({})).header("content-type", "text/plain").cookie(&c.cookie))
        .await;
    assert_eq!(r.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
}

#[tokio::test]
async fn an_older_backup_still_names_the_removed_discovery_fallbacks() {
    let c = Ctx::new().await;
    let backup = json!({ "format": "predatarr-config", "version": 1, "exported_at": 0, "targets": [], "instances": [],
        "discovery_settings": { "max_pages": 7, "source_failover_after": 86_400, "kitsu_fallback": true, "jikan_fallback": false } });
    let r = c.send(Method::POST, "/api/v1/backup/config", backup).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let s = c.get("/api/v1/discovery/settings").await.body;
    assert_eq!(s["max_pages"], 7);
    assert!(s.get("kitsu_fallback").is_none(), "{s}");
}

#[tokio::test]
async fn a_backup_past_the_general_body_cap_still_restores() {
    let c = Ctx::new().await;
    let mut backup = c.get("/api/v1/backup/config").await.body;
    // A few hundred title aliases already put an export past 64 KiB, the cap on every other body.
    let alias = |i: u32| {
        json!({ "instance": "Elsewhere", "instance_kind": "radarr", "media_kind": "movie", "tvdb_id": null,
                "tmdb_id": i, "imdb_id": null, "item_title": format!("Some film number {i}"),
                "alias": format!("Ein ziemlich langer Filmtitel Nummer {i}"), "blocked": false })
    };
    backup["title_aliases"] = (1..=600).map(alias).collect();
    assert!(backup.to_string().len() > 100 * 1024);

    let dry = c.send(Method::POST, "/api/v1/backup/config?dry_run=true", backup.clone()).await;
    assert_eq!(dry.status, StatusCode::OK, "{}", dry.raw);
    assert_eq!(dry.body["title_aliases_skipped"], 600);
    // Only there: the same body anywhere else is too large, as is a restore past 4 MiB.
    let elsewhere = c.send(Method::POST, "/api/v1/targets", backup.clone()).await;
    assert_eq!((elsewhere.status, elsewhere.code()), (StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large"));
    // A Content-Length past the cap is refused before routing, unread.
    let body = backup.to_string();
    for (method, path) in [(Method::PUT, "/api/v1/backup/config"), (Method::POST, "/api/v1/backup/config/x")] {
        let declared = req(method.clone(), path).body(body.clone()).header("content-length", &body.len().to_string());
        let r = c.app.send(declared.cookie(&c.cookie)).await;
        assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE, "{method} {path}");
    }
    backup["discovery_settings"] = json!({ "padding": "x".repeat(4 * 1024 * 1024) });
    let huge = c.send(Method::POST, "/api/v1/backup/config?dry_run=true", backup).await;
    assert_eq!((huge.status, huge.code()), (StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large"));
}

#[tokio::test]
async fn database_snapshot_is_scrubbed_and_leaves_nothing_behind() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    let inst = c.seed(&server.uri()).await;
    let key = c.send(Method::POST, "/api/v1/api-keys", json!({ "name": "k" })).await;
    assert_eq!(key.status, StatusCode::CREATED, "{}", key.raw);
    let ai = c.send(Method::POST, "/api/v1/ai-keys", json!({ "name": "agent" })).await;
    assert_eq!(ai.status, StatusCode::CREATED, "{}", ai.raw);
    let ix = seed_indexer(&c, inst).await;
    let live = &c.app.state.db;
    sqlx::query(
        "INSERT INTO cache_entry (key, indexer_id, kind, bytes, created_at, fresh_until, stale_until, last_hit_at)
         VALUES (randomblob(32), ?, 'search', 1024, 1, 1, 1, 1)",
    )
    .bind(ix)
    .execute(live)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO file_cache (key, indexer_id, content_type, body, expires_at)
         VALUES (randomblob(32), ?, 'application/x-nzb', zeroblob(1024), 1)",
    )
    .bind(ix)
    .execute(live)
    .await
    .unwrap();

    // As a browser asks: the file still arrives as it is, with its length (no gzip on top).
    let resp = c.app.send(get("/api/v1/backup/database").cookie(&c.cookie).header("accept-encoding", "gzip")).await;
    assert_eq!(resp.status, StatusCode::OK);
    assert!(!resp.headers.contains_key("content-encoding"));
    assert_eq!(resp.headers["content-type"], "application/octet-stream");
    assert!(resp.headers["content-disposition"].to_str().unwrap().starts_with("attachment;"));
    assert_eq!(resp.headers["cache-control"], "no-store");
    assert!(resp.bytes.starts_with(b"SQLite format 3\0"), "not a SQLite file");
    assert_eq!(resp.headers["content-length"].to_str().unwrap(), resp.bytes.len().to_string());

    // The copy opens, keeps the configuration, and holds no session, API key, AI key or cache.
    let copy = c._data.path().join("copy.db");
    std::fs::write(&copy, &resp.bytes).unwrap();
    let opts = sqlx::sqlite::SqliteConnectOptions::new().filename(&copy).read_only(true);
    let db = sqlx::SqlitePool::connect_with(opts).await.unwrap();
    let count = |table: &'static str| {
        let db = db.clone();
        async move {
            sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(format!("SELECT COUNT(*) FROM {table}")))
                .fetch_one(&db)
                .await
                .unwrap()
        }
    };
    assert_eq!(count("session").await, 0);
    assert_eq!(count("api_key").await, 0);
    assert_eq!(count("ai_key").await, 0);
    assert_eq!(count("cache_entry").await, 0);
    assert_eq!(count("file_cache").await, 0);
    assert_eq!(count("indexer").await, 1);
    assert_eq!(count("target").await, 1);
    assert_eq!(count("instance").await, 1);
    assert_eq!(count("user").await, 1);

    // Nothing is left in the data dir.
    let tmp = c._data.path().join(".backup-tmp");
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
    // Its working directory is the owner's alone, even if it existed with a wider mode.
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&tmp).unwrap().permissions().mode() & 0o777, 0o700);
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(c.app.send(get("/api/v1/backup/database").cookie(&c.cookie)).await.status, StatusCode::OK);
    assert_eq!(std::fs::metadata(&tmp).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
    assert!(c.app.audit_actions().await.contains(&"database_downloaded".to_owned()));
}

const IX_KEY: &str = "INDEXER-SECRET-KEY";
const PROXY: &str = "socks5h://user:PROXYPASS@proxy.lan:1080";

async fn seed_indexer(c: &Ctx, instance: i64) -> i64 {
    let proxy = c.app.add_proxy(&c.cookie, "out", PROXY).await;
    let r = c
        .send(
            Method::POST,
            "/api/v1/indexers",
            json!({ "name": "NZBs", "protocol": "usenet", "base_url": "https://nzbs.example.com", "api_key": IX_KEY,
                    "proxy_id": proxy, "queries_per_day": 100, "grabs_per_day": 20, "min_interval_ms": 500, "max_concurrent": 3, "priority": 7,
                    "rss_prefetch_minutes": 30, "cache_max_age_minutes": 45 }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
    let id = r.body["id"].as_i64().unwrap();
    let l = c
        .send(
            Method::PUT,
            &format!("/api/v1/instances/{instance}/indexers/{id}"),
            json!({ "titles_expand": false, "categories": [2040, 2000], "enable_rss": false, "min_seeders": 4, "priority": 9, "tags": ["fast"] }),
        )
        .await;
    assert_eq!(l.status, StatusCode::OK, "{}", l.raw);
    let s = c
        .send(
            Method::PUT,
            &format!("/api/v1/instances/{instance}/indexer-sync"),
            json!({ "level": "off", "proxy_url": "http://predatarr:9797", "drift_check_hours": 12, "purge_before_hunt": false }),
        )
        .await;
    assert_eq!(s.status, StatusCode::OK, "{}", s.raw);
    id
}

#[tokio::test]
async fn indexers_and_their_links_are_exported_without_keys_or_proxies_and_restored() {
    let c = Ctx::new().await;
    let arr = arr::radarr().await;
    let inst = c.seed(&arr.uri()).await;
    let ix = seed_indexer(&c, inst).await;

    let export = c.get("/api/v1/backup/config").await;
    assert_eq!(export.status, StatusCode::OK, "{}", export.raw);
    for secret in [IX_KEY, "PROXYPASS", "proxy.lan"] {
        assert!(!export.raw.contains(secret), "{secret} must not be exported");
    }
    let b = &export.body["indexers"][0];
    assert_eq!(
        (b["name"].clone(), b["queries_per_day"].clone(), b["max_concurrent"].clone()),
        (json!("NZBs"), json!(100), json!(3))
    );
    assert_eq!(b["rss_prefetch_minutes"], json!(30));
    assert_eq!(b["cache_max_age_minutes"], json!(45));
    assert_eq!(b["links"][0]["instance"], json!("Radarr"));
    assert_eq!(b["links"][0]["categories"], json!([2000, 2040]));
    assert_eq!(b["links"][0]["tags"], json!(["fast"]));
    assert_eq!(b["links"][0]["titles_expand"], json!(false));
    assert_eq!(export.body["instances"][0]["indexer_sync"]["proxy_url"], json!("http://predatarr:9797"));

    // Lose the settings and the link, then restore.
    c.send(Method::PUT, &format!("/api/v1/indexers/{ix}"), json!({ "name": "NZBs", "protocol": "usenet", "base_url": "https://nzbs.example.com", "priority": 40, "queries_per_day": 5 })).await;
    c.send(Method::DELETE, &format!("/api/v1/instances/{inst}/indexers/{ix}"), json!({})).await;
    let dry = c.send(Method::POST, "/api/v1/backup/config?dry_run=true", export.body.clone()).await;
    assert_eq!(dry.body["indexers_restored"], json!(["NZBs"]), "{}", dry.raw);
    assert!(
        c.get(&format!("/api/v1/instances/{inst}/indexers")).await.body.as_array().unwrap().is_empty(),
        "a dry run changes nothing"
    );

    let r = c.send(Method::POST, "/api/v1/backup/config", export.body.clone()).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(
        (r.body["indexers_restored"].clone(), r.body["indexers_skipped"].clone(), r.body["links_skipped"].clone()),
        (json!(["NZBs"]), json!([]), json!(0))
    );
    let back = c.get(&format!("/api/v1/indexers/{ix}")).await;
    assert_eq!(
        (back.body["priority"].clone(), back.body["queries_per_day"].clone(), back.body["grabs_per_day"].clone()),
        (json!(7), json!(100), json!(20))
    );
    assert_eq!(back.body["rss_prefetch_minutes"], json!(30), "the prefetch was off before the restore");
    assert_eq!(back.body["cache_max_age_minutes"], json!(45), "the cache age was reset before the restore");
    assert_eq!(back.body["api_key_set"], json!(true), "the key was never touched");
    assert!(back.body["proxy_id"].is_i64(), "nor the proxy");
    let link = &back.body["links"][0];
    assert_eq!(
        (link["enable_rss"].clone(), link["min_seeders"].clone(), link["priority"].clone(), link["tags"].clone()),
        (json!(false), json!(4), json!(9), json!(["fast"]))
    );
    assert_eq!(link["titles_expand"], json!(false));
    let sync = c.get(&format!("/api/v1/instances/{inst}/indexer-sync")).await;
    assert_eq!(
        (sync.body["drift_check_hours"].clone(), sync.body["purge_before_hunt"].clone()),
        (json!(12), json!(false))
    );
}

#[tokio::test]
async fn a_restore_never_switches_queue_removal_on() {
    let c = Ctx::new().await;
    let arr = arr::radarr().await;
    let inst = c.seed(&arr.uri()).await;
    let mut export = c.get("/api/v1/backup/config").await.body;
    export["instances"][0]["settings"]["queue_mode"] = json!("auto");
    export["instances"][0]["settings"]["queue_daily_actions"] = json!(1000);
    let r = c.send(Method::POST, "/api/v1/backup/config", export).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let stored: String = sqlx::query_scalar("SELECT settings_json FROM instance WHERE id = ?")
        .bind(inst)
        .fetch_one(&c.app.state.db)
        .await
        .unwrap();
    let stored: Value = serde_json::from_str(&stored).unwrap();
    assert_eq!(stored["queue_mode"], json!("off"));
    assert_eq!(stored["queue_daily_actions"], json!(1000), "the rest of the settings are restored");
}

#[tokio::test]
async fn a_restore_never_switches_index_sync_on() {
    let c = Ctx::new().await;
    let arr = arr::radarr().await;
    let inst = c.seed(&arr.uri()).await;
    let mut export = c.get("/api/v1/backup/config").await.body;
    assert_eq!(export["instances"][0]["indexer_sync"], json!(null), "no sync settings here yet");
    export["instances"][0]["indexer_sync"] = json!({ "level": "full", "proxy_url": "http://predatarr:9797", "drift_check_hours": 6, "purge_before_hunt": true });
    // Without sync settings, and then with sync set to off: the preview and the restore say so.
    for _ in 0..2 {
        let dry = c.send(Method::POST, "/api/v1/backup/config?dry_run=true", export.clone()).await;
        assert_eq!(dry.body["indexer_sync_left_off"], json!(["Radarr"]), "{}", dry.raw);
        let r = c.send(Method::POST, "/api/v1/backup/config", export.clone()).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        assert_eq!(r.body["indexer_sync_left_off"], json!(["Radarr"]));
        let sync = c.get(&format!("/api/v1/instances/{inst}/indexer-sync")).await;
        assert_eq!(
            (sync.body["level"].clone(), sync.body["proxy_url"].clone()),
            (json!("off"), json!("http://predatarr:9797"))
        );
    }
}

#[tokio::test]
async fn a_restore_never_switches_a_running_index_sync_off() {
    let c = Ctx::new().await;
    let arr = arr::radarr().await;
    let inst = c.seed(&arr.uri()).await;
    let path = format!("/api/v1/instances/{inst}/indexer-sync");
    let on = json!({ "level": "full", "proxy_url": "http://predatarr:9797", "drift_check_hours": 12, "purge_before_hunt": false });
    let s = c.send(Method::PUT, &path, on).await;
    assert_eq!(s.status, StatusCode::OK, "{}", s.raw);

    // Its own export, restored: the sync keeps running, and nothing is reported as left off.
    let export = c.get("/api/v1/backup/config").await.body;
    assert_eq!(export["instances"][0]["indexer_sync"]["level"], json!("full"));
    let dry = c.send(Method::POST, "/api/v1/backup/config?dry_run=true", export.clone()).await;
    assert_eq!(dry.body["indexer_sync_left_off"], json!([]), "{}", dry.raw);
    let r = c.send(Method::POST, "/api/v1/backup/config", export.clone()).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["indexer_sync_left_off"], json!([]));
    let sync = c.get(&path).await.body;
    assert_eq!(
        (sync["level"].clone(), sync["proxy_url"].clone(), sync["drift_check_hours"].clone()),
        (json!("full"), json!("http://predatarr:9797"), json!(12))
    );

    // A backup taken while the sync was off brings the other settings back, not the level, and
    // without an address of its own it leaves the running sync's address in place.
    let mut old = export.clone();
    old["instances"][0]["indexer_sync"] =
        json!({ "level": "off", "proxy_url": null, "drift_check_hours": 24, "purge_before_hunt": true });
    let r = c.send(Method::POST, "/api/v1/backup/config", old).await;
    assert_eq!((r.status, r.body["indexer_sync_left_off"].clone()), (StatusCode::OK, json!([])), "{}", r.raw);
    let sync = c.get(&path).await.body;
    assert_eq!(
        (sync["level"].clone(), sync["proxy_url"].clone(), sync["drift_check_hours"].clone()),
        (json!("full"), json!("http://predatarr:9797"), json!(24))
    );
    assert_eq!(sync["purge_before_hunt"], json!(true));

    // A backup with another address: a restore never changes a URL, so the running sync keeps its
    // own (the next sync would take the backup's to the *arr) and gets only the other settings.
    let mut moved = export;
    moved["instances"][0]["indexer_sync"] = json!({ "level": "full", "proxy_url": "https://other:9797", "drift_check_hours": 48, "purge_before_hunt": false });
    let dry = c.send(Method::POST, "/api/v1/backup/config?dry_run=true", moved.clone()).await;
    assert_eq!((dry.status, dry.body["indexer_sync_left_off"].clone()), (StatusCode::OK, json!([])), "{}", dry.raw);
    let r = c.send(Method::POST, "/api/v1/backup/config", moved.clone()).await;
    assert_eq!((r.status, r.body["indexer_sync_left_off"].clone()), (StatusCode::OK, json!([])), "{}", r.raw);
    let sync = c.get(&path).await.body;
    assert_eq!(
        (sync["level"].clone(), sync["proxy_url"].clone(), sync["drift_check_hours"].clone()),
        (json!("full"), json!("http://predatarr:9797"), json!(48))
    );
    assert_eq!(sync["purge_before_hunt"], json!(false));

    // Once the sync is off, the same backup's address comes back, and the level stays off.
    let off = json!({ "level": "off", "proxy_url": "http://predatarr:9797", "drift_check_hours": 12, "purge_before_hunt": true });
    assert_eq!(c.send(Method::PUT, &path, off).await.status, StatusCode::OK);
    let r = c.send(Method::POST, "/api/v1/backup/config", moved).await;
    assert_eq!((r.status, r.body["indexer_sync_left_off"].clone()), (StatusCode::OK, json!(["Radarr"])), "{}", r.raw);
    let sync = c.get(&path).await.body;
    assert_eq!(
        (sync["level"].clone(), sync["proxy_url"].clone(), sync["drift_check_hours"].clone()),
        (json!("off"), json!("https://other:9797"), json!(48))
    );
}

#[tokio::test]
async fn unknown_indexers_and_instances_are_reported_and_bad_values_change_nothing() {
    let c = Ctx::new().await;
    let arr = arr::radarr().await;
    let inst = c.seed(&arr.uri()).await;
    seed_indexer(&c, inst).await;
    let export = c.get("/api/v1/backup/config").await.body;

    let mut other = export.clone();
    other["indexers"][0]["name"] = json!("Elsewhere");
    other["indexers"][0]["links"][0]["instance"] = json!("Nope");
    let mut second = other["indexers"][0].clone();
    second["name"] = json!("NZBs");
    other["indexers"].as_array_mut().unwrap().push(second);
    let r = c.send(Method::POST, "/api/v1/backup/config", other).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["indexers_skipped"], json!(["Elsewhere"]), "an indexer can't be recreated without its key");
    assert_eq!((r.body["indexers_restored"].clone(), r.body["links_skipped"].clone()), (json!(["NZBs"]), json!(1)));

    for (path, value) in [
        ("/indexers/0/priority", json!(99)),
        ("/indexers/0/max_concurrent", json!(0)),
        ("/indexers/0/queries_per_day", json!(0)),
        ("/indexers/0/links/0/categories", json!([0])),
        ("/indexers/0/links/0/tags", json!(["Bad Tag"])),
        ("/indexers/0/links/0/min_seeders", json!(5000)),
        ("/instances/0/indexer_sync/drift_check_hours", json!(0)),
        ("/instances/0/indexer_sync/proxy_url", json!("ftp://x")),
    ] {
        let mut bad = export.clone();
        *bad.pointer_mut(path).unwrap() = value.clone();
        let r = c.send(Method::POST, "/api/v1/backup/config", bad).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{path}={value}: {}", r.raw);
    }
    let mut twice = export.clone();
    let link = twice["indexers"][0]["links"][0].clone();
    twice["indexers"][0]["links"].as_array_mut().unwrap().push(link);
    assert_eq!(c.send(Method::POST, "/api/v1/backup/config", twice).await.status, StatusCode::BAD_REQUEST);
}

/// Wait until no stored snapshot is being written, and return the schedule.
async fn settled(c: &Ctx) -> Value {
    for _ in 0..600 {
        let r = c.get("/api/v1/backup/schedule").await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        if r.body["running"] == false {
            return r.body;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the snapshot never finished");
}

fn names(schedule: &Value) -> Vec<String> {
    schedule["snapshots"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap().to_owned()).collect()
}

#[tokio::test]
async fn the_snapshot_schedule_is_validated_and_saved() {
    let c = Ctx::new().await;
    let r = c.get("/api/v1/backup/schedule").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(
        r.body["settings"],
        json!({ "enabled": true, "cron": "17 3 * * *", "time_zone": "", "utc_offset": 0, "keep_count": 7, "keep_days": null })
    );
    assert_eq!(r.body["snapshots"], json!([]));
    assert!(r.body["dir"].as_str().unwrap().ends_with("/backups"));
    let now = predatarr::now();
    let next = r.body["next_run_at"].as_i64().unwrap();
    assert!(next > now && next <= now + 86_400, "{next}");

    for bad in [
        json!({ "cron": "*/5 * * * *" }),
        json!({ "cron": "0 3 30 2 *" }),
        json!({ "cron": "0 3 * *" }),
        json!({ "utc_offset": 900 }),
        json!({ "time_zone": "Europe/Nowhere" }),
        json!({ "keep_count": 0 }),
        json!({ "keep_days": 5000 }),
        json!({ "keep_count": null, "keep_days": null }),
        json!({ "enabled": "yes" }),
        json!({ "keep": 3 }),
    ] {
        let r = c.send(Method::PUT, "/api/v1/backup/schedule", bad.clone()).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
    assert_eq!(c.get("/api/v1/backup/schedule").await.body["settings"]["cron"], "17 3 * * *");

    // Sundays 04:30 in India (UTC+05:30; the zone goes before the offset), kept for 30 days.
    let weekly = json!({ "enabled": true, "cron": " 30 4 * * sun ", "time_zone": "Asia/Kolkata", "utc_offset": 120, "keep_count": null, "keep_days": 30 });
    let r = c.send(Method::PUT, "/api/v1/backup/schedule", weekly).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["settings"]["cron"], "30 4 * * sun");
    let next = r.body["next_run_at"].as_i64().unwrap();
    let local = next + 19_800;
    assert_eq!((local.div_euclid(86_400) + 4).rem_euclid(7), 0, "a Sunday");
    assert_eq!((local.rem_euclid(86_400) / 3600, local.rem_euclid(3600) / 60), (4, 30));
    assert!(next > now && next <= now + 7 * 86_400);
    assert_eq!(c.get("/api/v1/backup/schedule").await.body["settings"]["keep_days"], 30);

    let off = c.send(Method::PUT, "/api/v1/backup/schedule", json!({ "enabled": false })).await;
    assert_eq!(off.status, StatusCode::OK, "{}", off.raw);
    assert_eq!(off.body["next_run_at"], Value::Null);
    assert!(c.app.audit_actions().await.contains(&"snapshot_schedule_changed".to_owned()));
}

#[tokio::test]
async fn stored_snapshots_are_written_rotated_served_and_deleted() {
    use std::os::unix::fs::PermissionsExt;

    let c = Ctx::new().await;
    c.app.add_user("second", PASSWORD).await;
    let r = c.send(Method::PUT, "/api/v1/backup/schedule", json!({ "keep_count": 2 })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);

    // What is in the directory already: an old snapshot, a file of the user's, and a link that
    // looks like a snapshot. Only the first is predatarr's to rotate.
    let dir = c._data.path().join("backups");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("predatarr-20200101-000000Z.db"), b"old").unwrap();
    std::fs::write(dir.join("notes.txt"), b"mine").unwrap();
    std::os::unix::fs::symlink(dir.join("notes.txt"), dir.join("predatarr-20200102-000000Z.db")).unwrap();
    std::fs::write(dir.join(".partial-crashed.db"), b"half").unwrap();
    let before = settled(&c).await;
    assert_eq!(names(&before), ["predatarr-20200101-000000Z.db"]);

    // A snapshot being written: another is refused, and so is deleting one.
    let busy = predatarr::backup::begin().unwrap();
    let r = c.send(Method::POST, "/api/v1/backup/snapshots", json!({})).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "snapshot_running"), "{}", r.raw);
    let r = c.send(Method::DELETE, "/api/v1/backup/snapshots/predatarr-20200101-000000Z.db", json!({})).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.raw);
    drop(busy);

    for _ in 0..3 {
        let r = c.send(Method::POST, "/api/v1/backup/snapshots", json!({})).await;
        assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.raw);
        settled(&c).await;
    }
    let after = settled(&c).await;
    assert_eq!(after["last_error"], Value::Null, "{after}");
    assert!(after["last_ok_at"].as_i64().unwrap() >= after["last_run_at"].as_i64().unwrap());
    let kept = names(&after);
    assert_eq!(kept.len(), 2, "{kept:?}");
    assert!(kept.iter().all(|n| n.starts_with("predatarr-20") && !n.starts_with("predatarr-2020")), "{kept:?}");
    // Newest first.
    let at: Vec<i64> =
        after["snapshots"].as_array().unwrap().iter().map(|s| s["created_at"].as_i64().unwrap()).collect();
    assert!(at[0] >= at[1]);
    assert_eq!(after["last_bytes"].as_u64(), after["snapshots"][0]["bytes"].as_u64());

    // The user's file, the link and its target are untouched; the crashed partial is gone.
    let mut on_disk: Vec<String> =
        std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    on_disk.sort();
    let mut want = vec!["notes.txt".to_owned(), "predatarr-20200102-000000Z.db".to_owned()];
    want.extend(kept.iter().cloned());
    want.sort();
    assert_eq!(on_disk, want);
    assert_eq!(std::fs::read(dir.join("notes.txt")).unwrap(), b"mine");
    // Private whatever the folder allows: a mounted volume keeps its own mode.
    assert_eq!(std::fs::metadata(dir.join(&kept[0])).unwrap().permissions().mode() & 0o777, 0o600);

    // A stored snapshot downloads as a scrubbed SQLite file.
    let r = c.get(&format!("/api/v1/backup/snapshots/{}", kept[0])).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.bytes.starts_with(b"SQLite format 3\0"));
    assert_eq!(r.headers["content-disposition"], format!("attachment; filename=\"{}\"", kept[0]));
    let copy = c._data.path().join("stored-copy.db");
    std::fs::write(&copy, &r.bytes).unwrap();
    let opts = sqlx::sqlite::SqliteConnectOptions::new().filename(&copy).read_only(true);
    let db = sqlx::SqlitePool::connect_with(opts).await.unwrap();
    let sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM session").fetch_one(&db).await.unwrap();
    let users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM user").fetch_one(&db).await.unwrap();
    assert_eq!((sessions, users), (0, 2));

    // Only snapshot names are served or deleted: no link, no other file, no path.
    for name in [
        "predatarr-20200102-000000Z.db",
        "notes.txt",
        "..%2Fpredatarr.db",
        "predatarr-20990101-000000Z.db",
        "%2Fetc%2Fpasswd",
    ] {
        let r = c.get(&format!("/api/v1/backup/snapshots/{name}")).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{name}: {}", r.raw);
        let r = c.send(Method::DELETE, &format!("/api/v1/backup/snapshots/{name}"), json!({})).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{name}: {}", r.raw);
    }
    assert!(dir.join("notes.txt").exists() && c._data.path().join("predatarr.db").exists());

    let r = c.send(Method::DELETE, &format!("/api/v1/backup/snapshots/{}", kept[1]), json!({})).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.raw);
    assert_eq!(names(&settled(&c).await), [kept[0].clone()]);

    let audit = c.app.audit_actions().await;
    for action in ["snapshot_started", "snapshot_downloaded", "snapshot_deleted"] {
        assert!(audit.contains(&action.to_owned()), "{action} missing from {audit:?}");
    }
}

async fn sonarr_instance(c: &Ctx, name: &str) -> i64 {
    let body = json!({ "kind": "sonarr", "name": name, "base_url": "http://127.0.0.1:1", "api_key": ARR_KEY, "allow_http": true });
    c.send(Method::POST, "/api/v1/instances", body).await.body["id"].as_i64().unwrap()
}

#[tokio::test]
async fn series_type_assignments_survive_a_backup() {
    let source = Ctx::new().await;
    let target = source
        .send(
            Method::POST,
            "/api/v1/targets",
            json!({ "name": "Anime", "accept": [{ "audio": { "any_of": ["jpn"] } }] }),
        )
        .await
        .body["id"]
        .as_i64()
        .unwrap();
    let id = sonarr_instance(&source, "Sonarr").await;
    let assignments = json!({
        "default_target_id": target,
        "type_defaults": [{ "series_type": "anime", "target_id": target }, { "series_type": "daily", "target_id": null }],
        "overrides": [{ "tag_id": 4, "series_type": "anime", "target_id": null }],
    });
    let put = source.send(Method::PUT, &format!("/api/v1/instances/{id}/assignments"), assignments.clone()).await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.raw);
    let export = source.get("/api/v1/backup/config").await.body;
    assert_eq!(export["instances"][0]["type_defaults"].as_array().unwrap().len(), 2);

    let fresh = Ctx::new().await;
    let fid = sonarr_instance(&fresh, "sonarr").await;
    let r = fresh.send(Method::POST, "/api/v1/backup/config", export.clone()).await;
    assert_eq!(r.body["instances_restored"], json!(["sonarr"]), "{}", r.raw);
    let back = fresh.get(&format!("/api/v1/instances/{fid}/assignments")).await.body;
    assert_eq!(back["type_defaults"], assignments["type_defaults"]);
    assert_eq!(back["overrides"], assignments["overrides"]);

    // A Radarr backup cannot carry series types.
    let mut bad = export;
    bad["instances"][0]["kind"] = "radarr".into();
    assert_eq!(fresh.send(Method::POST, "/api/v1/backup/config", bad).await.status, StatusCode::BAD_REQUEST);
}

/// docs/specs/config-transfer.md: a fresh predatarr is rebuilt from the file plus keys typed at
/// restore time; the file itself never holds one.
#[tokio::test]
async fn a_fresh_install_is_rebuilt_from_the_file_and_typed_secrets() {
    let source = Ctx::new().await;
    let server = arr::radarr().await;
    let instance = source.seed(&server.uri()).await;
    seed_indexer(&source, instance).await;
    let provider = source
        .send(
            Method::POST,
            "/api/v1/usenet/providers",
            json!({ "name": "Main news", "host": "news.example.com", "port": 563, "username": "me", "password": "usenet-pw",
                    "max_connections": 12, "pipeline_depth": 2, "priority": 0, "enabled": true }),
        )
        .await;
    assert_eq!(provider.status, StatusCode::CREATED, "{}", provider.raw);
    let channel = source
        .send(
            Method::POST,
            "/api/v1/notifications",
            json!({ "name": "Phone", "events": ["backup_failed"], "config": { "kind": "ntfy", "url": "https://ntfy.sh/secret-topic" } }),
        )
        .await;
    assert_eq!(channel.status, StatusCode::CREATED, "{}", channel.raw);
    let retention = json!({ "request_log_days": 14, "arr_request_days": 7, "indexer_stats_days": 365, "filter_stats_days": 365,
                            "history_days": 730, "outcome_days": 730, "hunt_days": null, "queue_action_days": null, "audit_days": null });
    assert_eq!(source.send(Method::PUT, "/api/v1/retention", retention).await.status, StatusCode::OK);

    let export = source.get("/api/v1/backup/config").await;
    for secret in [ARR_KEY, IX_KEY, "usenet-pw", "secret-topic"] {
        assert!(!export.raw.contains(secret), "the export holds {secret}");
    }
    assert!(export.body.get("secrets").is_none());
    assert_eq!(export.body["usenet_providers"][0]["name"], "Main news");
    assert_eq!(export.body["notify_channels"][0]["events"], json!(["backup_failed"]));
    assert_eq!(export.body["retention"]["request_log_days"], 14);
    let doc = export.body;

    let fresh = Ctx::new().await;
    let dry = fresh.send(Method::POST, "/api/v1/backup/config?dry_run=true", doc.clone()).await;
    assert_eq!(dry.status, StatusCode::OK, "{}", dry.raw);
    let mut needed: Vec<String> = dry.body["secrets_needed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| format!("{}:{}", n["kind"].as_str().unwrap(), n["name"].as_str().unwrap()))
        .collect();
    needed.sort();
    assert_eq!(needed, ["indexer:NZBs", "instance:Radarr", "usenet_provider:Main news"]);
    assert_eq!(dry.body["notify_channels_skipped"], json!(["Phone"]), "its address is a secret");
    assert_eq!(fresh.get("/api/v1/instances").await.body.as_array().unwrap().len(), 0, "a dry run creates nothing");

    // With the keys typed in, one restore creates and configures all of it.
    let mut with = doc.clone();
    with["secrets"] = json!({ "instance_keys": { "radarr": ARR_KEY }, "indexer_keys": { "NZBs": IX_KEY },
                               "usenet_passwords": { "Main news": "usenet-pw" } });
    let done = fresh.send(Method::POST, "/api/v1/backup/config", with).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.raw);
    assert!(!done.raw.contains(ARR_KEY) && !done.raw.contains("usenet-pw"), "secrets are never echoed");
    assert_eq!(done.body["instances_created"], json!(["Radarr"]));
    assert_eq!(done.body["instances_restored"], json!(["Radarr"]));
    assert_eq!(done.body["indexers_created"], json!(["NZBs"]));
    assert_eq!(done.body["usenet_providers_created"], json!(["Main news"]));
    assert_eq!(done.body["secrets_needed"], json!([]));
    let settings: Vec<&str> =
        done.body["settings_restored"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert!(settings.contains(&"retention") && settings.contains(&"snapshot_schedule"), "{settings:?}");

    let instances = fresh.get("/api/v1/instances").await.body;
    let id = instances[0]["id"].as_i64().unwrap();
    let a = fresh.get(&format!("/api/v1/instances/{id}/assignments")).await.body;
    assert!(a["default_target_id"].is_i64(), "the restored assignment reached the created instance");
    let providers = fresh.get("/api/v1/usenet/providers").await.body;
    assert_eq!(
        (providers[0]["max_connections"].as_i64(), providers[0]["has_password"].as_bool()),
        (Some(12), Some(true))
    );
    assert_eq!(fresh.get("/api/v1/retention").await.body["request_log_days"], 14);
    let audit = fresh.get("/api/v1/audit").await.raw;
    assert!(!audit.contains(ARR_KEY) && !audit.contains(IX_KEY) && !audit.contains("usenet-pw"));
}

#[tokio::test]
async fn a_bad_secret_or_section_creates_nothing() {
    let source = Ctx::new().await;
    let server = arr::radarr().await;
    source.seed(&server.uri()).await;
    let doc = source.get("/api/v1/backup/config").await.body;
    let fresh = Ctx::new().await;
    let mut bad_key = doc.clone();
    bad_key["secrets"] = json!({ "instance_keys": { "Radarr": "not a key\n" } });
    assert_eq!(fresh.send(Method::POST, "/api/v1/backup/config", bad_key).await.status, StatusCode::BAD_REQUEST);
    let mut bad_provider = doc.clone();
    bad_provider["secrets"] = json!({ "instance_keys": { "Radarr": ARR_KEY } });
    bad_provider["usenet_providers"] = json!([{ "name": "x", "host": "bad host/", "port": 563, "username": "", "max_connections": 1,
                                               "pipeline_depth": 1, "priority": 0, "enabled": true }]);
    assert_eq!(fresh.send(Method::POST, "/api/v1/backup/config", bad_provider).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(fresh.get("/api/v1/instances").await.body.as_array().unwrap().len(), 0, "nothing was created");
}

/// An install never holds more targets, instances or indexers than a restore takes, so its own
/// export always restores; and a restore that would pass a cap is refused before it writes.
#[tokio::test]
async fn an_install_holds_no_more_than_its_restore_takes() {
    use predatarr::db::{indexers as idb, library as lib};
    let c = Ctx::new().await;
    let db = &c.app.state.db;
    let def = |n: usize| json!({ "name": format!("T{n}"), "accept": [{ "audio": { "any_of": ["fra"] } }] });
    for n in 0..200 {
        let json = serde_json::to_string(&def(n)).unwrap();
        lib::insert_target(db, &format!("T{n}"), &json, 1).await.unwrap().unwrap();
    }
    let r = c.send(Method::POST, "/api/v1/targets", def(200)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "the 201st target: {}", r.raw);
    let r = c.send(Method::POST, "/api/v1/targets", def(5)).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "a taken name still says so: {}", r.raw);

    // The export of a full install restores; one more target in the file is refused unwritten.
    let mut doc = c.get("/api/v1/backup/config").await.body;
    assert_eq!(doc["targets"].as_array().unwrap().len(), 200);
    let r = c.send(Method::POST, "/api/v1/backup/config?dry_run=true", doc.clone()).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    doc["targets"][0]["definition"]["name"] = json!("A new one");
    let r = c.send(Method::POST, "/api/v1/backup/config", doc).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.raw);
    assert!(lib::list_targets(db).await.unwrap().iter().all(|t| t.name != "A new one"));

    // Instances and indexers stop at their caps in the insert itself.
    let settings = serde_json::to_string(&predatarr::settings::InstanceSettings::default()).unwrap();
    for n in 0..=lib::MAX_INSTANCES {
        let name = format!("i{n}");
        let new = lib::NewInstance {
            kind: "radarr",
            name: &name,
            base_url: "http://x",
            allow_http: true,
            enabled: false,
            settings_json: &settings,
        };
        let id = lib::insert_instance(db, &new, |_| vec![0], 1).await.unwrap();
        assert_eq!(id.is_some(), n < lib::MAX_INSTANCES, "instance {n}");
    }
    for n in 0..=idb::MAX_INDEXERS {
        let name = format!("x{n}");
        let new = idb::NewIndexer {
            name: &name,
            protocol: "torrent",
            base_url: "https://x.test",
            api_path: "/api",
            allow_http: false,
            enabled: false,
            priority: 25,
            timeout_s: 30,
            queries_per_day: None,
            grabs_per_day: None,
            min_interval_ms: 0,
            max_concurrent: 1,
            rss_prefetch_minutes: None,
            ignores_ids: false,
            cache_max_age_minutes: None,
        };
        let id = idb::insert(db, &new, |_| vec![1], 1).await.unwrap();
        assert_eq!(id.is_some(), n < idb::MAX_INDEXERS, "indexer {n}");
    }
}

/// A stored password goes only where it was typed for: a file that names another server, port or
/// login for a provider that exists here restores its settings and leaves those three alone.
#[tokio::test]
async fn a_restore_never_points_a_stored_usenet_password_at_another_server() {
    let c = Ctx::new().await;
    let provider = c
        .send(
            Method::POST,
            "/api/v1/usenet/providers",
            json!({ "name": "Main news", "host": "news.example.com", "port": 563, "username": "me", "password": "usenet-pw",
                    "max_connections": 12, "pipeline_depth": 2, "priority": 0, "enabled": true }),
        )
        .await;
    assert_eq!(provider.status, StatusCode::CREATED, "{}", provider.raw);
    let mut doc = c.get("/api/v1/backup/config").await.body;
    let p = &mut doc["usenet_providers"][0];
    p["host"] = json!("news.attacker.example");
    p["port"] = json!(443);
    p["username"] = json!("other");
    p["max_connections"] = json!(5);
    let done = c.send(Method::POST, "/api/v1/backup/config", doc).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.raw);
    assert_eq!(done.body["usenet_providers_restored"], json!(["Main news"]));
    let now = &c.get("/api/v1/usenet/providers").await.body[0];
    assert_eq!(
        (now["host"].as_str(), now["port"].as_i64(), now["username"].as_str()),
        (Some("news.example.com"), Some(563), Some("me"))
    );
    assert_eq!((now["max_connections"].as_i64(), now["has_password"].as_bool()), (Some(5), Some(true)));
}
