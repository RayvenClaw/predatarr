//! The hunt engine against a stateful mock Radarr (SPEC §5.2–§5.4).

mod common;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use common::arr::{self, fixture};
use predatarr::db::hunts as hdb;
use predatarr::db::library as lib;
use predatarr::db::outcomes;
use predatarr::hunt::cycle::Planned;
use predatarr::settings::InstanceSettings;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

fn rfc3339(ts: i64) -> String {
    predatarr::date::format_rfc3339(ts).unwrap()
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

/// `GET /api/v3/queue`: the records a test has put there.
struct QueuePage(Arc<Mutex<Vec<Value>>>);
impl Respond for QueuePage {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let records = self.0.lock().unwrap().clone();
        ResponseTemplate::new(200).set_body_json(json!({ "totalRecords": records.len(), "records": records }))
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
        Box::pin(self.app.state.hunt.tick(&inst, &settings, &mut self.plan, cycle_due)).await.unwrap();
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

    /// Like `hunt_state`, `None` when the item has no hunt row at all.
    async fn hunt_state_opt(&self, title: &str) -> Option<(String, i64, Option<i64>)> {
        let id = self.item(title).await;
        sqlx::query_as("SELECT state, attempts, cooldown_until FROM item_hunt WHERE item_id = ?")
            .bind(id)
            .fetch_optional(&self.app.state.db)
            .await
            .unwrap()
    }

    async fn hunts(&self) -> Vec<hdb::HuntRow> {
        hdb::list_hunts(&self.app.state.db, &hdb::HuntFilter { instance: Some(self.id), ..Default::default() }, 100)
            .await
            .unwrap()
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

async fn empty_searches(h: &Hunt, title: &str) -> i64 {
    sqlx::query_scalar("SELECT empty_searches FROM item_hunt WHERE item_id = ?")
        .bind(h.item(title).await)
        .fetch_one(&h.app.state.db)
        .await
        .unwrap()
}

/// Let the cooldown of every item pass, search, and finish the search without a grab.
async fn search_finding_nothing(h: &mut Hunt) {
    sqlx::query("UPDATE item_hunt SET cooldown_until = NULL").execute(&h.app.state.db).await.unwrap();
    h.arr.set(|s| {
        s.status = "started";
        s.history.clear();
    });
    let before = h.arr.posts().len();
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), before + 1, "searched again");
    h.arr.set(|s| s.status = "completed");
    h.tick(false).await;
}

#[tokio::test]
async fn searches_that_find_nothing_wait_longer_each_time() {
    let mut h = Hunt::new(json!({ "item_cooldown": 4 * 86_400, "cooldown_max": 10 * 86_400 })).await;
    let wait = |h: &Hunt| {
        let db = h.app.state.db.clone();
        async move {
            let (until, at): (i64, i64) = sqlx::query_as(
                "SELECT h.cooldown_until, h.updated_at FROM item_hunt h JOIN item i ON i.id = h.item_id
                 WHERE i.title = 'French'",
            )
            .fetch_one(&db)
            .await
            .unwrap();
            (until - at) / 86_400
        }
    };
    let mut seen = vec![];
    for _ in 0..3 {
        search_finding_nothing(&mut h).await;
        seen.push((wait(&h).await, empty_searches(&h, "French").await));
    }
    assert_eq!(seen, [(4, 1), (8, 2), (10, 3)], "doubled each time, up to the longest wait");
    let cookie = h.app.login().await;
    let d = h.app.send(common::get(&format!("/api/v1/items/{}", h.item("French").await)).cookie(&cookie)).await.body;
    assert_eq!(
        (d["hunt"]["empty_searches"].clone(), d["hunt"]["next_wait_secs"].clone()),
        (json!(3), json!(10 * 86_400))
    );

    // A person's hunt starts over.
    hdb::queue_items(&h.app.state.db, &[h.item("French").await], predatarr::now()).await.unwrap();
    assert_eq!(empty_searches(&h, "French").await, 0);

    // So does a grab, whoever made it.
    search_finding_nothing(&mut h).await;
    assert_eq!(empty_searches(&h, "French").await, 1);
    let at = rfc3339(predatarr::now() + 1);
    h.arr.set(|s| {
        s.history = vec![json!({ "eventType": "grabbed", "date": at, "movieId": 8, "data": { "indexer": "X" } })]
    });
    plain_french(&h).await;
    h.tick(false).await;
    assert_eq!(empty_searches(&h, "French").await, 0);
}

#[tokio::test]
async fn a_search_the_arr_did_not_finish_is_no_empty_search() {
    let mut h = Hunt::new(json!({ "item_cooldown": 4 * 86_400 })).await;
    search_finding_nothing(&mut h).await;
    assert_eq!(empty_searches(&h, "French").await, 1);

    // Failed, or cut off by a restart of the *arr: nobody knows what the search would have found.
    for status in ["failed", "aborted", "cancelled", "orphaned"] {
        sqlx::query("UPDATE item_hunt SET cooldown_until = NULL").execute(&h.app.state.db).await.unwrap();
        h.arr.set(|s| s.status = "started");
        h.tick(true).await;
        h.arr.set(|s| s.status = status);
        h.tick(false).await;
        let (state, attempts, until) = h.hunt_state("French").await;
        assert_eq!((state.as_str(), attempts), ("cooldown", 0), "{status}");
        assert!(until.unwrap() <= predatarr::now() + 4 * 86_400, "{status}: the base wait");
        assert_eq!(empty_searches(&h, "French").await, 1, "{status}: not counted");
    }
    // The next one that does finish goes on from there.
    search_finding_nothing(&mut h).await;
    assert_eq!(empty_searches(&h, "French").await, 2);
}

/// The digital release of a movie, as its library browser row holds it.
async fn out_on_digital(h: &Hunt, title: &str, at: i64) {
    sqlx::query(
        "UPDATE library_title SET detail_json = json_set(detail_json, '$.digital_release', ?)
         WHERE kind = 'movie' AND title = ?",
    )
    .bind(at)
    .bind(title)
    .execute(&h.app.state.db)
    .await
    .unwrap();
}

async fn finish_search(h: &mut Hunt) {
    h.arr.set(|s| s.status = "completed");
    h.tick(false).await;
    h.arr.set(|s| s.status = "started");
}

#[tokio::test]
async fn a_release_date_times_the_searches_of_a_missing_movie() {
    const HOUR: i64 = 3600;
    let mut h = Hunt::new(json!({})).await;
    let now = predatarr::now();
    // Searched in vain before its release, and a check found nothing either: it waits for weeks.
    let missing = h.item("Missing").await;
    sqlx::query(
        "INSERT INTO item_hunt (item_id, state, last_searched_at, cooldown_until, empty_searches, updated_at)
         VALUES (?, 'cooldown', ?, ?, 3, 1)",
    )
    .bind(missing)
    .bind(now - 86_400)
    .bind(now + 50 * 86_400)
    .execute(&h.app.state.db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO release_check (item_id, checked_at, file_id, verdict, total, better, grabbable, unverifiable)
         VALUES (?, ?, 0, 'no_releases', 0, 0, 0, 0)",
    )
    .bind(missing)
    .bind(now - 86_400)
    .execute(&h.app.state.db)
    .await
    .unwrap();

    // Out for an hour: not yet, but in five hours instead of 50 days.
    out_on_digital(&h, "Missing", now - HOUR).await;
    h.tick(true).await;
    assert_eq!(movie_ids(&h.arr.posts()[0]), [8]);
    assert_eq!(h.hunt_state("Missing").await, ("cooldown".into(), 0, Some(now + 5 * HOUR)));
    finish_search(&mut h).await;

    // Out for seven hours: searched, and again two hours later, without counting it.
    out_on_digital(&h, "Missing", now - 7 * HOUR).await;
    h.tick(true).await;
    assert_eq!(movie_ids(h.arr.posts().last().unwrap()), [9]);
    finish_search(&mut h).await;
    let (state, _, until) = h.hunt_state("Missing").await;
    let wait = until.unwrap() - predatarr::now();
    assert!(state == "cooldown" && (2 * HOUR - 60..=2 * HOUR).contains(&wait), "{state} {wait}");
    assert_eq!(empty_searches(&h, "Missing").await, 0);
    let cookie = h.app.login().await;
    let detail = common::get(&format!("/api/v1/items/{missing}")).cookie(&cookie);
    let d = h.app.send(detail).await.body;
    assert_eq!(
        d["hunt"]["release"],
        json!({ "released_at": now - 7 * HOUR, "search_at": now - HOUR, "retry_until": now + 23 * HOUR,
                "retry_secs": 2 * HOUR })
    );
    let sent = h.arr.posts().len();
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), sent, "not before the two hours are over");

    // A day after the first search the usual waits begin.
    out_on_digital(&h, "Missing", now - 29 * HOUR).await;
    sqlx::query("UPDATE item_hunt SET cooldown_until = NULL WHERE item_id = ?")
        .bind(missing)
        .execute(&h.app.state.db)
        .await
        .unwrap();
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), sent + 1);
    finish_search(&mut h).await;
    assert!(h.hunt_state("Missing").await.2.unwrap() > now + 6 * 86_400);
    assert_eq!(empty_searches(&h, "Missing").await, 1);
}

#[tokio::test]
async fn without_release_timing_dates_change_nothing() {
    let mut h = Hunt::new(json!({ "release_timing": false })).await;
    out_on_digital(&h, "Missing", predatarr::now() - 3600).await;
    h.tick(true).await;
    assert_eq!(movie_ids(&h.arr.posts()[0]), [8, 9]);
    finish_search(&mut h).await;
    assert!(h.hunt_state("Missing").await.2.unwrap() > predatarr::now() + 6 * 86_400);
}

#[tokio::test]
async fn a_movie_that_came_out_is_missing_before_the_next_full_sync() {
    let mut h = Hunt::new(json!({ "release_wait": 0 })).await;
    let now = predatarr::now();
    h.tick(true).await;
    finish_search(&mut h).await;
    let mut movie = arr::fixture("radarr", "movie")
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["title"] == "Unreleased")
        .cloned()
        .unwrap();
    movie["isAvailable"] = json!(true);
    movie["digitalRelease"] = json!(rfc3339(now - 60));
    Mock::given(method("GET"))
        .and(path("/api/v3/movie/10"))
        .respond_with(ResponseTemplate::new(200).set_body_json(movie))
        .expect(1)
        .mount(&h.server)
        .await;
    out_on_digital(&h, "Unreleased", now - 60).await;
    sqlx::query("UPDATE checkpoint SET last_cycle_at = ?").bind(now - 900).execute(&h.app.state.db).await.unwrap();
    h.tick(true).await;
    assert_eq!(movie_ids(h.arr.posts().last().unwrap()), [10]);
    // Its date is behind the last cycle now: it is not read again.
    h.tick(true).await;
}

#[tokio::test]
async fn without_growth_every_search_waits_the_same() {
    let mut h = Hunt::new(json!({ "item_cooldown": 4 * 86_400, "cooldown_growth": false })).await;
    for _ in 0..3 {
        search_finding_nothing(&mut h).await;
    }
    let (_, _, until) = h.hunt_state("French").await;
    assert!(until.unwrap() <= predatarr::now() + 4 * 86_400 + 5);
    assert_eq!(empty_searches(&h, "French").await, 3, "still counted, for the item's page");
}

#[tokio::test]
async fn turning_hunting_off_stops_every_search_even_a_manual_hunt() {
    let mut h = Hunt::new(json!({ "hunting_enabled": false })).await;
    let item = h.item("French").await;
    hdb::queue_items(&h.app.state.db, &[item], predatarr::now()).await.unwrap();
    h.tick(true).await;
    assert!(h.arr.posts().is_empty(), "{:?}", h.arr.posts());
    assert!(h.hunts().await.is_empty());

    let cookie = h.app.login().await;
    let r = h.app.send(common::post(&format!("/api/v1/instances/{}/hunt", h.id), json!({})).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "hunting_disabled"));
}

#[tokio::test]
async fn history_events_find_their_items_without_reading_the_library() {
    let h = Hunt::new(json!({})).await;
    let keys =
        vec![("movie".to_owned(), 8), ("movie".to_owned(), 9), ("movie".to_owned(), 999), ("episode".to_owned(), 8)];
    let ids = hdb::item_ids_for(&h.app.state.db, h.id, &keys).await.unwrap();
    assert_eq!(ids.len(), 2, "{ids:?}");
    assert_eq!(ids[&("movie".to_owned(), 8)], h.item("French").await);
    assert_eq!(ids[&("movie".to_owned(), 9)], h.item("Missing").await);
    assert!(hdb::item_ids_for(&h.app.state.db, h.id + 1, &keys).await.unwrap().is_empty());
    let arr = hdb::arr_ids_of(&h.app.state.db, &[h.item("French").await]).await.unwrap();
    assert_eq!(arr[&h.item("French").await], 8);
    let of_arr = hdb::item_ids_of_arr(&h.app.state.db, h.id, &[8], &[]).await.unwrap();
    assert_eq!(of_arr, [h.item("French").await]);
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

/// `GET /api/v3/movie/{id}` answering whatever the test put in last.
struct MovieNow(Arc<Mutex<Value>>);
impl Respond for MovieNow {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(self.0.lock().unwrap().clone())
    }
}

#[tokio::test]
async fn an_import_that_cannot_be_judged_is_no_fix_until_a_later_read_can_tell() {
    let mut h = Hunt::new(json!({})).await;
    h.tick(true).await;
    let french = h.item("French").await;
    // Radarr imported a new file for "French" but has not analysed it: no mediaInfo.
    let mut movie = fixture("radarr", "movie").as_array().unwrap().iter().find(|m| m["id"] == 8).unwrap().clone();
    movie["movieFile"]["id"] = json!(208);
    movie["movieFile"].as_object_mut().unwrap().remove("mediaInfo");
    let shown = Arc::new(Mutex::new(movie.clone()));
    Mock::given(method("GET"))
        .and(path("/api/v3/movie/8"))
        .respond_with(MovieNow(shown.clone()))
        .with_priority(1)
        .mount(&h.server)
        .await;
    let at = rfc3339(predatarr::now() + 1);
    h.arr.set(|s| {
        s.status = "completed";
        s.history = vec![
            json!({ "eventType": "grabbed", "date": at, "movieId": 8, "downloadId": "AAA", "data": { "indexer": "NZBdemo" } }),
            json!({ "eventType": "downloadFolderImported", "date": at, "movieId": 8, "downloadId": "AAA" }),
        ];
    });
    h.tick(false).await;
    let status = |db: sqlx::SqlitePool| async move {
        sqlx::query_scalar::<_, String>("SELECT status FROM finding WHERE item_id = ?")
            .bind(french)
            .fetch_one(&db)
            .await
            .unwrap()
    };
    assert_eq!(status(h.app.state.db.clone()).await, "unknown");
    let (state, attempts, until) = h.hunt_state("French").await;
    assert_eq!((state.as_str(), attempts), ("cooldown", 0), "neither resolved nor a failed attempt");
    assert!(until.is_some());
    let grabs: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT indexer, result FROM grab").fetch_all(&h.app.state.db).await.unwrap();
    assert_eq!(grabs, [("NZBdemo".to_owned(), Some("unverified".to_owned()))]);
    let open: Option<i64> = sqlx::query_scalar("SELECT closed_at FROM item_outcome WHERE item_id = ?")
        .bind(french)
        .fetch_one(&h.app.state.db)
        .await
        .unwrap();
    assert_eq!(open, None, "no fix is counted");
    let cookie = h.app.login().await;
    let o = h.app.send(common::get("/api/v1/stats/outcomes").cookie(&cookie)).await.body;
    assert_eq!((o["indexers"][0]["unverified"].clone(), o["indexers"][0]["fixed"].clone()), (json!(1), json!(0)));
    assert_eq!(o["indexers"][0]["fix_rate"], Value::Null, "an unjudged import is not in the rate");

    // Radarr analyses the file (a rescan, a rename): German audio. The next read settles the import.
    movie["movieFile"]["mediaInfo"] =
        fixture("radarr", "movie").as_array().unwrap().iter().find(|m| m["id"] == 8).unwrap()["movieFile"]["mediaInfo"]
            .clone();
    movie["movieFile"]["mediaInfo"]["audioLanguages"] = json!("ger");
    *shown.lock().unwrap() = movie;
    let later = rfc3339(predatarr::now() + 2);
    h.arr.set(|s| s.history = vec![json!({ "eventType": "movieFileRenamed", "date": later, "movieId": 8 })]);
    h.tick(false).await;
    assert_eq!(status(h.app.state.db.clone()).await, "ok");
    assert_eq!(h.hunt_state("French").await.0, "resolved");
    let grabs: Vec<Option<String>> =
        sqlx::query_scalar("SELECT result FROM grab").fetch_all(&h.app.state.db).await.unwrap();
    assert_eq!(grabs, [Some("fixed".to_owned())]);
    let by: Option<String> = sqlx::query_scalar("SELECT fixed_by FROM item_outcome WHERE item_id = ?")
        .bind(french)
        .fetch_one(&h.app.state.db)
        .await
        .unwrap();
    assert_eq!(by.as_deref(), Some("hunt"), "the fix is the hunt's after all");
}

