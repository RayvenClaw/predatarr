//! Queue automation against a stateful mock Radarr (docs/specs/queue-automation.md).

use crate::common;

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};

use common::arr::{self, fixture};
use predatarr::db::library as lib;
use predatarr::db::queue as qdb;
use predatarr::hunt::Event;
use predatarr::hunt::sync::client_for;
use predatarr::queue::engine::{self, Report};
use predatarr::settings::InstanceSettings;
use serde_json::{Value, json};
use tokio::sync::broadcast;
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

#[derive(Default)]
struct ArrState {
    queue: Vec<Value>,
    listings: BTreeMap<String, Vec<Value>>,
    /// `path?query` of every DELETE.
    deleted: Vec<String>,
    commands: Vec<Value>,
    /// Movies whose file the mock has replaced by the imported one.
    imported: HashSet<i64>,
    listing_status: u16,
    /// After each queue read the first entry finishes and leaves: a queue that moves while read.
    finish_one_per_read: bool,
    /// The statuses the next POSTed commands get instead of being taken; 504 takes the command all
    /// the same (a gateway gave up on the answer).
    refuse_commands: Vec<u16>,
    /// The same for removals.
    refuse_removals: Vec<u16>,
    /// The state every command reports; empty is `completed`.
    command_state: String,
    /// Reading a command's state is answered with 503.
    command_state_down: bool,
    /// The *arr took an import but has not carried it out: the files stay as they are.
    import_waits: bool,
}

#[derive(Clone, Default)]
struct Arr(Arc<Mutex<ArrState>>);

impl Arr {
    fn set(&self, f: impl FnOnce(&mut ArrState)) {
        f(&mut self.0.lock().unwrap());
    }
    fn posts(&self) -> Vec<Value> {
        self.0.lock().unwrap().commands.clone()
    }
    fn deleted(&self) -> Vec<String> {
        self.0.lock().unwrap().deleted.clone()
    }
}

struct QueueGet(Arr);
impl Respond for QueueGet {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let param = |name: &str| req.url.query_pairs().find(|(k, _)| k == name).and_then(|(_, v)| v.parse().ok());
        let (page, size): (usize, usize) = (param("page").unwrap_or(1), param("pageSize").unwrap_or(10));
        let mut s = self.0.0.lock().unwrap();
        let total = s.queue.len();
        let records: Vec<Value> = s.queue.iter().skip((page.max(1) - 1) * size).take(size).cloned().collect();
        if s.finish_one_per_read && !s.queue.is_empty() {
            s.queue.remove(0);
        }
        ResponseTemplate::new(200).set_body_json(json!({
            "page": page, "pageSize": size, "totalRecords": total, "records": records
        }))
    }
}

struct ListingGet(Arr);
impl Respond for ListingGet {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let s = self.0.0.lock().unwrap();
        if s.listing_status != 200 {
            return ResponseTemplate::new(s.listing_status);
        }
        let id =
            req.url.query_pairs().find(|(k, _)| k == "downloadId").map(|(_, v)| v.into_owned()).unwrap_or_default();
        ResponseTemplate::new(200).set_body_json(s.listings.get(&id).cloned().unwrap_or_default())
    }
}

struct QueueDelete(Arr);
impl Respond for QueueDelete {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let mut s = self.0.0.lock().unwrap();
        let id: i64 = req.url.path().rsplit('/').next().unwrap().parse().unwrap();
        let refused = if s.refuse_removals.is_empty() { 200 } else { s.refuse_removals.remove(0) };
        if !matches!(refused, 200 | 504) {
            return ResponseTemplate::new(refused);
        }
        s.deleted.push(format!("{}?{}", req.url.path(), req.url.query().unwrap_or("")));
        let before = s.queue.len();
        s.queue.retain(|r| r["id"] != id);
        if refused == 504 {
            return ResponseTemplate::new(504);
        }
        if s.queue.len() == before { ResponseTemplate::new(404) } else { ResponseTemplate::new(200) }
    }
}

struct PostCommand(Arr);
impl Respond for PostCommand {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let mut s = self.0.0.lock().unwrap();
        let body: Value = serde_json::from_slice(&req.body).unwrap();
        let refused = if s.refuse_commands.is_empty() { 201 } else { s.refuse_commands.remove(0) };
        if !matches!(refused, 201 | 504) {
            return ResponseTemplate::new(refused);
        }
        if body["name"] == "ManualImport" && !s.import_waits {
            for f in body["files"].as_array().unwrap() {
                s.imported.extend(f["movieId"].as_i64());
            }
            // The *arr drops the queue entry once it has imported the download.
            let dl: Vec<String> = body["files"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| f["downloadId"].as_str().unwrap().to_owned())
                .collect();
            s.queue.retain(|r| !dl.contains(&r["downloadId"].as_str().unwrap_or("").to_owned()));
        }
        s.commands.push(body.clone());
        if refused == 504 {
            return ResponseTemplate::new(504);
        }
        ResponseTemplate::new(201)
            .set_body_json(json!({ "id": 500 + s.commands.len(), "name": body["name"], "status": "queued" }))
    }
}

struct GetCommand(Arr);
impl Respond for GetCommand {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let id: i64 = req.url.path().rsplit('/').next().unwrap().parse().unwrap();
        let s = self.0.0.lock().unwrap();
        if s.command_state_down {
            return ResponseTemplate::new(503);
        }
        let state = if s.command_state.is_empty() { "completed" } else { &s.command_state };
        ResponseTemplate::new(200).set_body_json(json!({ "id": id, "name": "ManualImport", "status": state }))
    }
}

/// `GET /command`: every command the mock took, with its body.
struct ListCommands(Arr);
impl Respond for ListCommands {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let s = self.0.0.lock().unwrap();
        let all = s.commands.iter().enumerate();
        let list: Vec<Value> =
            all.map(|(n, b)| json!({ "id": 501 + n, "name": b["name"], "status": "started", "body": b })).collect();
        ResponseTemplate::new(200).set_body_json(list)
    }
}

struct MovieGet(Arr);
impl Respond for MovieGet {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let id: i64 = req.url.path().rsplit('/').next().unwrap().parse().unwrap();
        let mut movie = fixture("radarr", "movie").as_array().unwrap().iter().find(|m| m["id"] == id).cloned().unwrap();
        if self.0.0.lock().unwrap().imported.contains(&id) {
            movie["movieFile"] = json!({
                "id": 900 + id, "relativePath": "Imported.mkv", "size": 5000,
                "languages": [{ "id": 4, "name": "German" }],
                "quality": { "quality": { "id": 7, "name": "Bluray-1080p", "source": "bluray", "resolution": 1080 } },
                "customFormatScore": 500, "qualityCutoffNotMet": false,
                "mediaInfo": { "audioLanguages": "ger", "subtitles": "" }
            });
        }
        ResponseTemplate::new(200).set_body_json(movie)
    }
}

async fn mount(server: &MockServer) -> Arr {
    let arr = Arr::default();
    arr.set(|s| s.listing_status = 200);
    Mock::given(method("GET"))
        .and(path("/api/v3/queue"))
        .respond_with(QueueGet(arr.clone()))
        .with_priority(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v3/manualimport"))
        .respond_with(ListingGet(arr.clone()))
        .with_priority(1)
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v3/command"))
        .respond_with(PostCommand(arr.clone()))
        .with_priority(1)
        .mount(server)
        .await;
    Mock::given(method("DELETE"))
        .and(path_regex(r"^/api/v3/queue/\d+$"))
        .respond_with(QueueDelete(arr.clone()))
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
        .and(path_regex(r"^/api/v3/movie/\d+$"))
        .respond_with(MovieGet(arr.clone()))
        .with_priority(1)
        .mount(server)
        .await;
    arr
}

fn german_release(id: i64, movie: i64, dl: &str) -> (Value, Value) {
    release(id, movie, dl, json!([{ "id": 4, "name": "German" }]), 500)
}

fn release(id: i64, movie: i64, dl: &str, languages: Value, cf: i64) -> (Value, Value) {
    let rec = json!({
        "id": id, "downloadId": dl, "movieId": movie, "title": format!("Release.{dl}"),
        "status": "completed", "trackedDownloadStatus": "warning", "trackedDownloadState": "importBlocked",
        "statusMessages": [{ "title": "Release.mkv", "messages": ["Not an upgrade for existing movie file(s)."] }],
        "size": 5000.0, "sizeleft": 0.0, "outputPath": format!("/downloads/{dl}"),
        "protocol": "torrent", "downloadClient": "qbit"
    });
    let file = json!({
        "path": format!("/downloads/{dl}/Release.mkv"), "name": format!("Release.{dl}"), "size": 5000,
        "movie": { "id": movie },
        "quality": { "quality": { "id": 7, "name": "Bluray-1080p", "source": "bluray", "resolution": 1080 },
                     "revision": { "version": 1 } },
        "languages": languages, "releaseGroup": "GRP", "downloadId": dl, "customFormatScore": cf, "indexerFlags": 0,
        "rejections": [{ "reason": "Not an upgrade for existing movie file(s). Existing quality: Bluray-1080p.", "type": "permanent" }]
    });
    (rec, file)
}

struct Q {
    app: common::TestApp,
    _server: MockServer,
    arr: Arr,
    id: i64,
    t0: i64,
}

impl Q {
    async fn new() -> Self {
        Self::on("radarr", arr::radarr().await).await
    }

    async fn on(kind: &str, server: MockServer) -> Self {
        let app = common::app_with_user(&[]).await;
        let arr = mount(&server).await;
        let id = arr::add_instance(&app.state, kind, &server.uri()).await;
        let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
        app.state.hunt.sync_now(&inst).await.unwrap();
        Self { app, _server: server, arr, id, t0: predatarr::now() }
    }

    fn offer(&self, entries: Vec<(Value, Value)>) {
        self.arr.set(|s| {
            for (rec, file) in entries {
                let dl = rec["downloadId"].as_str().unwrap().to_owned();
                s.queue.push(rec);
                s.listings.entry(dl).or_default().push(file);
            }
        });
    }

    /// One scan, `secs` after the first.
    async fn scan(&self, settings: Value, secs: i64) -> Report {
        let settings = InstanceSettings::default().patched(&settings).unwrap();
        let inst = lib::get_instance(&self.app.state.db, self.id).await.unwrap().unwrap();
        let deps = self.app.state.hunt.deps();
        let client = client_for(deps, &inst).unwrap();
        engine::run(deps, &inst, &client, &settings, &self.app.state.hunt.events, self.t0 + secs).await.unwrap()
    }

    /// The pass between scans: only what is approved and due.
    async fn resume(&self, settings: Value, secs: i64) -> Report {
        let settings = InstanceSettings::default().patched(&settings).unwrap();
        let inst = lib::get_instance(&self.app.state.db, self.id).await.unwrap().unwrap();
        let deps = self.app.state.hunt.deps();
        let client = client_for(deps, &inst).unwrap();
        engine::resume(deps, &inst, &client, &settings, &self.app.state.hunt.events, self.t0 + secs).await.unwrap()
    }

    /// Two better downloads, both proposed and approved by a person.
    async fn two_approved() -> Self {
        let q = Self::new().await;
        q.offer(vec![german_release(11, 8, "DL1"), german_release(12, 1, "DL2")]);
        q.scan(on(json!({})), 0).await;
        q.scan(on(json!({})), 2 * HOUR).await;
        for a in q.actions().await {
            assert!(qdb::approve(&q.app.state.db, a.id, predatarr::now()).await.unwrap());
        }
        q
    }

    /// State, error and tries of every action, oldest first.
    async fn tries(&self) -> Vec<(String, Option<String>, i64)> {
        let mut all = self.actions().await;
        all.sort_by_key(|a| a.id);
        all.into_iter().map(|a| (a.state, a.error, a.attempts)).collect()
    }

    async fn actions(&self) -> Vec<qdb::ActionRow> {
        let filter = qdb::ActionFilter { instance: Some(self.id), ..Default::default() };
        let mut a = qdb::list_actions(&self.app.state.db, &filter, None, 100).await.unwrap();
        a.reverse();
        a
    }

    async fn item(&self, title: &str) -> i64 {
        sqlx::query_scalar("SELECT id FROM item WHERE title = ?")
            .bind(title)
            .fetch_one(&self.app.state.db)
            .await
            .unwrap()
    }

    async fn status(&self, title: &str) -> String {
        sqlx::query_scalar("SELECT f.status FROM finding f JOIN item i ON i.id = f.item_id WHERE i.title = ?")
            .bind(title)
            .fetch_one(&self.app.state.db)
            .await
            .unwrap()
    }
}

const HOUR: i64 = 3600;

/// Whether `queue.updated` went out for `instance` since `rx` subscribed.
fn queue_updated(rx: &mut broadcast::Receiver<Event>, instance: i64) -> bool {
    std::iter::from_fn(|| rx.try_recv().ok())
        .any(|e| matches!(e, Event::QueueUpdated { instance_id } if instance_id == instance))
}

fn on(extra: Value) -> Value {
    let mut base = json!({ "queue_mode": "propose", "queue_blocked_after": 3600 });
    base.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    base
}

#[tokio::test]
async fn a_better_download_is_proposed_then_imported_after_approval() {
    let q = Q::new().await;
    assert_eq!(q.status("French").await, "violation");
    q.offer(vec![german_release(11, 8, "DL1")]);

    // First sighting: the *arr gets its time to import it itself.
    assert_eq!(q.scan(on(json!({})), 0).await.proposed, 0);
    assert!(q.actions().await.is_empty());
    let note: Option<String> =
        sqlx::query_scalar("SELECT note FROM queue_seen WHERE queue_id = 11").fetch_one(&q.app.state.db).await.unwrap();
    assert_eq!(note.as_deref(), Some("waiting"));

    let r = q.scan(on(json!({})), 2 * HOUR).await;
    assert_eq!((r.proposed, r.done), (1, 0));
    let actions = q.actions().await;
    assert_eq!(
        (actions[0].action.as_str(), actions[0].reason.as_str(), actions[0].state.as_str()),
        ("import", "better_download", "proposed")
    );
    assert_eq!(actions[0].item_ids_json, format!("[{}]", q.item("French").await));
    let detail: Value = serde_json::from_str(&actions[0].detail_json).unwrap();
    assert_eq!(detail["files"][0]["verdict"]["decision"], "better");
    assert_eq!(detail["files"][0]["verdict"]["improves"], json!(["audio_language"]));
    assert!(q.arr.posts().is_empty(), "propose mode changes nothing");
    // The same proposal is not made twice.
    assert_eq!(q.scan(on(json!({})), 2 * HOUR + 60).await.proposed, 0);
    assert_eq!(q.actions().await.len(), 1);

    assert!(qdb::approve(&q.app.state.db, actions[0].id, predatarr::now()).await.unwrap());
    let r = q.scan(on(json!({})), 2 * HOUR + 120).await;
    assert_eq!((r.done, r.failed, r.items_changed), (1, 0, true));
    let posts = q.arr.posts();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0]["name"], "ManualImport");
    assert_eq!(posts[0]["importMode"], "auto");
    let file = &posts[0]["files"][0];
    assert_eq!(file["path"], "/downloads/DL1/Release.mkv");
    assert_eq!((file["movieId"].as_i64(), file["downloadId"].as_str()), (Some(8), Some("DL1")));
    assert_eq!(file["quality"]["quality"]["name"], "Bluray-1080p");
    assert_eq!(file["languages"][0]["name"], "German");
    assert_eq!(q.actions().await[0].state, "done");
    assert_eq!(q.actions().await[0].trigger, "manual");
    assert_eq!(q.status("French").await, "ok", "the item was refetched and re-evaluated");
}

