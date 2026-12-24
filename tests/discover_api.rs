//! The `/api/v1/discovery` API: rules validated against the live Sonarr,
//! both user flows (auto-add and pick-from-the-list), actions, previews,
//! listing, the cover proxy and input limits.

use crate::common;

use axum::http::{Method, StatusCode};
use common::arr::ARR_KEY;
use common::discover::{self as d, media, series, with_prequel};
use common::*;
use serde_json::{Value, json};

struct Ctx {
    app: TestApp,
    cookie: String,
    sources: d::SharedSources,
    sonarr: d::SharedSonarr,
    instance: i64,
    _servers: (wiremock::MockServer, wiremock::MockServer),
}

impl Ctx {
    async fn new() -> Self {
        let app = app_with_user(&[]).await;
        let cookie = app.login().await;
        let (src, sources) = d::sources(&app.state).await;
        let (son, sonarr) = d::sonarr().await;
        let instance = arr::add_instance(&app.state, "sonarr", &son.uri()).await;
        Self { app, cookie, sources, sonarr, instance, _servers: (src, son) }
    }

    async fn get(&self, path: &str) -> Resp {
        let r = self.app.send(get(path).cookie(&self.cookie)).await;
        assert!(!r.raw.contains(ARR_KEY), "the Sonarr API key leaked from {path}");
        r
    }

    async fn send(&self, method: Method, path: &str, body: Value) -> Resp {
        let r = self.app.send(req(method, path).body(body.to_string()).cookie(&self.cookie)).await;
        assert!(!r.raw.contains(ARR_KEY), "the Sonarr API key leaked from {path}");
        r
    }

    async fn post(&self, path: &str, body: Value) -> Resp {
        self.send(Method::POST, path, body).await
    }

    fn rule(&self, action: &str) -> Value {
        json!({ "position": 0, "definition": d::spec_rule(self.instance, action) })
    }

    async fn run(&self) {
        self.app.state.discover.run_once().await.unwrap();
    }

    async fn state_of(&self, id: i64) -> String {
        let r = self.get(&format!("/api/v1/discovery/candidates/{id}")).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        r.body["decision"]["state"].as_str().unwrap_or("").to_owned()
    }

    fn seed(&self) {
        let mut s = self.sources.lock().unwrap();
        let mut late = media(3002, "Later Show");
        late["startDate"] = json!({ "year": 2027, "month": 3, "day": 5 });
        let mut niche = media(3003, "Niche Show");
        niche["popularity"] = json!(12);
        s.pages =
            vec![vec![media(3001, "Alpha Show"), late, niche, with_prequel(media(3004, "Alpha Show Season 2"), 3001)]];
        s.map(3001, Some(430001), Some(1));
        s.map(3002, Some(430002), Some(1));
        s.map(3003, Some(430003), Some(1));
        s.map(3004, Some(430001), Some(2));
        let mut son = self.sonarr.lock().unwrap();
        son.known.insert(430001, ("Alpha Show".into(), vec![1]));
        son.known.insert(430002, ("Later Show".into(), vec![1]));
    }
}