#[tokio::test]
async fn an_unjudged_import_that_turns_out_violating_counts_towards_a_loop() {
    let mut h = Hunt::new(json!({ "max_attempts": 10 })).await;
    h.tick(true).await;
    let mut movie = fixture("radarr", "movie").as_array().unwrap().iter().find(|m| m["id"] == 8).unwrap().clone();
    let info = movie["movieFile"]["mediaInfo"].clone();
    movie["movieFile"]["id"] = json!(208);
    movie["movieFile"].as_object_mut().unwrap().remove("mediaInfo");
    let shown = Arc::new(Mutex::new(movie.clone()));
    Mock::given(method("GET"))
        .and(path("/api/v3/movie/8"))
        .respond_with(MovieNow(shown.clone()))
        .with_priority(1)
        .mount(&h.server)
        .await;
    let at = rfc3339(predatarr::now() + 1);
    h.arr.set(|s| {
        s.status = "completed";
        s.history = vec![
            json!({ "eventType": "grabbed", "date": at, "movieId": 8, "downloadId": "AAA", "data": { "indexer": "NZBdemo" } }),
            json!({ "eventType": "downloadFolderImported", "date": at, "movieId": 8, "downloadId": "AAA" }),
        ];
    });
    h.tick(false).await;
    assert_eq!(h.hunt_state("French").await.1, 0);
    // The analysis shows French audio, as before: the import fixed nothing.
    movie["movieFile"]["mediaInfo"] = info;
    *shown.lock().unwrap() = movie;
    let later = rfc3339(predatarr::now() + 2);
    h.arr.set(|s| s.history = vec![json!({ "eventType": "movieFileRenamed", "date": later, "movieId": 8 })]);
    h.tick(false).await;
    let (state, attempts, _) = h.hunt_state("French").await;
    assert_eq!((state.as_str(), attempts), ("cooldown", 1));
    let (result, audio): (Option<String>, Option<String>) =
        sqlx::query_as("SELECT result, audio FROM grab").fetch_one(&h.app.state.db).await.unwrap();
    assert_eq!((result.as_deref(), audio.as_deref()), (Some("no_fix"), Some("fra")));
    assert_eq!(outcomes::loop_imports(&h.app.state.db, h.item("French").await).await.unwrap(), 1);
}

/// Movie 8 as the library fixture has it, for a refetch that finds nothing changed.
async fn plain_french(h: &Hunt) {
    let movie = fixture("radarr", "movie").as_array().unwrap().iter().find(|m| m["id"] == 8).unwrap().clone();
    Mock::given(method("GET"))
        .and(path("/api/v3/movie/8"))
        .respond_with(ResponseTemplate::new(200).set_body_json(movie))
        .with_priority(2)
        .mount(&h.server)
        .await;
}

/// Mount a refetch of movie 8 that now has a German file, so an import fixes "French".
async fn german_french(h: &Hunt) {
    let mut fixed = fixture("radarr", "movie").as_array().unwrap().iter().find(|m| m["id"] == 8).unwrap().clone();
    fixed["movieFile"]["id"] = json!(208);
    fixed["movieFile"]["mediaInfo"]["audioLanguages"] = json!("ger");
    Mock::given(method("GET"))
        .and(path("/api/v3/movie/8"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixed))
        .with_priority(1)
        .mount(&h.server)
        .await;
}

async fn pending_download(h: &Hunt) -> Option<Option<String>> {
    sqlx::query_scalar("SELECT download_id FROM grab WHERE result IS NULL")
        .fetch_optional(&h.app.state.db)
        .await
        .unwrap()
}

#[tokio::test]
async fn only_the_import_of_the_download_a_hunt_started_settles_it() {
    let mut h = Hunt::new(json!({})).await;
    h.tick(true).await;
    plain_french(&h).await;
    let at = rfc3339(predatarr::now() + 1);
    let later = rfc3339(predatarr::now() + 2);
    h.arr.set(|s| {
        s.status = "completed";
        s.history = vec![
            json!({ "eventType": "grabbed", "date": at, "movieId": 8, "downloadId": "AAA", "data": { "indexer": "NZBdemo" } }),
            // Somebody imported another release for the movie meanwhile.
            json!({ "eventType": "downloadFolderImported", "date": later, "movieId": 8, "downloadId": "BBB" }),
        ];
    });
    h.tick(false).await;
    assert_eq!(h.hunt_state("French").await.0, "grabbed", "the hunt's own download is still on its way");
    assert_eq!(pending_download(&h).await, Some(Some("AAA".to_owned())));

    // Hours later the download it started is imported.
    german_french(&h).await;
    let done = rfc3339(predatarr::now() + 3);
    h.arr.set(|s| {
        s.history
            .push(json!({ "eventType": "downloadFolderImported", "date": done, "movieId": 8, "downloadId": "AAA" }))
    });
    h.tick(false).await;
    assert_eq!(h.hunt_state("French").await.0, "resolved");
    assert_eq!(pending_download(&h).await, None);
}

#[tokio::test]
async fn a_hunts_outcome_is_told_again_when_its_download_is_imported() {
    let mut h = Hunt::new(json!({})).await;
    h.tick(true).await;
    plain_french(&h).await;
    let at = rfc3339(predatarr::now() + 1);
    // The search finishes with a grab and nothing imported yet.
    h.arr.set(|s| {
        s.status = "completed";
        s.history =
            vec![json!({ "eventType": "grabbed", "date": at, "movieId": 8, "downloadId": "AAA", "data": { "indexer": "NZBdemo" } })];
    });
    h.tick(false).await;
    let outcome = |h: &Hunt| {
        let db = h.app.state.db.clone();
        async move {
            let raw: String =
                sqlx::query_scalar("SELECT outcome_json FROM hunt ORDER BY id LIMIT 1").fetch_one(&db).await.unwrap();
            serde_json::from_str::<Value>(&raw).unwrap()
        }
    };
    let first = outcome(&h).await;
    assert_eq!(
        (first["grabbed"].as_i64(), first["imported"].as_i64(), first["still_violating"].as_i64()),
        (Some(1), Some(0), Some(2))
    );

    german_french(&h).await;
    let done = rfc3339(predatarr::now() + 2);
    h.arr.set(|s| {
        s.history
            .push(json!({ "eventType": "downloadFolderImported", "date": done, "movieId": 8, "downloadId": "AAA" }))
    });
    h.tick(false).await;
    let after = outcome(&h).await;
    assert_eq!(
        (after["grabbed"].as_i64(), after["imported"].as_i64(), after["still_violating"].as_i64()),
        (Some(1), Some(1), Some(1))
    );

    // The API tells it all, as the Activity page reads it.
    let cookie = h.app.login().await;
    async fn told(h: &Hunt, cookie: &str) -> Value {
        h.app.send(common::get("/api/v1/hunts").cookie(cookie)).await.body[0]["outcome"].clone()
    }
    assert_eq!(told(&h, &cookie).await, json!({ "items": 2, "still_violating": 1, "grabbed": 1, "imported": 1 }));
    // Rows from before the counts, and Bazarr's, which hold other keys, still read.
    for (stored, shown) in [
        (json!({ "items": 3, "still_violating": 1 }), json!({ "items": 3, "still_violating": 1 })),
        (
            json!({ "items": 1, "still_violating": 0, "bazarr": { "asked": 1 } }),
            json!({ "items": 1, "still_violating": 0 }),
        ),
        (json!({ "error": "instance_error" }), json!({ "error": "instance_error" })),
    ] {
        sqlx::query("UPDATE hunt SET outcome_json = ?")
            .bind(stored.to_string())
            .execute(&h.app.state.db)
            .await
            .unwrap();
        assert_eq!(told(&h, &cookie).await, shown);
    }
}

