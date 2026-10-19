//! The hunt engine against a stateful mock Radarr (SPEC §5.2–§5.4).

mod common;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use common::arr::{self, fixture};
use predatarr::db::hunts as hdb;
use predatarr::db::library as lib;
use predatarr::hunt::cycle::Planned;
use predatarr::settings::InstanceSettings;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

fn rfc3339(ts: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp(ts)
        .unwrap()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap()
}

/// What the mock Radarr remembers between requests.
struct ArrState {
    commands: Vec<Value>,
    next_id: i64,
    /// Status reported for every command.
    status: &'static str,
    history: Vec<Value>,
    queue: i64,
    post_status: u16,
}

#[derive(Clone)]
struct Arr(Arc<Mutex<ArrState>>);

impl Arr {
    fn posts(&self) -> Vec<Value> {
        self.0.lock().unwrap().commands.iter().map(|c| c["body"].clone()).collect()
    }
    fn set(&self, f: impl FnOnce(&mut ArrState)) {
        f(&mut self.0.lock().unwrap());
    }
}

struct PostCommand(Arr);
impl Respond for PostCommand {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let mut s = self.0.0.lock().unwrap();
        if s.post_status != 201 {
            return ResponseTemplate::new(s.post_status);
        }
        let body: Value = serde_json::from_slice(&req.body).unwrap();
        s.next_id += 1;
        let cmd = json!({ "id": s.next_id, "name": body["name"], "status": "queued", "queued": rfc3339(predatarr::now()), "body": body });
        s.commands.push(cmd.clone());
        ResponseTemplate::new(201).set_body_json(cmd)
    }
}

struct GetCommand(Arr);
impl Respond for GetCommand {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let s = self.0.0.lock().unwrap();
        let id: i64 = req.url.path().rsplit('/').next().unwrap().parse().unwrap();
        match s.commands.iter().find(|c| c["id"] == id) {
            Some(c) => {
                let mut c = c.clone();
                c["status"] = json!(s.status);
                ResponseTemplate::new(200).set_body_json(c)
            }
            None => ResponseTemplate::new(404),
        }
    }
}

struct ListCommands(Arr);
impl Respond for ListCommands {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(self.0.0.lock().unwrap().commands.clone())
    }
}

struct History(Arr);
impl Respond for History {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(self.0.0.lock().unwrap().history.clone())
    }
}

struct Queue(Arr);
impl Respond for Queue {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(json!({ "totalCount": self.0.0.lock().unwrap().queue }))
    }
}