#[tokio::test]
async fn rules_are_validated_against_the_live_sonarr() {
    let c = Ctx::new().await;
    let r = c.post("/api/v1/discovery/rules", c.rule("propose")).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
    let id = r.body["id"].as_i64().unwrap();
    assert_eq!(r.body["definition"]["action"], "propose");

    let r = c.post("/api/v1/discovery/rules", c.rule("propose")).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "name_taken"));

    let mut bad_root = c.rule("add");
    bad_root["definition"]["name"] = json!("Elsewhere");
    bad_root["definition"]["sonarr"]["root_folder"] = json!("/not/there");
    let r = c.post("/api/v1/discovery/rules", bad_root).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.raw);

    let mut bad_profile = c.rule("add");
    bad_profile["definition"]["name"] = json!("Profile");
    bad_profile["definition"]["sonarr"]["quality_profile_id"] = json!(99);
    assert_eq!(c.post("/api/v1/discovery/rules", bad_profile).await.status, StatusCode::BAD_REQUEST);

    let radarr = arr::add_instance(&c.app.state, "radarr", "http://127.0.0.1:9").await;
    let mut wrong_kind = c.rule("add");
    wrong_kind["definition"]["name"] = json!("Radarr");
    wrong_kind["definition"]["sonarr"]["instance_id"] = json!(radarr);
    assert_eq!(c.post("/api/v1/discovery/rules", wrong_kind).await.status, StatusCode::BAD_REQUEST);

    let mut unknown_field = c.rule("add");
    unknown_field["definition"]["match"]["evil"] = json!(true);
    assert_eq!(c.post("/api/v1/discovery/rules", unknown_field).await.status, StatusCode::BAD_REQUEST);

    let mut update = c.rule("add");
    update["position"] = json!(3);
    let r = c.send(Method::PUT, &format!("/api/v1/discovery/rules/{id}"), update).await;
    assert_eq!((r.status, r.body["position"].as_i64()), (StatusCode::OK, Some(3)), "{}", r.raw);
    assert_eq!(c.get("/api/v1/discovery/rules").await.body.as_array().unwrap().len(), 1);
    let r = c.app.send(req(Method::DELETE, &format!("/api/v1/discovery/rules/{id}")).cookie(&c.cookie)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let actions = c.app.audit_actions().await;
    for a in ["discovery_rule_created", "discovery_rule_updated", "discovery_rule_deleted"] {
        assert!(actions.contains(&a.to_owned()), "{a}: {actions:?}");
    }

    let r = c.get("/api/v1/discovery/sonarr/1/options").await;
    assert_eq!(r.body["root_folders"], json!(["/tv/anime", "/tv"]));
    assert_eq!(r.body["quality_profiles"][0], json!({ "id": 4, "name": "HD-1080p" }));

    // The editor's next look is answered from what the instance said last, however slow its root
    // folder list is; saving a rule still asks the instance itself.
    c.sonarr.lock().unwrap().options_delay = std::time::Duration::from_millis(1500);
    let asked = std::time::Instant::now();
    let again = c.get("/api/v1/discovery/sonarr/1/options").await;
    assert_eq!(again.body, r.body, "{}", again.raw);
    assert!(asked.elapsed() < std::time::Duration::from_millis(1000), "{:?}", asked.elapsed());
    let saving = std::time::Instant::now();
    let saved = c.post("/api/v1/discovery/rules", c.rule("propose")).await;
    assert_eq!(saved.status, StatusCode::CREATED, "{}", saved.raw);
    assert!(saving.elapsed() >= std::time::Duration::from_millis(1500), "a save checks the live instance");
}

/// The cap holds for two rules saved at once: each waits on Sonarr between the check and the write.
#[tokio::test]
async fn two_rules_saved_at_once_cannot_pass_the_cap() {
    let c = Ctx::new().await;
    for n in 0..31 {
        let mut def = d::spec_rule(c.instance, "propose");
        def["name"] = json!(format!("Stored {n}"));
        d::add_rule(&c.app.state, n, def).await;
    }
    let named = |name: &str| {
        let mut r = c.rule("propose");
        r["definition"]["name"] = json!(name);
        r
    };
    let (a, b) = tokio::join!(
        c.post("/api/v1/discovery/rules", named("Racing A")),
        c.post("/api/v1/discovery/rules", named("Racing B"))
    );
    let mut statuses = [a.status, b.status];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::CREATED, StatusCode::BAD_REQUEST], "{} / {}", a.raw, b.raw);
    assert_eq!(predatarr::db::discover::count_rules(&c.app.state.db).await.unwrap(), 32);
}

