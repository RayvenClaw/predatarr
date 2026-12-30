//! M1 API: instances, targets, assignments, items, posters (SPEC §7.5).

mod common;

use std::io::Write;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use axum::http::{Method, StatusCode};
use common::arr::{self, ARR_KEY};
use common::*;
use predatarr::logger::{Filter, Format, Logger, Output};
use serde_json::{Value, json};
use wiremock::matchers::path;
use wiremock::{Mock, ResponseTemplate};

/// Every log line any test in this binary emits, at TRACE level.
fn logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let buf = Arc::new(Mutex::new(Vec::new()));
        let writer = buf.clone();
        let output = Output::new(Format::Json, LogWriter(writer));
        Logger::new(Filter::everything(), Some(output)).init().unwrap();
        buf
    })
}

struct LogWriter(Arc<Mutex<Vec<u8>>>);

impl Write for LogWriter {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct Ctx {
    app: TestApp,
    cookie: String,
}

impl Ctx {
    async fn new() -> Self {
        logs();
        let app = app_with_user(&[]).await;
        let cookie = app.login().await;
        Self { app, cookie }
    }

    async fn get(&self, path: &str) -> Resp {
        self.app.send(get(path).cookie(&self.cookie)).await
    }

    async fn post(&self, path: &str, body: Value) -> Resp {
        self.app.send(post(path, body).cookie(&self.cookie)).await
    }

    async fn send(&self, method: Method, path: &str, body: Value) -> Resp {
        self.app.send(req(method, path).body(body.to_string()).cookie(&self.cookie)).await
    }

    async fn create_target(&self, def: Value) -> i64 {
        let r = self.post("/api/v1/targets", def).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
        r.body["id"].as_i64().unwrap()
    }

    /// Create an instance through the API, assign `target` as default plus tag 2 → exclude, and sync.
    async fn radarr(&self, url: &str, target: i64) -> i64 {
        let r = self
            .post(
                "/api/v1/instances",
                json!({ "kind": "radarr", "name": "Radarr", "base_url": url, "api_key": ARR_KEY, "allow_http": true }),
            )
            .await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
        let id = r.body["id"].as_i64().unwrap();
        let a = self
            .send(
                Method::PUT,
                &format!("/api/v1/instances/{id}/assignments"),
                json!({ "default_target_id": target, "overrides": [{ "tag_id": 2, "target_id": null }] }),
            )
            .await;
        assert_eq!(a.status, StatusCode::OK, "{}", a.raw);
        // Sync directly and wait for it: the worker the API started may already
        // have finished a sync from before the assignments existed.
        let inst = predatarr::db::library::get_instance(&self.app.state.db, id).await.unwrap().unwrap();
        self.app.state.hunt.sync_now(&inst).await.unwrap();
        id
    }