async fn mount(server: &MockServer) -> Arr {
    let arr = Arr(Arc::new(Mutex::new(ArrState {
        commands: vec![],
        next_id: 100,
        status: "started",
        history: vec![],
        queue: 0,
        post_status: 201,
    })));
    Mock::given(method("POST"))
        .and(path("/api/v3/command"))
        .respond_with(PostCommand(arr.clone()))
        .with_priority(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/api/v3/command/\d+$"))
        .respond_with(GetCommand(arr.clone()))
        .with_priority(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v3/command"))
        .respond_with(ListCommands(arr.clone()))
        .with_priority(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v3/history/since"))
        .respond_with(History(arr.clone()))
        .with_priority(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v3/queue/status"))
        .respond_with(Queue(arr.clone()))
        .with_priority(1)
        .mount(server)
        .await;
    arr
}

struct Hunt {
    app: common::TestApp,
    server: MockServer,
    arr: Arr,
    id: i64,
    plan: VecDeque<Planned>,
}

impl Hunt {
    /// A synced Radarr instance (the M1 fixture library) with `settings` applied.
    async fn new(settings: Value) -> Self {
        let app = common::app_with_user(&[]).await;
        let server = arr::radarr().await;
        let arr = mount(&server).await;
        let id = arr::add_instance(&app.state, "radarr", &server.uri()).await;
        let s = InstanceSettings::default().patched(&settings).unwrap();
        sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
            .bind(serde_json::to_string(&s).unwrap())
            .bind(id)
            .execute(&app.state.db)
            .await
            .unwrap();
        let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
        app.state.hunt.sync_now(&inst).await.unwrap();
        Self { app, server, arr, id, plan: VecDeque::new() }
    }

    async fn tick(&mut self, cycle_due: bool) {
        let inst = lib::get_instance(&self.app.state.db, self.id).await.unwrap().unwrap();
        let settings = InstanceSettings::from_db(&inst.settings_json);
        self.app.state.hunt.tick(&inst, &settings, &mut self.plan, cycle_due).await.unwrap();
    }

    async fn item(&self, title: &str) -> i64 {
        sqlx::query_scalar("SELECT id FROM item WHERE title = ?")
            .bind(title)
            .fetch_one(&self.app.state.db)
            .await
            .unwrap()
    }

    async fn hunt_state(&self, title: &str) -> (String, i64, Option<i64>) {
        let id = self.item(title).await;
        sqlx::query_as("SELECT state, attempts, cooldown_until FROM item_hunt WHERE item_id = ?")
            .bind(id)
            .fetch_one(&self.app.state.db)
            .await
            .unwrap()
    }

    async fn hunts(&self) -> Vec<hdb::HuntRow> {
        hdb::list_hunts(&self.app.state.db, Some(self.id), None, &[], None, 100).await.unwrap()
    }
}

fn movie_ids(body: &Value) -> Vec<i64> {
    let mut v: Vec<i64> = body["movieIds"].as_array().unwrap().iter().map(|x| x.as_i64().unwrap()).collect();
    v.sort_unstable();
    v
}

#[tokio::test]
async fn a_cycle_searches_eligible_items_and_cools_them_down() {
    let mut h = Hunt::new(json!({})).await;
    h.tick(true).await;
    // French (audio) and Missing; subtitle findings are report-only, French Frozen is blocked.
    let posts = h.arr.posts();
    assert_eq!(posts.len(), 1, "{posts:?}");
    assert_eq!(posts[0]["name"], "MoviesSearch");
    assert_eq!(movie_ids(&posts[0]), [8, 9]);
    let hunts = h.hunts().await;
    assert_eq!((hunts[0].state.as_str(), hunts[0].search_units, hunts[0].trigger.as_str()), ("dispatched", 2, "auto"));
    assert_eq!(h.hunt_state("French").await.0, "dispatched");

    // One outstanding command at a time: a forced cycle sends nothing new.
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), 1);

    // The search finishes without a grab → cooldown, no attempt counted.
    h.arr.set(|s| s.status = "completed");
    h.tick(false).await;
    assert_eq!(h.hunts().await[0].state, "completed");
    let (state, attempts, until) = h.hunt_state("French").await;
    assert_eq!((state.as_str(), attempts), ("cooldown", 0));
    assert!(until.unwrap() > predatarr::now() + 6 * 86_400);
    // Cooled-down items aren't picked again.
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), 1);
}

#[tokio::test]
async fn caps_trim_and_then_stop_searches() {
    let mut h = Hunt::new(json!({ "hourly_search_cap": 1 })).await;
    h.tick(true).await;
    assert_eq!(movie_ids(&h.arr.posts()[0]).len(), 1);
    h.arr.set(|s| s.status = "completed");
    h.tick(false).await;
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), 1, "the hourly cap is spent");
    assert_eq!(hdb::units_since(&h.app.state.db, h.id, predatarr::now() - 3600).await.unwrap(), 1);
}

#[tokio::test]
async fn a_full_download_queue_skips_the_cycle() {
    let mut h = Hunt::new(json!({ "max_queue": 10 })).await;
    h.arr.set(|s| s.queue = 10);
    h.tick(true).await;
    assert!(h.arr.posts().is_empty());
    let cp = hdb::hunt_checkpoint(&h.app.state.db, h.id).await.unwrap();
    assert_eq!(cp.queue_total, Some(10));
    h.arr.set(|s| s.queue = 3);
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), 1);
}