/// A rule deleted while its change waits on Sonarr's check: the change answers 404 and is not
/// audited as an update of a rule that no longer exists.
#[tokio::test]
async fn a_change_to_a_rule_deleted_meanwhile_is_not_found() {
    let c = Ctx::new().await;
    let id = d::add_rule(&c.app.state, 0, d::spec_rule(c.instance, "propose")).await;
    c.sonarr.lock().unwrap().options_delay = std::time::Duration::from_millis(1500);
    let path = format!("/api/v1/discovery/rules/{id}");
    let delete = async {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        c.app.send(req(Method::DELETE, &path).cookie(&c.cookie)).await
    };
    let (put, del) = tokio::join!(c.send(Method::PUT, &path, c.rule("add")), delete);
    assert_eq!(del.status, StatusCode::NO_CONTENT, "{}", del.raw);
    assert_eq!(put.status, StatusCode::NOT_FOUND, "{}", put.raw);
    let actions = c.app.audit_actions().await;
    assert!(!actions.contains(&"discovery_rule_updated".to_owned()), "{actions:?}");
}

#[tokio::test]
async fn propose_flow_user_picks_what_to_add() {
    let c = Ctx::new().await;
    c.seed();
    assert_eq!(c.post("/api/v1/discovery/rules", c.rule("propose")).await.status, StatusCode::CREATED);
    c.run().await;

    let r = c.get("/api/v1/discovery/candidates?state=proposed").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let ids: Vec<i64> = r.body["items"].as_array().unwrap().iter().map(|i| i["anilist_id"].as_i64().unwrap()).collect();
    assert_eq!(ids, [3001, 3002], "ordered by start date");
    let first = &r.body["items"][0];
    assert_eq!(first["decision"]["plan"], json!({ "kind": "add_series", "tvdb_id": 430001 }));
    assert_eq!(first["mapping"]["confidence"], "confirmed");
    assert_eq!(first["has_cover"], true);
    assert!(c.sonarr.lock().unwrap().posts.is_empty(), "nothing is added before the user picks");

    // The user picks one and rejects the other.
    let r = c.post("/api/v1/discovery/actions", json!({ "action": "approve", "ids": [3001, 3003] })).await;
    assert_eq!(r.body, json!({ "affected": [3001], "skipped": [3003] }), "{}", r.raw);
    c.app.state.discover.act().await.unwrap();
    assert_eq!(c.state_of(3001).await, "added");
    assert_eq!(c.sonarr.lock().unwrap().posts.len(), 1);
    let r = c.post("/api/v1/discovery/actions", json!({ "action": "reject", "ids": [3002] })).await;
    assert_eq!(r.body["affected"], json!([3002]));
    c.run().await;
    assert_eq!(c.state_of(3002).await, "rejected");
    // The sequel's franchise is now in the library: proposed as a season.
    // The sequel's franchise is now in the library, added with
    // monitorNewItems=all: Sonarr picks season 2 up by itself.
    let r = c.get("/api/v1/discovery/candidates/3004").await;
    assert_eq!(r.body["decision"]["state"], "skipped", "{}", r.raw);
    assert_eq!(r.body["decision"]["reason"], "already_monitored");
    assert_eq!(r.body["trace"][0]["result"], "match");

    // Reset brings a rejected show back.
    let r = c.post("/api/v1/discovery/actions", json!({ "action": "reset", "ids": [3002] })).await;
    assert_eq!(r.body["affected"], json!([3002]));
    c.app.state.discover.reevaluate().await.unwrap();
    assert_eq!(c.state_of(3002).await, "proposed");
    let actions = c.app.audit_actions().await;
    for a in ["discovery_approved", "discovery_rejected", "discovery_reset", "discovery_series_added"] {
        assert!(actions.contains(&a.to_owned()), "{a}: {actions:?}");
    }
}