    /// Start a sync and wait until a successful one is recorded after it.
    async fn sync(&self, id: i64) {
        let before = self.get(&format!("/api/v1/instances/{id}")).await.body["last_sync"]["at"].as_i64();
        let r = self.post(&format!("/api/v1/instances/{id}/sync"), json!({})).await;
        assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.raw);
        for _ in 0..1200 {
            let inst = self.get(&format!("/api/v1/instances/{id}")).await.body;
            let done = inst["run"]["syncing"] == false && inst["last_sync"]["ok"] == true;
            if done
                && (before.is_none() || inst["last_sync"]["at"].as_i64() >= before)
                && inst["items"].as_i64() > Some(0)
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("sync of instance {id} never finished");
    }
}

fn titles(page: &Value) -> Vec<String> {
    page["items"]
        .as_array()
        .unwrap_or_else(|| {
            let logs = String::from_utf8_lossy(&logs().lock().unwrap()).into_owned();
            let errors: Vec<&str> = logs.lines().filter(|l| l.contains("\"ERROR\"")).collect();
            panic!("not a page: {page}\n{errors:#?}")
        })
        .iter()
        .map(|i| i["title"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn instance_crud_and_validation() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    let base =
        json!({ "kind": "radarr", "name": "R", "base_url": server.uri(), "api_key": ARR_KEY, "allow_http": true });

    for (patch, code) in [
        (json!({ "base_url": "https://169.254.169.254" }), "invalid_request"),
        (json!({ "base_url": "https://user:pw@radarr" }), "invalid_request"),
        (json!({ "base_url": "http://radarr:7878", "allow_http": false }), "invalid_request"),
        (json!({ "api_key": "" }), "invalid_request"),
        (json!({ "api_key": "x".repeat(129) }), "invalid_request"),
        (json!({ "name": "" }), "invalid_request"),
        (json!({ "settings": { "max_attempts": 0 } }), "invalid_request"),
        (json!({ "settings": { "nope": 1 } }), "invalid_request"),
        (json!({ "kind": "mylar" }), "invalid_request"),
    ] {
        let mut body = base.clone();
        body.as_object_mut().unwrap().extend(patch.as_object().unwrap().clone());
        let r = c.post("/api/v1/instances", body.clone()).await;
        assert_eq!((r.status, r.code()), (StatusCode::BAD_REQUEST, code), "{body}: {}", r.raw);
    }

    let r = c.post("/api/v1/instances", base.clone()).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
    assert_eq!(r.body["api_key_set"], true);
    assert!(r.body.get("api_key").is_none());
    assert_eq!(r.body["settings"]["batch_missing"], 5);
    let id = r.body["id"].as_i64().unwrap();

    let dup = c.post("/api/v1/instances", base.clone()).await;
    assert_eq!((dup.status, dup.code()), (StatusCode::CONFLICT, "name_taken"));

    // The URL can't change without re-entering the key.
    let moved =
        c.send(Method::PATCH, &format!("/api/v1/instances/{id}"), json!({ "base_url": "http://elsewhere:7878" })).await;
    assert_eq!((moved.status, moved.code()), (StatusCode::BAD_REQUEST, "api_key_required"));
    let moved = c
        .send(Method::PATCH, &format!("/api/v1/instances/{id}"), json!({ "base_url": server.uri(), "name": "Renamed" }))
        .await;
    assert_eq!(moved.status, StatusCode::OK, "same URL needs no key: {}", moved.raw);
    assert_eq!(moved.body["name"], "Renamed");

    let s =
        c.send(Method::PATCH, &format!("/api/v1/instances/{id}"), json!({ "settings": { "batch_missing": 9 } })).await;
    assert_eq!(s.body["settings"]["batch_missing"], 9);
    assert_eq!(s.body["settings"]["batch_upgrade"], 5);

    let list = c.get("/api/v1/instances").await;
    assert_eq!(list.body.as_array().unwrap().len(), 1);
    assert!(!list.raw.contains(ARR_KEY));

    let del = c.send(Method::DELETE, &format!("/api/v1/instances/{id}"), json!({})).await;
    assert_eq!(del.status, StatusCode::NO_CONTENT);
    assert_eq!(c.get(&format!("/api/v1/instances/{id}")).await.status, StatusCode::NOT_FOUND);
    assert!(c.app.audit_actions().await.contains(&"instance_deleted".to_owned()));
}

#[tokio::test]
async fn connection_tests() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    let ok = c
        .post(
            "/api/v1/instances/test",
            json!({ "kind": "radarr", "base_url": server.uri(), "api_key": ARR_KEY, "allow_http": true }),
        )
        .await;
    assert_eq!(ok.body, json!({ "ok": true, "version": "5.14.0.9383", "code": null, "message": null }));
    // Pointing a Radarr entry at Sonarr is caught.
    let wrong = c
        .post(
            "/api/v1/instances/test",
            json!({ "kind": "sonarr", "base_url": server.uri(), "api_key": ARR_KEY, "allow_http": true }),
        )
        .await;
    assert_eq!(wrong.body["ok"], false);
    assert_eq!(wrong.body["code"], "unsupported_version");
    let down = c
        .post(
            "/api/v1/instances/test",
            json!({ "kind": "radarr", "base_url": "http://127.0.0.1:1", "api_key": "k", "allow_http": true }),
        )
        .await;
    assert_eq!((down.body["ok"].clone(), down.body["code"].clone()), (json!(false), json!("instance_unreachable")));
    let no_key = c
        .post("/api/v1/instances/test", json!({ "kind": "radarr", "base_url": server.uri(), "allow_http": true }))
        .await;
    assert_eq!(no_key.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn findings_browsing_end_to_end() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    let target = c.create_target(arr::spec_target()).await;
    let id = c.radarr(&server.uri(), target).await;

    // Status + kind filters.
    let v = c.get("/api/v1/items?status=violation&sort=title").await;
    assert_eq!(titles(&v.body), ["Eng Only", "External Forced", "French", "French Frozen"]);
    let audio = c.get("/api/v1/items?status=violation&kind=audio").await;
    assert_eq!(titles(&audio.body), ["French", "French Frozen"]);
    let blocked = c.get("/api/v1/items?blocked=true").await;
    assert_eq!(titles(&blocked.body), ["French Frozen"]);
    assert_eq!(blocked.body["items"][0]["blocked_reason"], "upgrades_disabled");

    // Language and text filters.
    assert_eq!(titles(&c.get("/api/v1/items?audio_has=ger").await.body), ["Dual"]);
    assert_eq!(
        titles(&c.get("/api/v1/items?audio_has=fr&media=movie").await.body),
        ["French", "French Frozen", "Unmonitored"]
    );
    assert_eq!(titles(&c.get("/api/v1/items?q=frozen").await.body), ["French Frozen"]);
    assert_eq!(titles(&c.get("/api/v1/items?q=%25").await.body), Vec::<String>::new(), "% is literal");
    let sub = c.get("/api/v1/items?sub_has=deu").await;
    assert_eq!(titles(&sub.body), ["Anime", "Dual", "External Forced", "External Full"]);
    let row = &sub.body["items"][2];
    assert_eq!((row["subs_embedded"].clone(), row["subs_external"].clone()), (json!([]), json!(["deu"])));

    // Bad filters are rejected.
    for bad in [
        "status=nope",
        "kind=nope",
        "audio_has=klingon",
        "limit=0",
        "limit=501",
        "sort=x",
        "cursor=zz",
        "media=x",
        "bogus=1",
        "blocked_reason=nope",
    ] {
        assert_eq!(c.get(&format!("/api/v1/items?{bad}")).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let long_q = format!("/api/v1/items?q={}", "a".repeat(201));
    assert_eq!(c.get(&long_q).await.status, StatusCode::BAD_REQUEST);

    // Keyset pagination walks every item exactly once, in both directions.
    for sort in ["title", "-title", "added", "-added"] {
        let mut seen = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let url = match &cursor {
                Some(cur) => format!("/api/v1/items?limit=3&sort={sort}&cursor={cur}"),
                None => format!("/api/v1/items?limit=3&sort={sort}"),
            };
            let page = c.get(&url).await.body;
            seen.extend(titles(&page));
            match page["next_cursor"].as_str() {
                Some(next) => cursor = Some(next.to_owned()),
                None => break,
            }
        }
        let mut uniq = seen.clone();
        uniq.sort();
        uniq.dedup();
        assert_eq!((seen.len(), uniq.len()), (13, 13), "{sort}: {seen:?}");
    }

    // Quality names for the quality filter: each one finds as many items as it says.
    let names = c.get(&format!("/api/v1/items/qualities?instance={id}")).await;
    assert_eq!(names.status, StatusCode::OK, "{}", names.raw);
    let names = names.body.as_array().unwrap().clone();
    assert!(!names.is_empty());
    let counts: Vec<i64> = names.iter().map(|n| n["items"].as_i64().unwrap()).collect();
    assert!(counts.windows(2).all(|w| w[0] >= w[1]), "most common first: {names:?}");
    for n in &names {
        let q = url::form_urlencoded::byte_serialize(n["name"].as_str().unwrap().as_bytes()).collect::<String>();
        assert_eq!(c.get(&format!("/api/v1/items/facets?quality={q}")).await.body["total"], n["items"], "{n}");
    }
    assert_eq!(c.get("/api/v1/items/qualities").await.body.as_array().map(Vec::len), Some(names.len()));
    assert_eq!(c.get(&format!("/api/v1/items/qualities?instance={}", id + 99)).await.body, json!([]));
    for bad in ["instance=0", "instance=x", "bogus=1"] {
        let r = c.get(&format!("/api/v1/items/qualities?{bad}")).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    // `quality` takes at most 64 bytes, so a name of 40 characters but 80 bytes is never offered.
    let long = "ü".repeat(40);
    sqlx::query("UPDATE item SET quality_name = ? WHERE id = (SELECT MIN(id) FROM item WHERE instance_id = ?)")
        .bind(&long)
        .bind(id)
        .execute(&c.app.state.db)
        .await
        .unwrap();
    let offered = c.get(&format!("/api/v1/items/qualities?instance={id}")).await.body;
    assert!(offered.as_array().unwrap().iter().all(|n| n["name"] != json!(long)), "{offered}");

    // Facets.
    let f = c.get("/api/v1/items/facets").await.body;
    assert_eq!(f["total"], 13);
    assert_eq!(f["status"], json!({ "excluded": 3, "missing": 1, "ok": 4, "unknown": 1, "violation": 4 }));
    assert_eq!(f["kind"], json!({ "audio": 2, "missing": 1, "quality": 0, "subtitle": 2 }));
    assert_eq!(f["blocked"], 1);
    assert_eq!(f["instance"][id.to_string()], 13);
    let narrowed = c.get("/api/v1/items/facets?status=violation").await.body;
    assert_eq!(narrowed["total"], 4);
    assert_eq!(narrowed["status"]["ok"], 4, "the status facet ignores the status filter");

    // The blocked count is what the filter returns, whichever way that filter stands, and also
    // once the blocked item is ignored: a finding stays blocked under its ignore.
    let listed =
        async |query: &str| c.get(&format!("/api/v1/items?{query}")).await.body["items"].as_array().unwrap().len();
    let frozen = c.get("/api/v1/items?blocked=true").await.body["items"][0]["id"].clone();
    let ignore = json!({ "action": "ignore", "item_ids": [frozen] });
    let unignore = json!({ "action": "unignore", "item_ids": [frozen] });
    for action in [None, Some(ignore)] {
        if let Some(action) = action {
            assert_eq!(c.post("/api/v1/items/actions", action).await.status, StatusCode::OK);
        }
        for filter in ["blocked=true", "blocked=false"] {
            let f = c.get(&format!("/api/v1/items/facets?{filter}")).await.body;
            assert_eq!(f["blocked"], listed("blocked=true").await, "{filter}");
            assert_eq!(f["total"], listed(filter).await, "{filter}");
        }
    }
    // By reason: the list, the total and the other facets follow it; the reasons' own counts do not.
    assert_eq!(titles(&c.get("/api/v1/items?blocked_reason=no_dub,upgrades_disabled").await.body), ["French Frozen"]);
    assert_eq!(listed("blocked_reason=no_dub").await, 0);
    for (filter, total) in [("blocked_reason=upgrades_disabled", 1), ("blocked_reason=no_dub", 0)] {
        let f = c.get(&format!("/api/v1/items/facets?{filter}")).await.body;
        assert_eq!(f["total"], total, "{filter}");
        assert_eq!(f["blocked_reasons"], json!({ "upgrades_disabled": 1 }), "{filter}");
    }
    let by_status = c.get("/api/v1/items/facets?blocked=false").await.body;
    assert_eq!(by_status["status"]["ok"], 4, "the other facets keep the blocked filter");
    assert_eq!(by_status["status"].get("ignored"), None);
    assert_eq!(c.post("/api/v1/items/actions", unignore).await.status, StatusCode::OK);

    // Detail with a recomputed trace.
    let item = c.get("/api/v1/items?q=Anime").await.body["items"][0]["id"].as_i64().unwrap();
    let d = c.get(&format!("/api/v1/items/{item}")).await.body;
    assert_eq!(d["original_language"], json!({ "code": "jpn", "name": "Japanese", "raw": "Japanese" }));
    assert_eq!(d["target"]["name"], "German household");
    assert_eq!(d["trace"]["accept"], "pass");
    assert_eq!(d["trace"]["alternatives"][1]["clauses"][1]["langs"][0]["via"], "embedded ger");
    let frozen = c.get("/api/v1/items?blocked=true").await.body["items"][0]["id"].as_i64().unwrap();
    let fd = c.get(&format!("/api/v1/items/{frozen}")).await.body;
    assert!(fd["fix"].as_str().unwrap().contains("Upgrades Allowed"));
    assert_eq!(c.get("/api/v1/items/999999").await.status, StatusCode::NOT_FOUND);

    // Ignore / unignore.
    let ign = c
        .post(
            "/api/v1/items/actions",
            json!({ "action": "ignore", "item_ids": [item, frozen, 999999], "reason": "dub is fine" }),
        )
        .await;
    assert_eq!(ign.body["affected"], 2, "{}", ign.raw);
    assert_eq!(titles(&c.get("/api/v1/items?status=ignored").await.body), ["Anime", "French Frozen"]);
    let past = c.post("/api/v1/items/actions", json!({ "action": "ignore", "item_ids": [item], "until": 1 })).await;
    assert_eq!(past.status, StatusCode::BAD_REQUEST);
    let many: Vec<i64> = (1..=1001).collect();
    assert_eq!(
        c.post("/api/v1/items/actions", json!({ "action": "ignore", "item_ids": many })).await.status,
        StatusCode::BAD_REQUEST
    );
    let un = c.post("/api/v1/items/actions", json!({ "action": "unignore", "item_ids": [item, frozen] })).await;
    assert_eq!(un.body["affected"], 2);
    assert!(titles(&c.get("/api/v1/items?status=ignored").await.body).is_empty());
    assert_eq!(
        c.post("/api/v1/items/actions", json!({ "action": "explode", "item_ids": [item] })).await.status,
        StatusCode::BAD_REQUEST
    );

    // Dashboard stats.
    let stats = c.get("/api/v1/stats").await.body;
    assert_eq!(stats[0]["total"], 13);
    assert_eq!(stats[0]["blocked"], 1);

    // Preflight and tags.
    let pf = c.get(&format!("/api/v1/instances/{id}/preflight")).await.body;
    assert_eq!(pf["loaded"], true);
    let rows = pf["rows"].as_array().unwrap();
    let frozen_row = rows.iter().find(|r| r["profile_name"] == "Frozen" && r["language"] == "deu").unwrap();
    assert_eq!(frozen_row["reason"], "upgrades_disabled");
    let hd = rows.iter().find(|r| r["profile_name"] == "HD-1080p" && r["language"] == "deu").unwrap();
    assert_eq!((hd["ok"].clone(), hd["language_formats"].clone()), (json!(true), json!(["German DL"])));
    let tags = c.get(&format!("/api/v1/instances/{id}/tags")).await.body;
    assert_eq!(tags, json!([{ "id": 1, "label": "kids" }, { "id": 2, "label": "skip-predatarr" }]));
}

#[tokio::test]
async fn target_changes_reevaluate_and_preview_writes_nothing() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    let target = c.create_target(arr::spec_target()).await;
    let id = c.radarr(&server.uri(), target).await;

    // A French target makes the French movies ok.
    let french = json!({ "name": "French", "accept": [{ "audio": { "any_of": ["fra"] } }] });
    let preview = c.post("/api/v1/targets/preview", json!({ "definition": french, "instance_id": id })).await.body;
    assert_eq!(preview["total"], 13);
    let ok = preview["statuses"].as_array().unwrap().iter().find(|s| s["key"] == "ok").unwrap()["count"].clone();
    assert_eq!(ok, 2, "{preview}");
    assert_eq!(preview["samples"][0]["status"], "violation", "violations come first");
    assert_eq!(c.get("/api/v1/items/facets").await.body["status"]["violation"], 4, "preview wrote nothing");

    // Editing the assigned target re-evaluates at once.
    let mut edited = french.clone();
    edited["name"] = json!("German household");
    let put = c.send(Method::PUT, &format!("/api/v1/targets/{target}"), edited).await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.raw);
    assert_eq!(put.body["used_by"], json!([id]));
    assert_eq!(titles(&c.get("/api/v1/items?status=ok").await.body), ["French", "French Frozen"]);

    // In use → can't delete; unassign first.
    let del = c.send(Method::DELETE, &format!("/api/v1/targets/{target}"), json!({})).await;
    assert_eq!((del.status, del.code()), (StatusCode::CONFLICT, "target_in_use"));
    let a = c
        .send(
            Method::PUT,
            &format!("/api/v1/instances/{id}/assignments"),
            json!({ "default_target_id": null, "overrides": [] }),
        )
        .await;
    assert_eq!(a.status, StatusCode::OK);
    assert_eq!(c.get("/api/v1/items/facets").await.body["status"], json!({ "excluded": 13 }));
    assert_eq!(
        c.send(Method::DELETE, &format!("/api/v1/targets/{target}"), json!({})).await.status,
        StatusCode::NO_CONTENT
    );

    // Validation.
    for bad in [
        json!({ "name": "x", "accept": [{}] }),
        json!({ "name": "x", "accept": [{ "audio": { "any_of": ["xx"] } }] }),
        json!({ "name": "x", "accept": [{ "audio": { "any_of": ["de"] } }], "extra": true }),
    ] {
        assert_eq!(c.post("/api/v1/targets", bad.clone()).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let bad_assign = c
        .send(
            Method::PUT,
            &format!("/api/v1/instances/{id}/assignments"),
            json!({ "default_target_id": 424242, "overrides": [] }),
        )
        .await;
    assert_eq!(bad_assign.status, StatusCode::BAD_REQUEST);
    let dup_tags = c
        .send(
            Method::PUT,
            &format!("/api/v1/instances/{id}/assignments"),
            json!({ "default_target_id": null, "overrides": [{ "tag_id": 1, "target_id": null }, { "tag_id": 1, "target_id": null }] }),
        )
        .await;
    assert_eq!(dup_tags.status, StatusCode::BAD_REQUEST);

    let langs = c.get("/api/v1/languages").await.body;
    assert!(langs.as_array().unwrap().iter().any(|l| l == &json!({ "code": "deu", "name": "German" })));
}

/// `undetermined_subtitles` (SPEC §4.1): a new target defaults to `fail`, an old one keeps `unknown`,
/// and items that unclear subtitle data alone decides are counted on the Findings facets, filtered,
/// and counted in the preview.
#[tokio::test]
async fn unclear_subtitle_data_is_counted_and_follows_the_target_setting() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    let mut def = arr::spec_target();
    // Embedded subtitles only: a target that can use external ones resyncs on save, which would
    // read the file back from the mock.
    def["accept"][1]["subtitles"]["source"] = json!("embedded");
    let target = c.create_target(def.clone()).await;
    let made = c.get(&format!("/api/v1/targets/{target}")).await.body;
    assert_eq!(made["definition"]["undetermined_subtitles"], "fail", "a new target gets the better default");
    let id = c.radarr(&server.uri(), target).await;

    // "Eng Only" (English audio, no subtitles) gets an untagged embedded subtitle track.
    sqlx::query(
        "UPDATE item SET file_json = json_set(file_json, '$.embedded_subs', json('[{\"raw\":\"und\",\"lang\":null}]'))
         WHERE title = 'Eng Only'",
    )
    .execute(&c.app.state.db)
    .await
    .unwrap();
    // A target saved before the setting existed: no key, so `unknown`.
    let old = predatarr::db::library::insert_target(&c.app.state.db, "Old household", &def.to_string(), 1)
        .await
        .unwrap()
        .unwrap();
    assert!(c.get(&format!("/api/v1/targets/{old}")).await.body["definition"].get("undetermined_subtitles").is_none());

    // Saving it as is (the GUI sends what it read) keeps `unknown`: the item is unknown, flagged.
    let put = c.send(Method::PUT, &format!("/api/v1/targets/{target}"), def.clone()).await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.raw);
    let facets = c.get("/api/v1/items/facets").await.body;
    assert_eq!(facets["subs_unclear"], 1, "{facets}");
    let page = c.get("/api/v1/items?subs_unclear=true").await.body;
    assert_eq!(titles(&page), ["Eng Only"]);
    assert_eq!(page["items"][0]["status"], "unknown");
    let item = page["items"][0]["id"].as_i64().unwrap();
    let detail = c.get(&format!("/api/v1/items/{item}")).await.body;
    assert_eq!(detail["trace"]["subtitles_unclear"], true, "{detail}");
    assert_eq!(c.get("/api/v1/items/facets?status=unknown&subs_unclear=true").await.body["total"], 1);

    // `fail`: the same item is a subtitle violation, still flagged; the preview counts it either way.
    for policy in ["unknown", "fail"] {
        let mut d = def.clone();
        d["undetermined_subtitles"] = json!(policy);
        let preview = c.post("/api/v1/targets/preview", json!({ "definition": d, "instance_id": id })).await.body;
        assert_eq!(preview["subs_unclear"], 1, "{policy}: {preview}");
    }
    def["undetermined_subtitles"] = json!("fail");
    let put = c.send(Method::PUT, &format!("/api/v1/targets/{target}"), def.clone()).await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.raw);
    let page = c.get("/api/v1/items?subs_unclear=true").await.body;
    assert_eq!(
        (page["items"][0]["status"].clone(), page["items"][0]["kinds"].clone()),
        (json!("violation"), json!(["subtitle"]))
    );
    def["undetermined_subtitles"] = json!("maybe");
    assert_eq!(c.send(Method::PUT, &format!("/api/v1/targets/{target}"), def).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(c.get("/api/v1/items?subs_unclear=yes").await.status, StatusCode::BAD_REQUEST);
}

/// SPEC §4.4: an original language set in predatarr resolves `$original`, survives a sync, and
/// clearing it goes back to what the *arr reports. The *arr is never written to.
#[tokio::test]
async fn an_original_language_set_here_wins_over_the_arr_and_survives_a_sync() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    let target = c.create_target(arr::spec_target()).await;
    let id = c.radarr(&server.uri(), target).await;
    async fn french(c: &Ctx) -> Value {
        c.get("/api/v1/items?q=French%20Frozen").await.body["items"][0].clone()
    }
    let item = french(&c).await;
    assert_eq!(item["kinds"], json!(["audio"]), "French audio, English original: {item}");
    let item_id = item["id"].as_i64().unwrap();
    let path = format!("/api/v1/items/{item_id}/original-language");

    // The movie is French in truth: its audio is the original, only German subtitles are missing.
    let put = c.send(Method::PUT, &path, json!({ "language": "fr" })).await;
    assert_eq!((put.status, put.body.clone()), (StatusCode::OK, json!({ "language": "fra", "scope": "movie" })));
    assert_eq!(french(&c).await["kinds"], json!(["subtitle"]));
    let detail = c.get(&format!("/api/v1/items/{item_id}")).await.body;
    assert_eq!(detail["original_override"], "fra");
    assert_eq!(detail["original_language"]["code"], "fra");
    assert_eq!(detail["original_language"]["raw"], "English", "what the *arr says stays visible");

    // A full sync reads "English" from the *arr again and keeps the language set here.
    c.sync(id).await;
    assert_eq!(french(&c).await["kinds"], json!(["subtitle"]));
    let writes = server.received_requests().await.unwrap();
    assert!(writes.iter().all(|r| r.method.as_str() == "GET" || r.url.path() == "/api/v3/command"), "nothing written");

    // The library browser shows and sets it too.
    let title = c.get("/api/v1/library?q=French%20Frozen").await.body["items"][0]["id"].as_i64().unwrap();
    assert_eq!(c.get(&format!("/api/v1/library/{title}")).await.body["original_override"], "fra");
    let cleared =
        c.send(Method::PUT, &format!("/api/v1/library/{title}/original-language"), json!({ "language": null })).await;
    assert_eq!(cleared.status, StatusCode::OK, "{}", cleared.raw);
    assert_eq!(french(&c).await["kinds"], json!(["audio"]));
    assert!(c.get(&format!("/api/v1/items/{item_id}")).await.body["original_override"].is_null());

    for (body, code) in [
        (json!({ "language": "klingon" }), StatusCode::BAD_REQUEST),
        (json!({ "language": "x".repeat(65) }), StatusCode::BAD_REQUEST),
        (json!({ "language": "de", "extra": 1 }), StatusCode::BAD_REQUEST),
    ] {
        assert_eq!(c.send(Method::PUT, &path, body.clone()).await.status, code, "{body}");
    }
    let missing = c.send(Method::PUT, "/api/v1/items/999999/original-language", json!({ "language": "de" })).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let anon = c.app.send(req(Method::PUT, &path).body(json!({ "language": "de" }).to_string())).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
}

/// SPEC §4.4: a waiver takes kinds off the finding for good, "accept this file" holds only while
/// the file stays, and neither is an outcome the report counts as a fix.
#[tokio::test]
async fn a_waiver_takes_kinds_off_and_an_accepted_file_clears_when_it_changes() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    let target = c.create_target(arr::spec_target()).await;
    c.radarr(&server.uri(), target).await;
    async fn item(c: &Ctx, q: &str) -> Value {
        c.get(&format!("/api/v1/items?q={q}")).await.body["items"][0].clone()
    }
    let eng = item(&c, "Eng%20Only").await;
    let eng_id = eng["id"].as_i64().unwrap();
    assert_eq!((eng["status"].clone(), eng["kinds"].clone()), (json!("violation"), json!(["subtitle"])));
    let path = format!("/api/v1/items/{eng_id}/waiver");

    // Stop hunting subtitles: the finding is ok, shows what was waived, and the hunt skips it.
    let put = c.send(Method::PUT, &path, json!({ "kinds": ["subtitle"], "note": "no subs exist" })).await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.raw);
    assert_eq!(put.body["waiver"]["kinds"], json!(["subtitle"]));
    let eng = item(&c, "Eng%20Only").await;
    assert_eq!((eng["status"].clone(), eng["waived"].clone()), (json!("ok"), json!(["subtitle"])));
    let candidates = predatarr::db::hunts::candidates(&c.app.state.db, 1, predatarr::now()).await.unwrap();
    assert!(candidates.iter().all(|x| x.item_id != eng_id), "a waived finding is not hunted");
    let closed: Option<i64> = sqlx::query_scalar("SELECT fixed_by IS NOT NULL FROM item_outcome WHERE item_id = ?")
        .bind(eng_id)
        .fetch_optional(&c.app.state.db)
        .await
        .unwrap();
    assert_eq!(closed, Some(0), "closed by a rule change, not credited as a fix");