#[tokio::test]
async fn auto_mode_imports_by_itself_within_the_daily_limit() {
    let q = Q::new().await;
    q.offer(vec![german_release(11, 8, "DL1"), german_release(12, 1, "DL2")]);
    let auto = on(json!({ "queue_mode": "auto", "queue_daily_actions": 1 }));
    assert_eq!(q.scan(auto.clone(), 0).await.proposed, 0);
    // Every scan records the queue size the instance shows, with the max_queue gate off too.
    let cp = predatarr::db::hunts::hunt_checkpoint(&q.app.state.db, q.id).await.unwrap();
    assert_eq!((cp.queue_total, cp.queue_checked_at), (Some(2), Some(q.t0)));
    let r = q.scan(auto.clone(), 2 * HOUR).await;
    assert_eq!(r.done, 1, "{r:?}");
    let states: Vec<_> = q.actions().await.iter().map(|a| (a.state.clone(), a.trigger.clone())).collect();
    assert_eq!(states.len(), 2);
    assert!(states.contains(&("done".into(), "auto".into())), "{states:?}");
    assert!(states.contains(&("proposed".into(), "auto".into())), "past the limit it waits for a person: {states:?}");
    assert_eq!(q.arr.posts().len(), 1);
}

#[tokio::test]
async fn switching_to_auto_mode_also_runs_proposals_made_earlier() {
    let q = Q::new().await;
    q.offer(vec![german_release(11, 8, "DL1")]);
    assert_eq!(q.scan(on(json!({})), 0).await.proposed, 0);
    assert_eq!(q.scan(on(json!({})), 2 * HOUR).await.proposed, 1);
    assert_eq!(q.actions().await[0].state, "proposed");
    assert!(q.arr.posts().is_empty());

    let r = q.scan(on(json!({ "queue_mode": "auto" })), 2 * HOUR + 60).await;
    assert_eq!((r.proposed, r.done), (0, 1), "{r:?}");
    assert_eq!(q.actions().await[0].state, "done");
    assert_eq!(q.arr.posts().len(), 1);
}

#[tokio::test]
async fn approved_actions_run_up_to_the_per_scan_setting() {
    let q = Q::new().await;
    q.offer(vec![german_release(11, 8, "DL1"), german_release(12, 1, "DL2")]);
    let two = on(json!({ "queue_mode": "auto", "queue_actions_per_scan": 2 }));
    let one = on(json!({ "queue_mode": "auto", "queue_actions_per_scan": 1 }));
    assert_eq!(q.scan(one.clone(), 0).await.proposed, 0);
    let r = q.scan(one, 2 * HOUR).await;
    assert_eq!((r.proposed, r.done), (2, 1), "one per scan: {r:?}");
    let r = q.scan(two, 2 * HOUR + 60).await;
    assert_eq!(r.done, 1, "the other runs on the next scan: {r:?}");
    assert!(q.actions().await.iter().all(|a| a.state == "done"));
}

#[tokio::test]
async fn approved_actions_that_wait_for_their_turn_use_up_the_daily_limit() {
    let q = Q::new().await;
    q.arr.set(|s| s.queue = (1..=6).map(|n| failed_entry(20 + n, &format!("F{n}"), 1)).collect());
    let s = on(json!({ "queue_mode_failed": "auto", "queue_daily_actions": 3, "queue_actions_per_scan": 1 }));
    for n in 0..6 {
        q.scan(s.clone(), n * 60).await;
    }
    let states: Vec<String> = q.actions().await.into_iter().map(|a| a.state).collect();
    let count = |s: &str| states.iter().filter(|x| *x == s).count();
    assert_eq!((count("done"), count("proposed")), (3, 3), "{states:?}");
    assert_eq!(q.arr.deleted().len(), 3, "never more than the day allows");
}

#[tokio::test]
async fn a_long_queue_is_judged_in_turn() {
    let q = Q::new().await;
    // Twenty-five downloads that are no better and stay, and behind them one that is.
    let mut entries: Vec<_> =
        (1..=25).map(|n| release(100 + n, 9, &format!("S{n}"), json!([{ "id": 3, "name": "Spanish" }]), 0)).collect();
    entries.push(german_release(200, 8, "LAST"));
    q.offer(entries);
    let s = on(json!({ "queue_remove_not_upgrade": false, "queue_remove_unimportable": false }));
    q.scan(s.clone(), 0).await;
    assert!(notes(&q).await.values().all(|n| n.as_deref() == Some("waiting")));
    q.scan(s.clone(), 2 * HOUR).await;
    let first = notes(&q).await;
    assert_eq!(first.values().filter(|n| n.as_deref() == Some("waiting")).count(), 6, "twenty per scan: {first:?}");
    assert!(!q.actions().await.iter().any(|a| a.group_key.contains("LAST")));

    q.scan(s, 2 * HOUR + 60).await;
    let actions = q.actions().await;
    assert!(actions.iter().any(|a| a.group_key.contains("LAST")), "its turn has come: {actions:?}");
    let second = notes(&q).await;
    assert!(!second.values().any(|n| n.as_deref() == Some("waiting")), "every one was judged: {second:?}");
    assert_eq!(second[&115], first[&115], "one not judged this time keeps what was said about it");
}

#[tokio::test]
async fn a_download_that_is_not_better_is_never_imported() {
    let q = Q::new().await;
    let mut spanish = release(11, 8, "DL1", json!([{ "id": 3, "name": "Spanish" }]), 0);
    // A different movie than the one grabbed must not be imported either.
    let other = release(12, 9, "DL2", json!([{ "id": 4, "name": "German" }]), 0);
    spanish.1["movie"] = json!({ "id": 8 });
    let mut wrong_match = other;
    wrong_match.1["movie"] = json!({ "id": 1 });
    let mut sample = release(13, 1, "DL3", json!([{ "id": 4, "name": "German" }]), 0);
    sample.1["rejections"] = json!([{ "reason": "Sample", "type": "permanent" }]);
    let mut escaped = release(14, 1, "DL4", json!([{ "id": 4, "name": "German" }]), 0);
    escaped.1["path"] = json!("/media/movies/Other/Other.mkv");
    q.offer(vec![spanish, wrong_match, sample, escaped]);
    let s = on(json!({ "queue_mode": "auto", "queue_remove_not_upgrade": false }));
    q.scan(s.clone(), 0).await;
    let r = q.scan(s, 2 * HOUR).await;
    assert_eq!((r.proposed, r.done), (0, 0));
    assert!(q.arr.posts().is_empty() && q.arr.deleted().is_empty());
    let notes: BTreeMap<i64, Option<String>> =
        sqlx::query_as::<_, (i64, Option<String>)>("SELECT queue_id, note FROM queue_seen")
            .fetch_all(&q.app.state.db)
            .await
            .unwrap()
            .into_iter()
            .collect();
    assert_eq!(notes[&11].as_deref(), Some("no_improvement"));
    assert_eq!(notes[&12].as_deref(), Some("not_matched"));
    assert_eq!(notes[&13].as_deref(), Some("rejected_by_arr"));
    assert_eq!(notes[&14].as_deref(), Some("outside_download"));
}

#[tokio::test]
async fn unimportable_downloads_are_removed_only_when_asked_and_provably_not_better() {
    let q = Q::new().await;
    q.offer(vec![
        release(11, 8, "DL1", json!([{ "id": 3, "name": "Spanish" }]), 0),
        // No language label: it might be fine, so it stays.
        release(12, 1, "DL2", json!([]), 0),
    ]);
    // Switched off by default.
    let auto = on(json!({ "queue_mode": "auto", "queue_remove_not_upgrade": false }));
    q.scan(auto.clone(), 0).await;
    q.scan(auto.clone(), 2 * HOUR).await;
    assert!(q.arr.deleted().is_empty());

    let removing =
        on(json!({ "queue_mode": "auto", "queue_remove_unimportable": true, "queue_remove_not_upgrade": false }));
    let r = q.scan(removing, 3 * HOUR).await;
    assert_eq!(r.done, 1, "{r:?}");
    assert_eq!(
        q.arr.deleted(),
        ["/api/v3/queue/11?removeFromClient=true&blocklist=true&skipRedownload=true&changeCategory=false"]
    );
    let a = q.actions().await;
    assert_eq!((a[0].reason.as_str(), a[0].state.as_str()), ("unimportable", "done"));
    assert_eq!(a.len(), 1);
}

fn saying(mut r: (Value, Value), line: &str) -> (Value, Value) {
    r.0["statusMessages"] = json!([{ "title": "Release.mkv", "messages": [line] }]);
    r
}

const CF_NO_UPGRADE: &str =
    "Not a Custom Format upgrade for existing movie file(s). New: [] (0) do not improve on Existing: [Erai-Raws] (10)";
const BY_ID: &str =
    "Found matching movie via grab history, but release was matched to movie by ID. Manual Import required.";

