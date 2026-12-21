//! `/api/v1/ai`: a read-only view for AI agents, behind keys of its own.

use crate::common;

use axum::http::{Method, StatusCode};
use common::arr::ARR_KEY;
use common::*;
use predatarr::logs::{LogBuffer, LogEntry};
use serde_json::json;

async fn ai_key(app: &TestApp, cookie: &str) -> (i64, String) {
    let r = app.send(post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(cookie)).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
    let key = r.body["key"].as_str().unwrap().to_owned();
    assert!(key.starts_with("pdai_"), "{key}");
    (r.body["id"].as_i64().unwrap(), key)
}

fn bearer(path: &str, key: &str) -> Req {
    get(path).header("authorization", &format!("Bearer {key}"))
}

#[tokio::test]
async fn only_an_ai_key_opens_the_ai_api() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let (_, key) = ai_key(&app, &cookie).await;

    // No credentials, a session, a regular API key, and the proxy header: all refused.
    let regular = app.send(post("/api/v1/api-keys", json!({ "name": "script" })).cookie(&cookie)).await;
    let regular = regular.body["key"].as_str().unwrap().to_owned();
    for r in [
        get("/api/v1/ai/overview"),
        get("/api/v1/ai/overview").cookie(&cookie),
        get("/api/v1/ai/overview").header("x-api-key", &regular),
        get("/api/v1/ai/overview").header("authorization", &format!("Bearer {regular}")),
        get("/api/v1/ai/overview").header("authorization", &format!("Bearer pdai_1_{}", "0".repeat(64))),
        get("/api/v1/ai/overview").header("authorization", "Bearer nonsense"),
        get("/api/v1/ai/nothing-here"),
    ] {
        let resp = app.send(r).await;
        assert_eq!(resp.status, StatusCode::UNAUTHORIZED, "{}", resp.raw);
    }

    // Both ways to present the key work; unknown paths are 404 for a valid key.
    assert_eq!(app.send(bearer("/api/v1/ai/overview", &key)).await.status, StatusCode::OK);
    assert_eq!(app.send(get("/api/v1/ai/overview").header("x-api-key", &key)).await.status, StatusCode::OK);
    assert_eq!(app.send(bearer("/api/v1/ai/nothing-here", &key)).await.status, StatusCode::NOT_FOUND);

    // The key opens nothing outside /ai: not the regular API, not key management.
    for path in ["/api/v1/instances", "/api/v1/auth/me", "/api/v1/ai-keys", "/api/v1/backup/config", "/api/v1/logs"] {
        for r in [bearer(path, &key), get(path).header("x-api-key", &key)] {
            assert_eq!(app.send(r).await.status, StatusCode::UNAUTHORIZED, "{path}");
        }
    }
}

#[tokio::test]
async fn the_ai_api_never_changes_anything() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let (_, key) = ai_key(&app, &cookie).await;
    for method in [Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
        for path in ["/api/v1/ai/overview", "/api/v1/ai/instances", "/api/v1/ai/ai-keys", "/api/v1/ai/instances/1"] {
            let r = app.send(req(method.clone(), path).header("authorization", &format!("Bearer {key}"))).await;
            assert_eq!(r.status, StatusCode::METHOD_NOT_ALLOWED, "{method} {path}");
            // Without a key the answer is 401, not a hint that the route exists.
            let r = app.send(req(method.clone(), path)).await;
            assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{method} {path}");
        }
    }
    // Its own use leaves the audit log alone.
    let before = app.audit_actions().await;
    app.send(bearer("/api/v1/ai/overview", &key)).await;
    assert_eq!(app.audit_actions().await, before);
}

