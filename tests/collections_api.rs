//! `GET /collections` (docs/specs/film-series.md): what is missing from the film series in the library,
//! with Radarr's collections as Radarr 6.4.4 answers them.

use crate::common;

use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn film(tmdb: i64, title: &str, year: i64, status: &str) -> Value {
    json!({ "tmdbId": tmdb, "title": title, "year": year, "status": status, "overview": "Long.", "runtime": 120,
            "images": [{ "coverType": "poster", "remoteUrl": format!("https://image.tmdb.org/t/p/original/p{tmdb}.jpg") }],
            "folder": title, "isExisting": false, "isExcluded": false })
}

fn collection(tmdb: i64, title: &str, films: &[Value]) -> Value {
    json!({ "id": tmdb, "tmdbId": tmdb, "title": title, "monitored": false, "rootFolderPath": "/movies",
            "qualityProfileId": 4, "searchOnAdd": false, "minimumAvailability": "released", "missingMovies": 1,
            "tags": [], "movies": films })
}

/// The trilogy with one more to come and one Radarr excludes, a series that is complete, and one no
/// part of is in the library.
fn answer() -> Value {
    let mut spin_off = film(105, "Spin-off", 2004, "released");
    spin_off["isExcluded"] = json!(true);
    json!([
        collection(1, "Trilogy", &[
            film(103, "Part Three", 2003, "released"),
            film(101, "Part One", 1999, "released"),
            film(102, "Part Two", 2001, "released"),
            film(104, "Part Four", 0, "announced"),
            spin_off,
        ]),
        collection(2, "Complete", &[film(201, "Only One", 1990, "released")]),
        collection(3, "Foreign", &[film(301, "Elsewhere", 1990, "released"), film(302, "Elsewhere 2", 1991, "released")]),
        collection(4, "Alpha pair", &[
            film(401, "Alpha", 1990, "released"), film(402, "Beta", 1991, "released"), film(403, "Gamma", 1992, "inCinemas"),
        ]),
        { "title": "No id" },
    ])
}

struct Films {
    app: TestApp,
    cookie: String,
}

impl Films {
    async fn new() -> Self {
        let app = app_with_user(&[]).await;
        let cookie = app.login().await;
        Self { app, cookie }
    }

    async fn radarr(&self, answer: ResponseTemplate, times: std::ops::RangeInclusive<u64>) -> (i64, MockServer) {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v3/collection"))
            .respond_with(answer)
            .expect(times)
            .mount(&server)
            .await;
        let id = arr::add_instance(&self.app.state, "radarr", &server.uri()).await;
        // The helper names every Radarr alike, and names are unique.
        sqlx::query("UPDATE instance SET name = 'Radarr ' || id WHERE id = ?")
            .bind(id)
            .execute(&self.app.state.db)
            .await
            .unwrap();
        (id, server)
    }

    /// A film in an instance's library.
    async fn own(&self, instance: i64, tmdb: i64, has_file: bool, tags: &str) {
        let db = &self.app.state.db;
        sqlx::query(
            "INSERT INTO item (instance_id, kind, arr_id, title, sort_title, monitored, available, tmdb_id, tags_json, synced_at)
             VALUES (?1, 'movie', ?2, 'x', 'x', 1, 1, ?2, ?3, 1)",
        )
        .bind(instance)
        .bind(tmdb)
        .bind(tags)
        .execute(db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO library_title (id, instance_id, kind, arr_id, title, sort_title, monitored, file_count, detail_json, synced_at)
             VALUES (?1 * 1000 + ?2, ?1, 'movie', ?2, 'x', 'x', 1, ?3, '{}', 1)",
        )
        .bind(instance)
        .bind(tmdb)
        .bind(i64::from(has_file))
        .execute(db)
        .await
        .unwrap();
    }

    async fn get(&self, query: &str) -> Value {
        let r = self.app.send(get(&format!("/api/v1/collections{query}")).cookie(&self.cookie)).await;
        assert_eq!(r.status, StatusCode::OK, "{query}: {}", r.raw);
        r.body
    }
}

fn names(v: &Value) -> Vec<&str> {
    v["collections"].as_array().unwrap().iter().map(|c| c["title"].as_str().unwrap()).collect()
}

/// `(title, owned)` of a series' parts.
fn parts(c: &Value) -> Vec<(&str, bool)> {
    let parts = c["parts"].as_array().unwrap().iter();
    parts.map(|p| (p["film"]["title"].as_str().unwrap(), p["owned"].as_bool().unwrap())).collect()
}