#[tokio::test]
async fn a_download_still_in_the_arrs_queue_is_not_stalled() {
    let mut h = Hunt::new(json!({ "import_timeout": 3600 })).await;
    h.tick(true).await;
    plain_french(&h).await;
    let at = rfc3339(predatarr::now() + 1);
    h.arr.set(|s| {
        s.status = "completed";
        s.history =
            vec![json!({ "eventType": "grabbed", "date": at, "movieId": 8, "downloadId": "AAA", "data": { "indexer": "NZBdemo" } })];
    });
    let listed = Arc::new(Mutex::new(vec![
        json!({ "id": 5, "downloadId": "AAA", "movieId": 8, "status": "downloading", "title": "Big.Release" }),
    ]));
    Mock::given(method("GET"))
        .and(path("/api/v3/queue"))
        .respond_with(QueuePage(listed.clone()))
        .with_priority(1)
        .mount(&h.server)
        .await;
    h.tick(false).await;
    assert_eq!(h.hunt_state("French").await.0, "grabbed");
    // Far past the timeout, it is still downloading.
    sqlx::query("UPDATE item_hunt SET grabbed_at = ? WHERE state = 'grabbed'")
        .bind(predatarr::now() - 5 * 3600)
        .execute(&h.app.state.db)
        .await
        .unwrap();
    h.tick(false).await;
    assert_eq!(h.hunt_state("French").await.0, "grabbed", "the queue still holds it");

    // Gone from the queue and never imported: now it has stalled.
    listed.lock().unwrap().clear();
    h.tick(false).await;
    assert_eq!(h.hunt_state("French").await.0, "stalled");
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
async fn a_failed_download_the_arr_has_already_replaced_is_no_failed_attempt() {
    let mut h = Hunt::new(json!({})).await;
    h.tick(true).await;
    plain_french(&h).await;
    let at = |n: i64| rfc3339(predatarr::now() + n);
    let grab = |n: i64, id: &str| json!({ "eventType": "grabbed", "date": at(n), "movieId": 8, "downloadId": id, "data": { "indexer": id } });
    h.arr.set(|s| {
        s.status = "completed";
        s.history = vec![
            grab(1, "AAA"),
            json!({ "eventType": "downloadFailed", "date": at(2), "movieId": 8, "downloadId": "AAA" }),
            grab(3, "BBB"),
        ];
    });
    // The reads overlap, so the second tick sees the same events again.
    for _ in 0..2 {
        h.tick(false).await;
        let (state, attempts, _) = h.hunt_state("French").await;
        assert_eq!((state.as_str(), attempts), ("grabbed", 0));
        assert_eq!(pending_download(&h).await, Some(Some("BBB".to_owned())), "the new download is followed");
    }
    // Its own failure counts.
    h.arr.set(|s| {
        s.history.push(json!({ "eventType": "downloadFailed", "date": at(4), "movieId": 8, "downloadId": "BBB" }))
    });
    h.tick(false).await;
    let (state, attempts, _) = h.hunt_state("French").await;
    assert_eq!((state.as_str(), attempts), ("cooldown", 1));
}

/// Search "French" again, and let Radarr grab and import a release that still has only French audio.
async fn import_without_a_fix(h: &mut Hunt, n: i64) {
    sqlx::query("UPDATE item_hunt SET cooldown_until = NULL WHERE item_id = ?")
        .bind(h.item("French").await)
        .execute(&h.app.state.db)
        .await
        .unwrap();
    h.arr.set(|s| {
        s.status = "started";
        s.history.clear();
    });
    h.tick(true).await;
    assert!(h.arr.posts().last().is_some_and(|p| movie_ids(p).contains(&8)), "French was searched");
    let at = rfc3339(predatarr::now() + n);
    let download = format!("DL{n}");
    h.arr.set(|s| {
        s.status = "completed";
        s.history = vec![
            json!({ "eventType": "grabbed", "date": at, "movieId": 8, "downloadId": download,
                    "sourceTitle": format!("French.2020.German.DL.1080p.WEB.x264-FLUX{n}"),
                    "data": { "indexer": "NZBdemo", "releaseGroup": "FLUX" } }),
            json!({ "eventType": "downloadFolderImported", "date": at, "movieId": 8, "downloadId": download }),
        ];
    });
    h.tick(false).await;
}

#[tokio::test]
async fn imports_without_a_fix_make_an_upgrade_loop_that_is_explained_and_retried() {
    let mut h = Hunt::new(json!({ "loop_imports": 2, "max_attempts": 10 })).await;
    plain_french(&h).await;
    let cookie = h.app.login().await;
    let french = h.item("French").await;

    import_without_a_fix(&mut h, 1).await;
    assert_eq!(h.hunt_state("French").await.0, "cooldown", "one import is no loop yet");
    let grab: (Option<String>, Option<String>, Option<i64>, Option<String>) =
        sqlx::query_as("SELECT release, release_group, kinds, audio FROM grab WHERE result = 'no_fix'")
            .fetch_one(&h.app.state.db)
            .await
            .unwrap();
    assert_eq!(
        grab,
        (Some("French.2020.German.DL.1080p.WEB.x264-FLUX1".into()), Some("FLUX".into()), Some(4), Some("fra".into()))
    );

    import_without_a_fix(&mut h, 2).await;
    assert_eq!(h.hunt_state("French").await.0, "looping");
    let d = h.app.send(common::get(&format!("/api/v1/items/{french}")).cookie(&cookie)).await.body;
    let lp = &d["upgrade_loop"];
    assert_eq!((lp["imports"].clone(), lp["threshold"].clone()), (json!(2), json!(2)));
    // The target takes German audio, or the original language (English) with German subtitles.
    assert_eq!(
        lp["summary"],
        "2 imports did not fix it: each still lacked German or English audio (the files had French \
         audio), all from the group FLUX, all via NZBdemo."
    );
    let advice = lp["advice"].as_str().unwrap();
    assert!(advice.starts_with("Releases from FLUX keep arriving without German or English audio"), "{advice}");
    let looped_at = lp["looped_at"].as_i64().unwrap();
    assert_eq!(lp["retry_at"].as_i64(), Some(looped_at + 60 * 86_400), "retried after 60 days by default");
    assert_eq!(lp["grabs"][0]["release"], "French.2020.German.DL.1080p.WEB.x264-FLUX2", "newest first");
    assert_eq!(lp["grabs"][0]["kinds"], json!(["audio"]));
    assert_eq!(lp["grabs"][0]["audio"], json!(["fra"]));
    let looping = h.app.send(common::get("/api/v1/items?hunt_state=looping").cookie(&cookie)).await.body;
    assert_eq!(looping["items"][0]["id"], json!(french));
    // The imports the AI API's /items/loops groups: the ones the loop counted, newest first.
    let instance: i64 = sqlx::query_scalar("SELECT instance_id FROM item WHERE id = ?")
        .bind(french)
        .fetch_one(&h.app.state.db)
        .await
        .unwrap();
    let counted = outcomes::looping_imports(&h.app.state.db, instance, 10).await.unwrap();
    let seen: Vec<_> = counted
        .iter()
        .map(|r| (r.item_id, r.release_group.as_deref(), r.indexer.as_str(), r.audio.as_deref()))
        .collect();
    assert_eq!(seen, [(french, Some("FLUX"), "NZBdemo", Some("fra")); 2]);
    assert_eq!(counted[0].title, "French");
    assert_eq!(outcomes::looping_imports(&h.app.state.db, instance + 1, 10).await.unwrap(), []);

    // A cycle leaves it alone, cooldown or not.
    sqlx::query("UPDATE item_hunt SET cooldown_until = NULL WHERE item_id = ?")
        .bind(french)
        .execute(&h.app.state.db)
        .await
        .unwrap();
    let before = h.arr.posts().len();
    h.arr.set(|s| s.history.clear());
    h.tick(true).await;
    assert!(!h.arr.posts().iter().skip(before).any(|p| movie_ids(p).contains(&8)), "a loop is not searched");

    // 60 days on it is hunted again, and imports count afresh.
    sqlx::query("UPDATE item_hunt SET looped_at = looped_at - 60 * 86400 WHERE item_id = ?")
        .bind(french)
        .execute(&h.app.state.db)
        .await
        .unwrap();
    h.tick(false).await;
    assert_eq!(h.hunt_state("French").await.0, "idle");
    assert_eq!(outcomes::loop_imports(&h.app.state.db, french).await.unwrap(), 0);
    let d = h.app.send(common::get(&format!("/api/v1/items/{french}")).cookie(&cookie)).await.body;
    assert_eq!(d["upgrade_loop"], json!(null));
}

#[tokio::test]
async fn a_loop_can_leave_its_release_group_out_for_that_title_and_it_can_be_lifted() {
    let mut h = Hunt::new(json!({ "loop_imports": 2, "max_attempts": 10, "loop_block_group": true })).await;
    plain_french(&h).await;
    let cookie = h.app.login().await;
    let french = h.item("French").await;
    import_without_a_fix(&mut h, 1).await;
    let none: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM group_block").fetch_one(&h.app.state.db).await.unwrap();
    assert_eq!(none, 0, "one import is no loop");
    import_without_a_fix(&mut h, 2).await;
    assert_eq!(h.hunt_state("French").await.0, "looping");

    let row: (i64, String, i64, String, i64, i64) = sqlx::query_as(
        "SELECT instance_id, kind, arr_id, release_group, imports, expires_at - created_at FROM group_block",
    )
    .fetch_one(&h.app.state.db)
    .await
    .unwrap();
    assert_eq!(
        row,
        (h.id, "movie".into(), 8, "flux".into(), 2, 30 * 86_400),
        "the movie, the group in lower case, 30 days"
    );

    // The item says so, and the list names the title.
    let d = h.app.send(common::get(&format!("/api/v1/items/{french}")).cookie(&cookie)).await.body;
    assert_eq!(d["upgrade_loop"]["blocked"][0]["release_group"], "flux");
    let id = d["upgrade_loop"]["blocked"][0]["id"].as_i64().unwrap();
    let list = h.app.send(common::get(&format!("/api/v1/instances/{}/group-blocks", h.id)).cookie(&cookie)).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.raw);
    assert_eq!(
        (
            list.body["total"].as_i64(),
            list.body["items"][0]["title"].as_str(),
            list.body["items"][0]["release_group"].as_str()
        ),
        (Some(1), Some("French"), Some("flux"))
    );
    // The list comes a page at a time, five when nothing is asked, newest first; a block that ended
    // and a title the library does not know are handled.
    let now = predatarr::now();
    for n in 0..6 {
        predatarr::db::group_block::put(
            &h.app.state.db,
            (h.id, "movie", 900 + n, "pg"),
            1,
            3,
            now + 10 + n,
            now + 9000,
        )
        .await
        .unwrap();
    }
    predatarr::db::group_block::put(&h.app.state.db, (h.id, "movie", 950, "old"), 1, 3, now + 99, now - 1)
        .await
        .unwrap();
    let path = format!("/api/v1/instances/{}/group-blocks", h.id);
    let first = h.app.send(common::get(&path).cookie(&cookie)).await.body;
    let ids = |v: &serde_json::Value| -> Vec<i64> {
        v["items"].as_array().unwrap().iter().map(|b| b["arr_id"].as_i64().unwrap()).collect()
    };
    assert_eq!((first["total"].as_i64(), ids(&first)), (Some(7), vec![905, 904, 903, 902, 901]), "{first}");
    assert_eq!(first["items"][0]["title"], json!(null));
    let second = h.app.send(common::get(&format!("{path}?offset=5")).cookie(&cookie)).await.body;
    assert_eq!((second["total"].as_i64(), ids(&second)), (Some(7), vec![900, 8]), "{second}");
    let two = h.app.send(common::get(&format!("{path}?limit=2&offset=6")).cookie(&cookie)).await.body;
    assert_eq!(ids(&two), vec![8]);
    let past = h.app.send(common::get(&format!("{path}?offset=50")).cookie(&cookie)).await.body;
    assert_eq!((past["total"].as_i64(), ids(&past)), (Some(7), vec![]));
    for bad in ["limit=0", "limit=201", "offset=-1", "limit=x"] {
        let r = h.app.send(common::get(&format!("{path}?{bad}")).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
    sqlx::query("DELETE FROM group_block WHERE release_group IN ('pg', 'old')").execute(&h.app.state.db).await.unwrap();
    let ai = h.app.send(common::get(&format!("/api/v1/ai/instances/{}/group-blocks", h.id))).await;
    assert_eq!(ai.status, StatusCode::UNAUTHORIZED, "the AI API wants its own key");

    // Lifted: gone from the item and the list; unknown and anonymous calls are refused.
    let anon = h.app.send(common::req(axum::http::Method::DELETE, &format!("/api/v1/group-blocks/{id}"))).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
    let gone = h
        .app
        .send(common::req(axum::http::Method::DELETE, &format!("/api/v1/group-blocks/{id}")).cookie(&cookie))
        .await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.raw);
    let again = h
        .app
        .send(common::req(axum::http::Method::DELETE, &format!("/api/v1/group-blocks/{id}")).cookie(&cookie))
        .await;
    assert_eq!(again.status, StatusCode::NOT_FOUND);
    let d = h.app.send(common::get(&format!("/api/v1/items/{french}")).cookie(&cookie)).await.body;
    assert_eq!(d["upgrade_loop"]["blocked"], json!([]));

    // Off (the default for an instance that exists): nothing is blocked.
    let mut off = Hunt::new(json!({ "loop_imports": 1, "max_attempts": 10 })).await;
    plain_french(&off).await;
    import_without_a_fix(&mut off, 1).await;
    assert_eq!(off.hunt_state("French").await.0, "looping");
    let none: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM group_block").fetch_one(&off.app.state.db).await.unwrap();
    assert_eq!(none, 0);
}

#[tokio::test]
async fn a_reset_ends_a_loop_and_zero_never_flags_one() {
    let mut h = Hunt::new(json!({ "loop_imports": 1, "loop_retry_after": 0, "max_attempts": 10 })).await;
    plain_french(&h).await;
    import_without_a_fix(&mut h, 1).await;
    assert_eq!(h.hunt_state("French").await.0, "looping");
    // With retries off, it stays a loop however long ago it began.
    sqlx::query("UPDATE item_hunt SET looped_at = 0").execute(&h.app.state.db).await.unwrap();
    h.tick(false).await;
    assert_eq!(h.hunt_state("French").await.0, "looping");
    let french = h.item("French").await;
    hdb::reset_items(&h.app.state.db, &[french], predatarr::now()).await.unwrap();
    assert_eq!(h.hunt_state("French").await.0, "idle");
    assert_eq!(outcomes::loop_imports(&h.app.state.db, french).await.unwrap(), 0);

    let mut off = Hunt::new(json!({ "loop_imports": 0, "max_attempts": 10 })).await;
    plain_french(&off).await;
    for n in 1..=3 {
        import_without_a_fix(&mut off, n).await;
    }
    assert_eq!(off.hunt_state("French").await.0, "cooldown", "0 turns loop detection off");
}

#[tokio::test]
async fn a_history_event_is_refetched_once_though_the_reads_overlap() {
    async fn refetches(h: &Hunt) -> usize {
        h.server.received_requests().await.unwrap().iter().filter(|r| r.url.path() == "/api/v3/movie/8").count()
    }
    let mut h = Hunt::new(json!({})).await;
    h.tick(true).await;
    mount_movie(&h, 8).await;
    let now = rfc3339(predatarr::now() + 1);
    let grab = json!({ "id": 1, "eventType": "grabbed", "date": now, "movieId": 8, "data": { "indexer": "NZBdemo" } });
    h.arr.set(|s| s.history = vec![grab]);
    h.tick(false).await;
    assert_eq!(refetches(&h).await, 1);
    // Every read overlaps the last, so the grab comes back: it is not refetched again.
    h.tick(false).await;
    h.tick(false).await;
    assert_eq!(refetches(&h).await, 1);
    // A new event is.
    h.arr.set(|s| s.history.push(json!({ "id": 2, "eventType": "downloadFolderImported", "date": now, "movieId": 8 })));
    h.tick(false).await;
    assert_eq!(refetches(&h).await, 2);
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
        long_shots: 0,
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
    for _ in 0..1200 {
        let hunts = h.app.send(common::get("/api/v1/hunts").cookie(&cookie)).await.body;
        if let Some(found) = hunts.as_array().unwrap().iter().find(|x| x["trigger"] == "manual") {
            manual = Some(found.clone());
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let manual = manual.expect("no manual hunt was dispatched");
    let by_item = h.app.send(common::get(&format!("/api/v1/hunts?item={frozen}")).cookie(&cookie)).await.body;
    // A reader that shows only counts asks for no names, and the count stays whole.
    let bare = h.app.send(common::get(&format!("/api/v1/hunts?item={frozen}&items=0")).cookie(&cookie)).await.body;
    assert_eq!(bare[0]["items"], serde_json::json!([]));
    assert_eq!(bare[0]["item_count"], by_item[0]["item_count"]);
    assert_eq!(
        h.app.send(common::get("/api/v1/hunts?items=26").cookie(&cookie)).await.status,
        axum::http::StatusCode::BAD_REQUEST,
    );
    assert!(
        by_item.as_array().unwrap().iter().all(|x| x["items"].as_array().unwrap().iter().any(|i| i["id"] == frozen))
    );
    assert!(!by_item.as_array().unwrap().is_empty());
    assert_eq!(manual["items"][0]["title"], "French Frozen");
    assert_eq!(manual["command"], "MoviesSearch");
    assert_eq!((manual["removed"].as_u64(), bare[0]["removed"].as_u64()), (Some(0), Some(0)));
    // An item deleted since is left out of the names and counted apart, not as "more".
    let gone: i64 = sqlx::query_scalar(
        "INSERT INTO hunt (instance_id, command, trigger, item_ids_json, search_units, state, created_at)
         VALUES (?, 'MoviesSearch', 'manual', ?, 1, 'finished', ?) RETURNING id",
    )
    .bind(h.id)
    .bind(json!([frozen, 987_654]).to_string())
    .bind(predatarr::now() + 60)
    .fetch_one(&h.app.state.db)
    .await
    .unwrap();
    let listed = h.app.send(common::get("/api/v1/hunts").cookie(&cookie)).await.body;
    let row = listed.as_array().unwrap().iter().find(|x| x["id"] == gone).expect("the hunt is listed");
    assert_eq!((row["item_count"].as_u64(), row["removed"].as_u64()), (Some(2), Some(1)), "{row}");
    assert_eq!(row["items"].as_array().unwrap().len(), 1, "{row}");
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

/// The instances `item.updated` was sent for since `events` was last drained.
fn items_updated(events: &mut tokio::sync::broadcast::Receiver<predatarr::hunt::Event>) -> Vec<i64> {
    std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|e| match e {
            predatarr::hunt::Event::ItemsUpdated { instance_id } => Some(instance_id),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn item_actions_tell_every_open_gui() {
    let h = Hunt::new(json!({})).await;
    let cookie = h.app.login().await;
    let french = h.item("French").await;
    let mut events = h.app.state.hunt.events.subscribe();
    // Another tab, another user or an API client changed the item: every open GUI refetches.
    for action in ["ignore", "unignore", "reset"] {
        let body = json!({ "action": action, "item_ids": [french] });
        let r = h.app.send(common::post("/api/v1/items/actions", body).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::OK, "{action}: {}", r.raw);
        assert_eq!(items_updated(&mut events), [h.id], "{action}");
    }
    // Nothing changed, nothing to tell: neither for an item no instance has, nor for an item the
    // action leaves as it was (one never hunted has no hunt state to reset).
    let missing = h.item("Missing").await;
    assert_eq!(h.hunt_state_opt("Missing").await, None);
    for (action, item) in [("unignore", 999_999), ("reset", missing)] {
        let body = json!({ "action": action, "item_ids": [item] });
        let r = h.app.send(common::post("/api/v1/items/actions", body).cookie(&cookie)).await;
        assert_eq!((r.status, r.body["affected"].clone()), (StatusCode::OK, json!(0)), "{action}");
        assert!(items_updated(&mut events).is_empty(), "{action}");
    }
}

#[tokio::test]
async fn the_worker_announces_an_ignore_that_runs_out() {
    let h = Hunt::new(json!({})).await;
    let cookie = h.app.login().await;
    let french = h.item("French").await;
    // A disabled instance: its worker neither syncs nor hunts, so nothing else sends item.updated.
    sqlx::query("UPDATE instance SET enabled = 0 WHERE id = ?").bind(h.id).execute(&h.app.state.db).await.unwrap();
    h.app.state.hunt.start(h.id);
    let until = predatarr::now() + 2;
    let body = json!({ "action": "ignore", "item_ids": [french], "until": until });
    let r = h.app.send(common::post("/api/v1/items/actions", body).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let mut events = h.app.state.hunt.events.subscribe();
    // The status turns from ignored back to violation with no write; the worker says so.
    let ended = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            match events.recv().await.unwrap() {
                predatarr::hunt::Event::ItemsUpdated { instance_id } if instance_id == h.id => break predatarr::now(),
                _ => {}
            }
        }
    })
    .await
    .expect("item.updated once the ignore ran out");
    assert!(ended >= until, "sent at {ended}, before the ignore ended at {until}");
    let item = h.app.send(common::get(&format!("/api/v1/items/{french}")).cookie(&cookie)).await.body;
    assert_eq!(item["item"]["status"], "violation");
}

#[tokio::test]
async fn an_ignore_asks_the_arr_nothing() {
    let h = Hunt::new(json!({})).await;
    let cookie = h.app.login().await;
    let french = h.item("French").await;
    // Idle but active: synced, a cycle just ran, nothing planned or outstanding. The history is
    // read from now on, so every tick asks the *arr.
    let now = predatarr::now();
    hdb::record_cycle(&h.app.state.db, h.id, now, None).await.unwrap();
    hdb::set_history_since(&h.app.state.db, h.id, now).await.unwrap();
    let before = h.server.received_requests().await.unwrap().len();
    let mut events = h.app.state.hunt.events.subscribe();
    h.app.state.hunt.start(h.id);
    // The worker's first tick, then it waits for the next cycle, 15 minutes away.
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            match events.recv().await.unwrap() {
                predatarr::hunt::Event::InstanceStatus { instance_id } if instance_id == h.id => break,
                _ => {}
            }
        }
    })
    .await
    .expect("the worker ticked");
    let ticked = h.server.received_requests().await.unwrap().len();
    assert!(ticked > before, "a tick reads the history");

    // An ignore that runs out in two seconds, and an unignore: the worker looks up when the
    // ignore ends and announces it, and does not tick for any of it.
    let until = predatarr::now() + 2;
    let body = json!({ "action": "ignore", "item_ids": [french], "until": until });
    let r = h.app.send(common::post("/api/v1/items/actions", body).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let mut events = h.app.state.hunt.events.subscribe();
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            match events.recv().await.unwrap() {
                predatarr::hunt::Event::ItemsUpdated { instance_id } if instance_id == h.id => break,
                _ => {}
            }
        }
    })
    .await
    .expect("item.updated once the ignore ran out");
    let body = json!({ "action": "unignore", "item_ids": [french] });
    let r = h.app.send(common::post("/api/v1/items/actions", body).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let requests = h.server.received_requests().await.unwrap();
    let late: Vec<String> = requests[ticked..].iter().map(|r| format!("{} {}", r.method, r.url.path())).collect();
    assert!(late.is_empty(), "the *arr was asked {late:?}");
}