#[tokio::test]
async fn keys_are_created_listed_used_and_revoked_by_the_admin() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let (id, key) = ai_key(&app, &cookie).await;

    let list = app.send(get("/api/v1/ai-keys").cookie(&cookie)).await;
    assert_eq!(list.body[0]["name"], "debugger");
    assert!(list.body[0]["last_used_at"].is_null());
    assert!(!list.raw.contains(&key) && !list.raw.contains("key_sha256"));
    // AI keys and API keys are separate lists.
    assert_eq!(app.send(get("/api/v1/api-keys").cookie(&cookie)).await.body, json!([]));

    app.send(bearer("/api/v1/ai", &key)).await;
    let list = app.send(get("/api/v1/ai-keys").cookie(&cookie)).await;
    assert!(list.body[0]["last_used_at"].is_i64());

    for bad in [json!({ "name": "" }), json!({ "name": "x".repeat(65) }), json!({ "name": "a\nb" })] {
        assert_eq!(app.send(post("/api/v1/ai-keys", bad).cookie(&cookie)).await.status, StatusCode::BAD_REQUEST);
    }
    assert_eq!(app.send(get("/api/v1/ai-keys")).await.status, StatusCode::UNAUTHORIZED);

    let del = app.send(req(Method::DELETE, &format!("/api/v1/ai-keys/{id}")).cookie(&cookie)).await;
    assert_eq!(del.status, StatusCode::NO_CONTENT);
    assert_eq!(app.send(bearer("/api/v1/ai", &key)).await.status, StatusCode::UNAUTHORIZED);
    let del = app.send(req(Method::DELETE, &format!("/api/v1/ai-keys/{id}")).cookie(&cookie)).await;
    assert_eq!(del.status, StatusCode::NOT_FOUND);
    let actions = app.audit_actions().await;
    assert!(actions.contains(&"ai_key_created".to_owned()) && actions.contains(&"ai_key_revoked".to_owned()));
}