#[tokio::test]
async fn what_the_arr_says_is_kept_and_a_download_it_calls_no_upgrade_is_removed() {
    let q = Q::new().await;
    let mut cf = saying(release(11, 8, "DL1", json!([{ "id": 3, "name": "Spanish" }]), 0), CF_NO_UPGRADE);
    cf.1["rejections"] = json!([{ "reason": CF_NO_UPGRADE, "type": "permanent" }]);
    // No language label: predatarr can't tell, but the *arr has compared.
    let unlabelled = saying(release(12, 1, "DL2", json!([]), 0), CF_NO_UPGRADE);
    // The listing knows more than the queue: a sample is never removed as "no upgrade".
    let mut sample = saying(release(13, 9, "DL3", json!([]), 0), CF_NO_UPGRADE);
    sample.1["rejections"] = json!([{ "reason": "Sample", "type": "permanent" }]);
    // Matched by id only: the *arr wants a manual import, and the German file is better.
    let by_id = named(saying(german_release(14, 8, "DL4"), BY_ID), "French.2021.German.1080p.BluRay.x264-GRP");
    // Another obstacle besides "no upgrade".
    let mut other = release(15, 1, "DL5", json!([]), 0);
    other.0["statusMessages"] =
        json!([{ "title": "t", "messages": [CF_NO_UPGRADE, "No files found are eligible for import"] }]);
    q.offer(vec![cf, unlabelled, sample, by_id, other]);

    let s = on(json!({ "queue_mode": "propose" }));
    q.scan(s.clone(), 0).await;
    let seen: BTreeMap<i64, (Option<String>, Option<String>)> =
        sqlx::query_as::<_, (i64, Option<String>, Option<String>)>(
            "SELECT queue_id, arr_block, arr_message FROM queue_seen",
        )
        .fetch_all(&q.app.state.db)
        .await
        .unwrap()
        .into_iter()
        .map(|(id, b, m)| (id, (b, m)))
        .collect();
    assert_eq!(seen[&11], (Some("not_upgrade".into()), Some(CF_NO_UPGRADE.into())));
    assert_eq!(seen[&14], (Some("matched_by_id".into()), Some(BY_ID.into())));
    assert_eq!(seen[&15].0.as_deref(), Some("other"));
    assert_eq!(
        seen[&15].1.as_deref(),
        Some(format!("{CF_NO_UPGRADE}\nNo files found are eligible for import").as_str())
    );

    q.scan(s.clone(), 2 * HOUR).await;
    let reasons: BTreeMap<String, String> =
        q.actions().await.into_iter().map(|a| (a.title.clone(), a.reason.clone())).collect();
    assert_eq!(
        reasons,
        [
            ("Release.DL1".to_owned(), "not_upgrade".to_owned()),
            ("Release.DL2".to_owned(), "not_upgrade".to_owned()),
            ("French.2021.German.1080p.BluRay.x264-GRP".to_owned(), "better_download".to_owned()),
        ]
        .into(),
        "the sample and the download with another obstacle stay"
    );
    let detail: Value = serde_json::from_str(&q.actions().await[0].detail_json).unwrap();
    assert_eq!(detail["arr_block"], "not_upgrade");
    assert!(detail["messages"].as_array().unwrap().contains(&json!(CF_NO_UPGRADE)));

    // Approved, it is checked once more and removed like any other.
    let ids: Vec<i64> = q.actions().await.iter().filter(|a| a.reason == "not_upgrade").map(|a| a.id).collect();
    for id in &ids {
        qdb::approve(&q.app.state.db, *id, predatarr::now()).await.unwrap();
    }
    let r = q.scan(s.clone(), 2 * HOUR + 60).await;
    assert_eq!(r.done, 2, "{r:?}");
    let deleted = q.arr.deleted();
    assert!(
        deleted.iter().any(|d| d.starts_with("/api/v3/queue/11?"))
            && deleted.iter().any(|d| d.starts_with("/api/v3/queue/12?"))
    );
    assert_eq!(deleted.len(), 2);

    // Switched off, an open proposal of this kind closes.
    q.offer(vec![saying(release(16, 1, "DL6", json!([]), 0), CF_NO_UPGRADE)]);
    q.scan(s.clone(), 3 * HOUR).await;
    q.scan(s.clone(), 5 * HOUR).await;
    let open = |a: &[qdb::ActionRow]| a.iter().any(|x| x.title == "Release.DL6" && x.state == "proposed");
    assert!(open(&q.actions().await));
    q.scan(on(json!({ "queue_mode": "propose", "queue_remove_not_upgrade": false })), 6 * HOUR).await;
    assert!(!open(&q.actions().await));
}

#[tokio::test]
async fn trusting_the_arr_removes_and_blocks_a_no_upgrade_at_once() {
    let q = Q::new().await;
    // The listing finds a sample, so predatarr's own check would not agree to remove it.
    let mut sample = saying(release(13, 9, "DL3", json!([]), 0), CF_NO_UPGRADE);
    sample.1["rejections"] = json!([{ "reason": "Sample", "type": "permanent" }]);
    q.offer(vec![sample]);

    // Not trusted: it stays, however long it waits.
    let base = json!({ "queue_mode": "auto", "queue_blocklist": false, "queue_blocked_after": 3600 });
    q.scan(base.clone(), 0).await;
    q.scan(base.clone(), 2 * HOUR).await;
    assert!(q.arr.deleted().is_empty());

    // Trusted: removed in the very first scan after it is seen, blocklisted though the
    // general setting is off.
    let q = Q::new().await;
    let mut sample = saying(release(13, 9, "DL3", json!([]), 0), CF_NO_UPGRADE);
    sample.1["rejections"] = json!([{ "reason": "Sample", "type": "permanent" }]);
    q.offer(vec![sample]);
    let trusted = json!({
        "queue_mode": "auto", "queue_blocklist": false, "queue_not_upgrade_trust_arr": true,
        "queue_blocked_after": 30 * 86_400
    });
    let r = q.scan(trusted, 0).await;
    assert_eq!(r.done, 1, "{r:?}");
    let deleted = q.arr.deleted();
    assert_eq!(deleted.len(), 1, "{deleted:?}");
    assert!(deleted[0].starts_with("/api/v3/queue/13?") && deleted[0].contains("blocklist=true"), "{deleted:?}");
}

/// A busy queue keeps changing while predatarr reads it. Read 200 at a time, the download that
/// sat at the page boundary slid onto the first page and was missed: its removal proposal expired
/// as "gone from the queue" though it never left, and came back scans later. Read in one go, it
/// stays proposed and nothing is lost.
#[tokio::test]
async fn a_queue_that_changes_while_it_is_read_keeps_its_proposals() {
    let q = Q::new().await;
    q.offer((1..=200).map(|i| downloading(i, 8, &format!("D{i}"), json!([]))).collect());
    let mut no_upgrade = saying(release(300, 9, "NOUP", json!([]), 0), CF_NO_UPGRADE);
    no_upgrade.1["rejections"] = json!([{ "reason": "Sample", "type": "permanent" }]);
    q.offer(vec![no_upgrade]);
    q.offer((201..=250).map(|i| downloading(i, 8, &format!("D{i}"), json!([]))).collect());
    q.arr.set(|s| s.finish_one_per_read = true);
    let settings = on(json!({ "queue_not_upgrade_trust_arr": true, "queue_precheck_downloads": false }));
    for (n, secs) in [0, HOUR, 2 * HOUR].into_iter().enumerate() {
        q.scan(settings.clone(), secs).await;
        let a = q.actions().await;
        let states: Vec<_> = a.iter().map(|a| (a.state.as_str(), a.reason.as_str(), a.error.as_deref())).collect();
        assert_eq!(states, [("proposed", "not_upgrade", None)], "scan {n}");
        let seen: Vec<i64> = sqlx::query_scalar("SELECT queue_id FROM queue_seen ORDER BY queue_id")
            .fetch_all(&q.app.state.db)
            .await
            .unwrap();
        // Each read saw the queue whole: 251 entries less the ones finished before it.
        assert_eq!(seen.len(), 251 - n, "scan {n}");
        assert!(seen.contains(&300), "scan {n}");
    }
}

#[tokio::test]
async fn failed_and_stalled_downloads_are_removed_with_the_chosen_switches() {
    let q = Q::new().await;
    let failed = json!({
        "id": 21, "downloadId": "F1", "movieId": 8, "title": "Failed.Release", "status": "failed",
        "trackedDownloadStatus": "error", "trackedDownloadState": "failed", "size": 100.0, "sizeleft": 50.0,
        "errorMessage": "Download failed"
    });
    let stalled = json!({
        "id": 22, "downloadId": "S1", "movieId": 1, "title": "Stalled.Release", "status": "downloading",
        "trackedDownloadStatus": "warning", "trackedDownloadState": "downloading", "size": 100.0, "sizeleft": 50.0,
        "statusMessages": [{ "title": "t", "messages": ["The download is stalled with no connections"] }]
    });
    let moving_then_stuck = json!({
        "id": 23, "downloadId": "M1", "movieId": 9, "title": "Moving.Release", "status": "downloading",
        "trackedDownloadStatus": "ok", "trackedDownloadState": "downloading", "size": 100.0, "sizeleft": 50.0
    });
    q.arr.set(|s| s.queue = vec![failed, stalled, moving_then_stuck]);
    let s = json!({
        "queue_mode": "propose", "queue_stalled_after": 3600, "queue_blocklist": false, "queue_remove_from_client": false
    });
    // Failed at once; stalled only after an hour without progress.
    let r = q.scan(s.clone(), 0).await;
    assert_eq!(r.proposed, 1);
    q.arr.set(|a| a.queue[2]["sizeleft"] = json!(40.0));
    assert_eq!(
        q.scan(s.clone(), 2 * HOUR).await.proposed,
        1,
        "only the stalled download joins; the moving one doesn't"
    );
    let a = q.actions().await;
    assert_eq!(a.iter().map(|x| x.reason.as_str()).collect::<Vec<_>>(), ["failed", "stalled"]);
    assert!(q.arr.deleted().is_empty(), "propose mode removes nothing");

    // Approving the failed one removes it, without blocklisting or touching the client.
    qdb::approve(&q.app.state.db, a[0].id, predatarr::now()).await.unwrap();
    let r = q.scan(s.clone(), 2 * HOUR + 60).await;
    assert_eq!(r.done, 1);
    assert_eq!(
        q.arr.deleted(),
        ["/api/v3/queue/21?removeFromClient=false&blocklist=false&skipRedownload=true&changeCategory=false"]
    );

    // Dismissing the other means it is not proposed again.
    assert!(
        qdb::transition(&q.app.state.db, a[1].id, &["proposed"], "dismissed", None, predatarr::now()).await.unwrap()
    );
    q.scan(s.clone(), 3 * HOUR).await;
    let stalled_rows: Vec<_> = q.actions().await.into_iter().filter(|x| x.title == "Stalled.Release").collect();
    assert_eq!(stalled_rows.len(), 1, "a dismissed download is not proposed again");
    // The "moving" one has stood still for two hours by now, so it is stalled too.
    assert!(q.actions().await.iter().any(|x| x.title == "Moving.Release" && x.reason == "stalled"));
    assert_eq!(q.arr.deleted().len(), 1);

    // Switched off per category.
    let none = json!({ "queue_mode": "propose", "queue_stalled_after": 3600, "queue_remove_failed": false, "queue_remove_stalled": false });
    let open = |a: Vec<qdb::ActionRow>| a.into_iter().filter(|x| x.state == "proposed").count();
    assert_eq!(open(q.actions().await), 1);
    q.scan(none, 4 * HOUR).await;
    assert_eq!(open(q.actions().await), 0, "switching a category off closes its open proposals");
}

fn failed_entry(id: i64, dl: &str, movie: i64) -> Value {
    json!({
        "id": id, "downloadId": dl, "movieId": movie, "title": format!("Failed.{dl}"), "status": "failed",
        "trackedDownloadStatus": "error", "trackedDownloadState": "failed", "size": 100.0, "sizeleft": 50.0,
        "errorMessage": "Download failed"
    })
}