    // A file replaced by another one: the kind waiver stays.
    sqlx::query("UPDATE item SET file_json = json_set(file_json, '$.file_id', 9001) WHERE id = ?")
        .bind(eng_id)
        .execute(&c.app.state.db)
        .await
        .unwrap();
    assert_eq!(
        c.send(Method::PUT, &format!("/api/v1/targets/{target}"), arr::spec_target()).await.status,
        StatusCode::OK
    );
    assert_eq!(item(&c, "Eng%20Only").await["status"], "ok");

    // Accept the French file as it is (audio and the rest): ok until the file changes.
    let fr = item(&c, "French%20Frozen").await;
    let fr_id = fr["id"].as_i64().unwrap();
    assert_eq!(fr["status"], "violation");
    let fr_path = format!("/api/v1/items/{fr_id}/waiver");
    let put = c.send(Method::PUT, &fr_path, json!({ "accept_file": true })).await;
    assert_eq!((put.status, put.body["waiver"]["accepted_file"].clone()), (StatusCode::OK, json!(true)), "{}", put.raw);
    assert_eq!(item(&c, "French%20Frozen").await["status"], "ok");
    let detail = c.get(&format!("/api/v1/items/{fr_id}")).await.body;
    assert_eq!(detail["waiver"]["file_source"], "user");
    sqlx::query("UPDATE item SET file_json = json_set(file_json, '$.size', 4242) WHERE id = ?")
        .bind(fr_id)
        .execute(&c.app.state.db)
        .await
        .unwrap();
    assert_eq!(
        c.send(Method::PUT, &format!("/api/v1/targets/{target}"), arr::spec_target()).await.status,
        StatusCode::OK
    );
    assert_eq!(item(&c, "French%20Frozen").await["status"], "violation", "a changed file is judged again");
    assert!(c.get(&format!("/api/v1/items/{fr_id}")).await.body["waiver"].is_null(), "and the waiver is gone");