#[tokio::test]
async fn every_listed_endpoint_answers_and_no_secret_leaves() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let (_, key) = ai_key(&app, &cookie).await;
    let server = common::arr::radarr().await;
    let instance = common::arr::add_instance(&app.state, "radarr", &server.uri()).await;

    // An indexer with an API key and an outbound proxy, and an error text that carries both.
    let secret = "IndexerSecretKey0123456789abcdefXYZ";
    let proxy = app.add_proxy(&cookie, "out", "http://proxyuser:proxypass@proxy.example:3128").await;
    let created = app
        .send(
            post(
                "/api/v1/indexers",
                json!({
                    "name": "nzb", "protocol": "usenet", "base_url": "https://indexer.example",
                    "api_key": secret, "proxy_id": proxy,
                }),
            )
            .cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.raw);
    let leaky = format!("GET https://indexer.example/api?apikey={secret}&t=search failed");
    sqlx::query("UPDATE indexer SET last_error = ?, state = 'degraded', failures = 3")
        .bind(&leaky)
        .execute(&app.state.db)
        .await
        .unwrap();
    LogBuffer::global().push(LogEntry {
        seq: 0,
        ts: 1,
        level: "error".into(),
        target: "test".into(),
        message: format!("upstream said X-Api-Key: {secret} and apikey={ARR_KEY} and https://u:p@h/x"),
        fields: serde_json::Map::from_iter([("password".to_owned(), json!("hunter2"))]),
    });

    let index = app.send(bearer("/api/v1/ai", &key)).await;
    assert_eq!(index.status, StatusCode::OK);
    assert_eq!(index.body["read_only"], true);
    let endpoints = index.body["endpoints"].as_array().unwrap();
    assert!(endpoints.len() >= 50);
    // Live reads the mock *arr has no routes for, and endpoints that need a query parameter, a
    // Sonarr instance (instance 1 is a Radarr) or a proxy address (the sync preview).
    let live = ["/preflight", "/tags", "/delay", "/extra-files", "/webhook/preview", "/discovery/radarr/1/options"];
    let needs_more = [
        "/tvdb-suggestions",
        "/tmdb-suggestions",
        "/titles/match",
        "/discovery/sonarr/1/options",
        "/indexer-sync/preview",
        "/explain",
        "/items/loops",
    ];
    for e in endpoints {
        let path = e["path"].as_str().unwrap().replace("{id}", "1");
        let r = app.send(bearer(&path, &key)).await;
        // Missing records are 404.
        assert!(
            r.status == StatusCode::OK
                || r.status == StatusCode::NOT_FOUND
                || (r.status == StatusCode::BAD_GATEWAY && live.iter().any(|l| path.ends_with(l)))
                || (r.status == StatusCode::BAD_REQUEST && needs_more.iter().any(|l| path.ends_with(l))),
            "{path}: {} {}",
            r.status,
            r.raw
        );
        for secret in [secret, ARR_KEY, "hunter2", "proxypass", &key] {
            assert!(!r.raw.contains(secret), "{path} leaks {secret}: {}", r.raw);
        }
    }
    for path in [
        "/api/v1/ai/instances/1",
        "/api/v1/ai/indexers/1",
        "/api/v1/ai/targets",
        "/api/v1/ai/languages",
        "/api/v1/ai/titles/languages",
        "/api/v1/ai/library?media=movie&sort=-added&limit=5",
        "/api/v1/ai/library/facets",
        "/api/v1/ai/backup/schedule",
    ] {
        assert_eq!(app.send(bearer(path, &key)).await.status, StatusCode::OK, "{path}");
    }

    // The GUI's dry runs, for stored definitions; bad parameters are refused.
    let preview = app.send(bearer("/api/v1/ai/targets/1/preview?instance=1", &key)).await;
    assert_eq!(preview.status, StatusCode::OK, "{}", preview.raw);
    assert!(preview.body.is_object());
    for (path, status) in [
        ("/api/v1/ai/targets/99/preview", StatusCode::NOT_FOUND),
        ("/api/v1/ai/targets/1/preview?instance=99", StatusCode::NOT_FOUND),
        ("/api/v1/ai/targets/1/preview?instance=x", StatusCode::BAD_REQUEST),
        ("/api/v1/ai/targets/1/preview?other=1", StatusCode::BAD_REQUEST),
        ("/api/v1/ai/discovery/rules/1/preview", StatusCode::NOT_FOUND),
        ("/api/v1/ai/discovery/sonarr/1/options", StatusCode::BAD_REQUEST),
        ("/api/v1/ai/discovery/candidates/1/tvdb-suggestions?instance_id=1", StatusCode::NOT_FOUND),
        ("/api/v1/ai/discovery/candidates/1/tmdb-suggestions?instance_id=1", StatusCode::NOT_FOUND),
        ("/api/v1/ai/titles/match?instance=1&release=x", StatusCode::CONFLICT),
        ("/api/v1/ai/titles/match?instance=1", StatusCode::BAD_REQUEST),
        ("/api/v1/ai/library?media=book", StatusCode::BAD_REQUEST),
        ("/api/v1/ai/library?limit=0", StatusCode::BAD_REQUEST),
        ("/api/v1/ai/library/99", StatusCode::NOT_FOUND),
        ("/api/v1/ai/items/loops?instance=1&group=flux&limit=5", StatusCode::OK),
        ("/api/v1/ai/items/loops?instance=0", StatusCode::BAD_REQUEST),
        ("/api/v1/ai/items/loops?instance=1&limit=0", StatusCode::BAD_REQUEST),
        ("/api/v1/ai/items/loops?instance=1&group=%20", StatusCode::BAD_REQUEST),
        ("/api/v1/ai/items/loops?instance=1&other=1", StatusCode::BAD_REQUEST),
        ("/api/v1/ai/indexers/requests/decisions?instance=1&rule=imported_without_fix&limit=5", StatusCode::OK),
        ("/api/v1/ai/indexers/requests/decisions?instance=0", StatusCode::BAD_REQUEST),
        ("/api/v1/ai/indexers/requests/decisions?since=-1", StatusCode::BAD_REQUEST),
        ("/api/v1/ai/indexers/requests/decisions?rule=Not%20A%20Rule", StatusCode::BAD_REQUEST),
        ("/api/v1/ai/indexers/requests/decisions?limit=201", StatusCode::BAD_REQUEST),
        ("/api/v1/ai/indexers/requests/decisions?other=1", StatusCode::BAD_REQUEST),
    ] {
        let r = app.send(bearer(path, &key)).await;
        assert_eq!(r.status, status, "{path}: {}", r.raw);
    }

    // The release filter report, with what it cannot judge (engine), as the GUI shows it.
    let rf = app.send(bearer("/api/v1/ai/instances/1/release-filter?days=7", &key)).await;
    assert_eq!(rf.status, StatusCode::OK, "{}", rf.raw);
    assert_eq!(rf.body["instance_id"], 1);
    assert_eq!(rf.body["days"].as_array().unwrap().len(), 0);
    assert!(rf.body.get("engine").is_some());
    let bad = app.send(bearer("/api/v1/ai/instances/1/release-filter?days=0", &key)).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert_eq!(app.send(bearer("/api/v1/ai/instances/99/release-filter", &key)).await.status, StatusCode::NOT_FOUND);

    // The scrubbed text keeps what helps debugging.
    let ix = app.send(bearer("/api/v1/ai/indexers/1", &key)).await;
    assert_eq!(ix.body["api_key_set"], true);
    assert_eq!(ix.body["last_error"], "GET https://indexer.example/api?apikey=[redacted]&t=search failed");
    let logs = app.send(bearer("/api/v1/ai/logs?level=error&q=upstream%20said", &key)).await;
    let message = logs.body.as_array().unwrap().last().unwrap()["message"].as_str().unwrap().to_owned();
    assert_eq!(message, "upstream said X-Api-Key: [redacted] and apikey=[redacted] and https://[redacted]@h/x");
    // The search sees only what the answer shows: a guess at a redacted value finds nothing.
    let found = |q: String| {
        let app = &app;
        let key = &key;
        async move {
            let r = app.send(bearer(&format!("/api/v1/ai/logs?level=error&q={q}"), key)).await;
            r.body.as_array().unwrap().iter().any(|e| e["message"].as_str().unwrap().starts_with("upstream said"))
        }
    };
    assert!(found("apikey%3D%5Bredacted%5D".into()).await);
    assert!(!found(format!("apikey%3D{}", &ARR_KEY[..4])).await, "the *arr key can't be probed");
    assert!(!found(secret[..4].to_owned()).await, "nor the indexer key");
    assert!(!found("hunter".into()).await, "nor a scrubbed field");
    assert_eq!(app.send(bearer("/api/v1/ai/logs?level=loud", &key)).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(app.send(bearer("/api/v1/ai/logs?limit=0", &key)).await.status, StatusCode::BAD_REQUEST);

    let _ = instance;
}