#[tokio::test]
async fn a_hunt_can_be_started_ahead_of_the_schedule() {
    let h = Hunt::new(json!({})).await;
    let cookie = h.app.login().await;
    // A cycle just ran, so the schedule alone would not hunt for 15 minutes.
    hdb::record_cycle(&h.app.state.db, h.id, predatarr::now(), None).await.unwrap();
    let r = h.app.send(common::post(&format!("/api/v1/instances/{}/hunt", h.id), json!({})).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    for _ in 0..1200 {
        if !h.arr.posts().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let posts = h.arr.posts();
    assert_eq!(posts.len(), 1, "the forced cycle sent no search");
    assert_eq!(movie_ids(&posts[0]), [8, 9]);
    assert_eq!(h.hunts().await[0].trigger, "auto");
    let audit = h.app.send(common::get("/api/v1/audit").cookie(&cookie)).await.body;
    assert!(audit.to_string().contains("instance_hunt_started"), "{audit}");

    // Unknown and paused instances are refused.
    let missing = h.app.send(common::post("/api/v1/instances/9999/hunt", json!({})).cookie(&cookie)).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    lib::set_paused(&h.app.state.db, h.id, Some("user")).await.unwrap();
    let paused = h.app.send(common::post(&format!("/api/v1/instances/{}/hunt", h.id), json!({})).cookie(&cookie)).await;
    assert_eq!((paused.status, paused.code()), (StatusCode::CONFLICT, "instance_paused"));
    let anonymous = h.app.send(common::post(&format!("/api/v1/instances/{}/hunt", h.id), json!({}))).await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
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

/// Opens `/api/v1/events` on `router` with one credential header.
async fn open_events(router: &axum::Router, header: &str, value: &str) -> axum::body::Body {
    let resp = events_response(router, header, value).await;
    assert_eq!(resp.status(), StatusCode::OK);
    resp.into_body()
}

async fn events_response(router: &axum::Router, header: &str, value: &str) -> axum::response::Response {
    tower::ServiceExt::oneshot(
        router.clone(),
        axum::http::Request::builder()
            .uri("/api/v1/events")
            .header("host", common::HOST)
            .header(header, value)
            .extension(axum::extract::ConnectInfo(common::PEER.parse::<std::net::SocketAddr>().unwrap()))
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn the_event_stream_opts_out_of_proxy_buffering() {
    let app = common::app_with_user(&[]).await;
    let cookie = app.login().await;
    let resp = events_response(&app.router, "cookie", &cookie).await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()["content-type"], "text/event-stream");
    assert_eq!(resp.headers()["x-accel-buffering"], "no", "nginx would hold the events back");
}

/// Whether `body` ends within `limit`. Frames before the end (other tests' log lines) are skipped.
async fn ends_within(body: &mut axum::body::Body, limit: Duration) -> bool {
    use http_body_util::BodyExt;
    tokio::time::timeout(limit, async {
        while let Some(frame) = body.frame().await {
            frame.unwrap();
        }
    })
    .await
    .is_ok()
}

#[tokio::test]
async fn event_streams_end_on_shutdown() {
    let app = common::app_with_user(&[]).await;
    let cookie = app.login().await;
    let mut open = open_events(&app.router, "cookie", &cookie).await;
    assert!(!ends_within(&mut open, Duration::from_millis(200)).await, "the stream stays open");
    app.state.shutdown();
    assert!(ends_within(&mut open, Duration::from_secs(10)).await, "an open stream ends on shutdown");
    let mut late = open_events(&app.router, "cookie", &cookie).await;
    assert!(ends_within(&mut late, Duration::from_secs(10)).await, "one opened after it ends at once");
}

/// A router on `app`'s state whose event streams re-check their credentials every 100 ms.
fn quick_recheck(app: &common::TestApp) -> axum::Router {
    let mut st = app.state.clone();
    st.stream_recheck = Duration::from_millis(100);
    predatarr::http::router(st, None)
}

#[tokio::test]
async fn an_event_stream_pings_first_and_on_a_beat_events_do_not_push_back() {
    use http_body_util::BodyExt;
    let app = common::app_with_user(&[]).await;
    let mut st = app.state.clone();
    st.stream_ping = Duration::from_millis(100);
    let router = predatarr::http::router(st, None);
    let cookie = app.login().await;
    // A busy server: an event every 10 ms, never a beat's worth of quiet.
    let events = app.state.hunt.events.clone();
    let busy = tokio::spawn(async move {
        loop {
            let _ = events.send(predatarr::hunt::Event::InstanceStatus { instance_id: 1 });
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    let mut stream = open_events(&router, "cookie", &cookie).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    // The first event is a ping, though others were waiting: a client's silence watchdog holds
    // from the start.
    let first = tokio::time::timeout(Duration::from_secs(10), stream.frame()).await.unwrap().unwrap().unwrap();
    assert_eq!(first.into_data().unwrap(), "event: ping\ndata: {}\n\n");
    // And on every beat, however busy the stream is.
    let mut seen = String::new();
    let _ = tokio::time::timeout(Duration::from_secs(1), async {
        while let Some(frame) = stream.frame().await {
            if let Ok(data) = frame.unwrap().into_data() {
                seen.push_str(&String::from_utf8_lossy(&data));
            }
        }
    })
    .await;
    busy.abort();
    let (pings, others) = (seen.matches("event: ping\n").count(), seen.matches("event: instance.status\n").count());
    assert!(others >= 20, "the stream was busy: {others} events");
    assert!(pings >= 5, "{pings} pings in 1 s with a 100 ms beat");
}

#[tokio::test]
async fn an_event_stream_ends_with_its_session() {
    let app = common::app_with_user(&[]).await;
    let router = quick_recheck(&app);
    let db = &app.state.db;

    let a = app.login().await;
    let mut stream = open_events(&router, "cookie", &a).await;
    // The checks write nothing: an open tab doesn't keep an idle session alive.
    let hour_ago = predatarr::now() - 3600;
    sqlx::query("UPDATE session SET last_seen_at = ?").bind(hour_ago).execute(db).await.unwrap();
    assert!(!ends_within(&mut stream, Duration::from_millis(350)).await, "a live session keeps its stream");
    let seen: i64 = sqlx::query_scalar("SELECT last_seen_at FROM session").fetch_one(db).await.unwrap();
    assert_eq!(seen, hour_ago);
    let out = app.send(common::req(axum::http::Method::POST, "/api/v1/auth/logout").cookie(&a)).await;
    assert_eq!(out.status, StatusCode::NO_CONTENT);
    assert!(ends_within(&mut stream, Duration::from_secs(2)).await, "signing out ends it");

    let b = app.login().await;
    let mut stream = open_events(&router, "cookie", &b).await;
    sqlx::query("UPDATE session SET expires_at = ?").bind(predatarr::now()).execute(db).await.unwrap();
    assert!(ends_within(&mut stream, Duration::from_secs(2)).await, "expiry ends it");

    // Revoked from another session; the next login gets the freed row id, but not this stream.
    let other = app.login().await;
    let c = app.login().await;
    let mut stream = open_events(&router, "cookie", &c).await;
    let c_id: i64 = sqlx::query_scalar("SELECT MAX(id) FROM session").fetch_one(db).await.unwrap();
    let del =
        app.send(common::req(axum::http::Method::DELETE, &format!("/api/v1/sessions/{c_id}")).cookie(&other)).await;
    assert_eq!(del.status, StatusCode::NO_CONTENT);
    app.login().await;
    let reused: i64 = sqlx::query_scalar("SELECT MAX(id) FROM session").fetch_one(db).await.unwrap();
    assert_eq!(reused, c_id, "SQLite hands the id out again");
    assert!(ends_within(&mut stream, Duration::from_secs(2)).await, "revoking ends it");
}

#[tokio::test]
async fn an_event_stream_ends_when_its_api_key_is_revoked() {
    let app = common::app_with_user(&[]).await;
    let router = quick_recheck(&app);
    let cookie = app.login().await;
    let created = app.send(common::post("/api/v1/api-keys", json!({ "name": "script" })).cookie(&cookie)).await;
    assert_eq!(created.status, StatusCode::CREATED);
    let key = created.body["key"].as_str().unwrap();
    let mut stream = open_events(&router, "x-api-key", key).await;
    assert!(!ends_within(&mut stream, Duration::from_millis(350)).await, "a valid key keeps its stream");
    let path = format!("/api/v1/api-keys/{}", created.body["id"]);
    let del = app.send(common::req(axum::http::Method::DELETE, &path).cookie(&cookie)).await;
    assert_eq!(del.status, StatusCode::NO_CONTENT);
    assert!(ends_within(&mut stream, Duration::from_secs(2)).await, "revoking the key ends it");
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
async fn no_automatic_rescan_while_the_arr_does_not_analyse_files() {
    let mut h = Hunt::new(json!({ "batch_missing": 0, "batch_upgrade": 0 })).await;
    let db = h.app.state.db.clone();
    let french = h.item("French").await;
    sqlx::query("UPDATE finding SET media_info_missing = 1 WHERE item_id = ?").bind(french).execute(&db).await.unwrap();
    let analysis = |on: bool| {
        let db = db.clone();
        async move {
            sqlx::query("UPDATE arr_cache SET media_mgmt_json = ?")
                .bind(json!({ "importExtraFiles": false, "enableMediaInfo": on }).to_string())
                .execute(&db)
                .await
                .unwrap();
        }
    };
    analysis(false).await;
    h.tick(true).await;
    assert!(h.arr.posts().is_empty(), "a rescan cannot bring mediaInfo: {:?}", h.arr.posts());

    // A person's rescan still goes out.
    hdb::request_rescan(&db, &[french], predatarr::now()).await.unwrap();
    h.tick(true).await;
    assert_eq!(h.arr.posts(), [json!({ "name": "RescanMovie", "movieId": 8 })]);

    // Analysis on: the weekly rescans are back (after the one just made is old enough).
    plain_french(&h).await;
    h.arr.set(|s| s.status = "completed");
    h.tick(false).await;
    sqlx::query("UPDATE item_hunt SET last_rescan_at = NULL").execute(&db).await.unwrap();
    sqlx::query("UPDATE finding SET media_info_missing = 1 WHERE item_id = ?").bind(french).execute(&db).await.unwrap();
    analysis(true).await;
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), 2);
}

/// A rescan changes what the *arr knows about the file; the movie is read back as soon as the
/// command is done, not at the next full sync.
#[tokio::test]
async fn a_finished_rescan_is_read_back_at_once() {
    async fn reads(h: &Hunt) -> usize {
        h.server.received_requests().await.unwrap().iter().filter(|r| r.url.path() == "/api/v3/movie/2").count()
    }
    let mut h = Hunt::new(json!({ "batch_missing": 0, "batch_upgrade": 0 })).await;
    mount_movie(&h, 2).await;
    let dual = h.item("Dual").await;
    hdb::request_rescan(&h.app.state.db, &[dual], predatarr::now()).await.unwrap();
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), 1);
    h.tick(false).await;
    assert_eq!(reads(&h).await, 0, "the command is still running");
    h.arr.set(|s| s.status = "completed");
    h.tick(false).await;
    assert_eq!(reads(&h).await, 1, "done: the movie is read again");
    h.tick(false).await;
    assert_eq!(reads(&h).await, 1, "and only once");
}

#[tokio::test]
async fn the_daily_upgrade_cap_counts_real_upgrades_not_searches() {
    // Subtitle searches on: Eng Only (1), External Forced (5) and French (8) are upgrade candidates.
    let mut h = Hunt::new(json!({ "subtitle_fix": "search", "daily_upgrade_cap": 2, "item_cooldown": 3600 })).await;
    let upgrades = |h: &Hunt| {
        let db = h.app.state.db.clone();
        let id = h.id;
        async move { outcomes::upgrades_since(&db, id, 0).await.unwrap() }
    };
    h.tick(true).await;
    let first = movie_ids(&h.arr.posts()[0]);
    assert_eq!(first.len(), 3, "the missing movie plus 2 upgrades: {first:?}");
    assert!(first.contains(&9), "missing items don't count toward the upgrade cap");
    assert_eq!(h.hunts().await[0].search_units, 3, "search units still count everything");
    let running = upgrades(&h).await;
    assert_eq!((running.done(), running.searching), (0, 2), "a running search reserves, it hasn't upgraded");

    // The searches end without a grab: nothing was upgraded, so the third upgrade is searched.
    h.arr.set(|s| s.status = "completed");
    h.tick(false).await;
    assert_eq!(upgrades(&h).await, outcomes::Upgrades::default());
    h.tick(true).await;
    let posts = h.arr.posts();
    assert_eq!(posts.len(), 2, "searching alone doesn't use the cap");
    let third = movie_ids(&posts[1]);
    assert_eq!(third.len(), 1);
    assert!(!first.contains(&third[0]));

    // Its release is grabbed and imported: one real upgrade (the refetched file still violates).
    for m in fixture("radarr", "movie").as_array().unwrap() {
        Mock::given(method("GET"))
            .and(path(format!("/api/v3/movie/{}", m["id"])))
            .respond_with(ResponseTemplate::new(200).set_body_json(m.clone()))
            .with_priority(1)
            .mount(&h.server)
            .await;
    }
    let now = rfc3339(predatarr::now() + 1);
    let grab = |m: i64| json!({ "eventType": "grabbed", "date": now, "movieId": m, "data": { "indexer": "NZBdemo" } });
    let import = |m: i64| json!({ "eventType": "downloadFolderImported", "date": now, "movieId": m });
    h.arr.set(|s| s.history = vec![grab(third[0]), import(third[0])]);
    h.tick(false).await;
    let u = upgrades(&h).await;
    assert_eq!((u.imported, u.downloading, u.searching), (1, 0, 0), "{u:?}");
    assert_eq!(outcomes::upgrade_grabs(&h.app.state.db, h.id, 0).await.unwrap(), (1, 0), "the instance list's half");

    // Manual hunts are explicit requests: the cap doesn't limit them, and their grabs don't use it.
    let manual = h.item("Missing").await;
    let upgrade_left = first.iter().copied().find(|m| *m != 9).unwrap();
    let title = match upgrade_left {
        1 => "Eng Only",
        5 => "External Forced",
        _ => "French",
    };
    let item = h.item(title).await;
    hdb::queue_items(&h.app.state.db, &[item, manual], predatarr::now()).await.unwrap();
    h.tick(true).await;
    let posts = h.arr.posts();
    assert_eq!(posts.len(), 3);
    assert_eq!(movie_ids(&posts[2]), {
        let mut v = vec![upgrade_left, 9];
        v.sort_unstable();
        v
    });
    let now = rfc3339(predatarr::now() + 2);
    let grab = |m: i64| json!({ "eventType": "grabbed", "date": now, "movieId": m, "data": { "indexer": "NZBdemo" } });
    h.arr.set(|s| s.history = vec![grab(upgrade_left)]);
    h.tick(false).await;
    assert_eq!(upgrades(&h).await.done(), 1, "a manual hunt's grab is no automatic upgrade");

    // Another automatic upgrade still downloading fills the cap: nothing more is searched.
    let other = [1, 5, 8].into_iter().find(|m| *m != upgrade_left && *m != third[0]).unwrap();
    sqlx::query("UPDATE item_hunt SET state = 'idle', cooldown_until = NULL WHERE item_id IN (SELECT id FROM item WHERE arr_id = ?)")
        .bind(other)
        .execute(&h.app.state.db)
        .await
        .unwrap();
    h.tick(true).await;
    let posts = h.arr.posts();
    assert_eq!(posts.len(), 4);
    assert_eq!(movie_ids(&posts[3]), [other]);
    let now = rfc3339(predatarr::now() + 3);
    h.arr.set(|s| {
        s.history =
            vec![json!({ "eventType": "grabbed", "date": now, "movieId": other, "data": { "indexer": "NZBdemo" } })]
    });
    h.tick(false).await;
    let u = upgrades(&h).await;
    assert_eq!((u.imported, u.downloading), (1, 1), "{u:?}");
    sqlx::query("UPDATE item_hunt SET state = 'idle', cooldown_until = NULL WHERE item_id = ?")
        .bind(item)
        .execute(&h.app.state.db)
        .await
        .unwrap();
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), 4, "cap reached by real upgrades");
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
        long_shots: vec![],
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

// --- release checks ("is a fix out there?") ---------------------------------------

fn release(title: &str, languages: &[&str], rejected: bool, reasons: &[&str]) -> Value {
    json!({
        "title": title, "indexer": "NZBdemo", "size": 4_000_000_000i64,
        "quality": { "quality": { "id": 3, "name": "WEBDL-1080p", "source": "web", "resolution": 1080 } },
        "languages": languages.iter().map(|l| json!({ "id": 4, "name": l })).collect::<Vec<_>>(),
        "customFormatScore": 0, "rejected": rejected, "rejections": reasons,
    })
}

async fn mount_releases(h: &Hunt, movie: i64, status: u16, body: Value) {
    Mock::given(method("GET"))
        .and(path("/api/v3/release"))
        .and(wiremock::matchers::query_param("movieId", movie.to_string()))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .with_priority(1)
        .mount(&h.server)
        .await;
}

/// Start a check over the API and wait for it to finish.
async fn run_check(h: &Hunt, cookie: &str, item: i64) -> Value {
    let r = h.app.send(common::post(&format!("/api/v1/items/{item}/release-check"), json!({})).cookie(cookie)).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.raw);
    for _ in 0..1200 {
        let d = h.app.send(common::get(&format!("/api/v1/items/{item}")).cookie(cookie)).await.body;
        if d["release_check"]["running"] == json!(false) {
            return d["release_check"].clone();
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the check did not finish");
}

#[tokio::test]
async fn a_release_check_judges_the_releases_and_counts_as_a_search() {
    let h = Hunt::new(json!({})).await;
    let cookie = h.app.login().await;
    let french = h.item("French").await;
    mount_releases(
        &h,
        8,
        200,
        json!([
            release("French.2020.GERMAN.DL.1080p", &["German", "French"], false, &[]),
            release("French.2020.1080p", &["French"], false, &[]),
            release("French.2020.GERMAN.720p", &["German"], true, &["Not an upgrade for existing movie file"]),
        ]),
    )
    .await;
    let before = h.app.send(common::get(&format!("/api/v1/items/{french}")).cookie(&cookie)).await.body;
    assert_eq!(
        before["release_check"],
        json!({ "running": false, "queued": false, "error": null, "takeable_until": null, "last": null })
    );

    let c = run_check(&h, &cookie, french).await;
    let last = &c["last"];
    assert_eq!(c["error"], json!(null));
    assert_eq!(last["verdict"], "fixable");
    assert_eq!(last["current"], json!(true));
    assert_eq!(
        (last["total"].clone(), last["better"].clone(), last["grabbable"].clone()),
        (json!(3), json!(2), json!(1))
    );
    assert_eq!(last["best"]["title"], "French.2020.GERMAN.DL.1080p");
    assert_eq!(last["best"]["improves"], json!(["audio_language"]));

    // It cost one search unit, listed as a hunt of its own kind, and sent no command.
    assert_eq!(hdb::units_since(&h.app.state.db, h.id, 0).await.unwrap(), 1);
    assert_eq!(h.hunts().await[0].command, "ReleaseCheck");
    assert!(h.arr.posts().is_empty());
    // Nothing was touched on the item's hunt state.
    assert_eq!(h.hunt_state_opt("French").await, None);
}

/// `POST /api/v3/release`: grabs, and writes the grab into the history before it answers, as the real ones
/// do (docs/specs/release-check-probe).
struct Grab(Arr, u16);
impl Respond for Grab {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&req.body).unwrap();
        assert_eq!(body, json!({ "guid": "indexer/best", "indexerId": 3 }));
        if self.1 == 200 {
            let at = rfc3339(predatarr::now());
            let grab = json!({ "eventType": "grabbed", "date": at, "movieId": 8, "downloadId": "took", "data": { "indexer": "NZBdemo" } });
            self.0.set(|s| s.history.push(grab));
        }
        ResponseTemplate::new(self.1).set_body_json(json!({}))
    }
}

async fn mount_grab(h: &Hunt, status: u16) {
    Mock::given(method("POST"))
        .and(path("/api/v3/release"))
        .respond_with(Grab(h.arr.clone(), status))
        .with_priority(1)
        .up_to_n_times(1)
        .mount(&h.server)
        .await;
}

fn named(mut release: Value, guid: &str) -> Value {
    release["guid"] = json!(guid);
    release["indexerId"] = json!(3);
    release
}

#[tokio::test]
async fn the_release_a_check_found_can_be_taken_once_and_is_followed() {
    let mut h = Hunt::new(json!({})).await;
    let cookie = h.app.login().await;
    let french = h.item("French").await;
    plain_french(&h).await;
    h.tick(false).await; // sets the history checkpoint
    let take = || common::post(&format!("/api/v1/items/{french}/release-check/take"), json!({}));
    let r = h.app.send(take().cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "release_gone"), "nothing was checked");
    mount_releases(
        &h,
        8,
        200,
        json!([
            named(release("French.2020.GERMAN.2160p", &["German"], true, &["Not wanted"]), "indexer/refused"),
            named(release("French.2020.GERMAN.DL.1080p", &["German"], false, &[]), "indexer/best"),
        ]),
    )
    .await;
    let c = run_check(&h, &cookie, french).await;
    let left = c["takeable_until"].as_i64().unwrap() - predatarr::now();
    assert!((28 * 60..=29 * 60).contains(&left), "{left}");
    assert!(!c.to_string().contains("indexer/best"), "the guid may be a link of the indexer");
    let units = hdb::units_since(&h.app.state.db, h.id, 0).await.unwrap();

    // The indexer had lost it: it may be tried again.
    mount_grab(&h, 409).await;
    let r = h.app.send(take().cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::BAD_GATEWAY, "release_refused"));
    assert_eq!(h.hunt_state_opt("French").await, None);

    mount_grab(&h, 200).await;
    assert_eq!(h.app.send(take()).await.status, StatusCode::UNAUTHORIZED);
    let r = h.app.send(take().cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let hunt = &h.hunts().await[0];
    assert_eq!((hunt.command.as_str(), hunt.trigger.as_str(), hunt.search_units), ("ReleaseGrab", "manual", 0));
    assert_eq!(hdb::units_since(&h.app.state.db, h.id, 0).await.unwrap(), units, "taking it costs no search");
    let r = h.app.send(take().cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "release_gone"), "a second press takes nothing");

    h.tick(false).await;
    assert_eq!(h.hunt_state("French").await.0, "grabbed");
    // Another check may find one, but not while this download is on its way.
    let c = run_check(&h, &cookie, french).await;
    assert!(c["takeable_until"].is_i64());
    let r = h.app.send(take().cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "already_downloading"));
}