#[tokio::test]
async fn grab_and_import_of_a_fixed_file_resolves_the_item() {
    let mut h = Hunt::new(json!({})).await;
    h.tick(true).await;
    // Radarr grabbed and imported a German release for "French" (movie 8).
    let mut fixed = fixture("radarr", "movie").as_array().unwrap().iter().find(|m| m["id"] == 8).unwrap().clone();
    fixed["movieFile"]["id"] = json!(208);
    fixed["movieFile"]["mediaInfo"]["audioLanguages"] = json!("ger");
    Mock::given(method("GET"))
        .and(path("/api/v3/movie/8"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixed))
        .with_priority(1)
        .mount(&h.server)
        .await;
    let now = rfc3339(predatarr::now() + 1);
    h.arr.set(|s| {
        s.status = "completed";
        s.history = vec![
            json!({ "eventType": "grabbed", "date": now, "movieId": 8, "data": { "indexer": "NZBdemo" } }),
            json!({ "eventType": "downloadFolderImported", "date": now, "movieId": 8 }),
        ];
    });
    h.tick(false).await;
    assert_eq!(h.hunt_state("French").await.0, "resolved");
    let status: String = sqlx::query_scalar("SELECT status FROM finding WHERE item_id = ?")
        .bind(h.item("French").await)
        .fetch_one(&h.app.state.db)
        .await
        .unwrap();
    assert_eq!(status, "ok", "the refetched file was re-evaluated");
    // The grab is on record with its indexer, credited to the hunt, and the finding's outcome closed.
    let grabs: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT indexer, result FROM grab").fetch_all(&h.app.state.db).await.unwrap();
    assert_eq!(grabs, [("NZBdemo".to_owned(), Some("fixed".to_owned()))]);
    let (searches, closed, by): (i64, Option<i64>, Option<String>) =
        sqlx::query_as("SELECT searches, closed_at, fixed_by FROM item_outcome WHERE item_id = ?")
            .bind(h.item("French").await)
            .fetch_one(&h.app.state.db)
            .await
            .unwrap();
    assert_eq!((searches, by.as_deref()), (1, Some("hunt")));
    assert!(closed.is_some());
    // Missing had no events: searched without a grab.
    assert_eq!(h.hunt_state("Missing").await.0, "cooldown");
}

#[tokio::test]
async fn failed_downloads_count_until_exhausted() {
    let mut h = Hunt::new(json!({ "max_attempts": 1 })).await;
    h.tick(true).await;
    let missing = fixture("radarr", "movie").as_array().unwrap().iter().find(|m| m["id"] == 9).unwrap().clone();
    Mock::given(method("GET"))
        .and(path("/api/v3/movie/9"))
        .respond_with(ResponseTemplate::new(200).set_body_json(missing))
        .with_priority(1)
        .mount(&h.server)
        .await;
    let now = rfc3339(predatarr::now() + 1);
    h.arr.set(|s| {
        s.status = "completed";
        s.history = vec![
            json!({ "eventType": "grabbed", "date": now, "movieId": 9, "data": { "indexer": "Torrentleech\u{7}" } }),
            json!({ "eventType": "downloadFailed", "date": now, "movieId": 9 }),
        ];
    });
    h.tick(false).await;
    let (state, attempts, _) = h.hunt_state("Missing").await;
    assert_eq!((state.as_str(), attempts), ("exhausted", 1));
    let grabs: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT indexer, result FROM grab").fetch_all(&h.app.state.db).await.unwrap();
    assert_eq!(
        grabs,
        [("Torrentleech".to_owned(), Some("failed".to_owned()))],
        "control characters are stripped from the indexer name"
    );
    // Exhausted items are not hunted again automatically.
    h.arr.set(|s| s.history.clear());
    h.tick(true).await;
    assert!(!h.arr.posts().iter().skip(1).any(|p| movie_ids(p).contains(&9)));
}

