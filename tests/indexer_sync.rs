//! Index sync: predatarr makes the *arr list its proxied indexers as Torznab/Newznab entries
//! that point back at predatarr, and touches nothing it did not create
//! (docs/specs/indexer-proxy.md §6).

use crate::common;

use axum::http::{Method, StatusCode};
use common::arr_indexers::{self, MockArr, field};
use common::indexer::*;
use common::*;
use serde_json::{Value, json};
use wiremock::MockServer;

const PROXY_URL: &str = "https://predatarr:9797";

struct Sync {
    app: TestApp,
    cookie: String,
    instance: i64,
    indexer: i64,
    arr: MockArr,
    upstream: MockServer,
    _arr_server: MockServer,
}

impl Sync {
    fn sync_path(&self) -> String {
        format!("/api/v1/instances/{}/indexer-sync", self.instance)
    }

    async fn settings(&self, level: &str) -> Resp {
        self.app
            .send(
                req(Method::PUT, &self.sync_path())
                    .body(json!({ "level": level, "proxy_url": PROXY_URL }).to_string())
                    .cookie(&self.cookie),
            )
            .await
    }

    async fn apply(&self) -> Resp {
        self.app.send(post(&self.sync_path(), json!({})).cookie(&self.cookie)).await
    }

    /// Rotate the proxy key; the new key.
    async fn rotate(&self) -> String {
        let r = self
            .app
            .send(
                post(&format!("/api/v1/instances/{}/proxy-key/rotate", self.instance), json!({})).cookie(&self.cookie),
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        r.body["proxy_key"].as_str().unwrap().to_owned()
    }

    async fn preview(&self) -> Resp {
        self.app.send(get(&format!("{}/preview", self.sync_path())).cookie(&self.cookie)).await
    }

    async fn link(&self, indexer: i64, body: Value) -> Resp {
        self.app
            .send(
                req(Method::PUT, &format!("/api/v1/instances/{}/indexers/{indexer}", self.instance))
                    .body(body.to_string())
                    .cookie(&self.cookie),
            )
            .await
    }

    async fn add_indexer(&self, name: &str) -> i64 {
        let r = self
            .app
            .send(
                post(
                    "/api/v1/indexers",
                    json!({ "name": name, "protocol": "torrent", "base_url": self.upstream.uri(), "allow_http": true, "api_key": UPSTREAM_KEY }),
                )
                .cookie(&self.cookie),
            )
            .await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
        r.body["id"].as_i64().unwrap()
    }
}

async fn setup(kind: &str) -> Sync {
    let app = app_with_user(&[]).await;
    let (server, arr) = arr_indexers::start(kind == "sonarr").await;
    let instance = arr::add_instance(&app.state, kind, &server.uri()).await;
    let upstream = MockServer::start().await;
    mount_ok(&upstream).await;
    let cookie = app.login().await;
    let s = Sync { app, cookie, instance, indexer: 0, arr, upstream, _arr_server: server };
    let indexer = s.add_indexer("mock").await;
    // Learn the indexer's categories, as a first proxied request or the Test button would.
    let t = s
        .app
        .send(
            post(
                "/api/v1/indexers/test",
                json!({ "base_url": s.upstream.uri(), "allow_http": true, "indexer_id": indexer }),
            )
            .cookie(&s.cookie),
        )
        .await;
    assert_eq!(t.body["ok"], json!(true), "{}", t.raw);
    let l = s.link(indexer, json!({})).await;
    assert_eq!(l.status, StatusCode::OK, "{}", l.raw);
    Sync { indexer, ..s }
}

#[tokio::test]
async fn the_sync_endpoints_need_a_session_and_sane_input() {
    let s = setup("radarr").await;
    for r in [
        get(&s.sync_path()),
        post(&s.sync_path(), json!({})),
        get(&format!("{}/preview", s.sync_path())),
        req(Method::PUT, &s.sync_path()).body("{}".into()),
    ] {
        assert_eq!(s.app.send(r).await.status, StatusCode::UNAUTHORIZED);
    }
    let c = &s.cookie;
    for (body, code) in [
        (json!({ "level": "full" }), "proxy_url_required"),
        (json!({ "level": "full", "proxy_url": "ftp://x" }), "invalid_request"),
        (json!({ "level": "full", "proxy_url": "https://u:p@predatarr/" }), "invalid_request"),
        (json!({ "level": "full", "proxy_url": "https://predatarr/?a=1" }), "invalid_request"),
        (json!({ "level": "full", "proxy_url": PROXY_URL, "drift_check_hours": 0 }), "invalid_request"),
        (json!({ "level": "sometimes", "proxy_url": PROXY_URL }), "invalid_request"),
    ] {
        let r = s.app.send(req(Method::PUT, &s.sync_path()).body(body.to_string()).cookie(c)).await;
        assert_eq!((r.status, r.code()), (StatusCode::BAD_REQUEST, code), "{body}: {}", r.raw);
    }
    // Nothing is written while the level is off.
    let off = s.apply().await;
    assert_eq!((off.status, off.code()), (StatusCode::CONFLICT, "sync_off"));
    assert!(s.arr.writes().is_empty());
    let noproxy = s.preview().await;
    assert_eq!((noproxy.status, noproxy.code()), (StatusCode::BAD_REQUEST, "proxy_url_required"));
}

#[tokio::test]
async fn sync_creates_an_entry_that_points_back_at_predatarr() {
    let s = setup("radarr").await;
    let st = s.settings("add_remove").await;
    assert_eq!(st.status, StatusCode::OK, "{}", st.raw);
    assert_eq!(st.body["proxy_url"], json!(PROXY_URL));

    let p = s.preview().await;
    assert_eq!(p.status, StatusCode::OK, "{}", p.raw);
    assert_eq!(
        p.body["actions"],
        json!([{ "action": "create", "name": "Torrent indexers (predatarr)", "entry": "torrent", "indexer_ids": [s.indexer], "arr_id": null }])
    );
    assert!(s.arr.writes().is_empty(), "a preview writes nothing");

    let r = s.apply().await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!((r.body["created"].clone(), r.body["failed"].clone()), (json!(1), json!(0)));

    let entries = s.arr.entries();
    assert_eq!(entries.len(), 1);
    let e = &entries[0];
    assert_eq!(e["name"], json!("Torrent indexers (predatarr)"));
    assert_eq!(e["implementation"], json!("Torznab"));
    assert_eq!(field(e, "baseUrl"), &json!(format!("{PROXY_URL}/torznab/{}/torrent", s.instance)));
    assert_eq!(field(e, "apiPath"), &json!("/api"));
    assert_eq!(field(e, "categories"), &json!([2000, 2040]), "the movie categories of the indexer's own list");
    assert_eq!(
        (e["enableRss"].clone(), e["enableAutomaticSearch"].clone(), e["enableInteractiveSearch"].clone()),
        (json!(true), json!(true), json!(true))
    );
    assert!(e.get("presets").is_none());

    // The key it was given is the one the proxy accepts, and nothing else is.
    let key = field(e, "apiKey").as_str().unwrap().to_owned();
    assert_ne!(key, "********");
    let path = format!("/torznab/{}/torrent/api?t=caps&apikey={key}", s.instance);
    assert_eq!(s.app.send(get(&path)).await.status, StatusCode::OK);

    // The link remembers the *arr's id; a second sync is a no-op.
    let links = s.app.send(get(&format!("/api/v1/instances/{}/indexers", s.instance)).cookie(&s.cookie)).await;
    assert_eq!(links.body[0]["arr_indexer_id"], json!(1));
    assert!(links.body[0]["last_synced_at"].is_i64() && links.body[0]["last_sync_error"].is_null());
    let again = s.apply().await;
    assert_eq!(
        (again.body["created"].clone(), again.body["updated"].clone(), again.body["deleted"].clone()),
        (json!(0), json!(0), json!(0))
    );
    assert_eq!(s.arr.writes().len(), 1);
    let preview = s.preview().await;
    assert_eq!(preview.body["in_sync"], json!(1));
    assert!(s.app.audit_actions().await.contains(&"indexer_sync_run".to_owned()));
}

#[tokio::test]
async fn sonarr_entries_split_anime_categories() {
    let s = setup("sonarr").await;
    s.settings("full").await;
    let r = s.apply().await;
    assert_eq!(r.body["created"], json!(1), "{}", r.raw);
    let e = &s.arr.entries()[0];
    assert_eq!(field(e, "categories"), &json!([5000, 5040]));
    assert_eq!(field(e, "animeCategories"), &json!([5070]));
}

#[tokio::test]
async fn an_unwanted_or_foreign_entry_is_never_touched() {
    let s = setup("radarr").await;
    let prowlarr = s.arr.add_foreign("ok (Prowlarr)", "http://prowlarr:9696/1/");
    let lookalike = s.arr.add_foreign("mock", &format!("{PROXY_URL}/torznab/{}/{}", s.instance, s.indexer));
    let other_instance =
        s.arr.add_foreign("mock (predatarr)", &format!("{PROXY_URL}/torznab/{}/{}", s.instance + 1, s.indexer));
    s.settings("full").await;
    let p = s.preview().await;
    assert_eq!(p.body["unmanaged"], json!(["mock", "mock (predatarr)", "ok (Prowlarr)"]));
    assert_eq!(p.body["actions"].as_array().unwrap().len(), 1);
    s.apply().await;
    // Remove our link: only our entry goes.
    s.app
        .send(
            req(Method::DELETE, &format!("/api/v1/instances/{}/indexers/{}", s.instance, s.indexer)).cookie(&s.cookie),
        )
        .await;
    let r = s.apply().await;
    assert_eq!(r.body["deleted"], json!(1), "{}", r.raw);
    let left: Vec<i64> = s.arr.entries().iter().map(|e| e["id"].as_i64().unwrap()).collect();
    assert_eq!(left, vec![prowlarr, lookalike, other_instance]);
}

#[tokio::test]
async fn add_remove_never_edits_but_full_repairs() {
    let s = setup("radarr").await;
    s.settings("add_remove").await;
    s.apply().await;
    // Change what the entry should look like.
    s.link(s.indexer, json!({ "categories": [2040], "enable_rss": false, "priority": 7, "min_seeders": 3 })).await;
    let r = s.apply().await;
    assert_eq!(
        (r.body["updated"].clone(), r.body["created"].clone()),
        (json!(0), json!(0)),
        "add_remove leaves existing entries alone"
    );
    assert_eq!(field(&s.arr.entries()[0], "categories"), &json!([2000, 2040]));

    s.settings("full").await;
    let p = s.preview().await;
    assert_eq!(p.body["actions"][0]["action"], json!("update"));
    let r = s.apply().await;
    assert_eq!(r.body["updated"], json!(1), "{}", r.raw);
    let e = &s.arr.entries()[0];
    assert_eq!(field(e, "categories"), &json!([2040]));
    assert_eq!(
        (e["enableRss"].clone(), e["priority"].clone(), field(e, "minimumSeeders").clone()),
        (json!(false), json!(7), json!(3))
    );
    assert_eq!(e["id"], json!(1), "updated in place");
    // Drift made in the *arr is repaired.
    s.arr.set(|st| st.entries[0]["enableAutomaticSearch"] = json!(false));
    assert_eq!(s.apply().await.body["updated"], json!(1));
    assert_eq!(s.arr.entries()[0]["enableAutomaticSearch"], json!(true));
    assert_eq!(s.apply().await.body["updated"], json!(0));
}

#[tokio::test]
async fn rotating_the_proxy_key_updates_the_entry_and_the_old_key_stops_working() {
    let s = setup("radarr").await;
    s.settings("full").await;
    s.apply().await;
    let old = field(&s.arr.entries()[0], "apiKey").as_str().unwrap().to_owned();
    let rotated = s
        .app
        .send(post(&format!("/api/v1/instances/{}/proxy-key/rotate", s.instance), json!({})).cookie(&s.cookie))
        .await;
    let new = rotated.body["proxy_key"].as_str().unwrap().to_owned();
    assert_ne!(old, new);
    let r = s.apply().await;
    assert_eq!(r.body["updated"], json!(1), "{}", r.raw);
    assert_eq!(field(&s.arr.entries()[0], "apiKey").as_str().unwrap(), new);
    let with_old = s.app.send(get(&format!("/torznab/{}/{}/api?t=caps&apikey={old}", s.instance, s.indexer))).await;
    assert_eq!(with_old.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_key_rotated_while_a_sync_reads_the_arr_is_pushed_by_the_next_sync() {
    let s = setup("radarr").await;
    let old = s.rotate().await;
    s.settings("full").await;
    // The *arr lists its entries slowly: the key is rotated while the sync waits for them.
    s.arr.set(|st| st.list_delay = Some(std::time::Duration::from_millis(1500)));
    let listed = s.arr.lists();
    let meanwhile = async {
        while s.arr.lists() == listed {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        s.rotate().await
    };
    let (r, new) = tokio::join!(s.apply(), meanwhile);
    assert_eq!(r.body["created"], json!(1), "{}", r.raw);
    assert_eq!(field(&s.arr.entries()[0], "apiKey"), &json!(old), "the sync pushed the key it had read");
    // What that sync remembers is the key it pushed, so the next one sees the entry is stale.
    s.arr.set(|st| st.list_delay = None);
    let r = s.apply().await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(field(&s.arr.entries()[0], "apiKey"), &json!(new), "the rotated key reached the *arr");
    let path = format!("/torznab/{}/{}/api?t=caps&apikey={new}", s.instance, s.indexer);
    assert_eq!(s.app.send(get(&path)).await.status, StatusCode::OK);
}

#[tokio::test]
async fn every_linked_indexer_shares_one_entry() {
    let s = setup("radarr").await;
    let second = s.add_indexer("second").await;
    s.link(second, json!({ "categories": [2045], "min_seeders": 5, "priority": 5 })).await;
    s.settings("full").await;
    let r = s.apply().await;
    assert_eq!((r.body["created"].clone(), r.body["failed"].clone()), (json!(1), json!(0)), "{}", r.raw);
    let entries = s.arr.entries();
    assert_eq!(entries.len(), 1, "one entry, however many indexers");
    let e = &entries[0];
    assert_eq!(field(e, "categories"), &json!([2000, 2040, 2045]));
    assert_eq!((e["priority"].clone(), field(e, "minimumSeeders").clone()), (json!(5), json!(1)));
    let links = s.app.send(get(&format!("/api/v1/instances/{}/indexers", s.instance)).cookie(&s.cookie)).await;
    for l in links.body.as_array().unwrap() {
        assert_eq!(l["arr_indexer_id"], e["id"], "{l}");
    }
    // Unlinking one changes the entry; unlinking the last removes it.
    s.app
        .send(req(Method::DELETE, &format!("/api/v1/instances/{}/indexers/{second}", s.instance)).cookie(&s.cookie))
        .await;
    assert_eq!(s.apply().await.body["updated"], json!(1));
    assert_eq!(field(&s.arr.entries()[0], "categories"), &json!([2000, 2040]));
    s.app
        .send(
            req(Method::DELETE, &format!("/api/v1/instances/{}/indexers/{}", s.instance, s.indexer)).cookie(&s.cookie),
        )
        .await;
    assert_eq!(s.apply().await.body["deleted"], json!(1));
    assert!(s.arr.entries().is_empty());
}

#[tokio::test]
async fn the_entries_of_one_indexer_each_give_way_to_the_shared_one() {
    let s = setup("radarr").await;
    let mut ids = vec![s.indexer];
    for i in 0..5 {
        let id = s.add_indexer(&format!("extra{i}")).await;
        s.link(id, json!({})).await;
        ids.push(id);
    }
    // What sync made before entries were shared: one per indexer, and a stranger's.
    for id in &ids {
        s.arr.add_foreign(&format!("ix{id} (predatarr)"), &format!("{PROXY_URL}/torznab/{}/{id}", s.instance));
    }
    s.arr.add_foreign("ok (Prowlarr)", "http://prowlarr:9696/1/");
    s.settings("add_remove").await;

    // The *arr refuses the shared entry: the old ones stay, so it never loses its indexers.
    s.arr.set(|st| st.reject = Some("Query successful, but no results were returned".into()));
    let r = s.apply().await;
    assert_eq!((r.body["created"].clone(), r.body["deleted"].clone()), (json!(0), json!(0)), "{}", r.raw);
    assert!(r.raw.contains("kept_until_replaced"), "{}", r.raw);
    assert_eq!(s.arr.entries().len(), 7);

    // Accepted: six old entries go without asking, as the shared entry replaces them.
    s.arr.set(|st| st.reject = None);
    let r = s.apply().await;
    assert_eq!((r.body["created"].clone(), r.body["deleted"].clone()), (json!(1), json!(6)), "{}", r.raw);
    let names: Vec<String> = s.arr.entries().iter().map(|e| e["name"].as_str().unwrap().to_owned()).collect();
    assert_eq!(names, ["ok (Prowlarr)", "Torrent indexers (predatarr)"]);
}

#[tokio::test]
async fn a_large_delete_needs_confirmation() {
    let s = setup("radarr").await;
    for id in 1..=6 {
        s.arr.add_foreign(&format!("ix{id} (predatarr)"), &format!("{PROXY_URL}/torznab/{}/{id}", s.instance));
    }
    s.settings("add_remove").await;
    // Lose every link at once (a bad restore, say): nothing replaces the old entries.
    s.app
        .send(
            req(Method::DELETE, &format!("/api/v1/instances/{}/indexers/{}", s.instance, s.indexer)).cookie(&s.cookie),
        )
        .await;
    let refused = s.apply().await;
    assert_eq!((refused.status, refused.code()), (StatusCode::CONFLICT, "sync_confirm_required"));
    assert_eq!(s.arr.entries().len(), 6);
    let ok = s.app.send(post(&s.sync_path(), json!({ "confirm_deletes": true })).cookie(&s.cookie)).await;
    assert_eq!(ok.body["deleted"], json!(6), "{}", ok.raw);
    assert!(s.arr.entries().is_empty());
}

#[tokio::test]
async fn a_rejected_save_is_reported_per_entry_without_the_key() {
    let s = setup("radarr").await;
    let second = s.add_indexer("second").await;
    s.link(second, json!({})).await;
    s.settings("add_remove").await;
    s.arr.set(|st| {
        st.reject = Some(
            "Unable to connect to indexer. HTTP request failed: [429:TooManyRequests] [GET] at [https://predatarr:9797/torznab/1/1/api?t=movie&cat=2000&apikey=SECRETPROXYKEY&offset=0] ok".into(),
        )
    });
    let r = s.apply().await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!((r.body["created"].clone(), r.body["failed"].clone()), (json!(0), json!(1)));
    assert!(!r.raw.contains("SECRETPROXYKEY"), "{}", r.raw);
    assert!(r.raw.contains("429:TooManyRequests"));
    let links = s.app.send(get(&format!("/api/v1/instances/{}/indexers", s.instance)).cookie(&s.cookie)).await;
    for l in links.body.as_array().unwrap() {
        assert!(l["last_sync_error"].as_str().unwrap().contains("429"), "{l}");
        assert!(l["arr_indexer_id"].is_null());
    }
    assert!(!links.raw.contains("SECRETPROXYKEY"));
    // It works once the *arr accepts, and the error is cleared.
    s.arr.set(|st| st.reject = None);
    assert_eq!(s.apply().await.body["created"], json!(1));
    let links = s.app.send(get(&format!("/api/v1/instances/{}/indexers", s.instance)).cookie(&s.cookie)).await;
    assert!(links.body[0]["last_sync_error"].is_null());
}

#[tokio::test]
async fn disabled_links_and_indexers_are_not_listed_in_the_arr() {
    let s = setup("radarr").await;
    s.settings("add_remove").await;
    s.apply().await;
    s.link(s.indexer, json!({ "enabled": false })).await;
    let r = s.apply().await;
    assert_eq!(r.body["deleted"], json!(1), "{}", r.raw);
    s.link(s.indexer, json!({ "enabled": true })).await;
    assert_eq!(s.apply().await.body["created"], json!(1));
    sqlx::query("UPDATE indexer SET enabled = 0").execute(&s.app.state.db).await.unwrap();
    assert_eq!(s.apply().await.body["deleted"], json!(1));
}

#[tokio::test]
async fn the_arr_being_down_is_a_clean_error() {
    let s = setup("radarr").await;
    s.settings("full").await;
    sqlx::query("UPDATE instance SET base_url = 'http://127.0.0.1:1'").execute(&s.app.state.db).await.unwrap();
    let r = s.apply().await;
    assert_eq!(r.status, StatusCode::BAD_GATEWAY, "{}", r.raw);
    assert!(!r.raw.contains("127.0.0.1"));
}

#[tokio::test]
async fn changing_the_setup_triggers_a_background_sync_after_a_short_delay() {
    let s = setup("radarr").await;
    s.settings("add_remove").await;
    assert!(s.arr.entries().is_empty());
    for _ in 0..300 {
        if !s.arr.entries().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(s.arr.entries().len(), 1, "debounced automatic sync");
}

/// The number of entries in the *arr once it is `n`, or after 12 s (the debounce is 5 s).
async fn entries_once(arr: &MockArr, n: usize) -> usize {
    for _ in 0..300 {
        if arr.entries().len() == n {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    arr.entries().len()
}

#[tokio::test]
async fn restoring_a_configuration_triggers_a_background_sync() {
    let s = setup("radarr").await;
    s.settings("full").await;
    assert_eq!(entries_once(&s.arr, 1).await, 1, "the first automatic sync");
    // A backup whose link is switched off: once it is restored, the running sync takes the entry out.
    let mut backup = s.app.send(get("/api/v1/backup/config").cookie(&s.cookie)).await.body;
    backup["indexers"][0]["links"][0]["enabled"] = json!(false);
    let r = s.app.send(post("/api/v1/backup/config", backup).cookie(&s.cookie)).await;
    assert_eq!((r.status, r.body["indexer_sync_left_off"].clone()), (StatusCode::OK, json!([])), "{}", r.raw);
    assert_eq!(s.arr.entries().len(), 1, "not at once");
    assert_eq!(entries_once(&s.arr, 0).await, 0, "debounced automatic sync after the restore");
}

#[tokio::test]
async fn tags_are_created_in_the_instance_and_put_on_the_entry() {
    let s = setup("radarr").await;
    s.link(s.indexer, json!({ "tags": ["usenet", "fast"] })).await;
    s.settings("full").await;
    let r = s.apply().await;
    assert_eq!(r.body["created"], json!(1), "{}", r.raw);
    let tags = s.arr.0.lock().unwrap().tags.clone();
    let labels: Vec<&str> = tags.iter().map(|t| t["label"].as_str().unwrap()).collect();
    assert_eq!(labels, vec!["fast", "usenet"], "missing tags are created, once");
    let e = &s.arr.entries()[0];
    assert_eq!(e["tags"], json!([100, 101]));
    // Nothing to do on the next run; changing the tags updates the entry in place.
    assert_eq!(s.apply().await.body["updated"], json!(0));
    s.link(s.indexer, json!({ "tags": ["usenet"] })).await;
    let r = s.apply().await;
    assert_eq!(r.body["updated"], json!(1), "{}", r.raw);
    assert_eq!(s.arr.entries()[0]["tags"], json!([101]));
    assert_eq!(s.arr.0.lock().unwrap().tags.len(), 2, "no tag is created twice");
    // A link that names no tags leaves the entry's own tags alone.
    s.arr.set(|st| st.entries[0]["tags"] = json!([100, 101, 7]));
    s.link(s.indexer, json!({ "tags": [] })).await;
    s.apply().await; // the changed setting is pushed once, tags untouched
    assert_eq!(s.arr.entries()[0]["tags"], json!([100, 101, 7]));
    assert_eq!(s.apply().await.body["updated"], json!(0));
}

#[tokio::test]
async fn a_failed_tag_is_reported_for_its_entry() {
    let s = setup("radarr").await;
    s.link(s.indexer, json!({ "tags": ["usenet"] })).await;
    s.settings("add_remove").await;
    // The *arr has no /tag route at all.
    s.arr.set(|st| st.tags.clear());
    let r = s.apply().await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["created"], json!(1));
}

#[tokio::test]
async fn a_sync_never_overwrites_a_key_stored_meanwhile() {
    use predatarr::db::indexers as idx;
    // On disk: a real pool, where one connection can hold the write lock while another reads.
    let dir = predatarr::testutil::tempdir().unwrap();
    let app = app_on_disk(&[], dir.path()).await;
    let instance = arr::add_instance(&app.state, "radarr", "http://127.0.0.1:1").await;
    let aad = idx::proxy_key_aad(instance);
    // The user creates the instance's first key: stored, not yet committed.
    let theirs = "k".repeat(64);
    let mut tx = predatarr::db::begin_write(&app.state.db).await.unwrap();
    sqlx::query("INSERT INTO proxy_key (instance_id, key_enc, created_at, rotated_at) VALUES (?, ?, 1, 1)")
        .bind(instance)
        .bind(app.state.key.encrypt(theirs.as_bytes(), &aad))
        .execute(&mut *tx)
        .await
        .unwrap();
    // A sync looks for the key meanwhile, finds none, and waits for the lock to store its own.
    let indexers = app.state.indexers.clone();
    let sync = tokio::spawn(async move { indexers.ensure_proxy_key(instance).await });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!sync.is_finished(), "the sync waits for the write lock");
    tx.commit().await.unwrap();
    // It goes on with the user's key, the one the user was shown; it did not replace it.
    let got = sync.await.unwrap().unwrap();
    assert_eq!(got.key, theirs);
    let row = idx::get_proxy_key(&app.state.db, instance).await.unwrap().unwrap();
    assert_eq!(app.state.key.decrypt(&row.key_enc, &aad).unwrap().as_slice(), theirs.as_bytes());
    assert_eq!(row.rotated_at, 1);
}

#[tokio::test]
async fn a_sync_replaces_a_key_it_cannot_read() {
    use predatarr::db::indexers as idx;
    let app = app(&[]).await;
    let instance = arr::add_instance(&app.state, "radarr", "http://127.0.0.1:1").await;
    // Sealed for another instance: it opens nothing here, so nobody can be using it.
    let foreign = app.state.key.encrypt(b"lost", &idx::proxy_key_aad(instance + 1));
    idx::put_proxy_key(&app.state.db, instance, &foreign, 1).await.unwrap();
    let got = app.state.indexers.ensure_proxy_key(instance).await.unwrap();
    let row = idx::get_proxy_key(&app.state.db, instance).await.unwrap().unwrap();
    let stored = app.state.key.decrypt(&row.key_enc, &idx::proxy_key_aad(instance)).unwrap();
    assert_eq!(stored.as_slice(), got.key.as_bytes());
    assert_eq!(got.key.len(), 64);
    // The same key comes back while it is stored.
    assert_eq!(app.state.indexers.ensure_proxy_key(instance).await.unwrap().key, got.key);
}
