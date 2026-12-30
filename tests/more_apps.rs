//! Lidarr, Readarr, Chaptarr and Whisparr (docs/specs/more-apps.md): synced, judged and hunted
//! against mocks that answer as the apps do.

use crate::common;

use std::collections::{BTreeMap, VecDeque};

use common::arr;
use predatarr::arr::ArrKind;
use predatarr::db::library as lib;
use predatarr::hunt::cycle::Planned;
use predatarr::settings::InstanceSettings;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const MIGRATION: &str = include_str!("../migrations/0147_more_apps.sql");

/// The migration edits the definition of a table that others refer to: they keep their rows, the
/// CHECK takes the new kinds and nothing else, and the file stays sound for a new connection.
#[tokio::test]
async fn the_migration_only_widens_the_kinds() {
    let dir = predatarr::testutil::tempdir().unwrap();
    let db = predatarr::db::open(dir.path()).await.unwrap();
    // Back to the definition before it.
    let kinds = "'radarr', 'sonarr', 'lidarr', 'readarr', 'chaptarr', 'whisparr', 'whisparr_v3'";
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "PRAGMA writable_schema = ON;
         UPDATE sqlite_schema SET sql = replace(sql, \"{kinds}\", \"'radarr', 'sonarr'\") WHERE name = 'instance';
         CREATE TABLE t (x INTEGER); DROP TABLE t;
         PRAGMA writable_schema = RESET;"
    )))
    .execute(&db)
    .await
    .unwrap();
    db.close().await;

    let db = predatarr::db::open(dir.path()).await.unwrap();
    let insert = |kind: &'static str| {
        sqlx::query(
            "INSERT INTO instance (kind, name, base_url, api_key_enc, settings_json, created_at, updated_at)
             VALUES (?1, ?1, 'http://x', x'00', '{}', 1, 1)",
        )
        .bind(kind)
        .execute(&db)
    };
    insert("sonarr").await.unwrap();
    assert!(insert("lidarr").await.is_err(), "as it was before");
    sqlx::raw_sql(
        "INSERT INTO item (instance_id, kind, arr_id, series_arr_id, title, sort_title, monitored, available, synced_at)
         VALUES (1, 'episode', 100, 7, 'Show', 'show', 1, 1, 1)",
    )
    .execute(&db)
    .await
    .unwrap();

    let mut tx = db.begin().await.unwrap();
    sqlx::raw_sql(MIGRATION).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    for k in ArrKind::ALL.into_iter().filter(|k| *k != ArrKind::Sonarr) {
        insert(k.as_str()).await.unwrap_or_else(|e| panic!("{}: {e}", k.as_str()));
    }
    assert!(insert("prowlarr").await.is_err(), "the CHECK is still there");
    db.close().await;

    let db = predatarr::db::open(dir.path()).await.unwrap();
    let check: String = sqlx::query_scalar("PRAGMA integrity_check").fetch_one(&db).await.unwrap();
    assert_eq!(check, "ok");
    assert_eq!(lib::item_count(&db, 1).await.unwrap(), 1, "what refers to an instance is kept");
    let gone = sqlx::query("DELETE FROM instance WHERE id = 1").execute(&db).await.unwrap();
    assert_eq!(gone.rows_affected(), 1);
    let items: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM item").fetch_one(&db).await.unwrap();
    assert_eq!(items, 0, "and still goes with it");
}

/// Answers `GET /api/<v><p>` with `body`.
async fn get(server: &MockServer, p: &str, query: Option<(&str, &str)>, body: Value) {
    let mock = Mock::given(method("GET")).and(path(p));
    let mock = match query {
        Some((k, v)) => mock.and(query_param(k, v)),
        None => mock,
    };
    mock.respond_with(ResponseTemplate::new(200).set_body_json(body)).mount(server).await;
}

fn profile(id: i64, name: &str) -> Value {
    json!({
        "id": id, "name": name, "upgradeAllowed": true, "cutoff": 7,
        "items": [{ "quality": { "id": 7, "name": "Best" }, "items": [], "allowed": true }],
        "minFormatScore": 0, "cutoffFormatScore": 0, "formatItems": []
    })
}