#[tokio::test]
async fn a_refused_post_is_not_counted_and_items_stay_eligible() {
    let mut h = Hunt::new(json!({})).await;
    h.arr.set(|s| s.post_status = 500);
    h.tick(true).await;
    let hunts = h.hunts().await;
    assert_eq!(hunts[0].state, "dispatch_failed");
    assert_eq!(hdb::units_since(&h.app.state.db, h.id, 0).await.unwrap(), 0);
    assert_eq!(h.hunt_state("French").await.0, "idle");
    h.arr.set(|s| s.post_status = 201);
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), 1, "the next cycle searches again");
}

fn search(instance_id: i64, items: &[i64]) -> hdb::NewHunt<'_> {
    hdb::NewHunt {
        instance_id,
        command: "MoviesSearch",
        trigger: "auto",
        item_ids: items,
        series_arr_id: None,
        season: None,
        search_units: items.len() as i64,
        upgrade_items: 0,
    }
}

#[tokio::test]
async fn crash_recovery_never_resends() {
    let mut h = Hunt::new(json!({})).await;
    let french = h.item("French").await;
    let missing = h.item("Missing").await;
    let old = predatarr::now() - 600;
    // A: the *arr did receive the command before the crash.
    let a = hdb::begin_hunt(&h.app.state.db, &search(h.id, &[french]), old).await.unwrap();
    h.arr.set(|s| {
        s.commands.push(json!({ "id": 7, "name": "MoviesSearch", "status": "started", "queued": rfc3339(old + 1), "body": { "movieIds": [8] } }));
    });
    h.tick(false).await;
    let row = hdb::get_hunt(&h.app.state.db, a).await.unwrap().unwrap();
    assert_eq!((row.state.as_str(), row.arr_command_id), ("dispatched", Some(7)));

    // B: it never arrived → dispatch_unknown, items cool down, nothing resent.
    h.arr.set(|s| s.status = "completed");
    h.tick(false).await;
    let b = hdb::begin_hunt(&h.app.state.db, &search(h.id, &[missing]), old).await.unwrap();
    let posts_before = h.arr.posts().len();
    h.tick(false).await;
    assert_eq!(hdb::get_hunt(&h.app.state.db, b).await.unwrap().unwrap().state, "dispatch_unknown");
    assert_eq!(h.hunt_state("Missing").await.0, "cooldown");
    assert_eq!(h.arr.posts().len(), posts_before, "no blind resend");
}