#[tokio::test]
async fn a_release_the_arr_rejects_or_has_forgotten_is_not_taken() {
    let h = Hunt::new(json!({})).await;
    let cookie = h.app.login().await;
    let (french, missing) = (h.item("French").await, h.item("Missing").await);
    let take = |item: i64| common::post(&format!("/api/v1/items/{item}/release-check/take"), json!({}));
    let rejected = named(release("French.2020.GERMAN.1080p", &["German"], true, &["Not wanted"]), "indexer/best");
    mount_releases(&h, 8, 200, json!([rejected])).await;
    let c = run_check(&h, &cookie, french).await;
    assert_eq!((&c["last"]["verdict"], &c["takeable_until"]), (&json!("rejected"), &json!(null)));
    let r = h.app.send(take(french).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "release_gone"));

    // The *arr restarted since and has forgotten the list: the offer goes with it.
    let good = named(release("Missing.2020.GERMAN.1080p", &["German"], false, &[]), "indexer/best");
    mount_releases(&h, 9, 200, json!([good])).await;
    assert!(run_check(&h, &cookie, missing).await["takeable_until"].is_i64());
    mount_grab(&h, 404).await;
    let r = h.app.send(take(missing).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "release_gone"));
    let d = h.app.send(common::get(&format!("/api/v1/items/{missing}")).cookie(&cookie)).await.body;
    assert_eq!(d["release_check"]["takeable_until"], json!(null));
}

/// Wait until no item of the instance is running or waiting for a check.
async fn wait_for_checks(h: &Hunt, items: &[i64]) {
    for _ in 0..1200 {
        if items.iter().all(|i| !h.app.state.hunt.is_checking(h.id, *i) && !h.app.state.hunt.is_check_queued(*i)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the checks did not finish");
}

#[tokio::test]
async fn many_items_are_checked_one_after_the_other_within_the_limits() {
    let h = Hunt::new(json!({ "hourly_search_cap": 3 })).await;
    let cookie = h.app.login().await;
    let (french, missing, eng) = (h.item("French").await, h.item("Missing").await, h.item("Eng Only").await);
    for movie in [8, 9, 1] {
        mount_releases(&h, movie, 200, json!([release("Any.2020.GERMAN.1080p", &["German"], false, &[])])).await;
    }
    // One of them was checked a moment ago on the same file: it is not asked again.
    stored_check(&h, "Missing", "fixable", 60, None).await;
    let post = |ids: Value| common::post("/api/v1/items/release-checks", json!({ "item_ids": ids })).cookie(&cookie);
    let r = h.app.send(post(json!([french, missing, eng]))).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.raw);
    assert_eq!((r.body["started"].clone(), r.body["fresh"].clone()), (json!(2), json!(1)));
    wait_for_checks(&h, &[french, missing, eng]).await;
    // Two checks, two search units; both items show a result, and the cap (3) is not passed.
    assert_eq!(hdb::units_since(&h.app.state.db, h.id, 0).await.unwrap(), 2);
    for item in [french, eng] {
        let d = h.app.send(common::get(&format!("/api/v1/items/{item}")).cookie(&cookie)).await.body;
        assert_eq!(d["release_check"]["last"]["verdict"], "fixable", "{item}");
    }
    // The rows carry the verdict too.
    let list = h.app.send(common::get("/api/v1/items?limit=50").cookie(&cookie)).await;
    let verdicts: Vec<_> = list.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| !i["release_check"].is_null())
        .map(|i| (i["title"].as_str().unwrap().to_owned(), i["release_check"]["current"].clone()))
        .collect();
    assert_eq!(verdicts.len(), 3, "{verdicts:?}");
    assert!(verdicts.iter().all(|(_, current)| current == &json!(true)));

    // A second batch: one item was just checked, one has nothing to fix.
    let dual = h.item("Dual").await;
    let r = h.app.send(post(json!([dual, french]))).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.raw);
    assert_eq!(
        (r.body["started"].clone(), r.body["fresh"].clone(), r.body["ineligible"].clone()),
        (json!(0), json!(1), json!(1))
    );
    // Bad input is refused.
    for bad in [json!([]), json!([0]), Value::Array((1..=21).map(Value::from).collect())] {
        let r = h.app.send(post(bad)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.raw);
    }
}

#[tokio::test]
async fn rejected_releases_are_explained() {
    let h = Hunt::new(json!({})).await;
    let cookie = h.app.login().await;
    let french = h.item("French").await;
    mount_releases(
        &h,
        8,
        200,
        json!([
            release("A.GERMAN", &["German"], true, &["Not an upgrade for existing movie file"]),
            release("B.GERMAN", &["German"], true, &["Not an upgrade for existing movie file", "Blocklisted"]),
        ]),
    )
    .await;
    let last = run_check(&h, &cookie, french).await["last"].clone();
    assert_eq!(last["verdict"], "rejected");
    assert_eq!(last["rejections"][0], json!({ "reason": "Not an upgrade for existing movie file", "count": 2 }));
    assert_eq!(last["best"]["rejected"], json!(true));
}

#[tokio::test]
async fn a_failing_check_is_never_retried_and_reports_the_error() {
    let h = Hunt::new(json!({})).await;
    let cookie = h.app.login().await;
    let french = h.item("French").await;
    mount_releases(&h, 8, 503, json!([])).await;
    let c = run_check(&h, &cookie, french).await;
    assert_eq!(c["error"], "instance_error");
    assert_eq!(c["last"], json!(null));
    let asked =
        h.server.received_requests().await.unwrap().iter().filter(|r| r.url.path() == "/api/v3/release").count();
    assert_eq!(asked, 1, "a retry would repeat the search at the indexers");
}

#[tokio::test]
async fn a_check_is_refused_when_it_cannot_help_or_the_caps_are_spent() {
    let h = Hunt::new(json!({ "hourly_search_cap": 1 })).await;
    let cookie = h.app.login().await;
    let post = |item: i64| common::post(&format!("/api/v1/items/{item}/release-check"), json!({}));
    let ok_item: i64 = sqlx::query_scalar("SELECT item_id FROM finding WHERE status = 'ok' LIMIT 1")
        .fetch_one(&h.app.state.db)
        .await
        .unwrap();
    let r = h.app.send(post(ok_item).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "nothing_to_fix"));
    assert_eq!(h.app.send(post(999_999).cookie(&cookie)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(h.app.send(post(1)).await.status, StatusCode::UNAUTHORIZED);

    let french = h.item("French").await;
    mount_releases(&h, 8, 200, json!([])).await;
    let c = run_check(&h, &cookie, french).await;
    assert_eq!(c["last"]["verdict"], "no_releases");
    let r = h.app.send(post(french).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::TOO_MANY_REQUESTS, "search_cap_reached"));

    h.app.state.hunt.stop(h.id);
    sqlx::query("UPDATE instance SET paused_reason = 'user' WHERE id = ?")
        .bind(h.id)
        .execute(&h.app.state.db)
        .await
        .unwrap();
    let r = h.app.send(post(french).cookie(&cookie)).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "instance_paused"));
}