#[tokio::test]
async fn overview_reports_problems_config_and_database() {
    let app = app_with_user(&[("PREDATARR_LOG", "debug")]).await;
    let cookie = app.login().await;
    let (_, key) = ai_key(&app, &cookie).await;
    let server = common::arr::radarr().await;
    let instance = common::arr::add_instance(&app.state, "radarr", &server.uri()).await;
    let o = app.send(bearer("/api/v1/ai/overview", &key)).await;
    assert_eq!(o.status, StatusCode::OK, "{}", o.raw);
    assert_eq!(o.body["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(o.body["config"]["log_filter"], "debug");
    assert_eq!(o.body["config"]["admin_password_set"], false);
    assert_eq!(o.body["instances"].as_array().unwrap().len(), 1);
    // Never synced: shows up as a problem pointing at the instance.
    let problems = o.body["problems"].as_array().unwrap();
    assert!(
        problems
            .iter()
            .any(|p| p["message"] == "Never synced." && p["see"] == format!("/api/v1/ai/instances/{instance}"))
    );
    assert!(!o.raw.contains("PREDATARR_SECRET_KEY") && !o.raw.contains("/unused"));

    let c = app.send(bearer("/api/v1/ai/config", &key)).await;
    assert_eq!(c.body["encryption_key_source"], "file");
    assert!(c.body.get("secret_key").is_none() && c.body.get("admin_password").is_none());

    let d = app.send(bearer("/api/v1/ai/database", &key)).await;
    assert_eq!(d.status, StatusCode::OK, "{}", d.raw);
    let tables = d.body["tables"].as_array().unwrap();
    assert!(tables.iter().any(|t| t["table"] == "ai_key" && t["rows"] == 1));
    let item = tables.iter().find(|t| t["table"] == "item").unwrap();
    assert!(item["bytes"].as_i64().unwrap() >= 4096 && item["index_bytes"].as_i64().unwrap() >= 4096, "{item}");
    assert_eq!(d.body["auto_vacuum"], "incremental");
    assert!(d.body["migrations"].as_array().unwrap().iter().all(|m| m["success"] == true));
    assert!(d.body["size_bytes"].as_i64().unwrap() > 0);
}

#[tokio::test]
async fn overview_reports_queue_discovery_and_title_source_problems() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let (_, key) = ai_key(&app, &cookie).await;
    let server = common::arr::radarr().await;
    let instance = common::arr::add_instance(&app.state, "radarr", &server.uri()).await;
    let db = &app.state.db;
    let now = predatarr::now();
    sqlx::query(
        "INSERT INTO queue_action (instance_id, group_key, queue_ids_json, title, action, reason, state, trigger,
                                   created_at, updated_at)
         VALUES (?, 'd:1', '[1]', 'Movie.2020', 'remove', 'failed', 'proposed', 'auto', ?, ?)",
    )
    .bind(instance)
    .bind(now)
    .bind(now)
    .execute(db)
    .await
    .unwrap();
    for (id, class, blocked) in
        [(1, "failed", None), (2, "import_wait", Some(now - 30 * 86_400)), (3, "import_wait", Some(now))]
    {
        sqlx::query(
            "INSERT INTO queue_seen (instance_id, queue_id, group_key, title, status, first_seen_at, last_seen_at,
                                     last_progress_at, class, blocked_since)
             VALUES (?, ?, 'g', 't', 'completed', ?, ?, ?, ?, ?)",
        )
        .bind(instance)
        .bind(id)
        .bind(now)
        .bind(now)
        .bind(now)
        .bind(class)
        .bind(blocked)
        .execute(db)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO discovery_run (started_at, finished_at, source, outcome, report_json) VALUES (?, ?, 'anilist', 'failed', ?)",
    )
    .bind(now - 60)
    .bind(now)
    .bind(json!({ "errors": ["anilist:rate_limited"] }).to_string())
    .execute(db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO title_source_state (source, last_pass_at, status, last_error) VALUES ('imdb', ?, 'error', 'http_503')")
        .bind(now)
        .execute(db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO backup_schedule (id, last_run_at, last_error) VALUES (1, ?, 'disk_full')
         ON CONFLICT (id) DO UPDATE SET last_run_at = excluded.last_run_at, last_error = excluded.last_error",
    )
    .bind(now)
    .execute(db)
    .await
    .unwrap();

    let o = app.send(bearer("/api/v1/ai/overview", &key)).await;
    assert_eq!(o.status, StatusCode::OK, "{}", o.raw);
    let messages: Vec<(String, String)> = o.body["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["message"].as_str().unwrap().to_owned(), p["see"].as_str().unwrap().to_owned()))
        .collect();
    let has = |m: &str, see: &str| messages.iter().any(|(a, b)| a == m && b == see);
    let queue = format!("/api/v1/ai/queue/entries?instance={instance}&class=failed,import_wait");
    assert!(has("Downloads: 1 failed, 1 waiting for an import too long.", &queue), "{messages:?}");
    // The link lists the downloads the problem counts.
    let entries = app.send(bearer(&queue, &key)).await;
    assert_eq!(entries.status, StatusCode::OK, "{}", entries.raw);
    let ids: Vec<i64> = entries.body.as_array().unwrap().iter().map(|e| e["queue_id"].as_i64().unwrap()).collect();
    assert_eq!(ids, [1, 2, 3], "{}", entries.raw);
    let actions = format!("/api/v1/ai/queue/actions?instance={instance}&state=proposed");
    assert!(has("1 queue action(s) wait for approval.", &actions), "{messages:?}");
    let enabled = app.state.discover.settings().await.unwrap().discovery_enabled;
    assert_eq!(
        has("The last run failed: anilist:rate_limited", "/api/v1/ai/discovery/status"),
        enabled,
        "{messages:?}"
    );
    assert!(has("The last pass failed: http_503", "/api/v1/ai/titles/sources"), "{messages:?}");
    assert!(
        has("The last database snapshot failed: disk_full (details are in the log).", "/api/v1/ai/backup/schedule"),
        "{messages:?}"
    );
    let schedule = app.send(bearer("/api/v1/ai/backup/schedule", &key)).await;
    assert_eq!(schedule.body["last_error"], "disk_full", "{}", schedule.raw);

    // The schema document an AI key can read.
    let doc = app.send(bearer("/api/v1/ai/openapi.json", &key)).await;
    assert_eq!(doc.status, StatusCode::OK);
    assert!(doc.body["paths"]["/api/v1/queue/entries"].is_object());
}

#[tokio::test]
async fn the_log_summary_leaves_out_the_slow_statements_of_this_apis_own_queries() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let (_, key) = ai_key(&app, &cookie).await;
    let slow = |ts: i64, path: &str| LogEntry {
        seq: 0,
        ts,
        level: "warn".into(),
        target: "sqlx::query".into(),
        message: "slow statement: ownslowmarker".into(),
        fields: serde_json::Map::from_iter([("path".to_owned(), json!(path))]),
    };
    let rows = vec![
        slow(1_800_100_000_001, "/api/v1/ai/database"),
        slow(1_800_100_000_002, "/api/v1/ai/database"),
        slow(1_800_100_000_003, "/api/v1/items"),
    ];
    predatarr::db::logs::insert_batch(&app.state.db, &rows).await.unwrap();
    for e in &rows {
        LogBuffer::global().push(e.clone());
    }
    for source in ["memory", "stored"] {
        let base = format!("/api/v1/ai/logs/summary?source={source}&q=ownslowmarker");
        let r = app.send(bearer(&base, &key)).await;
        assert_eq!(r.status, StatusCode::OK, "{source}: {}", r.raw);
        assert_eq!(
            (r.body["entries"].as_u64(), r.body["own_slow_statements_skipped"].as_u64()),
            (Some(1), Some(2)),
            "{source}: {}",
            r.raw
        );
        assert_eq!(r.body["kinds"][0]["last_fields"]["path"], "/api/v1/items", "{source}: {}", r.raw);
        let r = app.send(bearer(&format!("{base}&include_own_slow=true"), &key)).await;
        assert_eq!(
            (r.body["entries"].as_u64(), r.body["own_slow_statements_skipped"].as_u64()),
            (Some(3), Some(0)),
            "{source}: {}",
            r.raw
        );
    }
}