#[tokio::test]
async fn auto_flow_adds_without_a_human() {
    let c = Ctx::new().await;
    c.seed();
    assert_eq!(c.post("/api/v1/discovery/rules", c.rule("add")).await.status, StatusCode::CREATED);
    c.run().await;
    assert_eq!(c.state_of(3001).await, "added");
    assert_eq!(c.state_of(3002).await, "added");
    assert_eq!(c.state_of(3003).await, "filtered_out");
    let r = c.get("/api/v1/discovery/status").await;
    assert_eq!(r.body["writes_last_24h"], 2, "{}", r.raw);
    assert_eq!(r.body["last_run"]["outcome"], "ok");
    assert_eq!(r.body["counts"]["added"], 2);
    assert_eq!(r.body["lists"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn manual_mapping_resolves_conflicts() {
    let c = Ctx::new().await;
    {
        let mut s = c.sources.lock().unwrap();
        s.pages = vec![vec![media(3010, "Conflicted")]];
        s.map(3010, Some(1), None);
        s.kometa = json!({ "x": { "anilist_id": 3010, "tvdb_id": 2 } });
        c.sonarr.lock().unwrap().known.insert(430010, ("Conflicted".into(), vec![1]));
    }
    c.post("/api/v1/discovery/rules", c.rule("propose")).await;
    c.run().await;
    let r = c.get("/api/v1/discovery/candidates/3010").await;
    assert_eq!(
        (r.body["decision"]["reason"].as_str(), r.body["mapping"]["confidence"].as_str()),
        (Some("conflict"), Some("conflict"))
    );
    assert!(r.body["evidence"]["arm"].is_object() && r.body["evidence"]["kometa"].is_object());
    // A conflict has no plan, so it can't be approved yet.
    let r = c.post("/api/v1/discovery/actions", json!({ "action": "approve", "ids": [3010] })).await;
    assert_eq!(r.body["skipped"], json!([3010]));

    let r = c.get("/api/v1/discovery/candidates/3010/tvdb-suggestions?instance_id=1").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body[0]["tvdb_id"], 430010);
    let r = c.get("/api/v1/discovery/candidates/3010/tvdb-suggestions?instance_id=1").await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS, "one lookup per second");

    let r = c
        .post(
            "/api/v1/discovery/actions",
            json!({ "action": "map", "ids": [3010], "tvdb_id": 430010, "tvdb_season": 1 }),
        )
        .await;
    assert_eq!(r.body["affected"], json!([3010]), "{}", r.raw);
    c.app.state.discover.reevaluate().await.unwrap();
    let r = c.get("/api/v1/discovery/candidates/3010").await;
    assert_eq!(
        r.body["mapping"],
        json!({ "tvdb_id": 430010, "season": 1, "tmdb_id": null, "via": "manual", "confidence": "confirmed" })
    );
    assert_eq!(r.body["decision"]["state"], "proposed");
    let r = c.post("/api/v1/discovery/actions", json!({ "action": "approve", "ids": [3010] })).await;
    assert_eq!(r.body["affected"], json!([3010]));
    c.app.state.discover.act().await.unwrap();
    assert_eq!(c.state_of(3010).await, "added");

    // Added, it is never planned again: a new mapping is refused, not stored as if it mattered.
    let r = c.post("/api/v1/discovery/actions", json!({ "action": "map", "ids": [3010], "tvdb_id": 430099 })).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "already_added"), "{}", r.raw);
    let r = c.get("/api/v1/discovery/candidates/3010").await;
    assert_eq!(r.body["mapping"]["tvdb_id"], 430010, "the mapping it was added with stays");
}