    // Undo, validation and auth.
    assert_eq!(c.send(Method::DELETE, &path, json!({})).await.status, StatusCode::NO_CONTENT);
    assert_eq!(item(&c, "Eng%20Only").await["status"], "violation");
    assert_eq!(c.send(Method::DELETE, &path, json!({})).await.status, StatusCode::NOT_FOUND);
    for body in
        [json!({ "kinds": ["missing"] }), json!({ "kinds": ["x"] }), json!({ "note": "a\nb" }), json!({ "x": 1 })]
    {
        assert_eq!(c.send(Method::PUT, &path, body.clone()).await.status, StatusCode::BAD_REQUEST, "{body}");
    }
    let nofile = item(&c, "Missing").await["id"].as_i64().unwrap();
    let r = c.send(Method::PUT, &format!("/api/v1/items/{nofile}/waiver"), json!({ "accept_file": true })).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "no_file"));
    let anon = c.app.send(req(Method::PUT, &path).body(json!({ "accept_file": true }).to_string())).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
}

/// The editor's live preview of an unchanged target counts what Findings shows: waivers included.
#[tokio::test]
async fn a_preview_counts_waivers_as_the_evaluation_does() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    let target = c.create_target(arr::spec_target()).await;
    let id = c.radarr(&server.uri(), target).await;
    let page = c.get("/api/v1/items?q=French%20Frozen").await.body;
    let fr = page["items"][0]["id"].as_i64().unwrap();
    let put = c.send(Method::PUT, &format!("/api/v1/items/{fr}/waiver"), json!({ "accept_file": true })).await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.raw);
    let page = c.get("/api/v1/items?q=Eng%20Only").await.body;
    let eng = page["items"][0]["id"].as_i64().unwrap();
    let put = c.send(Method::PUT, &format!("/api/v1/items/{eng}/waiver"), json!({ "kinds": ["subtitle"] })).await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.raw);

    let facets = c.get("/api/v1/items/facets").await.body;
    let preview =
        c.post("/api/v1/targets/preview", json!({ "definition": arr::spec_target(), "instance_id": id })).await.body;
    // Tag exclusions are the assignment's, which a preview of one target leaves out; violations agree.
    let violations = preview["statuses"].as_array().unwrap().iter().find(|s| s["key"] == "violation").unwrap();
    assert_eq!(violations["count"], facets["status"]["violation"], "{preview}");
    let sample = |item: i64| preview["samples"].as_array().unwrap().iter().find(|s| s["item_id"] == item).cloned();
    for item in [fr, eng] {
        assert_eq!(sample(item).map(|s| s["status"].clone()), Some(json!("ok")), "{preview}");
    }
}

