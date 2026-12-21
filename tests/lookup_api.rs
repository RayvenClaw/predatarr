//! The `/api/v1/lookup` API (docs/specs/add-titles.md): a title found by name through the
//! connected Radarr and Sonarr, added to one of them, searched, and its poster fetched only from
//! the two fixed image hosts.

use crate::common;

use axum::http::{Method, StatusCode};
use common::arr::ARR_KEY;
use common::discover as d;
use common::*;
use serde_json::{Value, json};

struct Ctx {
    app: TestApp,
    cookie: String,
    radarr: d::SharedRadarr,
    sonarr: d::SharedSonarr,
    radarr_id: i64,
    sonarr_id: i64,
    _servers: (wiremock::MockServer, wiremock::MockServer),
}

impl Ctx {
    async fn new() -> Self {
        let app = app_with_user(&[]).await;
        let cookie = app.login().await;
        let (rad_server, radarr) = d::radarr().await;
        let (son_server, sonarr) = d::sonarr().await;
        let radarr_id = arr::add_instance(&app.state, "radarr", &rad_server.uri()).await;
        let sonarr_id = arr::add_instance(&app.state, "sonarr", &son_server.uri()).await;
        {
            let mut r = radarr.lock().unwrap();
            r.known.insert(603, "The Matrix".into());
            r.known.insert(604, "The Matrix Reloaded".into());
            r.posters.insert(603, "Matrix.jpg".into());
        }
        sonarr.lock().unwrap().known.insert(81189, ("Matrix: The Series".into(), vec![0, 1, 2]));
        Self { app, cookie, radarr, sonarr, radarr_id, sonarr_id, _servers: (rad_server, son_server) }
    }

    async fn get(&self, path: &str) -> Resp {
        let r = self.app.send(get(path).cookie(&self.cookie)).await;
        assert!(!r.raw.contains(ARR_KEY), "an *arr API key leaked from {path}");
        r
    }

    async fn post(&self, path: &str, body: Value) -> Resp {
        let r = self.app.send(req(Method::POST, path).body(body.to_string()).cookie(&self.cookie)).await;
        assert!(!r.raw.contains(ARR_KEY), "an *arr API key leaked from {path}");
        r
    }

    /// The spec allows one lookup a second.
    async fn lookup(&self, query: &str) -> Resp {
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        self.get(&format!("/api/v1/lookup?{query}")).await
    }

