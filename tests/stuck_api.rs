//! `GET /stuck`, the audio language of untagged files (SPEC §4.4.1, §7.12.1) and saved views (§9.2.1).

use crate::common;

use axum::http::StatusCode;
use common::*;
use predatarr::db::library as lib;
use predatarr::lang::parse_track_list;
use predatarr::rules::FileEvidence;
use serde_json::{Value, json};

/// A Sonarr library written straight into the database: `(series, season, audio tags)` per episode, all
/// judged by a target that wants German.
struct Library {
    app: TestApp,
    id: i64,
    cookie: String,
}

impl Library {
    async fn new(episodes: &[(i64, i64, &str)]) -> Self {
        let app = app_with_user(&[]).await;
        let id = arr::add_instance(&app.state, "sonarr", "http://127.0.0.1:9").await;
        let cookie = app.login().await;
        for (n, (series, season, audio)) in episodes.iter().enumerate() {
            let file = FileEvidence {
                file_id: n as i64 + 1,
                size: 1000,
                audio: Some(parse_track_list(audio)),
                ..FileEvidence::default()
            };
            let langs: String = file.audio_langs().iter().map(|l| format!(",{l},")).collect();
            sqlx::query(
                "INSERT INTO item (id, instance_id, kind, arr_id, series_arr_id, season, episode, title, sort_title,
                                   monitored, available, file_json, audio_langs, synced_at)
                 VALUES (?1, ?2, 'episode', ?1, ?3, ?4, ?1, 'Show ' || ?3, 'show' || ?3, 1, 1, ?5, ?6, 1)",
            )
            .bind(n as i64 + 1)
            .bind(id)
            .bind(series)
            .bind(season)
            .bind(serde_json::to_string(&file).unwrap())
            .bind(langs)
            .execute(&app.state.db)
            .await
            .unwrap();
        }
        let lib = Self { app, id, cookie };
        let target = lib
            .post(
                "/api/v1/targets",
                json!({ "name": "German", "accept": [{ "audio": { "any_of": ["deu"] } }],
                "quality": { "use_arr_cutoff": false }, "undetermined_audio": "fail" }),
            )
            .await;
        assert_eq!(target.status, StatusCode::CREATED, "{}", target.raw);
        sqlx::query("UPDATE assignment SET target_id = ? WHERE instance_id = ?")
            .bind(target.body["id"].as_i64().unwrap())
            .bind(id)
            .execute(&lib.app.state.db)
            .await
            .unwrap();
        lib.app.state.hunt.evaluate(id).await.unwrap();
        lib
    }

    async fn get(&self, path: &str) -> Value {
        let r = self.app.send(get(path).cookie(&self.cookie)).await;
        assert_eq!(r.status, StatusCode::OK, "{path}: {}", r.raw);
        r.body
    }

    async fn post(&self, path: &str, body: Value) -> Resp {
        self.app.send(post(path, body).cookie(&self.cookie)).await
    }

    async fn put(&self, path: &str, body: Value) -> Resp {
        self.app.send(put(path, body).cookie(&self.cookie)).await
    }

    async fn sql(&self, q: &'static str) {
        sqlx::query(q).execute(&self.app.state.db).await.unwrap();
    }

    async fn status(&self, item: i64) -> String {
        sqlx::query_scalar("SELECT status FROM finding WHERE item_id = ?")
            .bind(item)
            .fetch_one(&self.app.state.db)
            .await
            .unwrap()
    }
}