#[tokio::test]
async fn only_one_check_runs_per_instance() {
    let h = Hunt::new(json!({})).await;
    let cookie = h.app.login().await;
    let (french, missing) = (h.item("French").await, h.item("Missing").await);
    Mock::given(method("GET"))
        .and(path("/api/v3/release"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])).set_delay(Duration::from_millis(400)))
        .with_priority(1)
        .mount(&h.server)
        .await;
    let post = |item: i64| common::post(&format!("/api/v1/items/{item}/release-check"), json!({}));
    assert_eq!(h.app.send(post(french).cookie(&cookie)).await.status, StatusCode::ACCEPTED);
    let busy = h.app.send(post(missing).cookie(&cookie)).await;
    assert_eq!((busy.status, busy.code()), (StatusCode::CONFLICT, "check_running"));
    let d = h.app.send(common::get(&format!("/api/v1/items/{french}")).cookie(&cookie)).await.body;
    assert_eq!(d["release_check"]["running"], json!(true));
    let d = h.app.send(common::get(&format!("/api/v1/items/{missing}")).cookie(&cookie)).await.body;
    assert_eq!(d["release_check"]["running"], json!(false), "only the checked item shows as running");
    // Once it ends the slot is free again.
    for _ in 0..1200 {
        if h.app.send(post(missing).cookie(&cookie)).await.status == StatusCode::ACCEPTED {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the instance stayed busy");
}

/// Store a check as if it ran `age` seconds ago on the item's current file.
async fn stored_check(h: &Hunt, title: &str, verdict: &str, age: i64, file_id: Option<i64>) {
    let item = h.item(title).await;
    let current: i64 =
        sqlx::query_scalar("SELECT COALESCE(json_extract(file_json, '$.file_id'), 0) FROM item WHERE id = ?")
            .bind(item)
            .fetch_one(&h.app.state.db)
            .await
            .unwrap();
    predatarr::db::probes::put(
        &h.app.state.db,
        &predatarr::db::probes::CheckRow {
            item_id: item,
            checked_at: predatarr::now() - age,
            file_id: file_id.unwrap_or(current),
            verdict: verdict.into(),
            total: 3,
            better: 0,
            grabbable: 0,
            unverifiable: 0,
            detail_json: "{}".into(),
        },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn fresh_checks_steer_the_cycle() {
    // Without checks the cycle searches French (audio) and Missing together.
    let mut h = Hunt::new(json!({})).await;
    stored_check(&h, "French", "nothing_better", 60, None).await;
    h.tick(true).await;
    let posts = h.arr.posts();
    assert_eq!(posts.len(), 1);
    assert_eq!(movie_ids(&posts[0]), [9], "French is skipped: a search would find nothing it can use");
    assert!(h.hunt_state_opt("French").await.is_none());

    // Switched off, or stale, or about another file: the check is ignored.
    for (setting, age, file) in [(false, 60, None), (true, 4 * 86_400, None), (true, 60, Some(999))] {
        let mut h = Hunt::new(json!({ "use_release_checks": setting })).await;
        stored_check(&h, "French", "rejected", age, file).await;
        h.tick(true).await;
        assert_eq!(movie_ids(&h.arr.posts()[0]), [8, 9], "setting={setting} age={age} file={file:?}");
    }

    // An unverifiable check does not skip anything.
    let mut h = Hunt::new(json!({})).await;
    stored_check(&h, "French", "unverifiable", 60, None).await;
    h.tick(true).await;
    assert_eq!(movie_ids(&h.arr.posts()[0]), [8, 9]);
}

#[tokio::test]
async fn items_with_a_grabbable_release_go_first() {
    // Subtitle searches are on, so several upgrades compete for one slot per cycle.
    let mut h = Hunt::new(json!({ "subtitle_fix": "search", "batch_upgrade": 1, "batch_missing": 0 })).await;
    let first = {
        let mut probe = Hunt::new(json!({ "subtitle_fix": "search", "batch_upgrade": 1, "batch_missing": 0 })).await;
        probe.tick(true).await;
        movie_ids(&probe.arr.posts()[0])
    };
    assert_eq!(first.len(), 1);
    // Mark an upgrade the cycle would not pick first as fixable: it jumps the queue.
    let others = ["Eng Only", "External Forced", "French"];
    let mut chosen = None;
    for t in others {
        let id: i64 = h.item(t).await;
        let arr_id: i64 = sqlx::query_scalar("SELECT arr_id FROM item WHERE id = ?")
            .bind(id)
            .fetch_one(&h.app.state.db)
            .await
            .unwrap();
        if arr_id != first[0] {
            chosen = Some((t, arr_id));
            break;
        }
    }
    let (title, arr_id) = chosen.unwrap();
    stored_check(&h, title, "fixable", 60, None).await;
    h.tick(true).await;
    assert_eq!(movie_ids(&h.arr.posts()[0]), [arr_id]);
}

// --- Bazarr subtitles --------------------------------------------------------------

use common::bazarr::{self, Bazarr};

/// A hunt whose instance fetches subtitles through a mock Bazarr that wants German
/// for "Eng Only" (movie 1) and "External Forced" (movie 5).
struct BzHunt {
    h: Hunt,
    bz: Bazarr,
    bz_server: MockServer,
}

impl BzHunt {
    async fn new(settings: Value) -> Self {
        let mut s = json!({ "subtitle_fix": "bazarr", "batch_missing": 0, "batch_upgrade": 0, "hunt_quality": false });
        s.as_object_mut().unwrap().extend(settings.as_object().unwrap().clone());
        let h = Hunt::new(json!({})).await;
        let bz_server = MockServer::start().await;
        let bz = bazarr::mount(&bz_server).await;
        bz.set(|s| {
            s.movies.insert(1, (1, vec!["de"]));
            s.movies.insert(5, (1, vec!["de"]));
        });
        let enc = h.app.state.key.encrypt(bazarr::KEY.as_bytes(), &predatarr::db::bazarr::api_key_aad(h.id));
        predatarr::db::bazarr::put(
            &h.app.state.db,
            h.id,
            &format!("{}/", bz_server.uri()),
            &enc,
            true,
            predatarr::now(),
        )
        .await
        .unwrap();
        let inst = lib::get_instance(&h.app.state.db, h.id).await.unwrap().unwrap();
        let merged = InstanceSettings::from_db(&inst.settings_json).patched(&s).unwrap();
        sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
            .bind(serde_json::to_string(&merged).unwrap())
            .bind(h.id)
            .execute(&h.app.state.db)
            .await
            .unwrap();
        mount_movie(&h, 1).await;
        mount_movie(&h, 5).await;
        Self { h, bz, bz_server }
    }

    /// Pretend Bazarr was asked a while ago.
    async fn age_hunts(&self, secs: i64) {
        sqlx::query("UPDATE hunt SET dispatched_at = dispatched_at - ?, created_at = created_at - ? WHERE command = 'BazarrSearch'")
            .bind(secs)
            .bind(secs)
            .execute(&self.h.app.state.db)
            .await
            .unwrap();
    }

    async fn note(&self, title: &str) -> Option<String> {
        let id = self.h.item(title).await;
        sqlx::query_scalar("SELECT note FROM item_hunt WHERE item_id = ?")
            .bind(id)
            .fetch_optional(&self.h.app.state.db)
            .await
            .unwrap()
            .flatten()
    }

    async fn bazarr_hunts(&self) -> Vec<hdb::HuntRow> {
        self.h.hunts().await.into_iter().filter(|x| x.command == "BazarrSearch").collect()
    }
}

/// Serve one movie of the fixture library on `GET /api/v3/movie/{id}` (a refetch reads it).
async fn mount_movie(h: &Hunt, id: i64) {
    let movie = fixture("radarr", "movie").as_array().unwrap().iter().find(|m| m["id"] == id).unwrap().clone();
    Mock::given(method("GET"))
        .and(path(format!("/api/v3/movie/{id}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(movie))
        .with_priority(2)
        .mount(&h.server)
        .await;
}

/// Radarr will list a German subtitle next to "Eng Only" once asked to look at the folder.
async fn radarr_has_german_for_eng_only(h: &Hunt) {
    Mock::given(method("GET"))
        .and(path("/api/v3/extrafile"))
        .and(wiremock::matchers::query_param("movieId", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            { "movieId": 1, "movieFileId": 101, "relativePath": "Eng Only (2020).de.srt", "extension": ".srt",
              "languageTags": [], "type": "subtitle", "id": 11 }
        ])))
        .with_priority(1)
        .mount(&h.server)
        .await;
    let movie = fixture("radarr", "movie").as_array().unwrap().iter().find(|m| m["id"] == 1).unwrap().clone();
    Mock::given(method("GET"))
        .and(path("/api/v3/movie/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(movie))
        .with_priority(1)
        .mount(&h.server)
        .await;
}

#[tokio::test]
async fn bazarr_fetches_the_missing_subtitle_and_the_item_resolves() {
    let mut b = BzHunt::new(json!({})).await;
    b.h.tick(true).await;

    // Bazarr was asked for German for both subtitle findings; the *arr was sent nothing.
    let mut patches = b.bz.patches();
    patches.sort();
    assert_eq!(
        patches,
        [
            "/api/movies/subtitles?radarrid=1&language=de&forced=False&hi=False",
            "/api/movies/subtitles?radarrid=5&language=de&forced=False&hi=False",
        ]
    );
    assert!(b.h.arr.posts().is_empty(), "{:?}", b.h.arr.posts());
    let hunts = b.bazarr_hunts().await;
    assert_eq!(hunts.len(), 1);
    assert_eq!((hunts[0].state.as_str(), hunts[0].search_units, hunts[0].trigger.as_str()), ("dispatched", 0, "auto"));
    assert_eq!(hunts[0].arr_command_id, None);
    assert_eq!(b.h.hunt_state("Eng Only").await.0, "dispatched");
    assert_eq!(hdb::units_since(&b.h.app.state.db, b.h.id, 0).await.unwrap(), 0, "Bazarr costs no search units");

    // Too early to judge: nothing changes.
    b.h.tick(false).await;
    assert_eq!(b.bazarr_hunts().await[0].state, "dispatched");

    // A while later Bazarr has the subtitles; Radarr sees one of them once it rescans.
    radarr_has_german_for_eng_only(&b.h).await;
    b.h.arr.set(|s| s.status = "completed");
    b.age_hunts(120).await;
    b.h.tick(false).await;

    let hunt = &b.bazarr_hunts().await[0];
    assert_eq!(hunt.state, "completed");
    assert_eq!(hunt.outcome()["items"], 2);
    assert_eq!(hunt.outcome()["still_violating"], 1, "External Forced is not visible to Radarr");
    assert_eq!(b.h.hunt_state("Eng Only").await.0, "resolved");
    let status: String = sqlx::query_scalar("SELECT status FROM finding WHERE item_id = ?")
        .bind(b.h.item("Eng Only").await)
        .fetch_one(&b.h.app.state.db)
        .await
        .unwrap();
    assert_eq!(status, "ok", "the new subtitle was read and the item re-evaluated");
    assert!(
        b.h.arr.posts().iter().any(|p| p["name"] == "RescanMovie" && p["movieId"] == 1),
        "Radarr was asked to look"
    );

    // The other one was downloaded by Bazarr but Radarr still doesn't list it: an attempt, with the reason.
    let (state, attempts, _) = b.h.hunt_state("External Forced").await;
    assert_eq!((state.as_str(), attempts), ("cooldown", 1));
    assert_eq!(b.note("External Forced").await.as_deref(), Some("bazarr_not_visible"));

    // The outcome report credits the subtitle download.
    let by: Option<String> = sqlx::query_scalar("SELECT fixed_by FROM item_outcome WHERE item_id = ?")
        .bind(b.h.item("Eng Only").await)
        .fetch_one(&b.h.app.state.db)
        .await
        .unwrap();
    assert_eq!(by.as_deref(), Some("subtitle"));
    // Resolved items are not asked again.
    b.h.tick(true).await;
    assert_eq!(b.bz.patches().len(), 2);
}

#[tokio::test]
async fn bazarr_that_finds_nothing_is_an_attempt_with_a_reason() {
    let mut b = BzHunt::new(json!({ "max_attempts": 2 })).await;
    b.bz.set(|s| s.fix_on_patch = false);
    b.h.tick(true).await;
    assert_eq!(b.bz.patches().len(), 2);

    // Still busy a minute later: keep waiting.
    b.bz.set(|s| s.idle = Some(false));
    b.age_hunts(60).await;
    b.h.tick(false).await;
    assert_eq!(b.bazarr_hunts().await[0].state, "dispatched");

    // Bazarr's queue empties without the subtitle: that ends it.
    b.bz.set(|s| s.idle = Some(true));
    b.h.arr.set(|s| s.status = "completed");
    b.h.tick(false).await;
    let hunt = &b.bazarr_hunts().await[0];
    assert_eq!(hunt.state, "completed");
    assert_eq!(hunt.outcome()["still_violating"], 2);
    assert_eq!(hunt.outcome()["bazarr"]["gave_up"], json!(true));
    let (state, attempts, until) = b.h.hunt_state("Eng Only").await;
    assert_eq!((state.as_str(), attempts), ("cooldown", 1));
    assert!(until.unwrap() > predatarr::now() + 6 * 86_400);
    assert_eq!(b.note("Eng Only").await.as_deref(), Some("bazarr_no_subtitle"));
}

#[tokio::test]
async fn a_bazarr_that_stops_answering_is_no_failed_attempt() {
    let mut b = BzHunt::new(json!({ "bazarr_wait": 120, "max_attempts": 1 })).await;
    b.h.tick(true).await;
    assert_eq!(b.bz.patches().len(), 2);
    b.bz_server.reset().await;
    b.h.arr.set(|s| s.status = "completed");
    b.age_hunts(60).await;
    b.h.tick(false).await;
    assert_eq!(b.bazarr_hunts().await[0].state, "dispatched", "it may come back");
    b.age_hunts(120).await;
    b.h.tick(false).await;
    assert_eq!(b.bazarr_hunts().await[0].state, "completed");
    let (state, attempts, _) = b.h.hunt_state("Eng Only").await;
    assert_eq!((state.as_str(), attempts), ("cooldown", 0), "nobody knows whether it found one");
    assert_eq!(b.note("Eng Only").await.as_deref(), Some("bazarr_unreachable"));
}

#[tokio::test]
async fn an_older_bazarr_without_a_job_queue_is_waited_out() {
    let mut b = BzHunt::new(json!({ "bazarr_wait": 120 })).await;
    b.bz.set(|s| {
        s.fix_on_patch = false;
        s.idle = None;
    });
    b.h.tick(true).await;
    b.age_hunts(100).await;
    b.h.tick(false).await;
    assert_eq!(b.bazarr_hunts().await[0].state, "dispatched", "no job queue to consult: wait for the time limit");
    b.age_hunts(30).await;
    b.h.arr.set(|s| s.status = "completed");
    b.h.tick(false).await;
    assert_eq!(b.bazarr_hunts().await[0].state, "completed");
}

#[tokio::test]
async fn items_bazarr_cannot_fix_are_counted_without_asking_it() {
    let mut b = BzHunt::new(json!({})).await;
    b.bz.set(|s| {
        // Movie 1: Bazarr's profile has no German at all. Movie 5: Bazarr doesn't know it.
        s.movies.insert(1, (2, vec![]));
        s.profiles.insert(2, vec!["en"]);
        s.movies.remove(&5);
    });
    b.h.tick(true).await;
    assert!(b.bz.patches().is_empty());
    assert!(b.bazarr_hunts().await.is_empty());
    let (state, attempts, _) = b.h.hunt_state("Eng Only").await;
    assert_eq!((state.as_str(), attempts), ("cooldown", 1), "a profile without the language can never work");
    assert_eq!(b.note("Eng Only").await.as_deref(), Some("bazarr_profile_mismatch"));
    let (state, attempts, _) = b.h.hunt_state("External Forced").await;
    assert_eq!((state.as_str(), attempts), ("cooldown", 0), "Bazarr may simply not have synced it yet");
    assert_eq!(b.note("External Forced").await.as_deref(), Some("bazarr_unknown_item"));
}

#[tokio::test]
async fn bazarr_already_holding_the_subtitle_only_needs_the_arr_to_look() {
    let mut b = BzHunt::new(json!({})).await;
    // Nothing missing for Eng Only: Bazarr has the German subtitle, Radarr hasn't seen it.
    b.bz.set(|s| {
        s.movies.insert(1, (1, vec![]));
        s.movies.remove(&5);
    });
    radarr_has_german_for_eng_only(&b.h).await;
    b.h.arr.set(|s| s.status = "completed");
    b.h.tick(true).await;
    assert!(b.bz.patches().is_empty(), "nothing to ask Bazarr");
    assert_eq!(b.h.hunt_state("Eng Only").await.0, "resolved");
    assert!(b.h.arr.posts().iter().any(|p| p["name"] == "RescanMovie"));
}

#[tokio::test]
async fn bazarr_hunts_obey_the_schedule_the_daily_limit_and_manual_requests() {
    // A closed window stops the cycle's own picks…
    let mut b = BzHunt::new(around_now("never_within")).await;
    b.h.tick(true).await;
    assert!(b.bz.patches().is_empty());
    // …but not a person's request.
    let id = b.h.item("Eng Only").await;
    hdb::queue_items(&b.h.app.state.db, &[id], predatarr::now()).await.unwrap();
    b.h.tick(false).await;
    assert_eq!(b.bz.patches().len(), 1);
    let hunts = b.bazarr_hunts().await;
    assert_eq!(hunts[0].trigger, "manual");
    assert!(b.h.arr.posts().is_empty(), "a subtitle-only manual hunt does not search for a new release");

    // The daily limit counts items asked of Bazarr.
    let mut limited = BzHunt::new(json!({ "bazarr_daily_cap": 1 })).await;
    limited.h.tick(true).await;
    assert_eq!(limited.bz.patches().len(), 1);
    limited.age_hunts(120).await;
    limited.h.arr.set(|s| s.status = "completed");
    limited.h.tick(false).await;
    limited.h.tick(true).await;
    assert_eq!(limited.bz.patches().len(), 1, "the limit is spent for the day");

    // A batch of 0 turns the cycle's picks off.
    let mut off = BzHunt::new(json!({ "bazarr_batch": 0 })).await;
    off.h.tick(true).await;
    assert!(off.bz.patches().is_empty());
}

#[tokio::test]
async fn bazarr_errors_are_recorded_and_a_request_is_not_retried_every_tick() {
    let mut b = BzHunt::new(json!({})).await;
    b.bz.set(|s| s.list_status = 500);
    let id = b.h.item("Eng Only").await;
    hdb::queue_items(&b.h.app.state.db, &[id], predatarr::now()).await.unwrap();
    b.h.tick(true).await;
    assert!(b.bz.patches().is_empty());
    let row = predatarr::db::bazarr::get(&b.h.app.state.db, b.h.id).await.unwrap().unwrap();
    assert_eq!(row.last_error.as_deref(), Some("bazarr_error"));
    assert_eq!(b.note("Eng Only").await.as_deref(), Some("bazarr_unreachable"));
    assert_eq!(b.h.hunt_state("Eng Only").await.0, "idle", "the request went back instead of looping");
    let before = b.bz_server.received_requests().await.unwrap().len();
    b.h.tick(false).await;
    assert_eq!(b.bz_server.received_requests().await.unwrap().len(), before, "no new request on the next tick");

    // Recovery: the next cycle asks again and the error clears.
    b.bz.set(|s| s.list_status = 200);
    b.h.tick(true).await;
    assert_eq!(b.bz.patches().len(), 2);
    let row = predatarr::db::bazarr::get(&b.h.app.state.db, b.h.id).await.unwrap().unwrap();
    assert_eq!(row.last_error, None);
}

#[tokio::test]
async fn a_refused_request_sends_the_items_back() {
    let mut b = BzHunt::new(json!({})).await;
    b.bz.set(|s| s.patch_status = 500);
    b.h.tick(true).await;
    let hunts = b.bazarr_hunts().await;
    assert_eq!(hunts[0].state, "dispatch_failed");
    assert_eq!(b.h.hunt_state("Eng Only").await.0, "idle");
    assert_eq!(hdb::bazarr_items_since(&b.h.app.state.db, b.h.id, 0).await.unwrap(), 0, "a refused hunt isn't counted");
}

#[tokio::test]
async fn a_bazarr_hunt_does_not_hold_back_the_arr_and_bazarr_stays_out_of_other_modes() {
    // Both at once: German audio missing for French goes to the *arr, subtitles to Bazarr.
    let mut b = BzHunt::new(json!({ "batch_upgrade": 5, "hunt_audio": true })).await;
    b.h.tick(true).await;
    assert_eq!(b.bz.patches().len(), 2);
    let posts = b.h.arr.posts();
    assert_eq!(posts.len(), 1, "{posts:?}");
    assert_eq!(movie_ids(&posts[0]), [8], "only the audio finding is searched in the *arr: {posts:?}");

    // Without choosing Bazarr, nothing is sent to it.
    let mut off = BzHunt::new(json!({ "subtitle_fix": "report" })).await;
    off.h.tick(true).await;
    assert!(off.bz_server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_hunt_clears_the_indexer_cache_for_the_items_it_searches() {
    use predatarr::db::indexers as idx;
    let mut h = Hunt::new(json!({})).await;
    let db = h.app.state.db.clone();
    let new = idx::NewIndexer {
        name: "mock",
        protocol: "torrent",
        base_url: "http://127.0.0.1:1",
        api_path: "/api",
        allow_http: true,
        enabled: true,
        priority: 25,
        timeout_s: 20,
        queries_per_day: None,
        grabs_per_day: None,
        min_interval_ms: 0,
        max_concurrent: 2,
        rss_prefetch_minutes: None,
        cache_max_age_minutes: None,
        ignores_ids: false,
    };
    let ix = idx::insert(&db, &new, |_| vec![1], 1).await.unwrap().unwrap();
    let link = idx::LinkSettings {
        enabled: true,
        categories_json: "[]",
        enable_rss: true,
        enable_auto: true,
        enable_interactive: true,
        min_seeders: 1,
        priority: None,
        tags_json: "[]",
        titles_expand: true,
    };
    idx::put_link(&db, ix, h.id, &link, 1).await.unwrap();
    let now = predatarr::now();
    for (i, (kind, terms)) in
        [("search", "imdb:0000008 tmdb:8888"), ("search", "tmdb:9999"), ("search", "tmdb:1234"), ("rss", "")]
            .into_iter()
            .enumerate()
    {
        let key = [i as u8; 32];
        let put = idx::CachePut {
            key: &key,
            indexer_id: ix,
            kind,
            body: b"{}",
            empty: false,
            fresh_until: now + 3600,
            stale_until: now + 7200,
            terms,
        };
        idx::cache_put(&db, &put, now).await.unwrap();
    }
    for (id, tmdb) in [(8, 8888), (9, 9999)] {
        Mock::given(method("GET"))
            .and(path(format!("/api/v3/movie/{id}")))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "id": id, "tmdbId": tmdb, "imdbId": format!("tt000000{id}") })),
            )
            .mount(&h.server)
            .await;
    }
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), 1, "the search itself went out");
    let left: Vec<String> =
        sqlx::query_scalar("SELECT terms FROM cache_entry ORDER BY key").fetch_all(&db).await.unwrap();
    assert_eq!(left, vec!["tmdb:1234".to_owned(), String::new()], "only the searched items' entries are gone");
}

#[tokio::test]
async fn a_search_is_held_back_while_every_linked_indexer_has_spent_its_day() {
    use predatarr::db::indexers as idx;
    let mut h = Hunt::new(json!({})).await;
    let db = h.app.state.db.clone();
    let new = idx::NewIndexer {
        name: "mock",
        protocol: "usenet",
        base_url: "http://127.0.0.1:1",
        api_path: "/api",
        allow_http: true,
        enabled: true,
        priority: 25,
        timeout_s: 20,
        queries_per_day: Some(1),
        grabs_per_day: None,
        min_interval_ms: 0,
        max_concurrent: 2,
        rss_prefetch_minutes: None,
        cache_max_age_minutes: None,
        ignores_ids: false,
    };
    let ix = idx::insert(&db, &new, |_| vec![1], 1).await.unwrap().unwrap();
    let link = idx::LinkSettings {
        enabled: true,
        categories_json: "[]",
        enable_rss: true,
        enable_auto: true,
        enable_interactive: true,
        min_seeders: 1,
        priority: None,
        tags_json: "[]",
        titles_expand: true,
    };
    idx::put_link(&db, ix, h.id, &link, 1).await.unwrap();
    assert!(!idx::all_linked_unavailable(&db, h.id, predatarr::now()).await.unwrap());
    assert!(idx::take_query(&db, ix, idx::day_of(predatarr::now()), Some(1)).await.unwrap());
    assert!(
        !idx::take_query(&db, ix, idx::day_of(predatarr::now()), Some(1)).await.unwrap(),
        "the budget is a hard limit"
    );
    assert!(idx::all_linked_unavailable(&db, h.id, predatarr::now()).await.unwrap());

    h.tick(true).await;
    assert!(h.arr.posts().is_empty(), "no search is sent while no indexer could answer it");

    // Tomorrow, or a higher limit, and the hunt goes on.
    sqlx::query("UPDATE indexer SET queries_per_day = 10").execute(&db).await.unwrap();
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), 1);

    // A fifth of a limit is kept for RSS: with 10 a search can use 8, and the hunt stops there.
    let day = idx::day_of(predatarr::now());
    for _ in 0..6 {
        assert!(idx::take_query(&db, ix, day, Some(10)).await.unwrap());
    }
    assert!(!idx::all_linked_unavailable(&db, h.id, predatarr::now()).await.unwrap(), "7 of 8 used");
    assert!(idx::take_query(&db, ix, day, Some(10)).await.unwrap());
    assert!(idx::all_linked_unavailable(&db, h.id, predatarr::now()).await.unwrap(), "8 of 8 used");
}

