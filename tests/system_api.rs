//! `/ready`, `/system/status` (jobs, disk, integrity), `/system/problems`, run-now.

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::json;

async fn ctx() -> (TestApp, String, predatarr::testutil::TempDir) {
    let data = predatarr::testutil::tempdir().unwrap();
    let app = app_on_disk(&[("PREDATARR_DATA_DIR", data.path().to_str().unwrap())], data.path()).await;
    app.add_user("admin", PASSWORD).await;
    let cookie = app.login().await;
    (app, cookie, data)
}

#[tokio::test]
async fn ready_is_public_and_health_stays_as_it_was() {
    let (app, _, _d) = ctx().await;
    let r = app.send(get("/api/v1/ready")).await;
    assert_eq!((r.status, r.body["status"].as_str()), (StatusCode::OK, Some("ready")));
    let h = app.send(get("/api/v1/health")).await;
    assert_eq!((h.status, h.body["status"].as_str()), (StatusCode::OK, Some("ok")));
}

#[tokio::test]
async fn status_lists_jobs_disk_and_the_schema() {
    let (app, cookie, _d) = ctx().await;
    assert_eq!(app.send(get("/api/v1/system/status")).await.status, StatusCode::UNAUTHORIZED);
    let r = app.send(get("/api/v1/system/status").cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["schema_version"], predatarr::db::snapshot::build_version());
    assert!(r.body["disk"]["free_bytes"].as_u64().unwrap() > 0);
    assert!(r.body["integrity"].is_null());
    let ids: Vec<&str> = r.body["jobs"].as_array().unwrap().iter().map(|j| j["id"].as_str().unwrap()).collect();
    for want in ["backup", "retention", "discovery", "integrity"] {
        assert!(ids.contains(&want), "{ids:?}");
    }
    assert_eq!(r.body["problems"], 0);
}

