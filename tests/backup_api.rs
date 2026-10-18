//! `/backup`: the secret-free configuration export and restore, and the database snapshot.

mod common;

use axum::http::{Method, StatusCode};
use common::arr::{self, ARR_KEY};
use common::*;
use serde_json::{Value, json};

struct Ctx {
    app: TestApp,
    cookie: String,
    _data: tempfile::TempDir,
}

impl Ctx {
    async fn new() -> Self {
        let data = tempfile::tempdir().unwrap();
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
async fn database_snapshot_is_scrubbed_and_leaves_nothing_behind() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    c.seed(&server.uri()).await;
    let key = c.send(Method::POST, "/api/v1/api-keys", json!({ "name": "k" })).await;
    assert_eq!(key.status, StatusCode::CREATED, "{}", key.raw);

    let resp = c.get("/api/v1/backup/database").await;
    assert_eq!(resp.status, StatusCode::OK);
    assert_eq!(resp.headers["content-type"], "application/octet-stream");
    assert!(resp.headers["content-disposition"].to_str().unwrap().starts_with("attachment;"));
    assert_eq!(resp.headers["cache-control"], "no-store");
    assert!(resp.bytes.starts_with(b"SQLite format 3\0"), "not a SQLite file");
    assert_eq!(resp.headers["content-length"].to_str().unwrap(), resp.bytes.len().to_string());

    // The copy opens, keeps the configuration, and holds no session or API key.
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
    assert_eq!(count("target").await, 1);
    assert_eq!(count("instance").await, 1);
    assert_eq!(count("user").await, 1);

    // Nothing is left in the data dir.
    let tmp = c._data.path().join(".backup-tmp");
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
    assert!(c.app.audit_actions().await.contains(&"database_downloaded".to_owned()));
}