/// SPEC §4.1: a new target rejects camera sources unless it says otherwise, an old one keeps
/// accepting them, and a score floor makes a low-scored file a quality violation.
#[tokio::test]
async fn quality_rules_judge_the_source_and_the_custom_format_score() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    let mut def = arr::spec_target();
    def["accept"][1]["subtitles"]["source"] = json!("embedded");
    let target = c.create_target(def.clone()).await;
    let made = c.get(&format!("/api/v1/targets/{target}")).await.body;
    assert_eq!(made["definition"]["quality"]["reject_low_sources"], true, "a new target gets the better default");
    c.radarr(&server.uri(), target).await;
    let dual = c.get("/api/v1/items?q=Dual").await.body["items"][0]["id"].as_i64().unwrap();
    async fn status(c: &Ctx, item: i64) -> Value {
        c.get(&format!("/api/v1/items/{item}")).await.body["item"].clone()
    }
    async fn put(c: &Ctx, target: i64, def: Value) -> Resp {
        c.send(Method::PUT, &format!("/api/v1/targets/{target}"), def).await
    }
    assert_eq!(status(&c, dual).await["status"], "ok");

    sqlx::query("UPDATE item SET file_json = json_set(file_json, '$.quality.source', 'cam', '$.quality.name', 'CAM') WHERE id = ?")
        .bind(dual)
        .execute(&c.app.state.db)
        .await
        .unwrap();
    def["quality"] = json!({ "use_arr_cutoff": true, "reject_low_sources": true });
    assert_eq!(put(&c, target, def.clone()).await.status, StatusCode::OK);
    let item = status(&c, dual).await;
    assert_eq!((item["status"].clone(), item["kinds"].clone()), (json!("violation"), json!(["quality"])));

    // Saved explicitly without it (as an old target is): the camera copy is accepted.
    def["quality"] = json!({ "use_arr_cutoff": true, "min_resolution": null, "reject_low_sources": false });
    assert_eq!(put(&c, target, def.clone()).await.status, StatusCode::OK);
    assert_eq!(status(&c, dual).await["status"], "ok");

    // A score floor above what the file scored.
    def["quality"]["min_cf_score"] = json!(5000);
    assert_eq!(put(&c, target, def.clone()).await.status, StatusCode::OK);
    let detail = c.get(&format!("/api/v1/items/{dual}")).await.body;
    let scored: Option<i64> = sqlx::query_scalar("SELECT json_extract(file_json, '$.scored') FROM item WHERE id = ?")
        .bind(dual)
        .fetch_one(&c.app.state.db)
        .await
        .unwrap();
    if scored == Some(1) {
        assert_eq!(detail["trace"]["quality"]["result"], "fail");
    } else {
        assert_eq!(detail["trace"]["quality"]["result"], "unknown", "an unscored file is not judged");
    }
    def["quality"]["min_cf_score"] = json!(2_000_000);
    assert_eq!(put(&c, target, def).await.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn only_settings_that_change_statuses_reevaluate() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    let target = c.create_target(arr::spec_target()).await;
    let id = c.radarr(&server.uri(), target).await;
    let unmonitored = c.get("/api/v1/items?q=Unmonitored").await.body["items"][0]["id"].as_i64().unwrap();
    let db = c.app.state.db.clone();
    let status = || {
        let db = db.clone();
        async move {
            sqlx::query_scalar::<_, String>("SELECT status FROM finding WHERE item_id = ?")
                .bind(unmonitored)
                .fetch_one(&db)
                .await
                .unwrap()
        }
    };
    assert_eq!(status().await, "excluded");
    // A stale finding shows whether a save re-evaluated.
    sqlx::query("UPDATE finding SET status = 'unknown' WHERE item_id = ?")
        .bind(unmonitored)
        .execute(&c.app.state.db)
        .await
        .unwrap();

    let path = format!("/api/v1/instances/{id}");
    let r = c.send(Method::PATCH, &path, json!({ "settings": { "batch_missing": 9, "monitored_only": true } })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(status().await, "unknown", "an unchanged policy evaluates nothing");

    let r = c.send(Method::PATCH, &path, json!({ "settings": { "monitored_only": false } })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(status().await, "violation", "monitored_only re-evaluates at once");
}

#[tokio::test]
async fn posters_are_proxied_and_checked() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    Mock::given(path("/api/v3/mediacover/1/poster.jpg"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(vec![0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3], "image/jpeg"))
        .mount(&server)
        .await;
    let target = c.create_target(arr::spec_target()).await;
    c.radarr(&server.uri(), target).await;
    let item = c.get("/api/v1/items?q=Eng%20Only").await.body["items"][0].clone();
    assert_eq!(item["has_poster"], true);
    // No 250 px copy (an *arr that has not made one): the original.
    let r = c.get(&format!("/api/v1/items/{}/poster", item["id"])).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.headers["content-type"], "image/jpeg");
    assert_eq!(r.headers["cache-control"], "private, max-age=86400");
    // An item without a poster.
    let dual = c.get("/api/v1/items?q=Dual").await.body["items"][0]["id"].as_i64().unwrap();
    assert_eq!(c.get(&format!("/api/v1/items/{dual}/poster")).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn posters_come_from_the_library_cover_without_asking_the_arr_again() {
    // Its own covers: the default data directory is shared with the other tests of this file.
    let dir = std::env::temp_dir().join(format!("predatarr-covers-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let app = app_with_user(&[("PREDATARR_DATA_DIR", dir.to_str().unwrap())]).await;
    let cookie = app.login().await;
    let c = Ctx { app, cookie };
    let server = arr::radarr().await;
    Mock::given(path("/api/v3/mediacover/1/poster-500.jpg"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(vec![0xFF, 0xD8, 0xFF, 0xE0, 2, 5, 0], "image/jpeg"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/api/v3/mediacover/1/poster.jpg"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(vec![0xFF, 0xD8, 0xFF, 0xE0, 9, 9, 9], "image/jpeg"))
        .expect(0)
        .mount(&server)
        .await;
    let target = c.create_target(arr::spec_target()).await;
    c.radarr(&server.uri(), target).await;
    let item = c.get("/api/v1/items?q=Eng%20Only").await.body["items"][0]["id"].as_i64().unwrap();
    let r = c.get(&format!("/api/v1/items/{item}/poster")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.bytes, vec![0xFF, 0xD8, 0xFF, 0xE0, 2, 5, 0], "the small copy, not the original");
    assert_eq!(c.get(&format!("/api/v1/items/{item}/poster")).await.bytes, r.bytes);
}

#[tokio::test]
async fn html_masquerading_as_a_poster_is_refused() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    Mock::given(path("/api/v3/mediacover/1/poster.jpg"))
        .respond_with(ResponseTemplate::new(200).set_body_raw("<script>alert(1)</script>", "image/jpeg"))
        .mount(&server)
        .await;
    let target = c.create_target(arr::spec_target()).await;
    c.radarr(&server.uri(), target).await;
    let item = c.get("/api/v1/items?q=Eng%20Only").await.body["items"][0]["id"].as_i64().unwrap();
    let r = c.get(&format!("/api/v1/items/{item}/poster")).await;
    assert_eq!(r.status, StatusCode::BAD_GATEWAY);
    assert_eq!(r.headers["content-type"], "application/json");
}

#[tokio::test]
async fn pause_resume_and_auth_failure() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    let target = c.create_target(arr::spec_target()).await;
    let id = c.radarr(&server.uri(), target).await;
    let p = c.post(&format!("/api/v1/instances/{id}/pause"), json!({})).await;
    assert_eq!(p.body["paused_reason"], "user");
    let s = c.post(&format!("/api/v1/instances/{id}/sync"), json!({})).await;
    assert_eq!((s.status, s.code()), (StatusCode::CONFLICT, "instance_paused"));
    let r = c.post(&format!("/api/v1/instances/{id}/resume"), json!({})).await;
    assert_eq!(r.body["paused_reason"], Value::Null);
    c.sync(id).await;

    // A rotated key upstream pauses the instance; entering the new key resumes it.
    server.reset().await;
    Mock::given(wiremock::matchers::any()).respond_with(ResponseTemplate::new(401)).mount(&server).await;
    c.post(&format!("/api/v1/instances/{id}/sync"), json!({})).await;
    let mut paused = Value::Null;
    for _ in 0..1200 {
        paused = c.get(&format!("/api/v1/instances/{id}")).await.body;
        if paused["paused_reason"] == "auth_failed" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(paused["paused_reason"], "auth_failed");
    // Whichever ran into the 401 first (a full sync or a hunt cycle) reports it.
    let error = if paused["last_sync"]["error"].is_null() {
        &paused["hunt"]["last_cycle_error"]
    } else {
        &paused["last_sync"]["error"]
    };
    assert_eq!(error, "instance_auth_failed");
    // Upstream stops rejecting the key, so the resync after the fix can't re-pause it.
    server.reset().await;
    let fixed = c.send(Method::PATCH, &format!("/api/v1/instances/{id}"), json!({ "api_key": "a-new-key" })).await;
    assert_eq!(fixed.body["paused_reason"], Value::Null);
}

#[tokio::test]
async fn the_arr_api_key_never_leaks() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    let target = c.create_target(arr::spec_target()).await;
    let id = c.radarr(&server.uri(), target).await;
    let mut bodies = String::new();
    for p in [
        "/api/v1/instances".to_owned(),
        format!("/api/v1/instances/{id}"),
        format!("/api/v1/instances/{id}/preflight"),
        "/api/v1/items".to_owned(),
        "/api/v1/items/facets".to_owned(),
        "/api/v1/stats".to_owned(),
    ] {
        bodies.push_str(&c.get(&p).await.raw);
    }
    bodies.push_str(&c.post(&format!("/api/v1/instances/{id}/test"), json!({})).await.raw);
    assert!(!bodies.contains(ARR_KEY), "API key in a response");
    let stored: Vec<u8> =
        sqlx::query_scalar("SELECT api_key_enc FROM instance").fetch_one(&c.app.state.db).await.unwrap();
    assert!(!String::from_utf8_lossy(&stored).contains(ARR_KEY), "API key stored in clear");
    let logs = String::from_utf8_lossy(&logs().lock().unwrap()).into_owned();
    assert!(logs.contains("sync finished"), "log capture works");
    // The mock *arr (wiremock) logs the requests it receives, headers included;
    // that is the test double, not predatarr.
    let leaks: Vec<&str> =
        logs.lines().filter(|l| l.contains(ARR_KEY) && !l.contains("\"target\":\"wiremock")).take(3).collect();
    assert!(leaks.is_empty(), "API key in the logs: {leaks:#?}");
}

#[tokio::test]
async fn assigning_a_subtitle_target_after_the_first_sync_fetches_external_subtitles() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    let target = c.create_target(arr::spec_target()).await;
    let r = c
        .post(
            "/api/v1/instances",
            json!({ "kind": "radarr", "name": "R", "base_url": server.uri(), "api_key": ARR_KEY, "allow_http": true }),
        )
        .await;
    let id = r.body["id"].as_i64().unwrap();
    // The worker's first sync runs before any target is assigned.
    for _ in 0..1200 {
        if c.get(&format!("/api/v1/instances/{id}")).await.body["last_sync"]["ok"] == true {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let a = c
        .send(
            Method::PUT,
            &format!("/api/v1/instances/{id}/assignments"),
            json!({ "default_target_id": target, "overrides": [] }),
        )
        .await;
    assert_eq!(a.status, StatusCode::OK);
    // No manual sync: the assignment change itself must lead to the external .de.srt being seen.
    let mut status = Value::Null;
    for _ in 0..1200 {
        status = c.get("/api/v1/items?q=External%20Full").await.body["items"][0]["status"].clone();
        if status == "ok" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(status, "ok");
}

#[tokio::test]
async fn a_save_during_a_long_sync_answers_and_evaluates_when_the_sync_ends() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    let target = c.create_target(arr::spec_target()).await;
    let id = c.radarr(&server.uri(), target).await;
    // A full sync holds the instance's lock for as long as it runs.
    let lock = c.app.state.hunt.lock_for(id);
    let held = lock.lock().await;
    let french = json!({ "name": "French", "accept": [{ "audio": { "any_of": ["fra"] } }] });
    let started = std::time::Instant::now();
    let put = c.send(Method::PUT, &format!("/api/v1/targets/{target}"), french).await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.raw);
    let waited = started.elapsed();
    assert!(waited >= predatarr::hunt::EVALUATE_WAIT, "it waited for the evaluation a while: {waited:?}");
    assert!(waited < predatarr::hunt::EVALUATE_WAIT + std::time::Duration::from_secs(5), "{waited:?}");
    // The sync ends: the evaluation that was left running in the background goes through.
    drop(held);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        if titles(&c.get("/api/v1/items?status=ok").await.body) == ["French", "French Frozen"] {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "the background evaluation never ran");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn a_sync_that_is_dropped_midway_stops_showing_as_syncing() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, ResponseTemplate};
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    let target = c.create_target(arr::spec_target()).await;
    let id = c.radarr(&server.uri(), target).await;
    // The library list now takes a long time.
    Mock::given(method("GET"))
        .and(path("/api/v3/movie"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])).set_delay(std::time::Duration::from_secs(5)))
        .with_priority(1)
        .mount(&server)
        .await;
    let inst = predatarr::db::library::get_instance(&c.app.state.db, id).await.unwrap().unwrap();
    // No worker: it would start a sync of its own the moment this one lets go of the lock.
    c.app.state.hunt.stop(id);
    drop(c.app.state.hunt.lock_for(id).lock().await);
    let mut sync = Box::pin(c.app.state.hunt.sync_now(&inst));
    let early = tokio::time::timeout(std::time::Duration::from_millis(300), &mut sync).await;
    assert!(early.is_err());
    assert!(c.app.state.hunt.run_state(id).syncing, "the sync is under way");
    drop(sync);
    assert!(!c.app.state.hunt.run_state(id).syncing, "a dropped sync is no longer shown as running");
}

#[tokio::test]
async fn assignments_by_series_type_are_stored_validated_and_read_back() {
    let c = Ctx::new().await;
    let target = c.create_target(arr::spec_target()).await;
    let sonarr = c
        .post(
            "/api/v1/instances",
            json!({ "kind": "sonarr", "name": "Sonarr", "base_url": "http://127.0.0.1:1", "api_key": ARR_KEY, "allow_http": true }),
        )
        .await;
    assert_eq!(sonarr.status, StatusCode::CREATED, "{}", sonarr.raw);
    let id = sonarr.body["id"].as_i64().unwrap();
    let path = format!("/api/v1/instances/{id}/assignments");
    let put = |body: Value| c.send(Method::PUT, &path, body);

    let body = json!({
        "default_target_id": target,
        "type_defaults": [{ "series_type": "anime", "target_id": null }],
        "overrides": [
            { "tag_id": 5, "series_type": "anime", "target_id": target },
            { "tag_id": 5, "series_type": "standard", "target_id": null },
            { "tag_id": 5, "target_id": target },
        ],
    });
    let saved = put(body.clone()).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.raw);
    let read = c.get(&path).await.body;
    assert_eq!(read["default_target_id"], target);
    assert_eq!(read["type_defaults"], body["type_defaults"]);
    assert_eq!(read["overrides"][0]["series_type"], "anime");
    assert_eq!(read["overrides"][2]["series_type"], Value::Null, "no type is every type");

    // Old clients that know no series types keep working.
    let plain = put(json!({ "default_target_id": target, "overrides": [] })).await;
    assert_eq!(plain.status, StatusCode::OK, "{}", plain.raw);
    assert_eq!(c.get(&path).await.body["type_defaults"], json!([]));

    for bad in [
        json!({ "default_target_id": null, "overrides": [{ "tag_id": 1, "series_type": "movie", "target_id": null }] }),
        json!({ "default_target_id": null, "overrides": [
            { "tag_id": 1, "series_type": "anime", "target_id": null },
            { "tag_id": 1, "series_type": "anime", "target_id": null }] }),
        json!({ "default_target_id": null, "overrides": [],
                "type_defaults": [{ "series_type": "daily", "target_id": null }, { "series_type": "daily", "target_id": null }] }),
        json!({ "default_target_id": null, "overrides": [],
                "type_defaults": [{ "series_type": "daily", "target_id": 424242 }] }),
    ] {
        assert_eq!(put(bad.clone()).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }

    // Radarr has no series types.
    let radarr = c
        .post(
            "/api/v1/instances",
            json!({ "kind": "radarr", "name": "Radarr", "base_url": "http://127.0.0.1:2", "api_key": ARR_KEY, "allow_http": true }),
        )
        .await;
    let rid = radarr.body["id"].as_i64().unwrap();
    let r = c
        .send(
            Method::PUT,
            &format!("/api/v1/instances/{rid}/assignments"),
            json!({ "default_target_id": null, "overrides": [],
                    "type_defaults": [{ "series_type": "anime", "target_id": target }] }),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.raw);
}

/// Bazarr having the wanted subtitles settles an item that only unclear subtitle data kept
/// unknown, for the current file (SPEC §4.4, docs/specs/bazarr.md §5).
#[tokio::test]
async fn bazarr_confirming_subtitles_settles_an_item_unclear_data_left_open() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    let mut def = arr::spec_target();
    def["accept"][1]["subtitles"]["source"] = json!("embedded");
    let target = c.create_target(def.clone()).await;
    c.radarr(&server.uri(), target).await;
    sqlx::query(
        "UPDATE item SET file_json = json_set(file_json, '$.embedded_subs', json('[{\"raw\":\"und\",\"lang\":null}]'))
         WHERE title = 'Eng Only'",
    )
    .execute(&c.app.state.db)
    .await
    .unwrap();
    def["undetermined_subtitles"] = json!("unknown");
    assert_eq!(c.send(Method::PUT, &format!("/api/v1/targets/{target}"), def.clone()).await.status, StatusCode::OK);
    let page = c.get("/api/v1/items?subs_unclear=true").await.body;
    assert_eq!(page["items"][0]["status"], "unknown");
    let id = page["items"][0]["id"].as_i64().unwrap();
    // A clear violation is not touched: Bazarr's word only counts where the data was unclear.
    let clear = c.get("/api/v1/items?q=French%20Frozen").await.body["items"][0]["id"].as_i64().unwrap();
    let marked =
        predatarr::db::waivers::bazarr_confirms(&c.app.state.db, &[id, clear], predatarr::now()).await.unwrap();
    assert_eq!(marked, [id]);
    assert_eq!(c.send(Method::PUT, &format!("/api/v1/targets/{target}"), def).await.status, StatusCode::OK);
    assert_eq!(c.get(&format!("/api/v1/items/{id}")).await.body["item"]["status"], "ok");
    assert_eq!(c.get(&format!("/api/v1/items/{id}")).await.body["waiver"]["file_source"], "bazarr");

    // A save with "accept the file" off keeps Bazarr's confirmation, also with nothing else waived;
    // removing the waiver ends it.
    let path = format!("/api/v1/items/{id}/waiver");
    for body in [json!({ "kinds": ["quality"], "note": "fine" }), json!({ "accept_file": false })] {
        let put = c.send(Method::PUT, &path, body.clone()).await;
        assert_eq!(put.status, StatusCode::OK, "{body}: {}", put.raw);
        assert_eq!(
            (put.body["waiver"]["file_source"].clone(), put.body["waiver"]["file_kinds"].clone()),
            (json!("bazarr"), json!(["subtitle"])),
            "{body}"
        );
        let detail = c.get(&format!("/api/v1/items/{id}")).await.body;
        assert_eq!(detail["item"]["status"], "ok", "{body}");
    }
    let accept = c.send(Method::PUT, &path, json!({ "accept_file": true })).await;
    assert_eq!(accept.body["waiver"]["file_source"], "user", "accepting the file is the person's own");
    let put = c.send(Method::PUT, &path, json!({})).await;
    assert!(put.body["waiver"].is_null(), "a person's accept is theirs to take back: {}", put.raw);
    bazarr_confirms_again(&c, id).await;
    assert_eq!(c.send(Method::DELETE, &path, json!({})).await.status, StatusCode::NO_CONTENT);
    let detail = c.get(&format!("/api/v1/items/{id}")).await.body;
    assert!(detail["waiver"].is_null());
    assert_eq!(detail["item"]["status"], "unknown");
}

async fn bazarr_confirms_again(c: &Ctx, id: i64) {
    let marked = predatarr::db::waivers::bazarr_confirms(&c.app.state.db, &[id], predatarr::now()).await.unwrap();
    assert_eq!(marked, [id]);
}

/// SPEC §4.5: ignoring a series covers its episodes now and the ones a later sync adds, can end,
/// and is undone as a whole without touching an episode's own ignore.
#[tokio::test]
async fn ignoring_a_series_covers_episodes_added_later_and_can_be_undone() {
    use predatarr::db::library::{ItemRecord, upsert_items};
    let c = Ctx::new().await;
    // Stored directly: an instance made through the API starts a worker whose sync would delete
    // the episodes this test adds by hand.
    let id = arr::add_instance(&c.app.state, "sonarr", "http://127.0.0.1:9").await;
    let db = &c.app.state.db;
    let episode = |n: i64| ItemRecord {
        kind: "episode",
        arr_id: 500 + n,
        series_arr_id: Some(77),
        season: Some(1),
        episode: Some(n),
        title: "Ignored Show".into(),
        sort_title: "ignored show".into(),
        monitored: true,
        available: true,
        ..ItemRecord::default()
    };
    upsert_items(db, id, &[episode(1), episode(2)], predatarr::now()).await.unwrap();
    async fn ep_id(c: &Ctx, inst: i64, n: i64) -> i64 {
        sqlx::query_scalar("SELECT id FROM item WHERE instance_id = ? AND arr_id = ?")
            .bind(inst)
            .bind(500 + n)
            .fetch_one(&c.app.state.db)
            .await
            .unwrap()
    }
    async fn ignored_until(c: &Ctx, item: i64) -> Option<i64> {
        sqlx::query_scalar::<_, Option<i64>>("SELECT ignored_until FROM item_hunt WHERE item_id = ?")
            .bind(item)
            .fetch_optional(&c.app.state.db)
            .await
            .unwrap()
            .flatten()
    }
    // Episode 2 is ignored on its own, for a week.
    let own = predatarr::now() + 7 * 86_400;
    predatarr::db::library::set_ignored(db, &[ep_id(&c, id, 2).await], Some(own), Some("mine")).await.unwrap();

    let path = format!("/api/v1/instances/{id}/series/77/ignore");
    let soon = predatarr::now() + 30 * 86_400;
    let put = c.send(Method::PUT, &path, json!({ "until": soon, "reason": "not interested" })).await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.raw);
    assert_eq!((put.body["episodes"].clone(), put.body["until"].clone()), (json!(2), json!(soon)));
    assert_eq!(ignored_until(&c, ep_id(&c, id, 1).await).await, Some(soon));
    assert_eq!(
        ignored_until(&c, ep_id(&c, id, 2).await).await,
        Some(own),
        "an episode's own ignore stays while it lasts"
    );

    // A later sync adds episode 3: it is ignored with the series, and the detail says why.
    upsert_items(db, id, &[episode(3)], predatarr::now()).await.unwrap();
    assert_eq!(ignored_until(&c, ep_id(&c, id, 3).await).await, Some(soon));
    let detail = c.get(&format!("/api/v1/items/{}", ep_id(&c, id, 3).await)).await.body;
    assert_eq!(detail["series_ignore"]["reason"], "not interested");
    assert_eq!(detail["hunt"]["ignored_until"], soon);
    let all = c.get("/api/v1/series-ignores").await.body;
    assert_eq!((all[0]["title"].clone(), all[0]["episodes"].clone()), (json!("Ignored Show"), json!(3)));

    // A person unignores episode 3 alone: a later sync leaves it unignored.
    predatarr::db::library::set_ignored(db, &[ep_id(&c, id, 3).await], None, None).await.unwrap();
    upsert_items(db, id, &[episode(3), episode(4)], predatarr::now()).await.unwrap();
    assert_eq!(ignored_until(&c, ep_id(&c, id, 3).await).await, None);
    assert_eq!(ignored_until(&c, ep_id(&c, id, 4).await).await, Some(soon));

    // A person ignores episode 3 again, and episode 1 (the series' so far), each on their own:
    // from then on those ignores are theirs, and neither a new date for the series nor its undo
    // takes them.
    let mine = predatarr::now() + 90 * 86_400;
    for n in [1, 3] {
        let r = c
            .post(
                "/api/v1/items/actions",
                json!({ "action": "ignore", "item_ids": [ep_id(&c, id, n).await], "until": mine, "reason": "mine" }),
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    }
    let later = soon + 86_400;
    let put = c.send(Method::PUT, &path, json!({ "until": later })).await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.raw);
    assert_eq!(ignored_until(&c, ep_id(&c, id, 1).await).await, Some(mine), "a new series date leaves it");
    assert_eq!(ignored_until(&c, ep_id(&c, id, 4).await).await, Some(later));

    // Undo: the series' ignore goes, the episode's own stays.
    assert_eq!(c.send(Method::DELETE, &path, json!({})).await.status, StatusCode::NO_CONTENT);
    assert_eq!(ignored_until(&c, ep_id(&c, id, 1).await).await, Some(mine));
    assert_eq!(ignored_until(&c, ep_id(&c, id, 3).await).await, Some(mine));
    assert_eq!(ignored_until(&c, ep_id(&c, id, 4).await).await, None);
    assert_eq!(ignored_until(&c, ep_id(&c, id, 2).await).await, Some(own));
    assert_eq!(c.send(Method::DELETE, &path, json!({})).await.status, StatusCode::NOT_FOUND);
    upsert_items(db, id, &[episode(5)], predatarr::now()).await.unwrap();
    assert_eq!(ignored_until(&c, ep_id(&c, id, 5).await).await, None, "nothing ignores new episodes any more");

    // An ignore that ran out is forgotten by the next sync.
    sqlx::query("INSERT INTO series_ignore (instance_id, series_arr_id, until, created_at) VALUES (?, 77, 5, 1)")
        .bind(id)
        .execute(db)
        .await
        .unwrap();
    upsert_items(db, id, &[episode(6)], predatarr::now()).await.unwrap();
    assert!(c.get("/api/v1/series-ignores").await.body.as_array().unwrap().is_empty());
    assert_eq!(ignored_until(&c, ep_id(&c, id, 6).await).await, None);

    // Validation, unknown series, auth.
    for body in [json!({ "until": 5 }), json!({ "reason": "a\nb" }), json!({ "x": 1 })] {
        assert_eq!(c.send(Method::PUT, &path, body.clone()).await.status, StatusCode::BAD_REQUEST, "{body}");
    }
    let nope = c.send(Method::PUT, &format!("/api/v1/instances/{id}/series/9999/ignore"), json!({})).await;
    assert_eq!(nope.status, StatusCode::NOT_FOUND);
    let anon = c.app.send(req(Method::PUT, &path).body("{}".to_owned())).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn simultaneous_instance_patches_keep_both_changes() {
    let c = Ctx::new().await;
    let server = arr::radarr().await;
    let made = c
        .post(
            "/api/v1/instances",
            json!({ "kind": "radarr", "name": "R", "base_url": server.uri(), "api_key": ARR_KEY, "allow_http": true }),
        )
        .await;
    let id = made.body["id"].as_i64().unwrap();
    let path = format!("/api/v1/instances/{id}");
    for round in 0..20i64 {
        let missing = 1 + round % 9;
        let upgrade = 1 + (round + 3) % 9;
        let (a, b) = tokio::join!(
            c.send(Method::PATCH, &path, json!({ "settings": { "batch_missing": missing } })),
            c.send(Method::PATCH, &path, json!({ "settings": { "batch_upgrade": upgrade } })),
        );
        assert_eq!((a.status, b.status), (StatusCode::OK, StatusCode::OK), "{} {}", a.raw, b.raw);
        let s = &c.get(&path).await.body["settings"];
        assert_eq!(
            (s["batch_missing"].as_i64(), s["batch_upgrade"].as_i64()),
            (Some(missing), Some(upgrade)),
            "round {round}: {s}"
        );
    }
    // A pause beside a settings save stays.
    let pause = format!("{path}/pause");
    for round in 0..10 {
        let (p, s) = tokio::join!(
            c.post(&pause, json!({})),
            c.send(Method::PATCH, &path, json!({ "settings": { "batch_missing": 2 + round } })),
        );
        assert!(p.status.is_success() && s.status == StatusCode::OK, "{} {}", p.raw, s.raw);
        let paused: Option<String> = sqlx::query_scalar("SELECT paused_reason FROM instance WHERE id = ?")
            .bind(id)
            .fetch_one(&c.app.state.db)
            .await
            .unwrap();
        assert_eq!(paused.as_deref(), Some("user"), "round {round}");
        assert!(c.post(&format!("{path}/resume"), json!({})).await.status.is_success());
    }
}