#[tokio::test]
async fn the_integrity_check_runs_on_demand_and_is_stored() {
    let (app, cookie, _d) = ctx().await;
    let r = app.send(post("/api/v1/system/integrity", json!({})).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.raw);
    let mut last = serde_json::Value::Null;
    for _ in 0..100 {
        last = app.send(get("/api/v1/system/status").cookie(&cookie)).await.body;
        if !last["integrity"].is_null() && last["integrity_running"] == false {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(last["integrity"]["ok"], true, "{last}");
    assert_eq!(last["integrity"]["messages"], json!([]));
    assert!(app.audit_actions().await.contains(&"integrity_check_started".to_owned()));
    let job = last["jobs"].as_array().unwrap().iter().find(|j| j["id"] == "integrity").unwrap();
    assert_eq!(job["last_ok"], true);
}

#[tokio::test]
async fn a_failed_check_is_a_problem() {
    let (app, cookie, _d) = ctx().await;
    sqlx::query("INSERT INTO integrity_check (id, ran_at, ok, took_ms, messages_json) VALUES (1, 5, 0, 1, '[\"row 1 missing\"]')")
        .execute(&app.state.db)
        .await
        .unwrap();
    let p = app.send(get("/api/v1/system/problems").cookie(&cookie)).await;
    assert_eq!(p.status, StatusCode::OK);
    assert_eq!(p.body[0]["kind"], "integrity_failed");
    assert_eq!(p.body[0]["severity"], "error");
}

#[tokio::test]
async fn problems_gather_the_separate_pages() {
    let (app, cookie, _d) = ctx().await;
    sqlx::query(
        "INSERT INTO instance (kind, name, base_url, api_key_enc, enabled, settings_json, paused_reason, version, created_at, updated_at)
         VALUES ('radarr', 'Movies', 'http://x', x'00', 1, '{}', 'auth_failed', 1, 1, 1)",
    )
    .execute(&app.state.db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO backup_schedule (id, last_error) VALUES (1, 'disk_full') ON CONFLICT (id) DO UPDATE SET last_error = 'disk_full'")
        .execute(&app.state.db)
        .await
        .unwrap();
    let p = app.send(get("/api/v1/system/problems").cookie(&cookie)).await;
    assert_eq!(p.status, StatusCode::OK, "{}", p.raw);
    let kinds: Vec<&str> = p.body.as_array().unwrap().iter().map(|x| x["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["instance_paused", "backup_failed"], "errors come first: {}", p.raw);
    assert_eq!(p.body[0]["subject"], "Movies");
    let st = app.send(get("/api/v1/system/status").cookie(&cookie)).await;
    assert_eq!(st.body["problems"], 2);
}

#[tokio::test]
async fn run_now_only_starts_known_safe_jobs() {
    let (app, cookie, _d) = ctx().await;
    for bad in ["nope", "sync:abc", "sync:99999", "hunt:1", "indexer-sync:5"] {
        let r = app.send(post(&format!("/api/v1/system/jobs/{bad}/run"), json!({})).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{bad}: {}", r.raw);
    }
    let anon = app.send(post("/api/v1/system/jobs/retention/run", json!({}))).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
    let r = app.send(post("/api/v1/system/jobs/retention/run", json!({})).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.raw);
    assert!(app.audit_actions().await.contains(&"job_run".to_owned()));
    let b = app.send(post("/api/v1/system/jobs/backup/run", json!({})).cookie(&cookie)).await;
    assert_eq!(b.status, StatusCode::ACCEPTED, "{}", b.raw);
}

#[tokio::test]
async fn the_ai_api_shows_problems_too() {
    let (app, cookie, _d) = ctx().await;
    let key = app.send(post("/api/v1/ai-keys", json!({ "name": "t" })).cookie(&cookie)).await;
    assert_eq!(key.status, StatusCode::CREATED, "{}", key.raw);
    let token = key.body["key"].as_str().unwrap().to_owned();
    let r = app.send(get("/api/v1/ai/system/problems").header("authorization", &format!("Bearer {token}"))).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body, json!([]));
}

#[tokio::test]
async fn storage_names_each_part_with_its_limit_and_what_happens_when_full() {
    let (app, cookie, d) = ctx().await;
    assert_eq!(app.send(get("/api/v1/system/storage")).await.status, StatusCode::UNAUTHORIZED);
    let covers = d.path().join("library-images").join("1");
    std::fs::create_dir_all(&covers).unwrap();
    std::fs::write(covers.join("m1-poster-1"), vec![0u8; 10_000]).unwrap();

    let r = app.send(get("/api/v1/system/storage").cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let parts = r.body["parts"].as_array().unwrap();
    let part = |id: &str| parts.iter().find(|p| p["id"] == id).unwrap_or_else(|| panic!("no part {id}: {}", r.raw));
    for p in parts {
        assert!(!p["limit"].as_str().unwrap().is_empty() && !p["when_full"].as_str().unwrap().is_empty(), "{p}");
    }
    assert_ne!(parts.last().unwrap()["id"], "other_tables", "a table no group lists: {}", r.raw);
    assert!(parts.iter().all(|p| p["id"] != "other_tables"), "{}", r.raw);
    assert_eq!(part("covers")["bytes"], 10_000);
    assert_eq!(part("covers")["place"], "files");
    assert_eq!(part("indexer_cache")["limit_bytes"], 1 << 30);
    assert_eq!(part("search_pictures")["limit_bytes"], 5i64 << 30);
    assert_eq!(part("nzb_library")["limit_rows"], 5000);
    assert_eq!(part("logs")["limit_rows"], 20_000);
    assert!(part("settings")["bytes"].as_i64().unwrap() > 0);
    assert!(r.body["database_bytes"].as_i64().unwrap() > 0);
    assert!(r.body["total_bytes"].as_i64().unwrap() >= r.body["database_bytes"].as_i64().unwrap() + 10_000);
    assert!(r.body["when_disk_full"].as_str().unwrap().contains("disk low"));
}