#[tokio::test]
async fn each_kind_of_action_is_proposed_or_run_as_its_own_mode_says() {
    let q = Q::new().await;
    q.offer(vec![german_release(11, 8, "DL1")]);
    q.arr.set(|s| s.queue.push(failed_entry(21, "F1", 1)));
    // Proposing overall, removing failed downloads by itself.
    let mixed = on(json!({ "queue_mode_failed": "auto" }));
    let r = q.scan(mixed.clone(), 0).await;
    assert_eq!(r.done, 1, "{r:?}");
    assert_eq!(q.arr.deleted().len(), 1, "the failed download went at once");
    let r = q.scan(mixed.clone(), 2 * HOUR).await;
    assert_eq!((r.proposed, r.done), (1, 0), "{r:?}");
    let a = q.actions().await;
    let got: Vec<_> = a.iter().map(|x| (x.reason.as_str(), x.state.as_str(), x.trigger.as_str())).collect();
    assert_eq!(got, [("failed", "done", "auto"), ("better_download", "proposed", "auto")]);
    assert!(q.arr.posts().is_empty(), "the import waits for a person");

    // Automatic overall, imports asked about: the import stays a proposal, a new failure goes.
    q.arr.set(|s| s.queue.push(failed_entry(22, "F2", 9)));
    let auto = on(json!({ "queue_mode": "auto", "queue_mode_import": "propose" }));
    let r = q.scan(auto, 2 * HOUR + 60).await;
    assert_eq!(r.done, 1, "{r:?}");
    assert!(q.arr.posts().is_empty(), "an earlier import proposal is not run by switching other kinds on");
    assert_eq!(q.arr.deleted().len(), 2);

    // Switching imports to automatic later runs the open proposal, within the daily limit.
    let r = q.scan(on(json!({ "queue_mode_import": "auto" })), 2 * HOUR + 120).await;
    assert_eq!(r.done, 1, "{r:?}");
    assert_eq!(q.arr.posts().len(), 1);
}

#[tokio::test]
async fn the_daily_limit_counts_only_automatic_actions() {
    let q = Q::new().await;
    q.arr.set(|s| s.queue = vec![failed_entry(21, "F1", 1), failed_entry(22, "F2", 8), failed_entry(23, "F3", 9)]);
    // One proposal approved by a person first: it does not use the automatic action of the day.
    q.scan(on(json!({})), 0).await;
    let first = q.actions().await[0].id;
    qdb::approve(&q.app.state.db, first, predatarr::now()).await.unwrap();
    let limited = on(json!({ "queue_mode_failed": "auto", "queue_daily_actions": 1 }));
    let r = q.scan(limited.clone(), 60).await;
    assert_eq!(r.done, 2, "the approved one and one automatic one: {r:?}");
    let a = q.actions().await;
    let got: Vec<_> = a.iter().map(|x| (x.state.as_str(), x.trigger.as_str())).collect();
    assert_eq!(got.iter().filter(|g| **g == ("done", "manual")).count(), 1, "{got:?}");
    assert_eq!(got.iter().filter(|g| **g == ("done", "auto")).count(), 1, "{got:?}");
    assert_eq!(got.iter().filter(|g| g.0 == "proposed").count(), 1, "past the limit it waits: {got:?}");
}

/// A person's own action on a download, approved, as `POST /queue/entries/../decide` makes it.
async fn by_hand(q: &Q, queue_id: i64, reason: &str) -> i64 {
    let (key, title): (String, String) = sqlx::query_as("SELECT group_key, title FROM queue_seen WHERE queue_id = ?")
        .bind(queue_id)
        .fetch_one(&q.app.state.db)
        .await
        .unwrap();
    let new = qdb::NewAction {
        instance_id: q.id,
        group_key: &key,
        queue_ids: &[queue_id],
        title: &title,
        action: engine::action_for(reason),
        reason,
        item_ids: &[],
        detail: &json!({}),
        state: "approved",
        trigger: "manual",
    };
    qdb::insert_action(&q.app.state.db, &new, predatarr::now()).await.unwrap().unwrap()
}

#[tokio::test]
async fn a_person_can_import_or_remove_a_download_predatarr_made_no_proposal_for() {
    let q = Q::new().await;
    // Not better (the same language the item has): no proposal, and the *arr will not import it.
    let spanish = release(11, 8, "DL1", json!([{ "id": 3, "name": "Spanish" }]), 0);
    let other = release(12, 9, "DL2", json!([{ "id": 3, "name": "Spanish" }]), 0);
    q.offer(vec![spanish, other]);
    let s = on(json!({ "queue_remove_not_upgrade": false }));
    q.scan(s.clone(), 0).await;
    let r = q.scan(s.clone(), 2 * HOUR).await;
    assert_eq!(r.proposed, 0);
    assert!(q.actions().await.is_empty());

    by_hand(&q, 11, "manual_import").await;
    let r = q.scan(s.clone(), 2 * HOUR + 60).await;
    assert_eq!((r.done, r.failed), (1, 0), "{r:?}");
    let posts = q.arr.posts();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0]["files"][0]["movieId"], 8, "imported whatever the verdict was");
    let a = &q.actions().await[0];
    assert_eq!((a.state.as_str(), a.trigger.as_str(), a.reason.as_str()), ("done", "manual", "manual_import"));

    // Remove uses the instance's remove options and counts nothing against the daily limit.
    by_hand(&q, 12, "manual_remove").await;
    let limited = on(json!({ "queue_daily_actions": 1 }));
    let r = q.scan(limited, 2 * HOUR + 120).await;
    assert_eq!(r.done, 1, "{r:?}");
    assert_eq!(
        q.arr.deleted(),
        ["/api/v3/queue/12?removeFromClient=true&blocklist=true&skipRedownload=true&changeCategory=false"]
    );
}

#[tokio::test]
async fn an_import_by_hand_with_nothing_importable_expires_and_a_left_download_is_forgotten_with_the_queue() {
    let q = Q::new().await;
    let mut sample = release(13, 1, "DL3", json!([{ "id": 4, "name": "German" }]), 0);
    sample.1["rejections"] = json!([{ "reason": "Sample", "type": "permanent" }]);
    q.offer(vec![sample]);
    q.scan(on(json!({})), 0).await;
    q.scan(on(json!({})), 2 * HOUR).await;
    let id = by_hand(&q, 13, "manual_import").await;
    let key: String = sqlx::query_scalar("SELECT group_key FROM queue_seen WHERE queue_id = 13")
        .fetch_one(&q.app.state.db)
        .await
        .unwrap();
    qdb::leave(&q.app.state.db, q.id, &key, predatarr::now()).await.unwrap();
    q.scan(on(json!({})), 2 * HOUR + 60).await;
    let a = qdb::get_action(&q.app.state.db, id).await.unwrap().unwrap();
    assert_eq!((a.state.as_str(), a.error.as_deref()), ("expired", Some("nothing_to_import")));
    assert!(q.arr.posts().is_empty());
    assert_eq!(qdb::left_entries(&q.app.state.db, q.id).await.unwrap(), 1);
    q.arr.set(|s| s.queue.clear());
    q.scan(on(json!({})), 3 * HOUR).await;
    assert!(qdb::left(&q.app.state.db, q.id).await.unwrap().is_empty(), "gone from the queue, gone from the list");
}

#[tokio::test]
async fn an_undone_dismissal_lets_the_download_be_proposed_again() {
    let q = Q::new().await;
    q.offer(vec![german_release(11, 8, "DL1")]);
    q.scan(on(json!({})), 0).await;
    q.scan(on(json!({})), 2 * HOUR).await;
    let a = q.actions().await.remove(0);
    qdb::transition(&q.app.state.db, a.id, &["proposed"], "dismissed", None, predatarr::now()).await.unwrap();
    assert_eq!(q.scan(on(json!({})), 3 * HOUR).await.proposed, 0);
    let dismissed = qdb::get_action(&q.app.state.db, a.id).await.unwrap().unwrap();
    assert!(qdb::undismiss(&q.app.state.db, &dismissed, predatarr::now()).await.unwrap());
    assert_eq!(q.scan(on(json!({})), 4 * HOUR).await.proposed, 1);
}

#[tokio::test]
async fn an_import_is_checked_again_just_before_it_runs() {
    let q = Q::new().await;
    q.offer(vec![german_release(11, 8, "DL1")]);
    q.scan(on(json!({})), 0).await;
    q.scan(on(json!({})), 2 * HOUR).await;
    let id = q.actions().await[0].id;
    qdb::approve(&q.app.state.db, id, predatarr::now()).await.unwrap();
    // Meanwhile the listing changes: the release now names another language.
    q.arr.set(|s| s.listings.get_mut("DL1").unwrap()[0]["languages"] = json!([{ "id": 3, "name": "Spanish" }]));
    let mut events = q.app.state.hunt.events.subscribe();
    let r = q.scan(on(json!({})), 2 * HOUR + 60).await;
    assert_eq!(r.done, 0);
    assert!(q.arr.posts().is_empty());
    let a = &q.actions().await[0];
    assert_eq!((a.state.as_str(), a.error.as_deref()), ("expired", Some("no_longer_better")));
    assert!(queue_updated(&mut events, q.id), "the page learns the approved import expired");
}

#[tokio::test]
async fn off_mode_and_gone_downloads() {
    let q = Q::new().await;
    q.offer(vec![german_release(11, 8, "DL1")]);
    let off = json!({ "queue_mode": "off", "queue_blocked_after": 3600 });
    q.scan(off.clone(), 0).await;
    q.scan(off, 2 * HOUR).await;
    assert!(q.actions().await.is_empty());
    let seen: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM queue_seen").fetch_one(&q.app.state.db).await.unwrap();
    assert_eq!(seen, 0, "off means the queue isn't even read");

    q.scan(on(json!({})), 3 * HOUR).await;
    q.scan(on(json!({})), 6 * HOUR).await;
    assert_eq!(q.actions().await[0].state, "proposed");
    // The *arr (or a person) dealt with it meanwhile.
    q.arr.set(|s| s.queue.clear());
    let mut events = q.app.state.hunt.events.subscribe();
    q.scan(on(json!({})), 7 * HOUR).await;
    let a = &q.actions().await[0];
    assert_eq!((a.state.as_str(), a.error.as_deref()), ("expired", Some("gone_from_queue")));
    assert!(queue_updated(&mut events, q.id), "the page learns the download is gone");
}

#[tokio::test]
async fn a_scan_an_auth_error_cuts_short_still_updates_the_page() {
    let q = Q::new().await;
    q.offer(vec![german_release(11, 8, "DL1"), german_release(12, 1, "DL2")]);
    q.scan(on(json!({})), 0).await;
    q.scan(on(json!({})), 2 * HOUR).await;
    let proposal = q.actions().await.into_iter().find(|a| a.title == "Release.DL1").unwrap();
    assert_eq!(proposal.state, "proposed");
    // DL1 leaves the queue, and the *arr rejects the key once DL2 is judged again.
    q.arr.set(|s| {
        s.queue.retain(|r| r["downloadId"] != "DL1");
        s.listing_status = 401;
    });
    let mut events = q.app.state.hunt.events.subscribe();
    let settings = InstanceSettings::default().patched(&on(json!({}))).unwrap();
    let inst = lib::get_instance(&q.app.state.db, q.id).await.unwrap().unwrap();
    let deps = q.app.state.hunt.deps();
    let client = client_for(deps, &inst).unwrap();
    let r = engine::run(deps, &inst, &client, &settings, &q.app.state.hunt.events, q.t0 + 3 * HOUR).await;
    assert!(matches!(&r, Err(e) if e.code() == "instance_auth_failed"), "the scan stops at the auth error");
    let a = q.actions().await.into_iter().find(|a| a.id == proposal.id).unwrap();
    assert_eq!((a.state.as_str(), a.error.as_deref()), ("expired", Some("gone_from_queue")));
    assert!(queue_updated(&mut events, q.id), "the page learns the proposal expired");
}

#[tokio::test]
async fn a_failing_listing_is_noted_not_fatal() {
    let q = Q::new().await;
    q.offer(vec![german_release(11, 8, "DL1")]);
    q.scan(on(json!({})), 0).await;
    q.arr.set(|s| s.listing_status = 500);
    let r = q.scan(on(json!({})), 2 * HOUR).await;
    assert_eq!(r.proposed, 0);
    let note: Option<String> =
        sqlx::query_scalar("SELECT note FROM queue_seen WHERE queue_id = 11").fetch_one(&q.app.state.db).await.unwrap();
    assert_eq!(note.as_deref(), Some("listing_failed"));
}