/// What every app answers beside its library.
async fn app(api: &str, name: &str, version: &str) -> MockServer {
    let server = MockServer::start().await;
    let at = |p: &str| format!("/api/{api}/{p}");
    get(&server, &at("system/status"), None, json!({ "appName": name, "version": version })).await;
    get(&server, &at("qualityprofile"), None, json!([profile(1, "Any"), profile(4, "E-Book"), profile(5, "Spoken")]))
        .await;
    get(&server, &at("language"), None, json!([{ "id": 1, "name": "English" }])).await;
    get(&server, &at("customformat"), None, json!([])).await;
    get(&server, &at("tag"), None, json!([{ "id": 1, "label": "kept" }, { "id": 2, "label": "skip" }])).await;
    get(&server, &at("config/mediamanagement"), None, json!({ "id": 1 })).await;
    get(&server, &at("queue/status"), None, json!({ "totalCount": 0 })).await;
    get(&server, &at("history/since"), None, json!([])).await;
    get(&server, &at("command"), None, json!([])).await;
    let command = json!({ "id": 1, "name": "x", "status": "started" });
    Mock::given(method("POST"))
        .and(path(at("command")))
        .respond_with(ResponseTemplate::new(201).set_body_json(command.clone()))
        .mount(&server)
        .await;
    get(&server, &at("command/1"), None, command).await;
    server
}

struct Run {
    app: common::TestApp,
    server: MockServer,
    id: i64,
}

impl Run {
    async fn new(kind: &str, server: MockServer) -> Self {
        let app = common::app_with_user(&[]).await;
        let id = arr::add_instance(&app.state, kind, &server.uri()).await;
        let run = Self { app, server, id };
        let report = run.app.state.hunt.sync_now(&run.instance().await).await.unwrap();
        assert_eq!(report.skipped, 0, "every record was read");
        run
    }

    async fn instance(&self) -> lib::InstanceRow {
        lib::get_instance(&self.app.state.db, self.id).await.unwrap().unwrap()
    }

    /// Status and kinds of each finding, by the app's id of the item.
    async fn findings(&self) -> BTreeMap<i64, (String, i64)> {
        sqlx::query_as::<_, (i64, String, i64)>(
            "SELECT i.arr_id, f.status, f.kinds FROM item i JOIN finding f ON f.item_id = i.id WHERE i.instance_id = ?",
        )
        .bind(self.id)
        .fetch_all(&self.app.state.db)
        .await
        .unwrap()
        .into_iter()
        .map(|(id, status, kinds)| (id, (status, kinds)))
        .collect()
    }

    /// The bodies one due cycle posts to the app's command endpoint.
    async fn cycle(&self) -> Vec<Value> {
        let inst = self.instance().await;
        let settings = InstanceSettings::from_db(&inst.settings_json);
        let mut plan: VecDeque<Planned> = VecDeque::new();
        Box::pin(self.app.state.hunt.tick(&inst, &settings, &mut plan, true)).await.unwrap();
        let sent = self.server.received_requests().await.unwrap();
        sent.iter().filter(|r| r.method.as_str() == "POST").map(|r| serde_json::from_slice(&r.body).unwrap()).collect()
    }
}

fn sorted(v: &Value) -> Vec<i64> {
    let mut ids: Vec<i64> = v.as_array().unwrap().iter().map(|x| x.as_i64().unwrap()).collect();
    ids.sort_unstable();
    ids
}

fn finding(status: &str, kinds: u8) -> (String, i64) {
    (status.to_owned(), i64::from(kinds))
}

use predatarr::rules::kinds::{MISSING, QUALITY};