#[tokio::test]
async fn preview_listing_and_settings() {
    let c = Ctx::new().await;
    c.seed();
    c.post("/api/v1/discovery/rules", c.rule("propose")).await;
    c.run().await;

    let mut def = d::spec_rule(c.instance, "propose");
    def["match"]["min_popularity"] = json!(0);
    let r = c.post("/api/v1/discovery/rules/preview", json!({ "definition": def })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["candidates"], 4);
    assert_eq!(r.body["library_known"], true);
    assert_eq!(
        r.body["counts"],
        json!([{ "key": "match", "count": 3 }, { "key": "sequel_not_in_library", "count": 1 }])
    );

    // Search, format, keyset paging.
    let r = c.get("/api/v1/discovery/candidates?q=alpha").await;
    assert_eq!(r.body["items"].as_array().unwrap().len(), 2);
    let r = c.get("/api/v1/discovery/candidates?q=%25").await;
    assert_eq!(r.body["items"].as_array().unwrap().len(), 0, "LIKE wildcards are literal");
    let r = c.get("/api/v1/discovery/candidates?limit=2").await;
    let cursor = r.body["next_cursor"].as_str().unwrap().to_owned();
    let r2 = c.get(&format!("/api/v1/discovery/candidates?limit=2&cursor={cursor}")).await;
    assert_eq!(r2.body["items"].as_array().unwrap().len(), 2);
    assert!(r2.body["next_cursor"].is_null());
    let r = c.get("/api/v1/discovery/candidates?from=20270300&to=20270399").await;
    assert_eq!(r.body["items"][0]["anilist_id"], 3002);

    for bad in ["?limit=0", "?limit=501", "?state=bogus", "?format=BOOK", "?cursor=abc", "?from=-1"] {
        let r = c.get(&format!("/api/v1/discovery/candidates{bad}")).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let long = "a".repeat(201);
    assert_eq!(c.get(&format!("/api/v1/discovery/candidates?q={long}")).await.status, StatusCode::BAD_REQUEST);
    // A control character is refused with a message that says so, not one about the length.
    let r = c.get("/api/v1/discovery/candidates?q=a%01b").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.body["error"]["message"], "q must be at most 200 characters without control characters.");

    let r = c
        .send(Method::PATCH, "/api/v1/discovery/settings", json!({ "discovery_enabled": true, "seasons_ahead": 2 }))
        .await;
    assert_eq!((r.status, r.body["seasons_ahead"].as_u64()), (StatusCode::OK, Some(2)), "{}", r.raw);
    assert_eq!(c.get("/api/v1/discovery/settings").await.body["discovery_enabled"], true);
    let r = c.send(Method::PATCH, "/api/v1/discovery/settings", json!({ "anilist_rpm": 90 })).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = c.get("/api/v1/discovery/status").await;
    assert!(r.body["next_run_at"].is_i64(), "{}", r.raw);
}

/// The page saves a number on blur and a checkbox on click, so two PATCHes of different fields
/// can be in flight at once: neither may undo the other.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_settings_patches_keep_both_changes() {
    let c = Ctx::new().await;
    for round in 0..20u64 {
        let pages = 1 + round % 50;
        let ahead = round % 5;
        let (a, b) = tokio::join!(
            c.send(Method::PATCH, "/api/v1/discovery/settings", json!({ "max_pages": pages })),
            c.send(Method::PATCH, "/api/v1/discovery/settings", json!({ "seasons_ahead": ahead })),
        );
        assert_eq!((a.status, b.status), (StatusCode::OK, StatusCode::OK), "{} {}", a.raw, b.raw);
        let s = c.get("/api/v1/discovery/settings").await.body;
        assert_eq!(
            (s["max_pages"].as_u64(), s["seasons_ahead"].as_u64()),
            (Some(pages), Some(ahead)),
            "round {round}: {s}"
        );
    }
}