#[tokio::test]
async fn the_log_summary_folds_kinds_scrubbed_from_memory_and_storage() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let (_, key) = ai_key(&app, &cookie).await;
    let at = |ts: i64, message: &str, code: &str| LogEntry {
        seq: 0,
        ts,
        level: "warn".into(),
        target: "summary_marker::net".into(),
        message: message.into(),
        fields: serde_json::Map::from_iter([
            ("code".to_owned(), json!(code)),
            ("url".to_owned(), json!(format!("https://h/api?apikey={ARR_KEY}"))),
        ]),
    };
    let hour = 1_800_000_000_000;
    let rows = vec![
        at(hour + 1, "request failed", "unreachable"),
        at(hour + 2, "request failed", "unreachable"),
        at(hour + 3_600_000, "request failed", "rate_limited"),
        at(hour + 3_600_001, "request failed", "unreachable"),
    ];
    predatarr::db::logs::insert_batch(&app.state.db, &rows).await.unwrap();
    for e in &rows {
        LogBuffer::global().push(e.clone());
    }
    for source in ["memory", "stored"] {
        let r = app.send(bearer(&format!("/api/v1/ai/logs/summary?source={source}&target=summary_marker"), &key)).await;
        assert_eq!(r.status, StatusCode::OK, "{source}: {}", r.raw);
        assert!(!r.raw.contains(ARR_KEY), "{source} leaks the key: {}", r.raw);
        assert_eq!((r.body["entries"].as_u64(), r.body["kinds_total"].as_u64()), (Some(4), Some(2)), "{}", r.raw);
        let kinds: Vec<_> = r.body["kinds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| {
                (k["code"].as_str().unwrap().to_owned(), k["count"].as_u64().unwrap(), k["first_ts"].as_i64().unwrap())
            })
            .collect();
        assert_eq!(kinds, [("unreachable".to_owned(), 3, hour + 1), ("rate_limited".to_owned(), 1, hour + 3_600_000)]);
        assert_eq!(r.body["kinds"][0]["last_ts"], hour + 3_600_001);
        assert_eq!(r.body["kinds"][0]["last_fields"]["url"], "https://h/api?apikey=[redacted]");
        assert_eq!(
            r.body["per_hour"],
            json!([{ "hour": 1_800_000_000, "count": 2 }, { "hour": 1_800_003_600, "count": 2 }])
        );
        // A time window and a limit on the kinds.
        let r = app
            .send(bearer(
                &format!("/api/v1/ai/logs/summary?source={source}&target=summary_marker&since=1800003600&limit=1"),
                &key,
            ))
            .await;
        assert_eq!((r.body["entries"].as_u64(), r.body["kinds_total"].as_u64()), (Some(2), Some(2)), "{}", r.raw);
        assert_eq!(r.body["kinds"].as_array().unwrap().len(), 1);
    }
    for bad in [
        "source=disk",
        "level=loud",
        "source=stored&level=info",
        "limit=0",
        "limit=201",
        "since=10&until=5",
        "target=a%20b",
        "other=1",
    ] {
        let r = app.send(bearer(&format!("/api/v1/ai/logs/summary?{bad}"), &key)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
}