#[tokio::test]
async fn lidarr_albums_are_judged_and_searched() {
    let s = app("v1", "Lidarr", "2.9.6.4552").await;
    let artist = json!({
        "id": 3, "artistName": "Ada Quill", "sortName": "quill, ada", "foreignArtistId": "11111111-2222-3333-4444-555555555555",
        "path": "/music/Ada Quill", "monitored": true, "qualityProfileId": 1, "tags": [],
        "statistics": { "albumCount": 5, "trackFileCount": 23, "sizeOnDisk": 1 }
    });
    get(&s, "/api/v1/artist", None, json!([artist])).await;
    let album = |id: i64, title: &str, date: &str, monitored: bool, have: i64, total: i64| {
        json!({
            "id": id, "artistId": 3, "title": title, "monitored": monitored, "releaseDate": date,
            "statistics": { "trackFileCount": have, "trackCount": have, "totalTrackCount": total }
        })
    };
    let albums = json!([
        album(1, "Whole", "2015-01-01T00:00:00Z", true, 2, 2),
        album(2, "Below The Cutoff", "2016-01-01T00:00:00Z", true, 2, 2),
        album(3, "Half", "2017-01-01T00:00:00Z", true, 1, 2),
        album(4, "Missing", "2018-01-01T00:00:00Z", true, 0, 9),
        album(5, "Unmonitored", "2019-01-01T00:00:00Z", false, 0, 9),
        album(6, "Not Out Yet", "2999-01-01T00:00:00Z", true, 0, 9),
    ]);
    get(&s, "/api/v1/album", Some(("artistId", "3")), albums).await;
    let file = |id: i64, album: i64, unmet: bool| {
        json!({
            "id": id, "artistId": 3, "albumId": album, "path": format!("/music/Ada Quill/A{album}/{id}.flac"), "size": 1000,
            "quality": { "quality": { "id": 7, "name": "FLAC" }, "revision": { "version": 1 } },
            "qualityCutoffNotMet": unmet, "customFormatScore": 0
        })
    };
    let files = json!([file(1, 1, false), file(2, 1, false), file(3, 2, false), file(4, 2, true), file(5, 3, false)]);
    get(&s, "/api/v1/trackfile", Some(("artistId", "3")), files).await;

    let run = Run::new("lidarr", s).await;
    let f = run.findings().await;
    assert_eq!(f[&1], finding("ok", 0), "the German audio of the target does not hold for music");
    assert_eq!(f[&2], finding("violation", QUALITY), "one track below the cutoff");
    assert_eq!(f[&3], finding("missing", MISSING), "an album counts once it is whole");
    assert_eq!(f[&4], finding("missing", MISSING));
    assert_eq!(f[&5].0, "excluded");
    assert_eq!(f[&6].0, "excluded");

    // The whole artist by hand: one search for each album that needs one. Nothing by seasons here.
    let cookie = run.app.login().await;
    let hunt = |season: Value| {
        let body = json!({ "instance_id": run.id, "series_arr_id": 3, "season": season, "dry_run": true });
        run.app.send(common::post("/api/v1/items/group-hunt", body).cookie(&cookie))
    };
    let all = hunt(Value::Null).await;
    assert_eq!((&all.body["items"], &all.body["searches"]), (&json!(3), &json!(3)), "{}", all.raw);
    let shelf = run.app.send(common::get("/api/v1/library").cookie(&cookie)).await;
    let url = format!("/api/v1/library/{}", shelf.body["items"][0]["id"]);
    let title = run.app.send(common::get(&url).cookie(&cookie)).await;
    let link = title.body["arr_url"].as_str().unwrap();
    assert!(link.ends_with("/artist/11111111-2222-3333-4444-555555555555"), "{link}");
    // What works by languages or release names is for Radarr and Sonarr.
    for path in ["formats", "delay"] {
        let url = format!("/api/v1/instances/{}/{path}/apply", run.id);
        let r = run.app.send(common::post(&url, json!({ "plan_hash": "x" })).cookie(&cookie)).await;
        assert_eq!(r.body["error"]["code"], "not_applicable", "{path}: {}", r.raw);
    }

    let posts = run.cycle().await;
    let searched: Vec<i64> = {
        let mut all: Vec<i64> = posts.iter().flat_map(|p| sorted(&p["albumIds"])).collect();
        all.sort_unstable();
        all
    };
    assert!(posts.iter().all(|p| p["name"] == "AlbumSearch"), "{posts:?}");
    assert_eq!(searched, [2, 3, 4]);
}

#[tokio::test]
async fn chaptarr_books_of_both_formats_follow_their_own_profile() {
    let s = app("v1", "Chaptarr", "0.8.9.1").await;
    let author = json!({
        "id": 2, "authorName": "Ida Quill", "sortName": "quill, ida", "path": "/books/Ida Quill", "monitored": true,
        "qualityProfileId": null, "ebookQualityProfileId": 4, "audiobookQualityProfileId": 5, "tags": null
    });
    get(&s, "/api/v1/author", None, json!([author])).await;
    let book = |id: i64, media: &str, files: i64| {
        json!({
            "id": id, "authorId": 2, "title": "The Long Way", "mediaType": media, "monitored": true,
            "releaseDate": "2012-01-01T00:00:00Z", "statistics": { "bookFileCount": files }
        })
    };
    get(&s, "/api/v1/book", Some(("authorId", "2")), json!([book(10, "ebook", 1), book(11, "audiobook", 0)])).await;
    let file = json!([{
        "id": 1, "authorId": 2, "bookId": 10, "path": "/books/Ida Quill/The Long Way.epub", "size": 1000,
        "quality": { "quality": { "id": 3, "name": "EPUB" }, "revision": { "version": 1 } },
        "qualityCutoffNotMet": false
    }]);
    get(&s, "/api/v1/bookfile", Some(("authorId", "2")), file).await;

    let run = Run::new("chaptarr", s).await;
    let f = run.findings().await;
    assert_eq!((f[&10].clone(), f[&11].clone()), (finding("ok", 0), finding("missing", MISSING)));
    let profiles: Vec<(i64, i64)> = sqlx::query_as("SELECT arr_id, quality_profile_id FROM item ORDER BY arr_id")
        .fetch_all(&run.app.state.db)
        .await
        .unwrap();
    assert_eq!(profiles, [(10, 4), (11, 5)]);
    let posts = run.cycle().await;
    assert_eq!(posts.len(), 1, "{posts:?}");
    assert_eq!((posts[0]["name"].as_str(), sorted(&posts[0]["bookIds"])), (Some("BookSearch"), vec![11]));
}

