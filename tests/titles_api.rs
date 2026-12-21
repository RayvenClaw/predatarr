//! `/api/v1/titles`: listing, the user's aliases and blocks, the dry-run matcher
//! (docs/specs/language-titles.md §8).

use crate::common;

use axum::http::{Method, StatusCode};
use common::*;
use predatarr::db::titles::{self as tdb, FoundAlias};
use predatarr::settings::{InstanceSettings, TitleRewrite};
use predatarr::titles::index::MediaKind;
use predatarr::titles::library::LibraryTitle;
use serde_json::json;

fn lt(arr_id: i64, title: &str, tmdb: u64, year: i32) -> LibraryTitle {
    LibraryTitle {
        kind: MediaKind::Movie,
        arr_id,
        tvdb_id: None,
        tmdb_id: Some(tmdb),
        imdb_id: None,
        title: title.into(),
        year: Some(year),
        original_title: None,
        original_lang: None,
        season_alternates: vec![],
        alternates: vec![],
    }
}

struct Fx {
    app: TestApp,
    cookie: String,
    instance: i64,
    godfather: i64,
    matrix: i64,
}

async fn fx(titles_on: bool) -> Fx {
    let app = app_with_user(&[]).await;
    let arr = arr::radarr().await;
    let instance = arr::add_instance(&app.state, "radarr", &arr.uri()).await;
    std::mem::forget(arr);
    let cookie = app.login().await;
    let db = &app.state.db;
    tdb::replace_library(db, instance, &[lt(1, "The Godfather", 238, 1972), lt(2, "The Matrix", 603, 1999)], 1)
        .await
        .unwrap();
    let id = |t: &'static str| async move {
        sqlx::query_scalar::<_, i64>("SELECT id FROM media_title WHERE title = ?").bind(t).fetch_one(db).await.unwrap()
    };
    let (godfather, matrix) = (id("The Godfather").await, id("The Matrix").await);
    let found = [FoundAlias {
        media_id: godfather,
        title: "Der Pate".into(),
        role: "official",
        region: Some("DE".into()),
        lang: "de",
    }];
    tdb::replace_source_aliases(db, "imdb", &[godfather], &found, 1).await.unwrap();
    let settings = InstanceSettings {
        titles_enabled: titles_on,
        titles_languages: vec!["de".into(), "en".into(), "ja".into()],
        titles_rewrite: TitleRewrite::On,
        ..InstanceSettings::default()
    };
    sqlx::query("UPDATE instance SET settings_json = ?")
        .bind(serde_json::to_string(&settings).unwrap())
        .execute(db)
        .await
        .unwrap();
    app.state.titles.rebuild().await.unwrap();
    Fx { app, cookie, instance, godfather, matrix }
}

impl Fx {
    async fn get(&self, path: &str) -> Resp {
        self.app.send(get(path).cookie(&self.cookie)).await
    }

    async fn post(&self, path: &str, body: serde_json::Value) -> Resp {
        self.app.send(post(path, body).cookie(&self.cookie)).await
    }

    /// The coverage tile, which is cached.
    async fn resolved(&self) -> i64 {
        self.get("/api/v1/titles/sources").await.body["resolved"].as_i64().unwrap()
    }

    async fn matches(&self, release: &str) -> Resp {
        self.post("/api/v1/titles/match", json!({ "instance_id": self.instance, "release_title": release })).await
    }
}

#[tokio::test]
async fn every_endpoint_needs_a_login() {
    let f = fx(true).await;
    for (method, path) in [
        (Method::GET, "/api/v1/titles"),
        (Method::GET, "/api/v1/titles/1"),
        (Method::POST, "/api/v1/titles/1/aliases"),
        (Method::DELETE, "/api/v1/titles/1/aliases/1"),
        (Method::POST, "/api/v1/titles/match"),
        (Method::GET, "/api/v1/titles/sources"),
        (Method::GET, "/api/v1/titles/languages"),
        (Method::POST, "/api/v1/titles/refresh"),
        (Method::GET, "/api/v1/titles/stats"),
        (Method::GET, "/api/v1/titles/renames"),
    ] {
        let r = f.app.send(req(method.clone(), path).body("{}".into())).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{method} {path}");
    }
}