#[tokio::test]
async fn a_search_is_held_back_while_every_linked_indexer_is_down() {
    use predatarr::db::indexers as idx;
    let mut h = Hunt::new(json!({})).await;
    let db = h.app.state.db.clone();
    let link = idx::LinkSettings {
        enabled: true,
        categories_json: "[]",
        enable_rss: true,
        enable_auto: true,
        enable_interactive: true,
        min_seeders: 1,
        priority: None,
        tags_json: "[]",
        titles_expand: true,
    };
    let mut ids = Vec::new();
    for name in ["backing-off", "refused"] {
        let new = idx::NewIndexer {
            name,
            protocol: "usenet",
            base_url: "http://127.0.0.1:1",
            api_path: "/api",
            allow_http: true,
            enabled: true,
            priority: 25,
            timeout_s: 20,
            queries_per_day: None,
            grabs_per_day: None,
            min_interval_ms: 0,
            max_concurrent: 2,
            rss_prefetch_minutes: None,
            cache_max_age_minutes: None,
            ignores_ids: false,
        };
        let ix = idx::insert(&db, &new, |_| vec![1], 1).await.unwrap().unwrap();
        idx::put_link(&db, ix, h.id, &link, 1).await.unwrap();
        ids.push(ix);
    }
    let now = predatarr::now();
    sqlx::query("UPDATE indexer SET state = 'degraded', backoff_until = ? WHERE id = ?")
        .bind(now + 600)
        .bind(ids[0])
        .execute(&db)
        .await
        .unwrap();
    assert!(!idx::all_linked_unavailable(&db, h.id, now).await.unwrap(), "one indexer can still search");
    // A refused key is off until its next try (spec §8.2); one with no time set is tried at once.
    sqlx::query("UPDATE indexer SET state = 'disabled', backoff_until = ? WHERE id = ?")
        .bind(now + 3600)
        .bind(ids[1])
        .execute(&db)
        .await
        .unwrap();
    assert!(idx::all_linked_unavailable(&db, h.id, now).await.unwrap());

    // The *arr would see an empty page from each and call it "nothing found": predatarr holds back.
    h.tick(true).await;
    assert!(h.arr.posts().is_empty(), "no search is sent while every indexer is down");

    // The backoff runs out, and the hunt goes on.
    sqlx::query("UPDATE indexer SET backoff_until = ? WHERE id = ?")
        .bind(now - 1)
        .bind(ids[0])
        .execute(&db)
        .await
        .unwrap();
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), 1);
}

#[tokio::test]
async fn the_log_ring_keeps_failed_requests_under_their_request_id() {
    use predatarr::logger::{Filter, Logger};
    use predatarr::logs::{ACCESS_TARGET, LogBuffer};
    // The server's subscriber, for the whole test binary: one set for this thread only
    // misses the callsites another test's thread reached first.
    Logger::new(Filter::parse("info").unwrap(), None).init().unwrap();
    let app = common::app_with_user(&[]).await;
    let cookie = app.login().await;
    let logged = |r: &common::Resp| {
        let id = r.headers["x-request-id"].to_str().unwrap().to_owned();
        LogBuffer::global().query(tracing::Level::TRACE, Some(&id), None, 10)
    };

    let ok = app.send(common::get("/api/v1/hunts").cookie(&cookie)).await;
    assert_eq!(ok.status, StatusCode::OK);
    assert_eq!(logged(&ok).len(), 0, "a successful request stays out of the ring");

    let bad = app.send(common::get("/api/v1/hunts?state=nope").cookie(&cookie)).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    let lines = logged(&bad);
    assert_eq!(lines.len(), 1, "{lines:?}");
    let f = &lines[0].fields;
    assert_eq!(lines[0].target, ACCESS_TARGET);
    assert_eq!(
        (f["method"].as_str(), f["path"].as_str(), f["status"].as_u64()),
        (Some("GET"), Some("/api/v1/hunts"), Some(400))
    );
}

#[tokio::test]
async fn ignored_items_are_never_hunted_even_when_asked_for() {
    let mut h = Hunt::new(json!({ "batch_missing": 0, "batch_upgrade": 0 })).await;
    let db = h.app.state.db.clone();
    let (french, missing) = (h.item("French").await, h.item("Missing").await);
    let now = predatarr::now();
    // Ignored first: the request skips it.
    lib::set_ignored(&db, &[french], Some(now + 3600), None).await.unwrap();
    assert_eq!(hdb::queue_items(&db, &[french, missing], now).await.unwrap(), 1);
    assert_eq!(h.hunt_state("French").await.0, "idle");
    // Asked for first, ignored while it waits: the request is taken back.
    lib::set_ignored(&db, &[missing], Some(now + 3600), None).await.unwrap();
    assert_eq!(h.hunt_state("Missing").await.0, "idle");
    // A request left queued from before is held back while the item is ignored.
    sqlx::query("UPDATE item_hunt SET state = 'queued' WHERE item_id = ?").bind(french).execute(&db).await.unwrap();
    assert!(hdb::queued(&db, h.id, now).await.unwrap().is_empty());
    h.tick(true).await;
    assert!(h.arr.posts().is_empty(), "{:?}", h.arr.posts());
    // Once the item is no longer ignored, the request goes out.
    lib::set_ignored(&db, &[french], None, None).await.unwrap();
    h.tick(true).await;
    assert_eq!(movie_ids(&h.arr.posts()[0]), [8]);
}

#[tokio::test]
async fn the_hunt_list_names_each_hunts_items_in_its_order() {
    let h = Hunt::new(json!({})).await;
    let cookie = h.app.login().await;
    let db = &h.app.state.db;
    let (french, missing, dual) = (h.item("French").await, h.item("Missing").await, h.item("Dual").await);
    let instance_id = h.id;
    let begin = |items: Vec<i64>| async move {
        let hunt = hdb::NewHunt {
            instance_id,
            command: "MoviesSearch",
            trigger: "manual",
            item_ids: &items,
            series_arr_id: None,
            season: None,
            search_units: items.len() as i64,
            upgrade_items: 0,
            long_shots: 0,
        };
        hdb::begin_hunt(db, &hunt, predatarr::now()).await.unwrap()
    };
    let first = begin(vec![missing, french]).await;
    let second = begin(vec![dual, missing]).await;
    // An item deleted since: still counted, no longer named.
    sqlx::query("UPDATE hunt SET item_ids_json = ? WHERE id = ?")
        .bind(json!([dual, 999_999, missing]).to_string())
        .bind(second)
        .execute(db)
        .await
        .unwrap();
    let list = h.app.send(common::get("/api/v1/hunts").cookie(&cookie)).await.body;
    let shown = |id: i64| {
        let hunt = list.as_array().unwrap().iter().find(|x| x["id"] == id).unwrap();
        let items: Vec<(i64, String)> = hunt["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| (i["id"].as_i64().unwrap(), i["title"].as_str().unwrap().to_owned()))
            .collect();
        (items, hunt["item_count"].as_i64().unwrap())
    };
    assert_eq!(shown(first), (vec![(missing, "Missing".into()), (french, "French".into())], 2));
    assert_eq!(shown(second), (vec![(dual, "Dual".into()), (missing, "Missing".into())], 3));
}

#[tokio::test]
async fn an_item_ignored_while_its_planned_search_waits_is_left_out() {
    // The cycle searches Missing (9) alone, and that search keeps running.
    let mut h = Hunt::new(json!({ "batch_missing": 1, "batch_upgrade": 0 })).await;
    h.tick(true).await;
    assert_eq!(movie_ids(&h.arr.posts()[0]), [9]);
    let db = h.app.state.db.clone();
    let (french, dual) = (h.item("French").await, h.item("Dual").await);
    let now = predatarr::now();
    assert_eq!(hdb::queue_items(&db, &[french, dual], now).await.unwrap(), 2);
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), 1, "planned, but held back while the first search runs");
    // French is ignored while its request waits in the plan.
    lib::set_ignored(&db, &[french], Some(now + 3600), None).await.unwrap();
    h.arr.set(|s| s.status = "completed");
    h.tick(false).await;
    let posts = h.arr.posts();
    assert_eq!(posts.len(), 2, "{posts:?}");
    assert_eq!(movie_ids(&posts[1]), [2], "the ignored movie is left out");
    let hunt = &h.hunts().await[0];
    assert_eq!((hunt.trigger.as_str(), hunt.item_ids(), hunt.search_units), ("manual", vec![dual], 1));
    assert_eq!(h.hunt_state("French").await.0, "idle");
}