#[tokio::test]
async fn whisparr_3_is_read_like_radarr() {
    let s = app("v3", "Whisparr", "3.0.0.1").await;
    let movie = json!({
        "id": 6, "title": "Quiet Garden", "sortTitle": "quiet garden", "year": 2020, "path": "/w/Quiet Garden",
        "monitored": true, "isAvailable": true, "hasFile": false, "qualityProfileId": 1, "tags": [],
        "releaseDate": "2020-01-01", "status": "released"
    });
    get(&s, "/api/v3/movie", None, json!([movie])).await;
    let run = Run::new("whisparr_v3", s).await;
    assert_eq!(run.findings().await[&6], finding("missing", MISSING));
    let posts = run.cycle().await;
    assert_eq!((posts[0]["name"].as_str(), sorted(&posts[0]["movieIds"])), (Some("MoviesSearch"), vec![6]));
}

#[tokio::test]
async fn whisparr_2_scenes_have_a_year_and_no_number() {
    let s = app("v3", "Whisparr", "2.0.0.548").await;
    let site = json!({
        "id": 8, "title": "Garden Studio", "sortTitle": "garden studio", "path": "/w/Garden Studio", "monitored": true,
        "qualityProfileId": 1, "tags": [], "seasons": [{ "seasonNumber": 2021, "monitored": true }]
    });
    get(&s, "/api/v3/series", None, json!([site])).await;
    let scene = |id: i64, title: &str| {
        json!({
            "id": id, "seriesId": 8, "seasonNumber": 2021, "title": title, "releaseDate": "2021-05-04",
            "monitored": true, "hasFile": false, "episodeFileId": 0
        })
    };
    get(&s, "/api/v3/episode", Some(("seriesId", "8")), json!([scene(1, "Roses"), scene(2, "Tulips")])).await;
    get(&s, "/api/v3/episodefile", Some(("seriesId", "8")), json!([])).await;
    let run = Run::new("whisparr", s).await;
    let f = run.findings().await;
    assert_eq!((f[&1].clone(), f[&2].clone()), (finding("missing", MISSING), finding("missing", MISSING)));
    let numbers: Vec<(Option<i64>, Option<i64>)> =
        sqlx::query_as("SELECT season, episode FROM item ORDER BY arr_id").fetch_all(&run.app.state.db).await.unwrap();
    assert_eq!(numbers, [(Some(2021), None), (Some(2021), None)]);
    let posts = run.cycle().await;
    let search = (posts[0]["name"].as_str(), posts[0]["seriesId"].as_i64(), posts[0]["seasonNumber"].as_i64());
    assert_eq!(search, (Some("SeasonSearch"), Some(8), Some(2021)), "a year that is missing is one search");
}

/// An app added under another type is refused with the name of what it is.
#[tokio::test]
async fn an_app_added_as_another_is_refused() {
    for (kind, api, name, version, says) in [
        ("lidarr", "v1", "Readarr", "0.4.18", "Readarr, not Lidarr"),
        ("whisparr", "v3", "Whisparr", "3.0.0.1", "Whisparr 3.0.0.1"),
        ("whisparr_v3", "v3", "Whisparr", "2.0.0.548", "Whisparr 2.0.0.548"),
        ("chaptarr", "v1", "Lidarr", "2.0.0", "Lidarr, not Chaptarr"),
        ("sonarr", "v1", "Lidarr", "2.0.0", "Lidarr, not Sonarr"),
        ("readarr", "v3", "Radarr", "5.0.0", "Radarr, not Readarr"),
    ] {
        let server = app(api, name, version).await;
        let test = common::app_with_user(&[]).await;
        let id = arr::add_instance(&test.state, kind, &server.uri()).await;
        let inst = lib::get_instance(&test.state.db, id).await.unwrap().unwrap();
        let e = test.state.hunt.sync_now(&inst).await.unwrap_err().to_string();
        assert!(e.contains(says), "{kind}: {e}");
    }
}