#[tokio::test]
async fn actions_are_bounded() {
    let c = Ctx::new().await;
    for body in [
        json!({ "action": "approve", "ids": [] }),
        json!({ "action": "approve", "ids": (1..=201).collect::<Vec<i64>>() }),
        json!({ "action": "approve", "ids": [0] }),
        json!({ "action": "approve", "ids": [1], "tvdb_id": 5 }),
        json!({ "action": "map", "ids": [1, 2], "tvdb_id": 5 }),
        json!({ "action": "map", "ids": [1], "tvdb_id": 0 }),
        json!({ "action": "map", "ids": [1], "tvdb_id": 5, "tvdb_season": 1001 }),
        json!({ "action": "delete", "ids": [1] }),
        json!({ "action": "approve", "ids": [1], "extra": 1 }),
    ] {
        let r = c.post("/api/v1/discovery/actions", body.clone()).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{body}: {}", r.raw);
    }
    let r = c.post("/api/v1/discovery/actions", json!({ "action": "map", "ids": [999], "tvdb_id": 5 })).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn cover_proxy_only_fetches_allowlisted_hosts() {
    let c = Ctx::new().await;
    let mut evil = media(3020, "Evil Cover");
    evil["coverImage"]["large"] = json!("https://169.254.169.254/latest/meta-data/x.jpg");
    c.sources.lock().unwrap().pages = vec![vec![evil]];
    c.post("/api/v1/discovery/rules", c.rule("propose")).await;
    c.run().await;
    let r = c.get("/api/v1/discovery/candidates/3020").await;
    assert_eq!(r.body["has_cover"], false);
    let r = c.get("/api/v1/discovery/candidates/3020/cover").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(c.get("/api/v1/discovery/candidates/0/cover").await.status, StatusCode::NOT_FOUND);
    assert_eq!(c.get("/api/v1/discovery/candidates/77/cover").await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn run_now_is_accepted_and_audited() {
    let c = Ctx::new().await;
    let r = c.post("/api/v1/discovery/run", json!({})).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.raw);
    assert!(c.app.audit_actions().await.contains(&"discovery_run_requested".to_owned()));
    // The triggered run finishes; a second explicit run serializes behind it.
    c.app.state.discover.run_once().await.unwrap();
}

#[tokio::test]
async fn library_series_seasons_are_listed_with_their_plan() {
    let c = Ctx::new().await;
    {
        let mut s = c.sources.lock().unwrap();
        s.pages = vec![vec![with_prequel(media(3030, "Frieren S3"), 3029)]];
        s.map(3030, Some(424536), Some(3));
    }
    c.sonarr.lock().unwrap().series.push(series(7, 424536, true, "anime", &[(1, true), (2, true), (3, false)]));
    c.post("/api/v1/discovery/rules", c.rule("propose")).await;
    c.run().await;
    let r = c.get("/api/v1/discovery/candidates/3030").await;
    assert_eq!(
        r.body["decision"]["plan"],
        json!({ "kind": "monitor_season", "series_id": 7, "tvdb_id": 424536, "season": 3 })
    );
    assert_eq!(r.body["is_sequel"], true);
}

#[tokio::test]
async fn discovery_changes_are_pushed_over_sse() {
    use http_body_util::BodyExt;
    let c = Ctx::new().await;
    let mut events = c.app.state.discover.events.subscribe();
    c.run().await;
    let phases: Vec<&str> = std::iter::from_fn(|| events.try_recv().ok()).map(|e| e.phase).collect();
    assert_eq!(phases.first(), Some(&"run_started"));
    assert!(phases.contains(&"run_finished"), "{phases:?}");

    let resp = tower::ServiceExt::oneshot(
        c.app.router.clone(),
        axum::http::Request::builder()
            .uri("/api/v1/events")
            .header("host", HOST)
            .header("cookie", &c.cookie)
            .extension(axum::extract::ConnectInfo(PEER.parse::<std::net::SocketAddr>().unwrap()))
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let mut body = resp.into_body();
    // An approval through the API is announced to every open GUI.
    c.post("/api/v1/discovery/actions", json!({ "action": "reject", "ids": [1] })).await;
    c.app.state.discover.emit("decisions", None);
    let text = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        let mut seen = String::new();
        while let Some(frame) = body.frame().await {
            if let Ok(data) = frame.unwrap().into_data() {
                seen.push_str(&String::from_utf8_lossy(&data));
                if seen.contains("discovery.updated") {
                    return seen;
                }
            }
        }
        seen
    })
    .await
    .expect("an event within 5 s");
    assert!(text.contains("event: discovery.updated"), "{text}");
    assert!(text.contains(r#"data: {"phase":"decisions"}"#), "{text}");
}

#[tokio::test]
async fn source_health_survives_a_restart() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let db = &app.state.db;
    // What a run and a list refresh left behind before the restart.
    sqlx::query(
        "INSERT INTO discovery_run (started_at, finished_at, source, outcome, report_json) VALUES (100, 160, 'anilist', 'partial', ?)",
    )
    .bind(json!({ "source": "anilist", "outcome": "partial", "errors": ["tvmaze:timeout", "kitsu:timeout", "sonarr:auth"] }).to_string())
    .execute(db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO id_list (name, sha256, entries, fetched_at, changed_at) VALUES ('fribb', 'x', 1, 90, 90)")
        .execute(db)
        .await
        .unwrap();
    let before = app.send(get("/api/v1/discovery/status").cookie(&cookie)).await;
    assert_eq!(before.body["sources"]["anilist"]["last_ok_at"], Value::Null, "{}", before.raw);

    app.state.discover.seed_health().await;
    let s = app.send(get("/api/v1/discovery/status").cookie(&cookie)).await.body["sources"].clone();
    assert_eq!(s["anilist"]["last_ok_at"], 160);
    assert_eq!(s["fribb"]["last_ok_at"], 90);
    assert_eq!(
        (s["tvmaze"]["last_error"].clone(), s["tvmaze"]["last_error_at"].clone()),
        (json!("timeout"), json!(160))
    );
    // An error of something that is not a source (or no longer one) is not pinned on one.
    assert_eq!(s["kometa"]["last_error"], Value::Null, "{s}");
}

#[tokio::test]
async fn movie_rules_point_at_radarr_and_films_map_to_tmdb() {
    let c = Ctx::new().await;
    let (radarr_server, radarr) = d::radarr().await;
    let radarr_id = arr::add_instance(&c.app.state, "radarr", &radarr_server.uri()).await;
    let rule = |name: &str, edit: &dyn Fn(&mut Value)| {
        let mut def = d::movie_rule(radarr_id, "propose");
        def["name"] = json!(name);
        edit(&mut def);
        json!({ "position": 1, "definition": def })
    };

    // Validated against the live Radarr, and only for films.
    let r = c.post("/api/v1/discovery/rules", rule("Films", &|_| {})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
    assert_eq!(r.body["definition"]["radarr"]["minimum_availability"], "released");
    assert!(r.body["definition"].get("sonarr").is_none());
    type Edit = Box<dyn Fn(&mut Value)>;
    let bad: Vec<(&str, Edit)> = vec![
        ("Root", Box::new(|v| v["radarr"]["root_folder"] = json!("/tv/anime"))),
        ("Profile", Box::new(|v| v["radarr"]["quality_profile_id"] = json!(1))),
        ("Shows", Box::new(|v| v["match"]["formats"] = json!(["TV"]))),
        (
            "Both",
            Box::new(|v| {
                v["sonarr"] = json!({ "instance_id": 1, "root_folder": "/tv/anime", "quality_profile_id": 4 })
            }),
        ),
    ];
    for (name, edit) in bad {
        let r = c.post("/api/v1/discovery/rules", rule(name, &*edit)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{name}: {}", r.raw);
    }
    // A movie rule on the Sonarr instance, and a show rule on the Radarr one, are refused.
    let r = c.post("/api/v1/discovery/rules", rule("Sonarr", &|v| v["radarr"]["instance_id"] = json!(1))).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.raw);
    let mut show = c.rule("propose");
    show["definition"]["sonarr"]["instance_id"] = json!(radarr_id);
    assert_eq!(c.post("/api/v1/discovery/rules", show).await.status, StatusCode::BAD_REQUEST);

    let r = c.get(&format!("/api/v1/discovery/radarr/{radarr_id}/options")).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["root_folders"], json!(["/movies/anime"]));
    assert_eq!(c.get("/api/v1/discovery/radarr/1/options").await.status, StatusCode::BAD_REQUEST);

    // A fresh film nobody maps yet: the user picks its TMDB entry.
    {
        let mut s = c.sources.lock().unwrap();
        s.pages = vec![vec![d::film(3020, "Fresh Film"), media(3021, "A Show")]];
        s.map_movie(3020, None);
        radarr.lock().unwrap().known.insert(940001, "Fresh Film".into());
    }
    c.run().await;
    let r = c.get("/api/v1/discovery/candidates/3020").await;
    assert_eq!((r.body["format"].as_str(), r.body["decision"]["state"].as_str()), (Some("MOVIE"), Some("unmapped")));
    let r = c.get(&format!("/api/v1/discovery/candidates/3020/tmdb-suggestions?instance_id={radarr_id}")).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body, json!([{ "tmdb_id": 940001, "title": "Fresh Film", "year": 2027, "in_library": false }]));
    let r = c.get("/api/v1/discovery/candidates/3020/tmdb-suggestions?instance_id=1").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "a Sonarr can't suggest films");

    for bad in [
        json!({ "action": "map", "ids": [3020], "tvdb_id": 5 }),
        json!({ "action": "map", "ids": [3020], "tmdb_id": 0 }),
        json!({ "action": "map", "ids": [3021], "tmdb_id": 5 }),
        json!({ "action": "approve", "ids": [3020], "tmdb_id": 5 }),
    ] {
        let r = c.post("/api/v1/discovery/actions", bad.clone()).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
    let r = c.post("/api/v1/discovery/actions", json!({ "action": "map", "ids": [3020], "tmdb_id": 940001 })).await;
    assert_eq!(r.body["affected"], json!([3020]), "{}", r.raw);
    c.app.state.discover.reevaluate().await.unwrap();
    let r = c.get("/api/v1/discovery/candidates/3020").await;
    assert_eq!(
        r.body["mapping"],
        json!({ "tvdb_id": null, "season": null, "tmdb_id": 940001, "via": "manual", "confidence": "confirmed" })
    );
    assert_eq!(r.body["decision"]["plan"], json!({ "kind": "add_movie", "tmdb_id": 940001 }));
    assert_eq!(r.body["decision"]["state"], "proposed");
    let r = c.get("/api/v1/discovery/candidates?mapped=true&format=MOVIE").await;
    assert_eq!(r.body["items"].as_array().unwrap().len(), 1, "{}", r.raw);

    let r = c.post("/api/v1/discovery/actions", json!({ "action": "approve", "ids": [3020] })).await;
    assert_eq!(r.body["affected"], json!([3020]));
    c.app.state.discover.act().await.unwrap();
    assert_eq!(c.state_of(3020).await, "added");
    assert_eq!(radarr.lock().unwrap().posts.len(), 1);
    assert!(c.sonarr.lock().unwrap().posts.is_empty());
    let actions = c.app.audit_actions().await;
    assert!(actions.contains(&"discovery_movie_added".to_owned()), "{actions:?}");

    // The rule preview counts films against the Radarr snapshot.
    let r = c.post("/api/v1/discovery/rules/preview", json!({ "definition": d::movie_rule(radarr_id, "add") })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["library_known"], true);
    let counts: Vec<(String, i64)> = r.body["counts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["key"].as_str().unwrap().to_owned(), c["count"].as_i64().unwrap()))
        .collect();
    assert_eq!(counts, [("format".to_owned(), 1), ("match".to_owned(), 1)], "{}", r.raw);
    drop(radarr_server);
}