fn causes(v: &Value) -> Vec<(&str, i64, i64)> {
    v["causes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["cause"].as_str().unwrap(), c["items"].as_i64().unwrap(), c["titles"].as_i64().unwrap()))
        .collect()
}

#[tokio::test]
async fn every_open_finding_has_one_cause_and_titles_are_grouped() {
    let l = Library::new(&[
        (1, 1, "jpn"),
        (1, 1, "jpn"),
        (1, 2, "jpn"),
        (2, 1, "jpn"),
        (3, 1, ""),
        (3, 1, "deu"),
        (4, 1, "jpn"),
        (4, 1, "jpn"),
    ])
    .await;
    l.sql("INSERT INTO item_hunt (item_id, state, updated_at) VALUES (1, 'looping', 1), (2, 'looping', 1), (3, 'looping', 1), (4, 'exhausted', 1)").await;
    l.sql("INSERT INTO item_hunt (item_id, state, ignored_until, updated_at) VALUES (7, 'idle', 9999999999, 1)").await;
    l.sql("UPDATE finding SET blocked_reason = 'no_dub' WHERE item_id = 8").await;
    l.sql("UPDATE item_outcome SET searches = 5 WHERE item_id IN (1, 2)").await;

    let all = l.get("/api/v1/stuck").await;
    assert_eq!(all["total"], 6, "the ignored and the fixed one are left out: {all}");
    assert_eq!(
        causes(&all),
        [("looping", 3, 1), ("given_up", 1, 1), ("no_dub", 1, 1), ("untagged_audio", 1, 1)],
        "{all}"
    );
    assert_eq!(all["titles"], json!([]));
    let blocked: Vec<bool> =
        all["causes"].as_array().unwrap().iter().map(|c| c["blocked"].as_bool().unwrap()).collect();
    assert_eq!(blocked, [false, false, true, false]);

    let loops = l.get(&format!("/api/v1/stuck?instance={}&cause=looping", l.id)).await;
    let t = &loops["titles"][0];
    assert_eq!(
        (&t["title"], &t["items"], &t["seasons"], &t["searches"], &t["item_ids"]),
        (&json!("Show 1"), &json!(3), &json!([1, 2]), &json!(10), &json!([1, 2, 3]))
    );
    assert_eq!(l.get("/api/v1/stuck?q=SHOW%202").await["total"], 1);

    for bad in ["limit=0", "limit=201", "cause=", "nope=1"] {
        let r = l.app.send(get(&format!("/api/v1/stuck?{bad}")).cookie(&l.cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
    assert_eq!(l.app.send(get("/api/v1/stuck?instance=999").cookie(&l.cookie)).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn titles_come_in_pages() {
    let episodes: Vec<(i64, i64, &str)> = (1..=5).map(|s| (s, 1, "jpn")).collect();
    let l = Library::new(&episodes).await;
    l.sql("INSERT INTO item_hunt (item_id, state, updated_at) SELECT id, 'exhausted', 1 FROM item").await;
    let mut seen = Vec::new();
    let mut offset = 0;
    loop {
        let page = l.get(&format!("/api/v1/stuck?cause=given_up&limit=2&offset={offset}")).await;
        seen.extend(page["titles"].as_array().unwrap().iter().map(|t| t["title"].as_str().unwrap().to_owned()));
        match page["next_offset"].as_u64() {
            Some(n) => offset = n,
            None => break,
        }
    }
    assert_eq!(seen, ["Show 1", "Show 2", "Show 3", "Show 4", "Show 5"]);
}

#[tokio::test]
async fn untagged_audio_takes_the_language_a_person_sets() {
    let l = Library::new(&[(1, 1, ""), (1, 2, "und"), (1, 2, "jpn"), (2, 1, "")]).await;
    let set = async |item: i64, language: Value, scope: &str| {
        l.put(&format!("/api/v1/items/{item}/audio-language"), json!({ "language": language, "scope": scope })).await
    };
    assert_eq!(l.status(1).await, "violation");
    let detail = l.get("/api/v1/items/1").await;
    assert_eq!(detail["audio_language"], json!({ "untagged": true, "title": null, "season": null }));

    let r = set(1, json!("deu"), "title").await;
    assert_eq!((r.status, &r.body["files"]), (StatusCode::OK, &json!(2)), "the tagged file is left alone: {}", r.raw);
    assert_eq!((l.status(1).await, l.status(2).await), ("ok".into(), "ok".into()));
    assert_eq!((l.status(3).await, l.status(4).await), ("violation".into(), "violation".into()));
    // What a person says is not a fix.
    let by: Option<String> = sqlx::query_scalar("SELECT fixed_by FROM item_outcome WHERE item_id = 1")
        .fetch_one(&l.app.state.db)
        .await
        .unwrap();
    assert_eq!(by.as_deref(), Some("policy"));

    // A season's own language wins, and clearing it goes back to the series'.
    assert_eq!(set(2, json!("jpn"), "season").await.body["files"], 1);
    assert_eq!((l.status(1).await, l.status(2).await), ("ok".into(), "violation".into()));
    assert_eq!(
        l.get("/api/v1/items/2").await["audio_language"],
        json!({ "untagged": true, "title": "deu", "season": "jpn" })
    );
    set(2, Value::Null, "season").await;
    assert_eq!(l.status(2).await, "ok");

    // A sync brings the same file as the *arr describes it: the language is laid over it again.
    let inst = lib::get_instance(&l.app.state.db, l.id).await.unwrap().unwrap();
    let raw = FileEvidence { file_id: 9, audio: Some(vec![]), ..FileEvidence::default() };
    let rec = lib::ItemRecord {
        kind: "episode",
        arr_id: 1,
        series_arr_id: Some(1),
        season: Some(1),
        episode: Some(1),
        title: "Show 1".into(),
        file_json: serde_json::to_string(&raw).ok(),
        ..lib::ItemRecord::default()
    };
    lib::upsert_items(&l.app.state.db, inst.id, &[rec], 5).await.unwrap();
    let langs: String =
        sqlx::query_scalar("SELECT audio_langs FROM item WHERE id = 1").fetch_one(&l.app.state.db).await.unwrap();
    assert_eq!(langs, ",deu,");

    set(1, Value::Null, "title").await;
    assert_eq!(l.status(2).await, "violation", "undone");
    for (body, want) in [
        (json!({ "language": "xx-nope", "scope": "title" }), StatusCode::BAD_REQUEST),
        (json!({ "language": "deu", "scope": "all" }), StatusCode::BAD_REQUEST),
        (json!({ "language": "deu" }), StatusCode::BAD_REQUEST),
    ] {
        assert_eq!(l.put("/api/v1/items/1/audio-language", body).await.status, want);
    }
    assert_eq!(set(999, json!("deu"), "title").await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_changed_target_tells_what_it_changes() {
    let l = Library::new(&[
        (1, 1, "jpn"),
        (1, 1, "eng"),
        (2, 1, "deu"),
        (2, 1, "deu"),
        (2, 1, "deu"),
        (3, 1, "deu"),
        (3, 1, "eng"),
    ])
    .await;
    let targets = l.get("/api/v1/targets").await;
    let id = targets.as_array().unwrap().iter().find(|t| t["name"] == "German").unwrap()["id"].as_i64().unwrap();
    let def = |audio: Value| json!({ "name": "x", "accept": [{ "audio": audio }], "quality": { "use_arr_cutoff": false }, "undetermined_audio": "fail" });
    let preview = async |audio: Value, target: Value| {
        let r = l.post("/api/v1/targets/preview", json!({ "definition": def(audio), "target_id": target })).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        r.body["change"].clone()
    };
    assert_eq!(preview(json!({ "any_of": ["deu"] }), Value::Null).await, Value::Null);
    let same = preview(json!({ "any_of": ["deu"] }), json!(id)).await;
    assert_eq!(
        (&same["items"], &same["new_findings"], &same["cleared"], &same["samples"]),
        (&json!(7), &json!(0), &json!(0), &json!([]))
    );

    let other = preview(json!({ "any_of": ["eng"] }), json!(id)).await;
    assert_eq!((&other["new_findings"], &other["cleared"]), (&json!(4), &json!(2)), "{other}");
    // Season 1 of series 2 as one search, the one episode of series 3 (half its season) as another.
    assert_eq!((&other["searches_added"], &other["searches_saved"]), (&json!(2), &json!(2)), "{other}");
    let first = &other["samples"][0];
    assert_eq!(
        (&first["before"], &first["after"], &first["kinds"]),
        (&json!("ok"), &json!("violation"), &json!(["audio"]))
    );

    let r = l
        .post("/api/v1/targets/preview", json!({ "definition": def(json!({ "any_of": ["eng"] })), "target_id": 999 }))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn saved_views_belong_to_whoever_saved_them() {
    let app = app_with_user(&[]).await;
    app.add_user("anna", PASSWORD).await;
    let (admin, anna) = (app.login().await, app.login_as("anna", PASSWORD).await);
    let view = |name: &str, query: &str| json!({ "name": name, "query": query, "sidebar": true });
    let r =
        app.send(post("/api/v1/views", view(" No German ", "status=violation&audio_lacks=deu")).cookie(&admin)).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
    let id = r.body["id"].as_i64().unwrap();
    assert_eq!(
        (&r.body["name"], &r.body["sidebar"], &r.body["dashboard"]),
        (&json!("No German"), &json!(true), &json!(false))
    );
    let again = app.send(post("/api/v1/views", view("no german", "q=x")).cookie(&admin)).await;
    assert_eq!((again.status, &again.body["error"]["code"]), (StatusCode::CONFLICT, &json!("name_taken")));

    assert_eq!(app.send(get("/api/v1/views").cookie(&anna)).await.body, json!([]));
    let path = format!("/api/v1/views/{id}");
    assert_eq!(app.send(put(&path, view("mine", "")).cookie(&anna)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(app.send(delete(&path).cookie(&anna)).await.status, StatusCode::NOT_FOUND);

    for bad in
        [view("", ""), view(&"x".repeat(41), ""), view("a", "a b"), view("a", "<x>"), view("a", &"x".repeat(1001))]
    {
        let r = app.send(post("/api/v1/views", bad.clone()).cookie(&admin)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let r = app.send(put(&path, view("Renamed", "q=y")).cookie(&admin)).await;
    assert_eq!((r.status, &r.body["query"]), (StatusCode::OK, &json!("q=y")));

    // They follow a rename of their owner, and go with the account.
    let me: i64 =
        sqlx::query_scalar("SELECT id FROM \"user\" WHERE username = 'admin'").fetch_one(&app.state.db).await.unwrap();
    let r = app.send(patch(&format!("/api/v1/users/{me}"), json!({ "username": "boss" })).cookie(&admin)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.raw);
    assert_eq!(app.send(get("/api/v1/views").cookie(&admin)).await.body[0]["name"], "Renamed");
    let r = app.send(delete(&format!("/api/v1/users/{me}")).cookie(&anna)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.raw);
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM saved_view").fetch_one(&app.state.db).await.unwrap();
    assert_eq!(left, 0);
}