#[tokio::test]
async fn the_list_shows_what_is_resolved_and_what_is_not() {
    let f = fx(true).await;
    let all = f.get("/api/v1/titles").await;
    assert_eq!(all.status, StatusCode::OK, "{}", all.raw);
    assert_eq!(all.body["total"], 2);
    let items = all.body["items"].as_array().unwrap();
    let godfather = items.iter().find(|i| i["title"] == "The Godfather").unwrap();
    assert_eq!((godfather["status"].as_str(), godfather["best_title"].as_str()), (Some("resolved"), Some("Der Pate")));
    let matrix = items.iter().find(|i| i["title"] == "The Matrix").unwrap();
    assert_eq!(matrix["status"], "gap");

    let gaps = f.get("/api/v1/titles?status=gap").await;
    assert_eq!(gaps.body["items"].as_array().unwrap().len(), 1);
    let found = f.get("/api/v1/titles?q=pate").await;
    assert_eq!(found.body["total"], 1, "an alias is searchable");
    let none = f.get("/api/v1/titles?q=%25").await;
    assert_eq!(none.body["total"], 0, "wildcards are text");
    for bad in ["status=odd", "limit=0", "limit=201", "offset=-1", "q=%00"] {
        assert_eq!(f.get(&format!("/api/v1/titles?{bad}")).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
}

#[tokio::test]
async fn the_list_counts_only_the_titles_in_the_instances_languages() {
    let f = fx(true).await;
    let db = &f.app.state.db;
    let found = |media_id, title: &str, lang| FoundAlias {
        media_id,
        title: title.into(),
        role: "official",
        region: None,
        lang,
    };
    let found = [
        found(f.godfather, "Der Pate", "de"),
        found(f.godfather, "Il padrino", "en"),
        found(f.matrix, "マトリックス", "ja"),
    ];
    tdb::replace_source_aliases(db, "imdb", &[f.godfather, f.matrix], &found, 1).await.unwrap();
    let german =
        InstanceSettings { titles_enabled: true, titles_languages: vec!["de".into()], ..InstanceSettings::default() };
    sqlx::query("UPDATE instance SET settings_json = ?")
        .bind(serde_json::to_string(&german).unwrap())
        .execute(db)
        .await
        .unwrap();
    let item = |list: &Resp, title: &str| {
        let it = list.body["items"].as_array().unwrap().iter().find(|i| i["title"] == title).unwrap().clone();
        (it["alias_count"].as_i64().unwrap(), it["best_title"].as_str().map(str::to_owned), it["status"].clone())
    };
    let all = f.get("/api/v1/titles").await;
    assert_eq!(item(&all, "The Godfather"), (1, Some("Der Pate".into()), json!("resolved")));
    assert_eq!(item(&all, "The Matrix"), (0, None, json!("gap")), "a Japanese title is not counted");
    let gaps = f.get("/api/v1/titles?status=gap").await;
    assert_eq!((gaps.body["total"].as_i64(), item(&gaps, "The Matrix").0), (Some(1), 0));
    assert_eq!(f.get("/api/v1/titles/sources").await.body["resolved"], 1);
    let d = f.get(&format!("/api/v1/titles/{}", f.godfather)).await;
    assert_eq!(
        (d.body["alias_count"].as_i64(), d.body["aliases"].as_array().unwrap().len()),
        (Some(1), 1),
        "the dialog lists what the row counts"
    );

    sqlx::query("UPDATE instance SET settings_json = ?")
        .bind(
            serde_json::to_string(&InstanceSettings {
                titles_enabled: true,
                titles_languages: vec!["de".into(), "en".into(), "ja".into()],
                ..InstanceSettings::default()
            })
            .unwrap(),
        )
        .execute(db)
        .await
        .unwrap();
    let all = f.get("/api/v1/titles").await;
    assert_eq!(item(&all, "The Godfather").0, 2);
    assert_eq!(item(&all, "The Matrix"), (1, Some("マトリックス".into()), json!("resolved")));
}

#[tokio::test]
async fn the_list_finds_items_that_share_a_title() {
    let f = fx(true).await;
    let shared = "/api/v1/titles?status=ambiguous";
    assert_eq!(f.get(shared).await.body["total"], 0);
    let added = f.post(&format!("/api/v1/titles/{}/aliases", f.matrix), json!({ "title": "Der Pate" })).await;
    assert_eq!(added.status, StatusCode::OK, "{}", added.raw);
    f.app.state.titles.rebuild().await.unwrap();

    let both = f.get(shared).await;
    assert_eq!(both.body["total"], 2, "{}", both.raw);
    let titles: Vec<&str> = both.body["items"].as_array().unwrap().iter().filter_map(|i| i["title"].as_str()).collect();
    assert_eq!(titles, ["The Godfather", "The Matrix"]);
    // With a search, and within an instance, like the other statuses.
    assert_eq!(f.get(&format!("{shared}&q=matrix")).await.body["total"], 1);
    assert_eq!(f.get(&format!("{shared}&instance_id={}", f.instance + 1)).await.body["total"], 0);
}

#[tokio::test]
async fn an_item_lists_its_aliases_with_their_source() {
    let f = fx(true).await;
    let d = f.get(&format!("/api/v1/titles/{}", f.godfather)).await;
    assert_eq!(d.status, StatusCode::OK, "{}", d.raw);
    assert_eq!(d.body["aliases"][0]["title"], "Der Pate");
    assert_eq!(d.body["aliases"][0]["source"], "imdb");
    assert_eq!(f.get("/api/v1/titles/999999").await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_user_adds_an_alias_and_it_renames_at_once() {
    let f = fx(true).await;
    assert_eq!(f.matches("Matrix.Reloaded.Deutsch.1999.German.DL.1080p-GRP").await.body["result"], "none");
    let resolved = f.resolved().await;
    let added =
        f.post(&format!("/api/v1/titles/{}/aliases", f.matrix), json!({ "title": "Matrix Reloaded Deutsch" })).await;
    assert_eq!(added.status, StatusCode::OK, "{}", added.raw);
    assert_eq!(added.body["aliases"][0]["source"], "manual");
    // The coverage tiles are cached: a user's alias must count on the very next read.
    assert_eq!(f.resolved().await, resolved + 1);
    // So is what a status filter reads; it pages the kept answer, and still counts them all.
    let past = f.get("/api/v1/titles?status=resolved&limit=1&offset=1000").await;
    assert_eq!(past.body["items"].as_array().unwrap().len(), 0, "{}", past.raw);
    assert_eq!(past.body["total"].as_i64().unwrap(), resolved + 1, "{}", past.raw);
    let other = f.get(&format!("/api/v1/titles?status=resolved&instance_id={}", f.instance + 1)).await;
    assert_eq!(other.body["total"], 0, "{}", other.raw);
    f.app.state.titles.rebuild().await.unwrap();
    let m = f.matches("Matrix.Reloaded.Deutsch.1999.German.DL.1080p-GRP").await;
    assert_eq!(m.body["result"], "rename", "{}", m.raw);
    assert_eq!(m.body["renamed"], "The.Matrix.1999.German.DL.1080p-GRP");
    assert_eq!(m.body["item_title"], "The Matrix");
    assert_eq!(m.body["rewrite"], "on");
    // adding it twice is the same alias
    let again =
        f.post(&format!("/api/v1/titles/{}/aliases", f.matrix), json!({ "title": "matrix reloaded deutsch" })).await;
    assert_eq!(again.body["aliases"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn removing_a_fetched_alias_blocks_it_and_removing_a_manual_one_deletes_it() {
    let f = fx(true).await;
    let d = f.get(&format!("/api/v1/titles/{}", f.godfather)).await;
    let alias_id = d.body["aliases"][0]["id"].as_i64().unwrap();
    let resolved = f.resolved().await;
    let r = f
        .app
        .send(req(Method::DELETE, &format!("/api/v1/titles/{}/aliases/{alias_id}", f.godfather)).cookie(&f.cookie))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let blocked = r.body["aliases"].as_array().unwrap().iter().find(|a| a["blocked"] == true).unwrap().clone();
    assert_eq!((blocked["source"].as_str(), blocked["title"].as_str()), (Some("manual"), Some("Der Pate")));
    assert_eq!(f.resolved().await, resolved - 1, "a block counts on the next read too");
    f.app.state.titles.rebuild().await.unwrap();
    assert_eq!(f.matches("Der.Pate.1972.German.DL.1080p-GRP").await.body["result"], "none");

    // the block survives a refresh of the source
    let found =
        [FoundAlias { media_id: f.godfather, title: "Der Pate".into(), role: "official", region: None, lang: "de" }];
    tdb::replace_source_aliases(&f.app.state.db, "imdb", &[f.godfather], &found, 5).await.unwrap();
    f.app.state.titles.rebuild().await.unwrap();
    assert_eq!(f.matches("Der.Pate.1972.German.DL.1080p-GRP").await.body["result"], "none");

    // lifting the block (deleting the manual row) brings the alias back
    let r = f
        .app
        .send(
            req(Method::DELETE, &format!("/api/v1/titles/{}/aliases/{}", f.godfather, blocked["id"])).cookie(&f.cookie),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    f.app.state.titles.rebuild().await.unwrap();
    assert_eq!(f.matches("Der.Pate.1972.German.DL.1080p-GRP").await.body["result"], "rename");

    let nope = f
        .app
        .send(req(Method::DELETE, &format!("/api/v1/titles/{}/aliases/999999", f.godfather)).cookie(&f.cookie))
        .await;
    assert_eq!(nope.status, StatusCode::NOT_FOUND);
    let other = f
        .app
        .send(req(Method::DELETE, &format!("/api/v1/titles/{}/aliases/{alias_id}", f.matrix)).cookie(&f.cookie))
        .await;
    assert_eq!(other.status, StatusCode::NOT_FOUND, "an alias of another item");
}

#[tokio::test]
async fn bad_aliases_are_refused() {
    let f = fx(true).await;
    let url = format!("/api/v1/titles/{}/aliases", f.matrix);
    for bad in [
        json!({ "title": "" }),
        json!({ "title": "Die" }),
        json!({ "title": "ab" }),
        json!({ "title": "a\u{0}b" }),
        json!({ "title": "x".repeat(201) }),
        json!({ "title": "a b c d e f g h i j k l m n" }),
        json!({ "title": "ok", "extra": 1 }),
        json!({}),
    ] {
        assert_eq!(f.post(&url, bad.clone()).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    assert_eq!(
        f.post("/api/v1/titles/999999/aliases", json!({ "title": "Gültiger Titel" })).await.status,
        StatusCode::NOT_FOUND
    );
    for i in 0..64 {
        assert_eq!(f.post(&url, json!({ "title": format!("Eigener Titel {i}") })).await.status, StatusCode::OK);
    }
    assert_eq!(f.post(&url, json!({ "title": "Einer zu viel" })).await.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_matcher_explains_itself() {
    let f = fx(true).await;
    let own = f.matches("The.Godfather.1972.German.DL.1080p-GRP").await;
    assert_eq!(own.body["result"], "own");
    let year = f.matches("Der.Pate.1990.German.DL").await;
    assert_eq!((year.body["result"].as_str(), year.body["reason"].as_str()), (Some("skipped"), Some("year_mismatch")));
    let other = f
        .post(
            "/api/v1/titles/match",
            json!({ "instance_id": f.instance, "release_title": "Der.Pate.1972.German", "media_id": f.matrix }),
        )
        .await;
    assert_eq!((other.body["result"].as_str(), other.body["reason"].as_str()), (Some("skipped"), Some("other_item")));
    for bad in [
        json!({ "instance_id": f.instance, "release_title": "" }),
        json!({ "instance_id": f.instance, "release_title": "a\u{0}" }),
        json!({ "instance_id": f.instance, "release_title": "x".repeat(513) }),
    ] {
        assert_eq!(f.post("/api/v1/titles/match", bad).await.status, StatusCode::BAD_REQUEST);
    }
    assert_eq!(
        f.post("/api/v1/titles/match", json!({ "instance_id": f.instance, "release_title": "x", "media_id": 99999 }))
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn the_ai_api_runs_the_same_matcher() {
    let f = fx(true).await;
    let created = f.post("/api/v1/ai-keys", json!({ "name": "debugger" })).await;
    let key = created.body["key"].as_str().unwrap().to_owned();
    let ask = |query: String| {
        let key = key.clone();
        let app = &f.app;
        async move {
            app.send(get(&format!("/api/v1/ai/titles/match?{query}")).header("authorization", &format!("Bearer {key}")))
                .await
        }
    };
    let gui = f.matches("Der.Pate.1972.German.DL.1080p-GRP").await;
    let ai = ask(format!("instance={}&release=Der.Pate.1972.German.DL.1080p-GRP", f.instance)).await;
    assert_eq!(ai.status, StatusCode::OK, "{}", ai.raw);
    assert_eq!(ai.body["result"], "rename");
    assert_eq!(ai.body, gui.body);
    let other = ask(format!("instance={}&release=Der.Pate.1972.German&media_id={}", f.instance, f.matrix)).await;
    assert_eq!(other.body["reason"], "other_item");
    for bad in [format!("instance={}&release=", f.instance), format!("instance={}", f.instance), "release=x".into()] {
        assert_eq!(ask(bad.clone()).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
}

#[tokio::test]
async fn an_instance_with_titles_off_cannot_be_asked() {
    let f = fx(false).await;
    let r = f.matches("Der.Pate.1972.German").await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "titles_disabled"));
    let sources = f.get("/api/v1/titles/sources").await;
    assert_eq!(sources.body["items"], 2);
    assert_eq!(sources.body["indexed"], 0);
}

#[tokio::test]
async fn sources_stats_and_the_report_start_empty_and_validate_input() {
    let f = fx(true).await;
    let s = f.get("/api/v1/titles/sources").await;
    assert_eq!(
        (s.body["items"].as_i64(), s.body["resolved"].as_i64(), s.body["indexed"].as_i64()),
        (Some(2), Some(1), Some(2))
    );
    assert_eq!(s.body["sources"][0]["source"], "imdb");
    assert_eq!(s.body["sources"][0]["status"], "never");
    assert_eq!(f.get("/api/v1/titles/stats").await.body, json!([]));
    assert_eq!(f.get("/api/v1/titles/renames").await.body, json!([]));
    assert_eq!(f.get("/api/v1/titles/stats?days=0").await.status, StatusCode::BAD_REQUEST);
    assert_eq!(f.get("/api/v1/titles/stats?days=366").await.status, StatusCode::BAD_REQUEST);
    assert_eq!(f.post("/api/v1/titles/refresh", json!({ "source": "tvdb" })).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(f.post("/api/v1/titles/refresh", json!({ "source": "imdb" })).await.status, StatusCode::ACCEPTED);
}

#[tokio::test]
async fn renames_filter_and_page() {
    let f = fx(true).await;
    let db = &f.app.state.db;
    let mut ids = Vec::new();
    for (media, applied, original, renamed) in [
        (f.godfather, true, "Der.Pate.1972.German.1080p", "The.Godfather.1972.German.1080p"),
        (f.matrix, false, "Matrix.1999.German.720p", "The.Matrix.1999.German.720p"),
        (f.godfather, false, "Der_Pate.1972.GERMAN", "The.Godfather.1972.GERMAN"),
    ] {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO title_rename_log (instance_id, media_id, at, applied, original, renamed)
             VALUES (?, ?, 1, ?, ?, ?) RETURNING id",
        )
        .bind(f.instance)
        .bind(media)
        .bind(applied)
        .bind(original)
        .bind(renamed)
        .fetch_one(db)
        .await
        .unwrap();
        ids.push(id);
    }
    let got = |r: &Resp| r.body.as_array().unwrap().iter().map(|x| x["id"].as_i64().unwrap()).collect::<Vec<_>>();
    for (query, want) in [
        (String::new(), vec![ids[2], ids[1], ids[0]]),
        (format!("instance_id={}", f.instance), vec![ids[2], ids[1], ids[0]]),
        (format!("instance_id={}", f.instance + 1), vec![]),
        (format!("media_id={}", f.godfather), vec![ids[2], ids[0]]),
        ("applied=true".into(), vec![ids[0]]),
        ("applied=false".into(), vec![ids[2], ids[1]]),
        ("q=matrix".into(), vec![ids[1]]),
        // In the new name only.
        ("q=Godfather".into(), vec![ids[2], ids[0]]),
        // `_` and `%` are plain text, not wildcards.
        ("q=Der_Pate".into(), vec![ids[2]]),
        ("q=%25".into(), vec![]),
        ("limit=1".into(), vec![ids[2]]),
        (format!("before={}&limit=1", ids[2]), vec![ids[1]]),
    ] {
        let r = f.get(&format!("/api/v1/titles/renames?{query}")).await;
        assert_eq!((r.status, got(&r)), (StatusCode::OK, want), "{query}: {}", r.raw);
    }
    let r = f.get("/api/v1/titles/renames?limit=1").await;
    assert_eq!(r.body[0]["renamed"], "The.Godfather.1972.GERMAN");
    for bad in ["limit=0", "limit=501", "q=", "before=0", "media_id=-1", "applied=yes", "page=2"] {
        assert_eq!(f.get(&format!("/api/v1/titles/renames?{bad}")).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
}

#[tokio::test]
async fn a_refresh_is_audited_under_its_own_source() {
    let f = fx(true).await;
    // Nothing answers there, so the passes the endpoint starts end at once.
    f.app.state.titles.set_imdb_base("http://127.0.0.1:1");
    f.app.state.titles.set_wikidata("http://127.0.0.1:1", std::time::Duration::ZERO);
    for source in ["wikidata", "imdb"] {
        assert_eq!(f.post("/api/v1/titles/refresh", json!({ "source": source })).await.status, StatusCode::ACCEPTED);
        let audit = f.get("/api/v1/audit").await;
        let newest = audit.body.as_array().unwrap().iter().find(|e| e["action"] == "titles_refresh").unwrap();
        assert_eq!(newest["detail"], json!({ "source": source }));
    }
}

#[tokio::test]
async fn the_languages_titles_can_be_kept_in_are_listed_by_name() {
    let f = fx(true).await;
    let r = f.get("/api/v1/titles/languages").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let list = r.body.as_array().unwrap();
    assert_eq!(list.len(), predatarr::titles::lang::LANGUAGES.len());
    assert!(list.contains(&json!({ "code": "fr", "name": "French" })));
    let names: Vec<&str> = list.iter().map(|l| l["name"].as_str().unwrap()).collect();
    assert!(names.is_sorted(), "{names:?}");
}

#[tokio::test]
async fn a_blocked_title_no_longer_finds_its_item() {
    let f = fx(true).await;
    assert_eq!(f.get("/api/v1/titles?q=Pate").await.body["total"], 1);
    let d = f.get(&format!("/api/v1/titles/{}", f.godfather)).await;
    let alias_id = d.body["aliases"][0]["id"].as_i64().unwrap();
    let r = f
        .app
        .send(req(Method::DELETE, &format!("/api/v1/titles/{}/aliases/{alias_id}", f.godfather)).cookie(&f.cookie))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    // The source's own row stays unblocked; the user's block row covers it.
    let found = f.get("/api/v1/titles?q=Pate").await;
    assert_eq!(found.body["total"], 0, "{}", found.raw);
}

#[tokio::test]
async fn blocking_a_title_the_user_already_has_needs_no_room() {
    let f = fx(true).await;
    let url = format!("/api/v1/titles/{}/aliases", f.godfather);
    assert_eq!(f.post(&url, json!({ "title": "Der Pate" })).await.status, StatusCode::OK);
    for i in 0..63 {
        assert_eq!(f.post(&url, json!({ "title": format!("Eigener Titel {i}") })).await.status, StatusCode::OK);
    }
    let d = f.get(&format!("/api/v1/titles/{}", f.godfather)).await;
    let fetched = d.body["aliases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["source"] != "manual" && a["title"] == "Der Pate")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    // Blocking it only marks the user's own row: no row is added.
    let r = f
        .app
        .send(req(Method::DELETE, &format!("/api/v1/titles/{}/aliases/{fetched}", f.godfather)).cookie(&f.cookie))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let own =
        r.body["aliases"].as_array().unwrap().iter().find(|a| a["source"] == "manual" && a["title"] == "Der Pate");
    assert_eq!(own.unwrap()["blocked"], true, "{}", r.raw);
}