#[tokio::test]
async fn a_season_pack_is_imported_file_by_file_for_the_episodes_it_was_grabbed_for() {
    let server = arr::sonarr(false).await;
    let series = fixture("sonarr", "series").as_array().unwrap()[0].clone();
    Mock::given(method("GET"))
        .and(path("/api/v3/series/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(series))
        .with_priority(1)
        .mount(&server)
        .await;
    let q = Q::on("sonarr", server).await;
    let entry = |id: i64, episode: i64| {
        json!({
            "id": id, "downloadId": "PACK", "seriesId": 1, "episodeId": episode, "seasonNumber": 1,
            "title": "The.Show.S01.German", "status": "completed", "trackedDownloadStatus": "warning",
            "trackedDownloadState": "importBlocked", "size": 9000.0, "sizeleft": 0.0,
            "outputPath": "/downloads/The.Show.S01.German", "protocol": "usenet"
        })
    };
    let file = |name: &str, episode: i64| {
        json!({
            "path": format!("/downloads/The.Show.S01.German/{name}.mkv"), "name": name, "size": 3000,
            "series": { "id": 1 }, "seasonNumber": 1, "episodes": [{ "id": episode }],
            "quality": { "quality": { "id": 7, "name": "Bluray-1080p", "source": "bluray", "resolution": 1080 } },
            "languages": [{ "id": 4, "name": "German" }], "releaseGroup": "GRP", "downloadId": "PACK",
            "customFormatScore": 0, "indexerFlags": 0, "releaseType": "seasonPack", "rejections": []
        })
    };
    q.arr.set(|s| {
        // Grabbed for E04 (has a French file) and E02 (missing); the pack also holds E03.
        s.queue = vec![entry(31, 14), entry(32, 12)];
        s.listings.insert(
            "PACK".into(),
            vec![file("S01E04", 14), file("S01E02", 12), file("S01E03", 13), file("S01E01", 11)],
        );
    });
    let auto = on(json!({ "queue_mode": "propose" }));
    q.scan(auto.clone(), 0).await;
    assert_eq!(q.scan(auto.clone(), 2 * HOUR).await.proposed, 1, "one action for the whole download");
    let a = q.actions().await;
    assert_eq!(a[0].queue_ids_json, "[31,32]");
    let detail: Value = serde_json::from_str(&a[0].detail_json).unwrap();
    let chosen: Vec<_> = detail["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["name"].as_str().unwrap().to_owned(), f["selected"].as_bool().unwrap(), f["skip"].clone()))
        .collect();
    assert_eq!(
        chosen,
        [
            ("S01E04.mkv".into(), true, Value::Null),
            ("S01E02.mkv".into(), true, Value::Null),
            ("S01E03.mkv".into(), false, json!("not_matched")),
            ("S01E01.mkv".into(), false, json!("not_matched")),
        ]
    );

    qdb::approve(&q.app.state.db, a[0].id, predatarr::now()).await.unwrap();
    let r = q.scan(auto, 2 * HOUR + 60).await;
    // The mock library never changes, so the check after the import notices nothing arrived.
    assert_eq!((r.done, r.failed), (0, 1));
    let posts = q.arr.posts();
    assert_eq!(posts.len(), 1);
    let files = posts[0]["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    for f in files {
        assert_eq!(f["seriesId"], 1);
        assert_eq!(f["downloadId"], "PACK");
        assert_eq!(f["releaseType"], "seasonPack");
    }
    let ids: Vec<Value> = files.iter().map(|f| f["episodeIds"].clone()).collect();
    assert!(ids.contains(&json!([14])) && ids.contains(&json!([12])), "{ids:?}");
    assert_eq!(q.actions().await[0].state, "failed");
}

/// A download still in progress, as the *arr reports it with the quality and languages it parsed.
fn downloading(id: i64, movie: i64, dl: &str, languages: Value) -> (Value, Value) {
    let rec = json!({
        "id": id, "downloadId": dl, "movieId": movie, "title": format!("Release.{dl}"),
        "status": "downloading", "trackedDownloadStatus": "ok", "trackedDownloadState": "downloading",
        "statusMessages": [], "size": 5000.0, "sizeleft": 2500.0,
        "quality": { "quality": { "id": 7, "name": "Bluray-1080p", "source": "bluray", "resolution": 1080 },
                     "revision": { "version": 1 } },
        "languages": languages, "customFormatScore": 0,
        "protocol": "torrent", "downloadClient": "qbit"
    });
    (rec, Value::Null)
}

#[tokio::test]
async fn a_download_in_progress_that_would_be_no_upgrade_is_removed_and_blocklisted() {
    let q = Q::new().await;
    let german = json!([{ "id": 4, "name": "German" }]);
    // Movie 2 already has German and English: nothing downloaded for it can be better.
    // Movie 8 has French only: the German release would fix it. Movie 4 has no usable file info.
    let mut no_quality = downloading(13, 8, "DL3", german.clone());
    no_quality.0["quality"] = Value::Null;
    q.offer(vec![downloading(11, 2, "DL1", german.clone()), downloading(12, 8, "DL2", german.clone()), no_quality]);

    // Off by default: nothing is judged.
    assert_eq!(q.scan(on(json!({})), 0).await.proposed, 0);
    let s = on(json!({ "queue_precheck_downloads": true, "queue_blocklist": false }));
    let r = q.scan(s.clone(), 60).await;
    assert_eq!(r.proposed, 1, "{r:?}");
    let actions = q.actions().await;
    assert_eq!(
        (actions[0].action.as_str(), actions[0].reason.as_str(), actions[0].title.as_str()),
        ("remove", "pending_not_upgrade", "Release.DL1")
    );
    let detail: Value = serde_json::from_str(&actions[0].detail_json).unwrap();
    assert_eq!(detail["files"][0]["verdict"]["decision"], "not_better");
    assert!(q.arr.deleted().is_empty(), "propose mode changes nothing");

    // Approved, it is removed, blocklisted even though the general switch is off.
    qdb::approve(&q.app.state.db, actions[0].id, predatarr::now()).await.unwrap();
    let r = q.scan(s, 120).await;
    assert_eq!(r.done, 1, "{r:?}");
    let deleted = q.arr.deleted();
    assert_eq!(deleted.len(), 1);
    assert!(deleted[0].starts_with("/api/v3/queue/11?") && deleted[0].contains("blocklist=true"), "{deleted:?}");
}

/// Radarr's movie listing carries no custom-format score; `GET /moviefile` does.
async fn radarr_with_scores(scores: Value) -> MockServer {
    let server = arr::radarr().await;
    Mock::given(method("GET"))
        .and(path("/api/v3/moviefile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(scores))
        .with_priority(1)
        .mount(&server)
        .await;
    server
}

async fn stored_file(q: &Q, title: &str) -> Value {
    let json: String = sqlx::query_scalar("SELECT file_json FROM item WHERE title = ?")
        .bind(title)
        .fetch_one(&q.app.state.db)
        .await
        .unwrap();
    serde_json::from_str(&json).unwrap()
}

#[tokio::test]
async fn radarr_file_scores_are_read_from_the_moviefile_endpoint() {
    let server = radarr_with_scores(json!([
        { "id": 102, "customFormatScore": 1500, "qualityCutoffNotMet": false },
        { "id": 101, "customFormatScore": 300, "qualityCutoffNotMet": true }
    ]))
    .await;
    let q = Q::on("radarr", server).await;
    let dual = stored_file(&q, "Dual").await;
    assert_eq!(dual["cf_score"], 1500, "{dual}");
    let eng = stored_file(&q, "Eng Only").await;
    assert_eq!((eng["cf_score"].as_i64(), eng["cutoff_not_met"].as_bool()), (Some(300), Some(true)), "{eng}");
    // A file the endpoint does not list keeps what the listing said.
    assert_eq!(stored_file(&q, "Und Nothing").await["cf_score"], 0);
}

#[tokio::test]
async fn a_download_the_arr_would_upgrade_to_is_left_running() {
    // Movie 2 has the right languages but a score under the profile's cutoff (1000): the *arr
    // still upgrades it to a release with a higher score, so predatarr must not remove it.
    let low = radarr_with_scores(json!([{ "id": 102, "customFormatScore": 0, "qualityCutoffNotMet": false }])).await;
    let q = Q::on("radarr", low).await;
    let mut dl = downloading(11, 2, "DL1", json!([{ "id": 4, "name": "German" }]));
    dl.0["customFormatScore"] = json!(500);
    q.offer(vec![dl.clone()]);
    let s = on(json!({ "queue_precheck_downloads": true }));
    let r = q.scan(s.clone(), 60).await;
    assert_eq!(r.proposed, 0, "{r:?}");
    assert!(q.actions().await.is_empty());

    // With the score already past the cutoff, the same release is no upgrade and goes.
    let high =
        radarr_with_scores(json!([{ "id": 102, "customFormatScore": 1500, "qualityCutoffNotMet": false }])).await;
    let q = Q::on("radarr", high).await;
    q.offer(vec![dl]);
    let r = q.scan(s.clone(), 60).await;
    assert_eq!(r.proposed, 1, "{r:?}");

    // The proposal stays open while the verdict holds. Once the next scan finds the *arr would
    // upgrade after all (the file, or the rules judging it, changed), it takes the proposal back
    // instead of leaving a stale "would be no upgrade" waiting for a decision.
    assert_eq!(q.scan(s.clone(), 120).await.proposed, 0);
    assert_eq!(q.actions().await[0].state, "proposed");
    sqlx::query("UPDATE item SET file_json = json_set(file_json, '$.cf_score', 0) WHERE title = 'Dual'")
        .execute(&q.app.state.db)
        .await
        .unwrap();
    let r = q.scan(s, 180).await;
    assert_eq!((r.proposed, r.done), (0, 0), "{r:?}");
    let a = &q.actions().await[0];
    assert_eq!((a.state.as_str(), a.error.as_deref()), ("expired", Some("no_longer_applies")));
    assert!(q.arr.deleted().is_empty());
}

async fn notes(q: &Q) -> BTreeMap<i64, Option<String>> {
    sqlx::query_as::<_, (i64, Option<String>)>("SELECT queue_id, note FROM queue_seen")
        .fetch_all(&q.app.state.db)
        .await
        .unwrap()
        .into_iter()
        .collect()
}

#[tokio::test]
async fn a_judged_download_without_a_proposal_says_why_predatarr_holds_back() {
    // Movie 2 already meets its target, but its score (0) is under the profile's cutoff: the *arr
    // would take the German release scoring 500, predatarr calls it no better. The *arr gives no
    // reason for waiting, so predatarr neither imports nor removes it.
    let low = radarr_with_scores(json!([{ "id": 102, "customFormatScore": 0, "qualityCutoffNotMet": false }])).await;
    let q = Q::on("radarr", low).await;
    let mut quiet = german_release(11, 2, "DL1");
    quiet.0["statusMessages"] = json!([]);
    q.offer(vec![
        quiet,
        named(saying(german_release(12, 8, "DL2"), BY_ID), "French.2021.German.1080p.BluRay.x264-GRP"),
    ]);
    let s = on(json!({ "queue_remove_unimportable": true, "queue_import": false }));
    q.scan(s.clone(), 0).await;
    let r = q.scan(s, 2 * HOUR).await;
    assert_eq!(r.proposed, 0, "{r:?}");
    let n = notes(&q).await;
    assert_eq!(n[&11].as_deref(), Some("arr_would_upgrade"));
    assert_eq!(n[&12].as_deref(), Some("import_off"), "better, but importing is off");

    // A proposal a person dismissed is not made again, and the page says so.
    let r = q.scan(on(json!({})), 2 * HOUR + 60).await;
    assert_eq!(r.proposed, 1, "{r:?}");
    let a = q.actions().await;
    assert!(
        qdb::transition(&q.app.state.db, a[0].id, &["proposed"], "dismissed", None, predatarr::now()).await.unwrap()
    );
    let r = q.scan(on(json!({})), 2 * HOUR + 120).await;
    assert_eq!(r.proposed, 0, "{r:?}");
    assert_eq!(notes(&q).await[&12].as_deref(), Some("dismissed"));
}

/// Sonarr downloads can wait for good on "matched to series by ID. Automatic import is not
/// possible", though Sonarr's own rules call each an upgrade. That manual import is all the
/// *arr asks for, so predatarr proposes it (and runs it in auto mode) as `arr_upgrade`.
#[tokio::test]
async fn the_arrs_own_upgrade_matched_by_id_only_is_imported_for_it() {
    // Movie 2 meets its target; its score (0) is under the cutoff, so the *arr wants the German
    // release scoring 500. Not better for the target, but the *arr's upgrade, nothing lost.
    let low = radarr_with_scores(json!([{ "id": 102, "customFormatScore": 0, "qualityCutoffNotMet": false }])).await;
    let q = Q::on("radarr", low).await;
    q.offer(vec![named(saying(german_release(11, 2, "DL1"), BY_ID), "Dual.2021.German.1080p.BluRay.x264-GRP")]);
    // The first sighting starts the *arr's time to import it itself.
    assert_eq!(q.scan(on(json!({})), 0).await.proposed, 0);
    let r = q.scan(on(json!({})), 2 * HOUR).await;
    assert_eq!(r.proposed, 1, "{r:?}");
    let a = q.actions().await;
    assert_eq!((a[0].action.as_str(), a[0].reason.as_str()), ("import", "arr_upgrade"));
    assert_eq!(a[0].item_ids_json, format!("[{}]", q.item("Dual").await));
    let detail: Value = serde_json::from_str(&a[0].detail_json).unwrap();
    assert_eq!(detail["files"][0]["verdict"]["decision"], "not_better");
    assert_eq!(detail["files"][0]["verdict"]["arr_upgrade"], true);
    assert_eq!(detail["files"][0]["selected"], true);
    assert!(q.arr.posts().is_empty(), "propose mode changes nothing");

    assert!(qdb::approve(&q.app.state.db, a[0].id, predatarr::now()).await.unwrap());
    let r = q.scan(on(json!({})), 2 * HOUR + 60).await;
    assert_eq!((r.done, r.failed), (1, 0), "{r:?}");
    let posts = q.arr.posts();
    assert_eq!(posts[0]["name"], "ManualImport");
    assert_eq!(posts[0]["files"][0]["movieId"], 2);

    // Importing switched off: the proposal is not made, and the page says why.
    let low = radarr_with_scores(json!([{ "id": 102, "customFormatScore": 0, "qualityCutoffNotMet": false }])).await;
    let q = Q::on("radarr", low).await;
    q.offer(vec![named(saying(german_release(11, 2, "DL1"), BY_ID), "Dual.2021.German.1080p.BluRay.x264-GRP")]);
    q.scan(on(json!({ "queue_import": false })), 0).await;
    assert_eq!(q.scan(on(json!({ "queue_import": false })), 2 * HOUR).await.proposed, 0);
    assert_eq!(notes(&q).await[&11].as_deref(), Some("import_off"));

    // Auto mode imports it by itself.
    let low = radarr_with_scores(json!([{ "id": 102, "customFormatScore": 0, "qualityCutoffNotMet": false }])).await;
    let q = Q::on("radarr", low).await;
    q.offer(vec![named(saying(german_release(11, 2, "DL1"), BY_ID), "Dual.2021.German.1080p.BluRay.x264-GRP")]);
    q.scan(on(json!({ "queue_mode": "auto" })), 0).await;
    let r = q.scan(on(json!({ "queue_mode": "auto" })), 2 * HOUR).await;
    assert_eq!(r.done, 1, "{r:?}");
    assert_eq!(q.arr.posts()[0]["name"], "ManualImport");
}

/// The release and file named as `name`.
fn named(mut r: (Value, Value), name: &str) -> (Value, Value) {
    r.0["title"] = json!(name);
    let dl = r.0["downloadId"].as_str().unwrap().to_owned();
    r.1["path"] = json!(format!("/downloads/{dl}/{name}.mkv"));
    r.1["name"] = json!(name);
    r
}

/// Matched by id only, a file imported on the *arr's word alone must be named after the movie or
/// series: "Street.World.Moonverse.Returned.the.Anime" is no name of a series the library
/// knows only as "Kingdom Street: Moonverse Returned".
#[tokio::test]
async fn the_arrs_own_upgrade_is_imported_only_under_one_of_the_items_names() {
    let low = radarr_with_scores(json!([{ "id": 102, "customFormatScore": 0, "qualityCutoffNotMet": false }])).await;
    let q = Q::on("radarr", low).await;
    q.offer(vec![named(saying(german_release(11, 2, "DL1"), BY_ID), "Duel.2021.German.1080p.BluRay.x264-GRP")]);
    q.scan(on(json!({ "queue_mode": "auto" })), 0).await;
    let r = q.scan(on(json!({ "queue_mode": "auto" })), 2 * HOUR).await;
    assert_eq!((r.proposed, r.done), (0, 0), "{r:?}");
    assert!(q.arr.posts().is_empty(), "nothing imported");
    assert!(q.arr.deleted().is_empty(), "nor removed: it may be the right movie after all");
    assert_eq!(notes(&q).await[&11].as_deref(), Some("name_mismatch"));

    // Added as an alias (the user's, the *arr's or a title source's), the name passes.
    let media: i64 = sqlx::query_scalar("SELECT id FROM media_title WHERE kind = 'movie' AND arr_id = 2")
        .fetch_one(&q.app.state.db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO title_alias (media_id, title, source, role, lang, fetched_at)
         VALUES (?, 'Duel', 'manual', 'alternative', 'en', 0)",
    )
    .bind(media)
    .execute(&q.app.state.db)
    .await
    .unwrap();
    let r = q.scan(on(json!({ "queue_mode": "auto" })), 2 * HOUR + 60).await;
    assert_eq!(r.done, 1, "{r:?}");
    assert_eq!(q.arr.posts()[0]["name"], "ManualImport");
}

#[tokio::test]
async fn a_release_name_without_languages_is_not_judged_by_the_arrs_stand_in() {
    // Sonarr lists "DUAL" and "Tri Audio" releases that name no language as the
    // series' original language. That stand-in made downloads "lose" a language they may
    // well have; they were removed and blocklisted.
    let q = Q::new().await;
    let english = json!([{ "id": 1, "name": "English" }]);
    let mut unlabelled = downloading(11, 1, "DL1", english.clone());
    unlabelled.0["title"] = json!("Eng.Only.2020.1080p.BluRay.DUAL.x264-GRP");
    let mut multi = downloading(12, 1, "DL2", english.clone());
    multi.0["title"] = json!("Eng.Only.2020.MULTi.1080p.BluRay.x264-GRP");
    let mut french = downloading(13, 1, "DL3", json!([{ "id": 2, "name": "French" }]));
    french.0["title"] = json!("Eng.Only.2020.FRENCH.1080p.BluRay.x264-GRP");
    q.offer(vec![unlabelled, multi, french]);

    let r = q.scan(on(json!({ "queue_precheck_downloads": true })), 60).await;
    assert_eq!(r.proposed, 1, "{r:?}");
    let a = q.actions().await;
    // Only the release that names its language is known to be no better.
    assert_eq!(
        (a[0].reason.as_str(), a[0].title.as_str()),
        ("pending_not_upgrade", "Eng.Only.2020.FRENCH.1080p.BluRay.x264-GRP")
    );
}

#[tokio::test]
async fn an_empty_listing_proves_a_download_unimportable_only_when_the_arr_says_so() {
    // Right after predatarr imported a "matched by ID" episode the download was still
    // queued with no files left to list, and the next scan proposed removing and blocklisting it.
    let q = Q::new().await;
    let just_imported = saying(german_release(11, 8, "DL1"), BY_ID);
    let nothing_there =
        saying(german_release(12, 1, "DL2"), "No files found are eligible for import in /downloads/DL2");
    q.offer(vec![just_imported, nothing_there]);
    q.arr.set(|s| s.listings.clear());

    let removing = on(json!({ "queue_remove_unimportable": true }));
    q.scan(removing.clone(), 0).await;
    let r = q.scan(removing, 2 * HOUR).await;
    assert_eq!(r.proposed, 1, "{r:?}");
    let a = q.actions().await;
    assert_eq!((a[0].reason.as_str(), a[0].title.as_str()), ("unimportable", "Release.DL2"));
    let notes = notes(&q).await;
    assert_eq!(notes[&11], Some("no_files".into()));
}

#[tokio::test]
async fn a_better_file_the_arr_refuses_is_kept_not_removed_as_unimportable() {
    // A German DL Bluray waited with "Unable to determine if file is a sample" and was
    // proposed for removal, never judged. predatarr still doesn't import it, but a removal needs
    // proof that it is no better.
    let q = Q::new().await;
    let sample = "Unable to determine if file is a sample";
    let refuse = |mut r: (Value, Value)| {
        r.1["rejections"] = json!([{ "reason": sample, "type": "permanent" }]);
        saying(r, sample)
    };
    // Movie 8 has French audio: German fixes it. Movie 1 is English: Spanish does not.
    q.offer(vec![
        refuse(german_release(11, 8, "DL1")),
        refuse(release(12, 1, "DL2", json!([{ "id": 3, "name": "Spanish" }]), 0)),
    ]);

    let removing = on(json!({ "queue_remove_unimportable": true }));
    q.scan(removing.clone(), 0).await;
    let r = q.scan(removing, 2 * HOUR).await;
    assert_eq!(r.proposed, 1, "{r:?}");
    let a = q.actions().await;
    assert_eq!((a[0].action.as_str(), a[0].title.as_str()), ("remove", "Release.DL2"));
    // The refused German file is judged better, but never imported.
    let notes = notes(&q).await;
    assert_eq!(notes[&11], Some("rejected_by_arr".into()));
    assert!(q.arr.posts().iter().all(|c| c["name"] != "ManualImport"));
}

/// Sonarr takes `….German.HR.WS.PDTV.XviD-…` for HDTV-720p at the grab and then refuses the file
/// as SDTV. Every listed file keeps what its name claimed against what the *arr read from it
/// (spec §10), agreeing or not; nothing is filtered or decided on it.
#[tokio::test]
async fn every_listed_file_keeps_what_its_name_claimed() {
    let q = Q::new().await;
    let quality = |name: &str, source: &str, res: i64| json!({ "quality": { "id": 1, "name": name, "source": source, "resolution": res } });
    let mut pdtv = saying(release(21, 8, "DL21", json!([{ "id": 4, "name": "German" }]), 0), CF_NO_UPGRADE);
    pdtv.0["title"] = json!("Some.Movie.2003.German.HR.WS.PDTV.XviD-TGRP");
    pdtv.0["indexer"] = json!("NZBdemo");
    pdtv.0["quality"] = quality("HDTV-720p", "television", 720);
    pdtv.1["quality"] = quality("SDTV", "television", 480);
    pdtv.1["releaseGroup"] = json!("TGRP");
    let mut fine = saying(release(22, 1, "DL22", json!([]), 0), CF_NO_UPGRADE);
    fine.0["title"] = json!("Other.Movie.2020.German.DL.1080p.BluRay.x264-GRP");
    fine.0["quality"] = quality("Bluray-1080p", "bluray", 1080);
    // A queue entry without a parsed quality has no claim to compare.
    let mut unknown = saying(release(23, 9, "DL23", json!([]), 0), CF_NO_UPGRADE);
    unknown.0["title"] = json!("Third.Movie.2021.German.1080p.WEB");
    q.offer(vec![pdtv, fine, unknown]);

    let s = on(json!({ "queue_mode": "propose" }));
    q.scan(s.clone(), 0).await;
    q.scan(s.clone(), 2 * HOUR).await;
    q.scan(s.clone(), 3 * HOUR).await;

    let all = qdb::list_claims(&q.app.state.db, &qdb::ClaimFilter { limit: 10, ..Default::default() }).await.unwrap();
    assert_eq!(all.len(), 2, "{all:?}");
    let lower = all.iter().find(|c| c.verdict == "lower").unwrap();
    assert_eq!(lower.release_title, "Some.Movie.2003.German.HR.WS.PDTV.XviD-TGRP");
    assert_eq!(lower.file_name, "Release.mkv");
    assert_eq!((lower.claimed_quality.as_str(), lower.claimed_resolution), ("HDTV-720p", 720));
    assert_eq!((lower.file_quality.as_str(), lower.file_resolution), ("SDTV", 480));
    assert_eq!((lower.indexer.as_deref(), lower.release_group.as_deref()), (Some("NZBdemo"), Some("TGRP")));
    assert_eq!((lower.item_kind.as_str(), lower.arr_item_id), ("movie", Some(8)));
    assert_eq!(lower.arr_block.as_deref(), Some("not_upgrade"));
    assert!(lower.rejections_json.contains("Not an upgrade"), "{}", lower.rejections_json);
    assert_eq!(lower.seen_count, 2, "listed in two scans, stored once");
    let agrees = all.iter().find(|c| c.verdict == "agrees").unwrap();
    assert_eq!(agrees.parsed_quality.as_deref(), Some("Bluray-1080p"), "predatarr's own parse of the name");

    // The API: rows with their markers, and the summary a rule would be judged by.
    let cookie = q.app.login().await;
    let rows = q.app.send(common::get("/api/v1/queue/quality-claims?verdict=lower&days=30").cookie(&cookie)).await;
    assert_eq!(rows.status, 200, "{}", rows.raw);
    assert_eq!(rows.body.as_array().unwrap().len(), 1);
    assert_eq!(rows.body[0]["markers"], json!(["GERMAN", "HR", "WS", "PDTV", "XVID", "TGRP"]));
    assert_eq!(
        rows.body[0]["rejections"][0],
        "Not an upgrade for existing movie file(s). Existing quality: Bluray-1080p."
    );
    let sum = q.app.send(common::get("/api/v1/queue/quality-claims/summary?days=30").cookie(&cookie)).await;
    assert_eq!(sum.status, 200, "{}", sum.raw);
    assert_eq!((sum.body["files"].as_i64(), sum.body["total"]["lower"].as_i64()), (Some(2), Some(1)));
    let pdtv = sum.body["markers"].as_array().unwrap().iter().find(|m| m["key"] == "PDTV").unwrap().clone();
    assert_eq!((pdtv["files"].as_i64(), pdtv["lower"].as_i64()), (Some(1), Some(1)));
    let german = sum.body["markers"].as_array().unwrap().iter().find(|m| m["key"] == "GERMAN").unwrap().clone();
    assert_eq!(
        (german["files"].as_i64(), german["lower"].as_i64(), german["agrees"].as_i64()),
        (Some(2), Some(1), Some(1))
    );
    assert_eq!(sum.body["pairs"][0]["key"], "HDTV-720p → SDTV");
    for bad in ["verdict=worse", "days=0", "limit=501", "unknown=1"] {
        let r = q.app.send(common::get(&format!("/api/v1/queue/quality-claims?{bad}")).cookie(&cookie)).await;
        assert_eq!(r.status, 400, "{bad}: {}", r.raw);
    }
    let r = q.app.send(common::get("/api/v1/queue/quality-claims?q=a%01b").cookie(&cookie)).await;
    assert_eq!(r.body["error"]["message"], "q must be at most 200 characters without control characters.");

    // The retention job keeps the newest claims within its bound.
    assert_eq!(qdb::trim_claims(&q.app.state.db, 1, 0).await.unwrap(), 1);
    assert_eq!(
        qdb::list_claims(&q.app.state.db, &qdb::ClaimFilter { limit: 10, ..Default::default() }).await.unwrap().len(),
        1
    );
}

/// Sonarr may match "Fathom.2026.S01E0x" by id to "Nadia's Fathoming with Deep Waters". The name
/// check is not only for the *arr's own upgrades: a better file must be named after its item too.
#[tokio::test]
async fn a_better_file_matched_by_id_is_imported_only_under_one_of_the_items_names() {
    let q = Q::on("radarr", arr::radarr().await).await;
    q.offer(vec![named(saying(german_release(11, 8, "DL1"), BY_ID), "Fathom.2026.German.1080p.BluRay.x264-GRP")]);
    q.scan(on(json!({ "queue_mode": "auto" })), 0).await;
    let r = q.scan(on(json!({ "queue_mode": "auto" })), 2 * HOUR).await;
    assert_eq!((r.proposed, r.done), (0, 0), "{r:?}");
    assert!(q.arr.posts().is_empty(), "nothing imported");
    assert_eq!(notes(&q).await[&11].as_deref(), Some("name_mismatch"));
}

/// Radarr matched downloads by id whose name starts with a collection or another language's
/// title; the movie's own title stood right before its year, further in.
#[tokio::test]
async fn a_movie_named_before_its_year_passes_the_name_check_wherever_it_stands() {
    let q = Q::on("radarr", arr::radarr().await).await;
    // "Eng Only" (2020) under a collection's name, with another year: not this film for sure.
    q.offer(vec![named(
        saying(german_release(11, 1, "DL1"), BY_ID),
        "Vault.50.Eng.Only.2019.German.1080p.BluRay.x264-GRP",
    )]);
    q.scan(on(json!({ "queue_mode": "auto" })), 0).await;
    let r = q.scan(on(json!({ "queue_mode": "auto" })), 2 * HOUR).await;
    assert_eq!((r.proposed, r.done), (0, 0), "{r:?}");
    assert_eq!(notes(&q).await[&11].as_deref(), Some("name_mismatch"));

    // With its own year the name is the film's.
    q.offer(vec![named(
        saying(german_release(12, 1, "DL2"), BY_ID),
        "Vault.50.Eng.Only.2020.German.1080p.BluRay.x264-GRP",
    )]);
    q.scan(on(json!({ "queue_mode": "auto" })), 3 * HOUR).await;
    let r = q.scan(on(json!({ "queue_mode": "auto" })), 5 * HOUR).await;
    assert_eq!(r.done, 1, "{r:?}");
    assert_eq!(q.arr.posts()[0]["name"], "ManualImport");
}

#[tokio::test]
async fn a_download_that_stands_still_is_removed_only_when_asked_and_never_while_paused() {
    let q = Q::new().await;
    let entry = |id: i64, dl: &str, status: &str| {
        json!({
            "id": id, "downloadId": dl, "movieId": 8, "title": format!("Slow.{dl}"), "status": status,
            "trackedDownloadStatus": "ok", "trackedDownloadState": "downloading", "size": 100.0, "sizeleft": 50.0
        })
    };
    q.arr.set(|s| s.queue = vec![entry(31, "Q1", "queued"), entry(32, "P1", "paused")]);
    let off = on(json!({ "queue_stalled_after": 30 * 86_400 }));
    q.scan(off.clone(), 0).await;
    assert_eq!(q.scan(off, 4 * 24 * HOUR).await.proposed, 0, "off unless asked for");

    let asked = on(json!({ "queue_stalled_after": 30 * 86_400, "queue_remove_no_progress": true }));
    // Two days is short of the three the setting waits for.
    assert_eq!(q.scan(asked.clone(), 2 * 24 * HOUR).await.proposed, 0);
    let r = q.scan(asked.clone(), 4 * 24 * HOUR + 60).await;
    assert_eq!(r.proposed, 1, "{r:?}");
    let a = q.actions().await;
    assert_eq!((a[0].reason.as_str(), a[0].action.as_str(), a[0].title.as_str()), ("no_progress", "remove", "Slow.Q1"));
    let detail: Value = serde_json::from_str(&a[0].detail_json).unwrap();
    assert!(detail["waited_secs"].as_i64().unwrap() >= 4 * 24 * 3600);

    // It moves again: the proposal no longer holds.
    q.arr.set(|s| s.queue[0]["sizeleft"] = json!(40.0));
    q.scan(asked, 4 * 24 * HOUR + 120).await;
    let a = q.actions().await;
    assert_eq!((a[0].state.as_str(), a[0].error.as_deref()), ("expired", Some("no_longer_applies")));
}

/// A torrent that waited two days for its turn starts by looking for peers, which its client shows as
/// stalled: it was removed and blocklisted at once, for the time it had waited.
#[tokio::test]
async fn a_download_whose_turn_has_just_come_is_not_stalled() {
    let q = Q::new().await;
    let entry = |status: &str| {
        json!({
            "id": 31, "downloadId": "T1", "movieId": 8, "title": "Queued.Torrent", "status": status,
            "trackedDownloadStatus": "ok", "trackedDownloadState": "downloading", "size": 100.0, "sizeleft": 100.0
        })
    };
    let auto = on(json!({ "queue_mode": "auto", "queue_stalled_after": 86_400 }));
    let hold = |status: &str| q.arr.set(|s| s.queue = vec![entry(status)]);
    hold("queued");
    q.scan(auto.clone(), 0).await;
    q.scan(auto.clone(), 48 * HOUR).await;
    hold("warning");
    let r = q.scan(auto.clone(), 48 * HOUR + 900).await;
    assert_eq!((r.proposed, r.done), (0, 0), "{r:?}");
    q.scan(auto.clone(), 71 * HOUR).await;
    assert!(q.arr.deleted().is_empty());
    // A day later there is still not a byte: now it has stalled, and the evidence says for how long.
    let r = q.scan(auto, 73 * HOUR).await;
    assert_eq!(r.done, 1, "{r:?}");
    let a = q.actions().await;
    assert_eq!((a.len(), a[0].reason.as_str(), a[0].state.as_str()), (1, "stalled", "done"));
    let detail: Value = serde_json::from_str(&a[0].detail_json).unwrap();
    assert_eq!(detail["waited_secs"], 73 * HOUR - (48 * HOUR + 900));
}

/// Episode 14 (S01E04) of the fixture's The Show, finished and held back by Sonarr because the
/// release's name numbers it `named`.
fn other_number(id: i64, dl: &str, named: &str, languages: Value) -> (Value, Value) {
    let title = format!("[Grp] The Show {named} [1080p][Multi]");
    let why = format!("Episode 1x04 was unexpected considering the {title} folder name");
    let rec = json!({
        "id": id, "downloadId": dl, "seriesId": 1, "episodeId": 14, "seasonNumber": 1, "title": title,
        "status": "completed", "trackedDownloadStatus": "warning", "trackedDownloadState": "importBlocked",
        "statusMessages": [{ "title": "f.mkv", "messages": [why] }],
        "size": 3000.0, "sizeleft": 0.0, "outputPath": format!("/downloads/{dl}"), "protocol": "usenet"
    });
    let file = json!({
        "path": format!("/downloads/{dl}/f.mkv"), "name": "f", "size": 3000,
        "series": { "id": 1 }, "seasonNumber": 1, "episodes": [{ "id": 14 }],
        "quality": { "quality": { "id": 7, "name": "Bluray-1080p", "source": "bluray", "resolution": 1080 } },
        "languages": languages, "releaseGroup": "Grp", "downloadId": dl, "customFormatScore": 0,
        "indexerFlags": 0, "releaseType": "singleEpisode",
        "rejections": [{ "reason": why, "type": "permanent" }]
    });
    (rec, file)
}

async fn sonarr_queue() -> Q {
    let server = arr::sonarr(false).await;
    let series = fixture("sonarr", "series").as_array().unwrap()[0].clone();
    Mock::given(method("GET"))
        .and(path("/api/v3/series/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(series))
        .with_priority(1)
        .mount(&server)
        .await;
    Q::on("sonarr", server).await
}

#[tokio::test]
async fn an_episode_the_name_numbers_otherwise_is_asked_about_once_per_series() {
    let german = || json!([{ "id": 4, "name": "German" }]);
    let q = sonarr_queue().await;
    q.offer(vec![other_number(41, "N1", "S01E17", german())]);
    // Even with automatic imports: nobody has confirmed the number.
    let auto = on(json!({ "queue_mode": "auto" }));
    q.scan(auto.clone(), 0).await;
    let r = q.scan(auto.clone(), 2 * HOUR).await;
    assert_eq!((r.proposed, r.done), (1, 0));
    let a = q.actions().await.remove(0);
    assert_eq!(
        (a.action.as_str(), a.reason.as_str(), a.state.as_str()),
        ("import", "episode_mismatch", "proposed"),
        "{}",
        a.detail_json
    );
    let detail: Value = serde_json::from_str(&a.detail_json).unwrap();
    let n = &detail["files"][0]["numbering"];
    assert_eq!((n["name"].as_str(), n["item"].as_str()), (Some("S01E17"), Some("S01E04")), "{detail}");
    assert_eq!((n["shift"].as_i64(), n["known"].as_bool()), (Some(13), Some(false)));
    assert!(q.arr.posts().is_empty());

    // Approved and remembered over the API; the import names the episode the *arr grabbed.
    let cookie = q.app.login().await;
    let settings = InstanceSettings::default().patched(&auto).unwrap();
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
        .bind(serde_json::to_string(&settings).unwrap())
        .bind(q.id)
        .execute(&q.app.state.db)
        .await
        .unwrap();
    let url = format!("/api/v1/queue/actions/{}/approve?remember=true", a.id);
    let ok = q.app.send(common::post(&url, json!({})).cookie(&cookie)).await;
    assert_eq!(ok.status, 200, "{}", ok.raw);
    q.scan(auto.clone(), 2 * HOUR + 60).await;
    let posts = q.arr.posts();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0]["files"][0]["episodeIds"], json!([14]));
    let kept = q.app.send(common::get("/api/v1/queue/episode-offsets").cookie(&cookie)).await;
    assert_eq!(
        (kept.body[0]["title"].as_str(), kept.body[0]["name_season"].as_i64(), kept.body[0]["shift"].as_i64()),
        (Some("The Show"), Some(1), Some(13)),
        "{}",
        kept.raw
    );

    // The next one with the same difference needs no confirmation; another difference does.
    q.offer(vec![other_number(42, "N2", "S01E17", german()), other_number(43, "N3", "S01E30", german())]);
    q.scan(on(json!({})), 2 * HOUR + 120).await;
    q.scan(on(json!({})), 5 * HOUR).await;
    let open: Vec<(String, String)> =
        q.actions().await.into_iter().filter(|a| a.state == "proposed").map(|a| (a.group_key, a.reason)).collect();
    assert!(open.contains(&("d:N2".into(), "better_download".into())), "{open:?}");
    assert!(open.contains(&("d:N3".into(), "episode_mismatch".into())), "{open:?}");

    // Forgotten, it is asked about again.
    let id = kept.body[0]["id"].as_i64().unwrap();
    let del =
        || common::req(axum::http::Method::DELETE, &format!("/api/v1/queue/episode-offsets/{id}")).cookie(&cookie);
    assert_eq!(q.app.send(del()).await.status, 204);
    assert_eq!(q.app.send(del()).await.status, 404);
}

#[tokio::test]
async fn only_a_number_the_arr_stumbles_over_is_asked_about() {
    let q = sonarr_queue().await;
    // Its language is not known to be right, but the *arr would import it by itself: a confirmed
    // numbering lets it through under its own reason.
    let und = || json!([]);
    // A sample is a real obstacle, whatever its number.
    let mut sample = other_number(52, "S2", "S01E17", und());
    let reasons = sample.1["rejections"].as_array_mut().unwrap();
    reasons.push(json!({ "reason": "Sample", "type": "permanent" }));
    // The file it has is as good, says the *arr too.
    let mut worse = other_number(53, "S3", "S01E17", und());
    worse.1["rejections"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "reason": "Not an upgrade for existing episode file(s)." }));
    // An absolute number without a season, and a name that cannot be read for sure.
    let absolute = other_number(54, "S4", "- 17", und());
    let unsure = other_number(55, "S5", "Part 3 of 17", und());
    q.offer(vec![sample, worse, absolute, unsure]);
    let s = on(json!({ "queue_remove_unimportable": false, "queue_remove_not_upgrade": false }));
    q.scan(s.clone(), 0).await;
    q.scan(s.clone(), 2 * HOUR).await;
    let mut got: Vec<(String, Value)> = q
        .actions()
        .await
        .into_iter()
        .map(|a| {
            assert_eq!(a.reason, "episode_mismatch");
            let d: Value = serde_json::from_str(&a.detail_json).unwrap();
            (a.group_key, d["files"][0]["numbering"]["name_season"].clone())
        })
        .collect();
    got.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(got, [("d:S4".to_owned(), json!(-1)), ("d:S5".to_owned(), Value::Null)]);

    // Nothing to remember for the one whose name cannot be read.
    let cookie = q.app.login().await;
    let actions = q.actions().await;
    let id = |key: &str| actions.iter().find(|a| a.group_key == key).unwrap().id;
    let approve = async |key: &str| {
        let url = format!("/api/v1/queue/actions/{}/approve?remember=true", id(key));
        q.app.send(common::post(&url, json!({})).cookie(&cookie)).await
    };
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
        .bind(serde_json::to_string(&InstanceSettings::default().patched(&s).unwrap()).unwrap())
        .bind(q.id)
        .execute(&q.app.state.db)
        .await
        .unwrap();
    assert_eq!(approve("d:S5").await.status, 400);
    assert_eq!(approve("d:S4").await.status, 200);
    // A season beside the absolute number is another numbering than none.
    q.offer(vec![other_number(56, "S6", "- 17", und()), other_number(57, "S7", "S2 - 17", und())]);
    q.scan(s.clone(), 3 * HOUR).await;
    q.scan(s, 6 * HOUR).await;
    let actions = q.actions().await;
    let action = |key: &str| actions.iter().find(|a| a.group_key == key).unwrap();
    let (again, other) = (action("d:S6"), action("d:S7"));
    assert_eq!(again.reason, "episode_offset", "{}", again.detail_json);
    assert_eq!(other.reason, "episode_mismatch", "{}", other.detail_json);
    let detail: Value = serde_json::from_str(&other.detail_json).unwrap();
    let n = &detail["files"][0]["numbering"];
    assert_eq!((n["name"].as_str(), n["name_season"].as_i64()), (Some("17"), Some(2)), "{detail}");
}

fn tried(state: &str, error: Option<&str>, attempts: i64) -> (String, Option<String>, i64) {
    (state.into(), error.map(str::to_owned), attempts)
}

#[tokio::test]
async fn a_busy_arr_gets_the_approved_imports_again_later() {
    let q = Q::two_approved().await;
    // Its database is locked: the first import is refused, and the second is not even sent.
    q.arr.set(|s| s.refuse_commands = vec![500]);
    let at = 2 * HOUR + 60;
    let r = q.scan(on(json!({})), at).await;
    assert_eq!((r.done, r.failed), (0, 0), "{r:?}");
    assert_eq!(q.tries().await, [tried("approved", Some("instance_error"), 1), tried("approved", None, 0)]);
    assert!(q.arr.posts().is_empty());
    let next = qdb::next_run(&q.app.state.db, q.id, 0).await.unwrap().unwrap();
    assert!((q.t0 + at + 30..q.t0 + at + 45).contains(&next), "due in half a minute: {next}");

    // Not before its time.
    q.resume(on(json!({})), at + 10).await;
    assert!(q.arr.posts().is_empty());

    let r = q.resume(on(json!({})), at + 60).await;
    assert_eq!((r.done, r.proposed), (2, 0), "{r:?}");
    assert_eq!(q.arr.posts().len(), 2, "each import once");
    assert_eq!(q.tries().await, [tried("done", None, 1), tried("done", None, 0)]);
    assert_eq!(qdb::next_run(&q.app.state.db, q.id, 0).await.unwrap(), None);
}

#[tokio::test]
async fn an_import_whose_answer_was_lost_is_looked_up_not_sent_twice() {
    let q = Q::two_approved().await;
    q.arr.set(|s| s.refuse_commands = vec![504]);
    q.scan(on(json!({})), 2 * HOUR + 60).await;
    assert_eq!(q.tries().await[0], tried("approved", Some("instance_error"), 1));
    // The import ran, so the download has left the queue: that is no reason to call it expired.
    let r = q.resume(on(json!({})), 2 * HOUR + 180).await;
    assert_eq!(r.done, 2, "{r:?}");
    let imports = q.arr.posts();
    assert_eq!(imports.len(), 2, "one POST per download: {imports:?}");
    assert!(q.tries().await.iter().all(|t| t.0 == "done"));
}

#[tokio::test]
async fn an_import_the_arr_is_still_working_on_is_followed_and_holds_the_next_one() {
    let q = Q::two_approved().await;
    q.arr.set(|s| {
        s.import_waits = true;
        s.command_state = "started".into();
        s.command_state_down = true;
    });
    let at = 2 * HOUR + 60;
    q.scan(on(json!({})), at).await;
    assert_eq!(q.tries().await, [tried("executing", None, 0), tried("approved", None, 0)], "taken, no try is lost");
    q.arr.set(|s| s.command_state_down = false);
    q.resume(on(json!({})), at + 60).await;
    assert_eq!(q.tries().await, [tried("executing", None, 0), tried("approved", None, 0)]);
    assert_eq!(q.arr.posts().len(), 1, "one import at a time");

    // Now it is done with it.
    q.arr.set(|s| {
        s.import_waits = false;
        s.command_state.clear();
        s.imported.insert(8);
        s.queue.retain(|r| r["downloadId"] != "DL1");
    });
    let r = q.resume(on(json!({})), at + 300).await;
    assert_eq!(r.done, 2, "{r:?}");
    assert_eq!(q.arr.posts().len(), 2);
}

#[tokio::test]
async fn an_import_the_arr_never_finishes_ends_as_failed() {
    let q = Q::two_approved().await;
    q.arr.set(|s| {
        s.import_waits = true;
        s.command_state = "started".into();
        s.command_state_down = true;
    });
    q.scan(on(json!({})), 2 * HOUR + 60).await;
    q.arr.set(|s| {
        s.command_state_down = false;
        s.refuse_commands = vec![500];
    });
    q.resume(on(json!({})), 9 * HOUR).await;
    assert_eq!(q.tries().await[0], tried("failed", Some("import_too_slow"), 0));
}

#[tokio::test]
async fn an_import_the_arr_dropped_in_a_restart_is_sent_again() {
    let q = Q::two_approved().await;
    q.arr.set(|s| {
        s.import_waits = true;
        s.command_state = "orphaned".into();
    });
    let at = 2 * HOUR + 60;
    q.scan(on(json!({ "queue_actions_per_scan": 1 })), at).await;
    assert_eq!(q.tries().await[0], tried("approved", Some("instance_invalid_response"), 1));
    q.arr.set(|s| {
        s.import_waits = false;
        s.command_state.clear();
    });
    let r = q.resume(on(json!({})), at + 60).await;
    assert_eq!(r.done, 2, "{r:?}");
}

#[tokio::test]
async fn a_removal_is_tried_again_and_given_up_after_ten_tries() {
    let q = Q::new().await;
    q.arr.set(|s| s.queue = vec![failed_entry(21, "F1", 1), failed_entry(22, "F2", 9)]);
    let s = on(json!({ "queue_mode_failed": "auto" }));
    // The first is removed though the answer is lost; the second has to wait.
    q.arr.set(|a| a.refuse_removals = vec![504]);
    q.scan(s.clone(), 0).await;
    assert_eq!(q.tries().await, [tried("approved", Some("instance_error"), 1), tried("approved", None, 0)]);
    q.arr.set(|a| a.refuse_removals = vec![503; 20]);
    let mut at = 0;
    for _ in 0..9 {
        at += HOUR;
        q.scan(s.clone(), at).await;
    }
    assert_eq!(q.tries().await, [tried("done", None, 1), tried("approved", Some("instance_error"), 9)]);
    let r = q.scan(s.clone(), at + 2 * HOUR).await;
    assert_eq!(r.failed, 1, "{r:?}");
    assert_eq!(q.tries().await[1].0, "failed");
    assert_eq!(q.arr.deleted().len(), 1);
}

#[tokio::test]
async fn an_automatic_removal_never_overtakes_an_import_that_is_tried_again() {
    let q = Q::new().await;
    let spanish = release(11, 8, "DL1", json!([{ "id": 3, "name": "Spanish" }]), 0);
    q.offer(vec![spanish]);
    q.scan(on(json!({ "queue_remove_not_upgrade": false })), 0).await;
    by_hand(&q, 11, "manual_import").await;
    q.arr.set(|s| s.refuse_commands = vec![503]);
    let trusting = on(json!({ "queue_mode": "auto", "queue_not_upgrade_trust_arr": true }));
    q.scan(trusting.clone(), 60).await;
    q.scan(trusting.clone(), 70).await;
    assert!(q.arr.deleted().is_empty(), "the person chose to import it");
    assert_eq!(q.actions().await.len(), 1);
    assert_eq!(q.scan(trusting, 180).await.done, 1);
    assert_eq!(q.arr.posts().len(), 1);
}

#[tokio::test]
async fn an_arr_that_lists_no_downloads_after_a_restart_does_not_end_a_retry() {
    let q = Q::two_approved().await;
    q.arr.set(|s| s.refuse_commands = vec![503]);
    let at = 2 * HOUR + 60;
    q.scan(on(json!({})), at).await;
    // The failure is as old as that scan, whose clock is two hours ahead of the real one.
    sqlx::query("UPDATE queue_action SET updated_at = ?").bind(q.t0 + at).execute(&q.app.state.db).await.unwrap();
    let mut queue = vec![];
    q.arr.set(|s| queue = std::mem::take(&mut s.queue));
    q.resume(on(json!({})), at + 60).await;
    assert_eq!(q.tries().await[0], tried("approved", Some("instance_error"), 2));
    assert_eq!(q.tries().await[1], tried("approved", None, 0));
    q.arr.set(|s| s.queue = queue);
    q.resume(on(json!({})), at + 180).await;
    assert!(q.tries().await.iter().all(|t| t.0 == "done"), "{:?}", q.tries().await);
}

#[tokio::test]
async fn the_worker_wakes_by_itself_when_a_retry_is_due() {
    let q = Q::two_approved().await;
    let db = &q.app.state.db;
    let settings = InstanceSettings::default().patched(&on(json!({}))).unwrap();
    sqlx::query("UPDATE instance SET settings_json = ?")
        .bind(serde_json::to_string(&settings).unwrap())
        .execute(db)
        .await
        .unwrap();
    sqlx::query("UPDATE queue_action SET attempts = 1, retry_at = ?")
        .bind(predatarr::now() + 4)
        .execute(db)
        .await
        .unwrap();
    q.app.state.hunt.start(q.id);
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    assert!(q.arr.posts().iter().all(|p| p["name"] != "ManualImport"), "not before its time");
    for _ in 0..60 {
        if q.tries().await.iter().all(|t| t.0 == "done") {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    panic!("{:?}", q.tries().await);
}