#[tokio::test]
async fn manual_hunts_go_through_the_worker_and_the_api() {
    let h = Hunt::new(json!({})).await;
    let cookie = h.app.login().await;
    let frozen = h.item("French Frozen").await;
    let r = h
        .app
        .send(common::post("/api/v1/items/actions", json!({ "action": "hunt", "item_ids": [frozen] })).cookie(&cookie))
        .await;
    assert_eq!((r.status, r.body["affected"].clone()), (StatusCode::OK, json!(1)));
    // The real worker picks it up: blocked findings are fair game when asked for.
    let mut manual = None;
    for _ in 0..200 {
        let hunts = h.app.send(common::get("/api/v1/hunts").cookie(&cookie)).await.body;
        if let Some(found) = hunts.as_array().unwrap().iter().find(|x| x["trigger"] == "manual") {
            manual = Some(found.clone());
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let manual = manual.expect("no manual hunt was dispatched");
    let by_item = h.app.send(common::get(&format!("/api/v1/hunts?item={frozen}")).cookie(&cookie)).await.body;
    assert!(
        by_item.as_array().unwrap().iter().all(|x| x["items"].as_array().unwrap().iter().any(|i| i["id"] == frozen))
    );
    assert!(!by_item.as_array().unwrap().is_empty());
    assert_eq!(manual["items"][0]["title"], "French Frozen");
    assert_eq!(manual["command"], "MoviesSearch");
    let inst = h.app.send(common::get(&format!("/api/v1/instances/{}", h.id)).cookie(&cookie)).await.body;
    assert!(inst["hunt"]["units_last_hour"].as_i64().unwrap() >= 1);

    // Reset and rescan are accepted too; bad combinations are not.
    let reset = h
        .app
        .send(common::post("/api/v1/items/actions", json!({ "action": "reset", "item_ids": [frozen] })).cookie(&cookie))
        .await;
    assert_eq!(reset.status, StatusCode::OK);
    let bad = h
        .app
        .send(
            common::post("/api/v1/items/actions", json!({ "action": "hunt", "item_ids": [frozen], "reason": "x" }))
                .cookie(&cookie),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn logs_and_events_are_served() {
    let h = Hunt::new(json!({})).await;
    let cookie = h.app.login().await;
    let logs = h.app.send(common::get("/api/v1/logs?level=warn&limit=10").cookie(&cookie)).await;
    assert_eq!(logs.status, StatusCode::OK);
    assert!(logs.body.is_array());
    for bad in ["level=loud", "limit=0", "limit=1001"] {
        assert_eq!(
            h.app.send(common::get(&format!("/api/v1/logs?{bad}")).cookie(&cookie)).await.status,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        h.app.send(common::get("/api/v1/hunts?state=nope").cookie(&cookie)).await.status,
        StatusCode::BAD_REQUEST
    );
    // The SSE stream answers with event-stream headers (the body stays open).
    let resp = tower::ServiceExt::oneshot(
        h.app.router.clone(),
        axum::http::Request::builder()
            .uri("/api/v1/events")
            .header("host", common::HOST)
            .header("cookie", &cookie)
            .extension(axum::extract::ConnectInfo("10.0.0.9:1".parse::<std::net::SocketAddr>().unwrap()))
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()["content-type"], "text/event-stream");
}

#[tokio::test]
async fn requested_rescans_are_manual_and_cost_no_units() {
    let mut h = Hunt::new(json!({ "batch_missing": 0, "batch_upgrade": 0 })).await;
    let dual = h.item("Dual").await;
    hdb::request_rescan(&h.app.state.db, &[dual], predatarr::now()).await.unwrap();
    h.tick(true).await;
    let posts = h.arr.posts();
    assert_eq!(posts, [json!({ "name": "RescanMovie", "movieId": 2 })]);
    let hunt = &h.hunts().await[0];
    assert_eq!((hunt.command.as_str(), hunt.trigger.as_str(), hunt.search_units), ("RescanMovie", "manual", 0));
    assert_eq!(hdb::units_since(&h.app.state.db, h.id, 0).await.unwrap(), 0);
}

#[tokio::test]
async fn the_daily_upgrade_cap_limits_automatic_upgrades() {
    // Subtitle searches on: Eng Only, External Forced and French are upgrade candidates.
    let mut h = Hunt::new(json!({ "subtitle_fix": "search", "daily_upgrade_cap": 2, "item_cooldown": 3600 })).await;
    h.tick(true).await;
    let first = movie_ids(&h.arr.posts()[0]);
    assert_eq!(first.len(), 3, "the missing movie plus 2 upgrades: {first:?}");
    assert!(first.contains(&9), "missing items don't count toward the upgrade cap");
    assert_eq!(hdb::upgrades_since(&h.app.state.db, h.id, 0).await.unwrap(), 2);
    assert_eq!(h.hunts().await[0].search_units, 3, "search units still count everything");

    // The third upgrade waits for tomorrow, even once the first searches are done.
    h.arr.set(|s| s.status = "completed");
    h.tick(false).await;
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), 1, "cap reached: no new upgrade search");

    // A manual hunt is an explicit request: not limited by the upgrade cap.
    let left: Vec<i64> = [1, 5, 8].into_iter().filter(|m| !first.contains(m)).collect();
    let title = match left[0] {
        1 => "Eng Only",
        5 => "External Forced",
        _ => "French",
    };
    let id = h.item(title).await;
    hdb::queue_items(&h.app.state.db, &[id], predatarr::now()).await.unwrap();
    h.tick(true).await;
    let posts = h.arr.posts();
    assert_eq!(posts.len(), 2);
    assert_eq!(movie_ids(&posts[1]), left);
    assert_eq!(hdb::upgrades_since(&h.app.state.db, h.id, 0).await.unwrap(), 2, "manual hunts don't use the cap");
}

/// A window (UTC, every day) from 30 minutes before now to 30 minutes after.
fn around_now(mode: &str) -> Value {
    let minute = (predatarr::now().rem_euclid(86_400) / 60) as i64;
    json!({
        "window_mode": mode,
        "window_start": (minute - 30).rem_euclid(1440),
        "window_end": (minute + 30).rem_euclid(1440),
    })
}

#[tokio::test]
async fn quiet_hours_stop_automatic_searches_but_not_manual_ones() {
    let mut h = Hunt::new(around_now("never_within")).await;
    h.tick(true).await;
    assert!(h.arr.posts().is_empty(), "inside the quiet window nothing is searched on its own");
    // Then a person asks for a hunt, which goes out regardless of the window.
    let frozen = h.item("French Frozen").await;
    hdb::queue_items(&h.app.state.db, &[frozen], predatarr::now()).await.unwrap();
    h.tick(true).await;
    let posts = h.arr.posts();
    assert_eq!(posts.len(), 1, "a person's hunt goes out regardless: {posts:?}");
    assert_eq!(h.hunts().await[0].trigger, "manual");
}

#[tokio::test]
async fn an_open_window_hunts_and_a_closed_one_does_not() {
    let mut open = Hunt::new(around_now("only_within")).await;
    open.tick(true).await;
    assert_eq!(open.arr.posts().len(), 1, "inside an only-within window the cycle runs");

    // A window that closed after the cycle planned stops the queued commands.
    let mut h = Hunt::new(json!({ "batch_upgrade": 0 })).await;
    h.tick(true).await;
    h.arr.set(|s| s.status = "completed");
    h.tick(false).await;
    let inst = lib::get_instance(&h.app.state.db, h.id).await.unwrap().unwrap();
    let mut closed = InstanceSettings::from_db(&inst.settings_json).patched(&around_now("never_within")).unwrap();
    closed.item_cooldown = 3600;
    let mut plan: VecDeque<Planned> = VecDeque::from([Planned {
        spec: predatarr::hunt::cycle::Spec::MoviesSearch(vec![9]),
        items: vec![h.item("Missing").await],
        trigger: "auto",
        upgrades: vec![],
    }]);
    h.app.state.hunt.tick(&inst, &closed, &mut plan, false).await.unwrap();
    assert!(plan.is_empty(), "automatic commands are dropped when the window closes");
    assert_eq!(h.arr.posts().len(), 1, "and none was sent");
}

#[tokio::test]
async fn the_instance_reports_the_schedule() {
    let h = Hunt::new(around_now("never_within")).await;
    let cookie = h.app.login().await;
    let inst = h.app.send(common::get(&format!("/api/v1/instances/{}", h.id)).cookie(&cookie)).await.body;
    assert_eq!(inst["hunt"]["schedule_open"], json!(false));
    let at = inst["hunt"]["schedule_changes_at"].as_i64().unwrap();
    assert!(at > predatarr::now() && at <= predatarr::now() + 31 * 60, "{at}");
    let bad = h
        .app
        .send(
            common::patch(
                &format!("/api/v1/instances/{}", h.id),
                json!({ "settings": { "window_start": 5, "window_end": 5 } }),
            )
            .cookie(&cookie),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
}