/// `GET /api/v3/health` answering whatever the test sets.
#[derive(Clone, Default)]
struct HealthList(Arc<Mutex<Value>>);
impl Respond for HealthList {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(self.0.lock().unwrap().clone())
    }
}

/// What Radarr lists without an indexer (docs/specs/arr-settings-probe/probe-output.txt).
fn no_indexers() -> Value {
    json!([
        { "source": "IndexerRssCheck", "type": "error", "message": "No indexers available with RSS sync enabled, Radarr will not grab new releases automatically",
          "wikiUrl": "https://wiki.servarr.com/radarr/system#no-indexers-available-with-rss-sync-enabled-radarr-will-not-grab-new-releases-automatically" },
        { "source": "IndexerSearchCheck", "type": "warning", "message": "No indexers available with Automatic Search enabled, Radarr will not provide any automatic search results",
          "wikiUrl": "https://wiki.servarr.com/radarr/system#no-indexers-available-with-automatic-search-enabled" }
    ])
}

async fn with_health(settings: Value, list: Value) -> (Hunt, HealthList) {
    let health = HealthList(Arc::new(Mutex::new(list)));
    // Mounted before the sync inside `Hunt::new` reads it: start from a server of our own.
    let mut h = Hunt::new(settings).await;
    Mock::given(method("GET"))
        .and(path("/api/v3/health"))
        .respond_with(health.clone())
        .with_priority(1)
        .mount(&h.server)
        .await;
    let inst = lib::get_instance(&h.app.state.db, h.id).await.unwrap().unwrap();
    h.app.state.hunt.sync_now(&inst).await.unwrap();
    h.plan.clear();
    (h, health)
}

#[tokio::test]
async fn the_arr_saying_it_cannot_search_holds_automatic_searches_back() {
    let (mut h, health) = with_health(json!({}), no_indexers()).await;
    h.tick(true).await;
    assert!(h.arr.posts().is_empty(), "{:?}", h.arr.posts());
    assert_eq!(h.hunt_state_opt("French").await, None, "no attempt is charged");
    // A hunt a person asks for still goes out.
    let item = h.item("French").await;
    hdb::queue_items(&h.app.state.db, &[item], predatarr::now()).await.unwrap();
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), 1);
    assert_eq!(movie_ids(&h.arr.posts()[0]), [8]);
    h.arr.set(|s| s.status = "completed");
    h.tick(false).await;
    // An indexer added: the next cycle reads the list again and searches.
    *health.0.lock().unwrap() = json!([]);
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), 2, "{:?}", h.arr.posts());
    assert_eq!(movie_ids(&h.arr.posts()[1]), [9]);
}

fn no_download_client() -> Value {
    json!([{ "source": "DownloadClientCheck", "type": "error", "message": "No download client is available",
             "wikiUrl": "https://wiki.servarr.com/radarr/system#no-download-client-is-available" }])
}

#[tokio::test]
async fn no_working_download_client_holds_automatic_searches_back_for_its_own_reason() {
    let (mut h, health) = with_health(json!({}), no_download_client()).await;
    h.tick(true).await;
    assert!(h.arr.posts().is_empty(), "{:?}", h.arr.posts());
    assert_eq!(h.hunt_state_opt("French").await, None, "no attempt is charged");
    let cookie = h.app.login().await;
    let health_api = h.app.send(common::get(&format!("/api/v1/instances/{}/health", h.id)).cookie(&cookie)).await;
    assert_eq!(
        (health_api.body["gate"].clone(), health_api.body["gate_reason"].clone()),
        (json!(true), json!("download_client"))
    );
    let list = h.app.send(common::get("/api/v1/instances").cookie(&cookie)).await;
    assert_eq!(list.body[0]["health"]["gate_reason"], "download_client");
    // The AI API says why nothing happens.
    let key = h.app.send(common::post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(&cookie)).await;
    let key = key.body["key"].as_str().unwrap().to_owned();
    let overview =
        h.app.send(common::get("/api/v1/ai/overview").header("authorization", &format!("Bearer {key}"))).await;
    assert!(
        overview.body["problems"].to_string().contains("no download client works"),
        "{}",
        overview.body["problems"]
    );
    // A client back: the next cycle searches.
    *health.0.lock().unwrap() = json!([]);
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), 1, "{:?}", h.arr.posts());
}

#[tokio::test]
async fn the_download_client_gate_can_be_switched_off() {
    let (mut h, _health) = with_health(json!({ "download_client_gate": false }), no_download_client()).await;
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), 1);
}

#[tokio::test]
async fn the_health_gate_can_be_switched_off_and_the_api_shows_the_list() {
    let (mut h, _health) = with_health(json!({ "health_gate": false }), no_indexers()).await;
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), 1, "with the gate off the cycle searches as before");

    let cookie = h.app.login().await;
    let r = h.app.send(common::get(&format!("/api/v1/instances/{}/health", h.id)).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["items"][0]["source"], "IndexerRssCheck");
    assert_eq!(r.body["items"][0]["affects"], "search");
    assert!(r.body["items"][1]["wiki_url"].as_str().unwrap().starts_with("https://wiki.servarr.com/"));
    assert_eq!(r.body["gate"], false);
    let list = h.app.send(common::get("/api/v1/instances").cookie(&cookie)).await;
    assert_eq!(list.body[0]["health"]["errors"], 1);
    assert_eq!(list.body[0]["health"]["warnings"], 1);
    assert!(list.body[0]["health"]["first"].as_str().unwrap().starts_with("No indexers available with RSS"));
    // The AI API's problems name it.
    let key = h.app.send(common::post("/api/v1/ai-keys", json!({ "name": "debugger" })).cookie(&cookie)).await;
    let key = key.body["key"].as_str().unwrap().to_owned();
    let overview =
        h.app.send(common::get("/api/v1/ai/overview").header("authorization", &format!("Bearer {key}"))).await;
    let problems = overview.body["problems"].to_string();
    assert!(problems.contains("Radarr health: IndexerSearchCheck: No indexers available"), "{problems}");
}

#[tokio::test]
async fn open_tabs_share_one_live_health_read() {
    let (h, _health) = with_health(json!({}), no_indexers()).await;
    let cookie = h.app.login().await;
    let reads = || async {
        h.server.received_requests().await.unwrap().iter().filter(|r| r.url.path() == "/api/v3/health").count()
    };
    let stale = || async {
        sqlx::query("UPDATE arr_health SET fetched_at = 1 WHERE instance_id = ?")
            .bind(h.id)
            .execute(&h.app.state.db)
            .await
            .unwrap();
    };
    stale().await;
    let before = reads().await;
    let url = format!("/api/v1/instances/{}/health", h.id);
    let ask = || h.app.send(common::get(&url).cookie(&cookie));
    let answers = futures_util::future::join_all((0..5).map(|_| ask())).await;
    assert!(answers.iter().all(|r| r.status == StatusCode::OK));
    assert_eq!(reads().await - before, 1, "five tabs, one read of the *arr");
    // Stale again within the minute (as after a failed read): still no second read.
    stale().await;
    assert_eq!(ask().await.status, StatusCode::OK);
    assert_eq!(reads().await - before, 1);
}

#[tokio::test]
async fn a_stream_that_fell_behind_ends_so_the_gui_reloads() {
    let app = common::app_with_user(&[]).await;
    let cookie = app.login().await;
    let mut open = open_events(&app.router, "cookie", &cookie).await;
    // More hunt events than the channel holds, before the stream reads one: some are lost.
    for i in 0..300 {
        let _ = app.state.hunt.events.send(predatarr::hunt::Event::ItemsUpdated { instance_id: i });
    }
    // The GUI reconnects after a lost stream and fetches everything again, so ending it is how
    // it learns that it missed something.
    assert!(ends_within(&mut open, Duration::from_secs(2)).await, "the stream ends after a lag");
}

#[tokio::test]
async fn a_queue_with_too_many_bytes_left_skips_the_cycle_unless_a_person_left_the_download() {
    let mut h = Hunt::new(json!({ "max_queue": 0, "max_queue_gb": 5 })).await;
    let gib = 1_i64 << 30;
    let entry = |id: i64, dl: &str, left: i64| {
        json!({ "id": id, "downloadId": dl, "movieId": 8, "status": "downloading", "title": "Big.Release",
                "size": (4 * gib) as f64, "sizeleft": left as f64 })
    };
    let listed = Arc::new(Mutex::new(vec![entry(5, "AAA", 3 * gib), entry(6, "BBB", 3 * gib)]));
    Mock::given(method("GET"))
        .and(path("/api/v3/queue"))
        .respond_with(QueuePage(listed))
        .with_priority(1)
        .mount(&h.server)
        .await;
    h.tick(true).await;
    assert!(h.arr.posts().is_empty(), "6 GiB left is over the 5 GiB limit");
    let cp = hdb::hunt_checkpoint(&h.app.state.db, h.id).await.unwrap();
    assert_eq!(cp.queue_bytes, Some(6 * gib), "the whole queue's figure is shown");

    // The person leaves one download alone: 3 GiB count, and the hunt goes on.
    sqlx::query("INSERT INTO queue_left (instance_id, group_key, left_at) VALUES (?, 'd:BBB', 0)")
        .bind(h.id)
        .execute(&h.app.state.db)
        .await
        .unwrap();
    h.tick(true).await;
    assert_eq!(h.arr.posts().len(), 1);
}

#[tokio::test]
async fn hunts_filter_by_trigger_command_time_and_grabs() {
    let h = Hunt::new(json!({})).await;
    let cookie = h.app.login().await;
    for (command, trigger, at, outcome) in [
        ("SeasonSearch", "auto", 1_000, r#"{"grabbed":0}"#),
        ("EpisodeSearch", "manual", 2_000, r#"{"grabbed":2}"#),
        ("SeasonSearch", "auto", 3_000, r#"{"grabbed":1}"#),
        ("RescanSeries", "auto", 4_000, "{}"),
    ] {
        sqlx::query(
            "INSERT INTO hunt (instance_id, command, trigger, item_ids_json, search_units, state, created_at,
                               outcome_json)
             VALUES (?, ?, ?, '[]', 1, 'completed', ?, ?)",
        )
        .bind(h.id)
        .bind(command)
        .bind(trigger)
        .bind(at)
        .bind(outcome)
        .execute(&h.app.state.db)
        .await
        .unwrap();
    }
    let times = |query: &str| {
        let (app, cookie) = (&h.app, &cookie);
        let path = format!("/api/v1/hunts?instance={}&{query}", h.id);
        async move {
            let r = app.send(common::get(&path).cookie(cookie)).await;
            assert_eq!(r.status, StatusCode::OK, "{path}: {}", r.raw);
            r.body.as_array().unwrap().iter().map(|x| x["created_at"].as_i64().unwrap()).collect::<Vec<_>>()
        }
    };
    assert_eq!(times("").await, [4_000, 3_000, 2_000, 1_000]);
    assert_eq!(times("trigger=manual").await, [2_000]);
    assert_eq!(times("command=SeasonSearch,RescanSeries").await, [4_000, 3_000, 1_000]);
    assert_eq!(times("since=2000").await, [4_000, 3_000, 2_000]);
    assert_eq!(times("grabbed=true").await, [3_000, 2_000]);
    assert_eq!(times("grabbed=false").await, [1_000], "a hunt that recorded nothing matches neither");
    assert_eq!(times("trigger=auto&command=SeasonSearch&grabbed=true").await, [3_000]);
    for bad in ["trigger=cron", "command=Season%20Search", "command=a,b,c,d,e,f,g,h,i", "since=-1", "grabbed=maybe"] {
        let r = h.app.send(common::get(&format!("/api/v1/hunts?{bad}")).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
}

#[tokio::test]
async fn a_row_and_its_drawer_agree_that_an_old_check_is_out_of_date() {
    let h = Hunt::new(json!({ "release_check_valid_for": 3600 })).await;
    let cookie = h.app.login().await;
    let french = h.item("French").await;
    // Older than the instance keeps a check: the hunt ignores it, and so must the row's chip.
    stored_check(&h, "French", "fixable", 3601, None).await;
    let row = |list: &Value| {
        list["items"].as_array().unwrap().iter().find(|i| i["id"] == json!(french)).unwrap()["release_check"].clone()
    };
    let list = h.app.send(common::get("/api/v1/items?limit=50").cookie(&cookie)).await.body;
    assert_eq!(row(&list)["current"], json!(false), "{}", row(&list));
    let d = h.app.send(common::get(&format!("/api/v1/items/{french}")).cookie(&cookie)).await.body;
    assert_eq!(d["release_check"]["last"]["current"], json!(false));
    assert_eq!(d["item"]["release_check"]["current"], json!(false));

    // A recent one is current in both.
    stored_check(&h, "French", "fixable", 60, None).await;
    let list = h.app.send(common::get("/api/v1/items?limit=50").cookie(&cookie)).await.body;
    assert_eq!(row(&list)["current"], json!(true));
    let d = h.app.send(common::get(&format!("/api/v1/items/{french}")).cookie(&cookie)).await.body;
    assert_eq!(d["item"]["release_check"]["current"], json!(true));
}

#[tokio::test]
async fn an_import_tells_the_media_servers_to_look_at_the_title_again() {
    let mut h = Hunt::new(json!({})).await;
    h.tick(true).await;
    let jelly = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(wiremock::matchers::header("X-Emby-Token", "key-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "Items": [
            { "Id": "wrong", "ProviderIds": { "Tmdb": "1" } },
            { "Id": "abc123", "ProviderIds": { "Tmdb": "603" } },
        ] })))
        .mount(&jelly)
        .await;
    Mock::given(method("POST"))
        .and(path("/Items/abc123/Refresh"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&jelly)
        .await;
    let cfg = predatarr::mediaserver::ServerConfig { url: jelly.uri(), token: "key-1".into() };
    let new = predatarr::db::mediaserver::NewServer {
        name: "Jelly",
        kind: "jellyfin",
        summary: "127.0.0.1",
        enabled: true,
        allow_http: true,
    };
    let key = h.app.state.key.clone();
    predatarr::db::mediaserver::insert(
        &h.app.state.db,
        &new,
        5,
        |id| key.encrypt(&cfg.to_json(), &predatarr::db::mediaserver::config_aad(id)),
        1,
    )
    .await
    .unwrap()
    .unwrap();
    predatarr::mediaserver::start(predatarr::http::routes::media_servers::sender(&h.app.state));

    let mut fixed = fixture("radarr", "movie").as_array().unwrap().iter().find(|m| m["id"] == 8).unwrap().clone();
    fixed["movieFile"]["id"] = json!(208);
    fixed["movieFile"]["mediaInfo"]["audioLanguages"] = json!("ger");
    // The refetched movie carries the id the media server knows it by.
    fixed["tmdbId"] = json!(603);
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
    // The worker gathers a wave for a few seconds, then asks.
    let mut refreshed = 0;
    for _ in 0..60 {
        refreshed = sqlx::query_scalar("SELECT refreshed FROM media_server").fetch_one(&h.app.state.db).await.unwrap();
        if refreshed > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(refreshed >= 1, "the server was told to refresh the title");
    let calls = jelly.received_requests().await.unwrap();
    assert!(calls.iter().any(|r| r.method.as_str() == "POST" && r.url.path() == "/Items/abc123/Refresh"));
    assert!(calls.iter().all(|r| r.url.path() != "/Items/wrong/Refresh"), "only the item whose provider id matches");
}