#[tokio::test]
async fn a_missing_part_is_listed_with_how_the_others_were_added() {
    let f = Films::new().await;
    // Asked once: the second request and those with other filters use what is kept.
    let (id, _server) = f.radarr(ResponseTemplate::new(200).set_body_json(answer()), 1..=1).await;
    sqlx::query(
        "INSERT INTO arr_cache (instance_id, languages_json, profiles_json, custom_formats_json, tags_json, media_mgmt_json, fetched_at)
         VALUES (?, '[]', '[]', '[]', '[{\"id\":1,\"label\":\"german\"},{\"id\":2,\"label\":\"kids\"}]', '{}', 1)",
    )
    .bind(id)
    .execute(&f.app.state.db)
    .await
    .unwrap();
    f.own(id, 101, true, "[1,2]").await;
    f.own(id, 103, false, "[1]").await;
    f.own(id, 201, true, "[]").await;
    f.own(id, 401, true, "[]").await;

    let all = f.get("").await;
    assert_eq!(names(&all), ["Trilogy", "Alpha pair"], "fewest missing first");
    assert_eq!((all["total"].as_i64(), all["missing"].as_i64(), all["asked"].as_i64()), (Some(2), Some(3), Some(1)));
    let t = &all["collections"][0];
    assert_eq!(parts(t), [("Part One", true), ("Part Two", false), ("Part Three", true)]);
    assert_eq!((t["owned"].as_i64(), t["missing"].as_i64()), (Some(2), Some(1)));
    assert_eq!(t["parts"][2]["has_file"], false, "in the library, not yet on disk");
    let two = &t["parts"][1]["film"];
    assert_eq!((two["tmdb_id"].as_i64(), two["kind"].as_str()), (Some(102), Some("movie")));
    assert_eq!(two["poster"], "https://image.tmdb.org/t/p/w342/p102.jpg");
    assert_eq!(two["instances"][0]["arr_id"], Value::Null);
    assert_eq!(t["parts"][0]["film"]["instances"][0]["library_id"], id * 1000 + 101);
    assert_eq!(
        t["presets"],
        json!([{ "instance_id": id, "root_folder": "/movies", "quality_profile_id": 4,
                 "minimum_availability": "released", "tags": ["german"], "monitored": false }])
    );

    assert_eq!(names(&f.get("?sort=title").await), ["Alpha pair", "Trilogy"]);
    let more = f.get("?upcoming=true&q=trilogy").await;
    assert_eq!(parts(&more["collections"][0]).last(), Some(&("Part Four", false)), "no date sorts last");
    assert_eq!(names(&f.get("?q=GAMMA").await), ["Alpha pair"], "a film's name finds its series");
    let page = f.get("?limit=1").await;
    assert_eq!((names(&page), page["next_offset"].as_i64()), (vec!["Trilogy"], Some(1)));
    assert_eq!(names(&f.get("?limit=1&offset=1").await), ["Alpha pair"]);

    // What the library gained is seen at once, without asking Radarr again.
    f.own(id, 102, false, "[1]").await;
    assert_eq!(names(&f.get("").await), ["Alpha pair"]);

    for bad in ["limit=0", "limit=101", "sort=year", "x=1"] {
        let r = f.app.send(get(&format!("/api/v1/collections?{bad}")).cookie(&f.cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let r = f.app.send(get("/api/v1/collections?instance=999").cookie(&f.cookie)).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(f.app.send(get("/api/v1/collections")).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_part_in_another_radarr_is_not_missing_and_a_silent_radarr_is_named() {
    let f = Films::new().await;
    assert_eq!(f.get("").await["asked"], 0);
    let (hd, _a) = f.radarr(ResponseTemplate::new(200).set_body_json(answer()), 1..=1).await;
    let (uhd, _b) = f.radarr(ResponseTemplate::new(200).set_body_json(answer()), 1..=1).await;
    f.own(hd, 101, true, "[]").await;
    f.own(hd, 102, true, "[]").await;
    f.own(uhd, 103, true, "[]").await;

    let all = f.get("").await;
    assert_eq!(names(&all), Vec::<&str>::new(), "the two together have the trilogy");
    let one = f.get(&format!("?instance={uhd}")).await;
    assert_eq!(parts(&one["collections"][0]), [("Part One", false), ("Part Two", false), ("Part Three", true)]);

    let (down, _c) = f.radarr(ResponseTemplate::new(404), 1..=9).await;
    let with_problem = f.get("").await;
    assert_eq!(with_problem["problems"][0]["instance_id"], down);
    assert_eq!(with_problem["asked"], 3);
}