    async fn give_library_row(&self, instance: i64, kind: &str, arr_id: i64) {
        sqlx::query(
            "INSERT INTO library_title (instance_id, kind, arr_id, title, sort_title, monitored, detail_json, synced_at)
             VALUES (?, ?, ?, 'x', 'x', 1, '{}', 1)",
        )
        .bind(instance)
        .bind(kind)
        .bind(arr_id)
        .execute(&self.app.state.db)
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn a_search_finds_films_and_series_with_posters_and_what_each_instance_has() {
    let c = Ctx::new().await;
    let mut have = d::movie(77, 603, true);
    have["title"] = json!("The Matrix");
    c.radarr.lock().unwrap().movies.push(have);
    let r = c.lookup("term=matrix").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["asked"], 2);
    let results = r.body["results"].as_array().unwrap();
    assert_eq!(results.len(), 3, "{}", r.raw);
    let matrix = results.iter().find(|t| t["tmdb_id"] == 603).unwrap();
    assert_eq!(matrix["kind"], "movie");
    // A film Radarr has: its id there, and the poster cut to the cached size.
    assert_eq!(matrix["instances"][0]["arr_id"], 77);
    let reloaded = results.iter().find(|t| t["tmdb_id"] == 604).unwrap();
    assert_eq!(reloaded["instances"][0]["arr_id"], Value::Null);
    assert_eq!(reloaded["instances"][0]["instance_id"], c.radarr_id);
    let series = results.iter().find(|t| t["kind"] == "series").unwrap();
    assert_eq!((series["tvdb_id"].as_i64(), series["seasons"].as_i64()), (Some(81189), Some(2)));
    assert_eq!(series["instances"][0]["instance_id"], c.sonarr_id);
}

#[tokio::test]
async fn the_kind_narrows_the_search_and_bad_input_is_refused() {
    let c = Ctx::new().await;
    let only_series = c.lookup("term=matrix&kind=series").await;
    assert_eq!(only_series.body["asked"], 1);
    assert_eq!(only_series.body["results"].as_array().unwrap().len(), 1);
    let only_movies = c.lookup("term=matrix&kind=movie").await;
    assert!(only_movies.body["results"].as_array().unwrap().iter().all(|t| t["kind"] == "movie"));
    for bad in ["term=a", "term=a%0Ab", "term=matrix&kind=anime", "term=matrix&x=1", ""] {
        let r = c.lookup(bad).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
    let long = c.lookup(&format!("term={}", "x".repeat(201))).await;
    assert_eq!(long.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn searches_are_paced_and_need_a_session() {
    let c = Ctx::new().await;
    assert_eq!(c.lookup("term=matrix").await.status, StatusCode::OK);
    let again = c.get("/api/v1/lookup?term=matrix").await;
    assert_eq!(again.status, StatusCode::TOO_MANY_REQUESTS, "{}", again.raw);
    let anon = c.app.send(get("/api/v1/lookup?term=matrix")).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
    let anon_cover =
        c.app.send(get("/api/v1/lookup/cover?u=https%3A%2F%2Fimage.tmdb.org%2Ft%2Fp%2Foriginal%2Fa.jpg")).await;
    assert_eq!(anon_cover.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_instance_that_fails_is_named_and_the_others_still_answer() {
    let c = Ctx::new().await;
    // Radarr's API key is wrong from now on.
    sqlx::query("UPDATE instance SET base_url = 'http://127.0.0.1:9' WHERE id = ?")
        .bind(c.radarr_id)
        .execute(&c.app.state.db)
        .await
        .unwrap();
    let r = c.lookup("term=matrix").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["problems"].as_array().unwrap().len(), 1);
    assert_eq!(r.body["problems"][0]["instance_id"], c.radarr_id);
    assert_eq!(r.body["results"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn the_cover_route_fetches_nothing_outside_the_two_poster_hosts() {
    let c = Ctx::new().await;
    for bad in [
        "http%3A%2F%2Fimage.tmdb.org%2Ft%2Fp%2Foriginal%2Fa.jpg",
        "https%3A%2F%2Fexample.com%2Fa.jpg",
        "https%3A%2F%2Fimage.tmdb.org.evil.example%2Ft%2Fp%2Foriginal%2Fa.jpg",
        "https%3A%2F%2F169.254.169.254%2Fa.jpg",
        "https%3A%2F%2Fimage.tmdb.org%3A8443%2Ft%2Fp%2Foriginal%2Fa.jpg",
        "https%3A%2F%2Fartworks.thetvdb.com%2Fbanners%2F..%2Fa.jpg",
        "https%3A%2F%2Fartworks.thetvdb.com%2Fbanners%2Fa.jpg%3Fx%3D1",
        "%2FMediaCover%2F1%2Fposter.jpg",
    ] {
        let r = c.get(&format!("/api/v1/lookup/cover?u={bad}")).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
    let long = c.get(&format!("/api/v1/lookup/cover?u={}", "a".repeat(400))).await;
    assert_eq!(long.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_film_is_added_with_the_chosen_folder_profile_and_search() {
    let c = Ctx::new().await;
    let body = json!({
        "instance_id": c.radarr_id, "tmdb_id": 603, "root_folder": "/movies/anime",
        "quality_profile_id": 4, "tags": ["from-predatarr"], "minimum_availability": "inCinemas",
        "search_on_add": true,
    });
    let r = c.post("/api/v1/lookup/add", body.clone()).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["added"], true);
    let posts = c.radarr.lock().unwrap().posts.clone();
    assert_eq!(posts.len(), 1);
    let sent = &posts[0];
    assert_eq!(sent["tmdbId"], 603);
    assert_eq!(sent["rootFolderPath"], "/movies/anime");
    assert_eq!(sent["qualityProfileId"], 4);
    assert_eq!(sent["minimumAvailability"], "inCinemas");
    assert_eq!(sent["addOptions"]["searchForMovie"], true);
    assert_eq!(sent["tags"].as_array().unwrap().len(), 1);
    assert!(c.app.audit_actions().await.contains(&"title.add".to_owned()));
    // The same again adds nothing: the instance has it.
    let again = c.post("/api/v1/lookup/add", body).await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.raw);
    assert_eq!((again.body["added"].as_bool(), again.body["arr_id"] == r.body["arr_id"]), (Some(false), true));
    assert_eq!(c.radarr.lock().unwrap().posts.len(), 1);
}

#[tokio::test]
async fn a_series_is_added_with_its_monitor_type_and_folders() {
    let c = Ctx::new().await;
    let r = c
        .post(
            "/api/v1/lookup/add",
            json!({
                "instance_id": c.sonarr_id, "tvdb_id": 81189, "root_folder": "/tv", "quality_profile_id": 1,
                "monitor": "firstSeason", "series_type": "anime", "season_folder": false, "search_on_add": false,
            }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let sent = c.sonarr.lock().unwrap().posts[0].clone();
    assert_eq!(sent["tvdbId"], 81189);
    assert_eq!(sent["seriesType"], "anime");
    assert_eq!(sent["seasonFolder"], false);
    assert_eq!(sent["addOptions"]["monitor"], "firstSeason");
    assert_eq!(sent["addOptions"]["searchForMissingEpisodes"], false);
}

#[tokio::test]
async fn an_add_that_does_not_fit_is_refused_before_anything_is_sent() {
    let c = Ctx::new().await;
    let base =
        json!({ "instance_id": c.radarr_id, "tmdb_id": 603, "root_folder": "/movies/anime", "quality_profile_id": 4 });
    let with = |k: &str, v: Value| {
        let mut b = base.clone();
        b[k] = v;
        b
    };
    for (what, body) in [
        ("a folder the instance lacks", with("root_folder", json!("/elsewhere"))),
        ("a profile the instance lacks", with("quality_profile_id", json!(99))),
        ("no folder", with("root_folder", json!(""))),
        ("a bad tag", with("tags", json!(["No Spaces"]))),
        ("too many tags", with("tags", json!(["a", "b", "c", "d", "e", "f"]))),
        ("no id", with("tmdb_id", Value::Null)),
        ("an unknown field", with("path", json!("/x"))),
    ] {
        let r = c.post("/api/v1/lookup/add", body).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{what}: {}", r.raw);
    }
    let missing = c.post("/api/v1/lookup/add", with("tmdb_id", json!(999_999))).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "{}", missing.raw);
    let nobody = c.post("/api/v1/lookup/add", with("instance_id", json!(999))).await;
    assert_eq!(nobody.status, StatusCode::NOT_FOUND);
    assert!(c.radarr.lock().unwrap().posts.is_empty());
}

#[tokio::test]
async fn a_search_starts_only_for_a_title_the_library_holds() {
    let c = Ctx::new().await;
    let unknown = c.post("/api/v1/lookup/search", json!({ "instance_id": c.radarr_id, "arr_id": 77 })).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND, "{}", unknown.raw);
    assert!(c.radarr.lock().unwrap().commands.is_empty());

    c.give_library_row(c.radarr_id, "movie", 77).await;
    let r = c.post("/api/v1/lookup/search", json!({ "instance_id": c.radarr_id, "arr_id": 77 })).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.raw);
    assert_eq!(c.radarr.lock().unwrap().commands, vec![json!({ "name": "MoviesSearch", "movieIds": [77] })]);

    c.give_library_row(c.sonarr_id, "series", 5).await;
    let s = c.post("/api/v1/lookup/search", json!({ "instance_id": c.sonarr_id, "arr_id": 5 })).await;
    assert_eq!(s.status, StatusCode::NO_CONTENT, "{}", s.raw);
    assert_eq!(c.sonarr.lock().unwrap().commands, vec![json!({ "name": "SeriesSearch", "seriesId": 5 })]);
    assert!(c.app.audit_actions().await.contains(&"title.search".to_owned()));
    let bad = c.post("/api/v1/lookup/search", json!({ "instance_id": c.radarr_id, "arr_id": 0 })).await;
    assert_eq!(bad.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_read_only_key_cannot_add_or_search() {
    let c = Ctx::new().await;
    let made = c.post("/api/v1/api-keys", json!({ "name": "reader", "scope": "read" })).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.raw);
    let key = made.body["key"].as_str().unwrap().to_owned();
    let add = c
        .app
        .send(
            req(Method::POST, "/api/v1/lookup/add")
                .header("x-api-key", &key)
                .body(json!({ "instance_id": c.radarr_id, "tmdb_id": 603, "root_folder": "/movies/anime", "quality_profile_id": 4 }).to_string()),
        )
        .await;
    assert_eq!(add.status, StatusCode::FORBIDDEN, "{}", add.raw);
    assert!(c.radarr.lock().unwrap().posts.is_empty());
}
