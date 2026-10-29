//! `/backup`: the secret-free configuration export and restore, and the database snapshot.

mod common;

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
    assert_eq!(a["overrides"], json!([{ "tag_id": 2, "target_id": null }]));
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
                "targets": [{ "definition": { "name": "T", "accept": [] } }], "instances": [] }),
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
        async move { sqlx::query_scalar::<_, i64>(&format!("SELECT COUNT(*) FROM {table}")).fetch_one(&db).await.unwrap() }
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
    assert!(c.app.audit_actions().await.contains(&"database_downloaded".to_owned()));
}

const IX_KEY: &str = "INDEXER-SECRET-KEY";
const PROXY: &str = "socks5h://user:PROXYPASS@proxy.lan:1080";

async fn seed_indexer(c: &Ctx, instance: i64) -> i64 {
    let r = c
        .send(
            Method::POST,
            "/api/v1/indexers",
            json!({ "name": "NZBs", "protocol": "usenet", "base_url": "https://nzbs.example.com", "api_key": IX_KEY,
                    "proxy_url": PROXY, "queries_per_day": 100, "grabs_per_day": 20, "min_interval_ms": 500, "max_concurrent": 3, "priority": 7,
                    "rss_prefetch_minutes": 30 }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
    let id = r.body["id"].as_i64().unwrap();
    let l = c
        .send(
            Method::PUT,
            &format!("/api/v1/instances/{instance}/indexers/{id}"),
            json!({ "categories": [2040, 2000], "enable_rss": false, "min_seeders": 4, "priority": 9, "tags": ["fast"] }),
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
    assert_eq!(b["links"][0]["instance"], json!("Radarr"));
    assert_eq!(b["links"][0]["categories"], json!([2000, 2040]));
    assert_eq!(b["links"][0]["tags"], json!(["fast"]));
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
    assert_eq!(back.body["api_key_set"], json!(true), "the key was never touched");
    assert_eq!(back.body["proxy_url_set"], json!(true), "nor the proxy");
    let link = &back.body["links"][0];
    assert_eq!(
        (link["enable_rss"].clone(), link["min_seeders"].clone(), link["priority"].clone(), link["tags"].clone()),
        (json!(false), json!(4), json!(9), json!(["fast"]))
    );
    let sync = c.get(&format!("/api/v1/instances/{inst}/indexer-sync")).await;
    assert_eq!(
        (sync.body["drift_check_hours"].clone(), sync.body["purge_before_hunt"].clone()),
        (json!(12), json!(false))
    );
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
