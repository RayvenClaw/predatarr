//! Discovery of series and movies beside anime (docs/specs/discovery-catalogs.md), against mock
//! sources, a fake Sonarr and a fake Radarr.

use crate::common;

use axum::http::StatusCode;
use common::discover::{self as d};
use common::*;
use predatarr::discover::model::{CANDIDATE_ID_MAX, MOVIE_ID_BASE, SERIES_ID_BASE};
use serde_json::{Value, json};

struct Env {
    app: TestApp,
    sources: d::SharedSources,
    sonarr: d::SharedSonarr,
    radarr: d::SharedRadarr,
    sonarr_id: i64,
    radarr_id: i64,
    _servers: (wiremock::MockServer, wiremock::MockServer, wiremock::MockServer),
}

async fn env() -> Env {
    let app = app_with_user(&[]).await;
    let (src_server, sources) = d::sources(&app.state).await;
    let (sonarr_server, sonarr) = d::sonarr().await;
    let (radarr_server, radarr) = d::radarr().await;
    let sonarr_id = arr::add_instance(&app.state, "sonarr", &sonarr_server.uri()).await;
    let radarr_id = arr::add_instance(&app.state, "radarr", &radarr_server.uri()).await;
    Env { app, sources, sonarr, radarr, sonarr_id, radarr_id, _servers: (src_server, sonarr_server, radarr_server) }
}

/// A date inside the discovery window, whenever the test runs: soon.
fn soon() -> String {
    (predatarr::date::Date::today() + 20).to_string()
}

fn episode(show: i64, season: i64, tvdb: Option<i64>, patch: Value) -> Value {
    let mut s = json!({
        "id": show, "name": format!("Show {show}"), "type": "Scripted", "language": "English",
        "genres": ["Drama"], "weight": 80, "externals": { "thetvdb": tvdb },
        "network": { "country": { "code": "US" } }, "url": "https://www.tvmaze.com/shows/1/x",
    });
    for (k, v) in patch.as_object().unwrap() {
        s[k] = v.clone();
    }
    json!({ "season": season, "number": 1, "airdate": soon(), "_embedded": { "show": s } })
}

fn film(tmdb: i64) -> Value {
    let cell = |v: String| json!({ "value": v });
    json!({
        "film": cell("http://www.wikidata.org/entity/Q9".into()), "tmdb": cell(tmdb.to_string()),
        "title": cell(format!("Film {tmdb}")), "first": cell(format!("{}T00:00:00Z", soon())),
        "links": cell("30".into()), "iso": cell("US".into()), "lang": cell("English".into()),
        "genres": cell("thriller film".into()),
    })
}

fn series_rule(instance: i64, action: &str) -> Value {
    json!({
        "name": "Drama", "catalog": "series", "action": action,
        "match": { "formats": ["TV"], "countries": [], "genres": { "include_any": ["Drama"] }, "sequels": "filter" },
        "sonarr": { "instance_id": instance, "root_folder": "/tv", "quality_profile_id": 1 },
    })
}

fn movies_rule(instance: i64, action: &str) -> Value {
    json!({
        "name": "Thrillers", "catalog": "movies", "action": action,
        "match": { "formats": ["MOVIE"], "countries": [], "genres": { "include_any": ["Thriller"] } },
        "radarr": { "instance_id": instance, "root_folder": "/movies/anime", "quality_profile_id": 4 },
    })
}

fn series_id(show: i64, season: i64) -> i64 {
    SERIES_ID_BASE + show * 10_000 + season
}

impl Env {
    async fn run(&self) -> predatarr::discover::RunReport {
        self.app.state.discover.run_once().await.unwrap()
    }

    async fn state(&self, id: i64) -> (String, Option<String>) {
        d::decision(&self.app.state, id).await
    }
}

#[tokio::test]
async fn a_series_rule_adds_a_standard_series_by_its_tvdb_id() {
    let e = env().await;
    e.sources.lock().unwrap().tvmaze = vec![episode(5, 1, Some(77), json!({}))];
    e.sonarr.lock().unwrap().known.insert(77, ("Show 5".to_owned(), vec![1]));
    d::add_rule(&e.app.state, 0, series_rule(e.sonarr_id, "add")).await;
    let report = e.run().await;
    assert_eq!(report.fetched, 1, "{report:?}");
    assert_eq!(e.state(series_id(5, 1)).await.0, "added");
    let posts = e.sonarr.lock().unwrap().posts.clone();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0]["tvdbId"], 77);
    assert_eq!(posts[0]["seriesType"], "standard", "not an anime series");
}

#[tokio::test]
async fn a_movies_rule_adds_a_film_by_its_tmdb_id() {
    let e = env().await;
    e.sources.lock().unwrap().wikidata = vec![film(603)];
    e.radarr.lock().unwrap().known.insert(603, "Film 603".to_owned());
    d::add_rule(&e.app.state, 0, movies_rule(e.radarr_id, "add")).await;
    e.run().await;
    assert_eq!(e.state(MOVIE_ID_BASE + 603).await.0, "added");
    let posts = e.radarr.lock().unwrap().posts.clone();
    assert_eq!(posts[0]["tmdbId"], 603);
}

#[tokio::test]
async fn a_film_gets_its_poster_from_radarr_once_and_keeps_it() {
    let e = env().await;
    let cookie = e.app.login().await;
    e.sources.lock().unwrap().wikidata = vec![film(603), film(604), film(605)];
    {
        let mut r = e.radarr.lock().unwrap();
        r.known.extend([(603, "Film 603".to_owned()), (604, "Film 604".to_owned())]);
        r.posters.insert(603, "Poster603.jpg".to_owned());
    }
    d::add_rule(&e.app.state, 0, movies_rule(e.radarr_id, "propose")).await;
    e.run().await;
    let cover = |tmdb: i64| format!("/api/v1/discovery/candidates/{}/cover", MOVIE_ID_BASE + tmdb);
    let db = e.app.state.db.clone();
    let stored = |tmdb: i64| {
        let db = db.clone();
        async move { predatarr::db::discover::get_candidate(&db, MOVIE_ID_BASE + tmdb).await.unwrap().unwrap().cover_url }
    };

    let detail =
        e.app.send(get(&format!("/api/v1/discovery/candidates/{}", MOVIE_ID_BASE + 603)).cookie(&cookie)).await;
    assert_eq!(detail.body["has_cover"], true, "the list shows a slot until Radarr says there is none");

    // The poster is found and kept at the cached size. The image host itself is out of reach here, so
    // the answer is a bad gateway, not a 404.
    let r = e.app.send(get(&cover(603)).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::BAD_GATEWAY, "{}", r.raw);
    assert_eq!(stored(603).await.as_deref(), Some("https://image.tmdb.org/t/p/w342/Poster603.jpg"));
    // A film Radarr knows without a poster, and one it does not know: 404, each asked once.
    for tmdb in [604, 605] {
        for _ in 0..2 {
            let r = e.app.send(get(&cover(tmdb)).cookie(&cookie)).await;
            assert_eq!(r.status, StatusCode::NOT_FOUND, "{tmdb}: {}", r.raw);
        }
        assert_eq!(stored(tmdb).await, None);
    }
    e.app.send(get(&cover(603)).cookie(&cookie)).await;
    assert_eq!(e.radarr.lock().unwrap().lookups, [603, 604, 605], "one lookup each, however often it is asked for");

    // The next run lists the film again without a poster; the one found stays.
    e.run().await;
    assert_eq!(stored(603).await.as_deref(), Some("https://image.tmdb.org/t/p/w342/Poster603.jpg"));
}

#[tokio::test]
async fn a_film_without_a_radarr_has_no_poster_and_nothing_is_asked() {
    let e = env().await;
    let cookie = e.app.login().await;
    e.sources.lock().unwrap().wikidata = vec![film(603)];
    d::add_rule(&e.app.state, 0, movies_rule(e.radarr_id, "propose")).await;
    e.run().await;
    sqlx::query("DELETE FROM instance WHERE id = ?").bind(e.radarr_id).execute(&e.app.state.db).await.unwrap();
    let r =
        e.app.send(get(&format!("/api/v1/discovery/candidates/{}/cover", MOVIE_ID_BASE + 603)).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.raw);
    assert!(e.radarr.lock().unwrap().lookups.is_empty());
}

fn limited(after: &str) -> wiremock::ResponseTemplate {
    wiremock::ResponseTemplate::new(429).insert_header("Retry-After", after)
}

#[tokio::test]
async fn a_short_limit_is_waited_out_within_the_run() {
    let e = env().await;
    {
        let mut s = e.sources.lock().unwrap();
        s.wikidata = vec![film(603)];
        s.wikidata_first.extend([limited("1"), limited("1")]);
    }
    e.radarr.lock().unwrap().known.insert(603, "Film 603".to_owned());
    d::add_rule(&e.app.state, 0, movies_rule(e.radarr_id, "add")).await;
    let report = e.run().await;
    assert_eq!(report.outcome, "ok", "{report:?}");
    assert_eq!(e.sources.lock().unwrap().wikidata_calls, 3);
    assert_eq!(e.state(MOVIE_ID_BASE + 603).await.0, "added");
    assert_eq!(e.app.state.discover.listed_retry_at().await.unwrap(), None);
}

#[tokio::test]
async fn a_limit_that_outlasts_the_tries_stops_asking() {
    let e = env().await;
    e.sources.lock().unwrap().wikidata_first.extend([limited("1"), limited("1"), limited("1"), limited("1")]);
    d::add_rule(&e.app.state, 0, movies_rule(e.radarr_id, "add")).await;
    let report = e.run().await;
    assert_eq!(report.outcome, "partial", "{report:?}");
    assert_eq!(e.sources.lock().unwrap().wikidata_calls, 3);
}

/// A limit too long to sit through ends the ask at once, and the catalog gets its own retry instead
/// of waiting for tomorrow's run. The retry asks nobody else and leaves the schedule alone.
#[tokio::test]
async fn a_long_limit_is_retried_alone_an_hour_later() {
    let e = env().await;
    {
        let mut s = e.sources.lock().unwrap();
        s.wikidata = vec![film(603)];
        s.wikidata_first.push_back(limited("900"));
        s.tvmaze = vec![episode(5, 1, Some(77), json!({}))];
    }
    e.radarr.lock().unwrap().known.insert(603, "Film 603".to_owned());
    e.sonarr.lock().unwrap().known.insert(77, ("Show 5".to_owned(), vec![1]));
    d::add_rule(&e.app.state, 0, movies_rule(e.radarr_id, "add")).await;
    d::add_rule(&e.app.state, 1, series_rule(e.sonarr_id, "propose")).await;
    let discover = &e.app.state.discover;

    let report = e.run().await;
    assert_eq!(report.errors, ["wikidata:source_rate_limited"], "{report:?}");
    assert_eq!(e.sources.lock().unwrap().wikidata_calls, 1, "no asking before the time it named");
    let failed_at = discover.health().wikidata.last_error_at.unwrap();
    assert_eq!(discover.listed_retry_at().await.unwrap(), Some(failed_at + 3600));

    let settings = discover.settings().await.unwrap();
    let next_run = discover.next_run_at(&settings).await.unwrap();
    let (anilist, tvmaze) = {
        let s = e.sources.lock().unwrap();
        (s.anilist_calls, s.tvmaze_calls)
    };
    let again = discover.retry_listed().await.unwrap();
    assert_eq!(again.outcome, "ok", "{again:?}");
    assert_eq!(e.state(MOVIE_ID_BASE + 603).await.0, "added");
    assert!(discover.health().wikidata.last_ok_at.is_some());
    assert_eq!(discover.listed_retry_at().await.unwrap(), None);
    assert_eq!(discover.next_run_at(&settings).await.unwrap(), next_run);
    let s = e.sources.lock().unwrap();
    assert_eq!((s.anilist_calls, s.tvmaze_calls), (anilist, tvmaze));
}

#[tokio::test]
async fn a_failed_catalog_no_rule_wants_is_not_retried() {
    let e = env().await;
    e.sources.lock().unwrap().wikidata_first.push_back(limited("900"));
    d::add_rule(&e.app.state, 0, movies_rule(e.radarr_id, "add")).await;
    e.run().await;
    assert!(e.app.state.discover.listed_retry_at().await.unwrap().is_some());
    sqlx::query("DELETE FROM discovery_rule").execute(&e.app.state.db).await.unwrap();
    assert_eq!(e.app.state.discover.listed_retry_at().await.unwrap(), None);
}

#[tokio::test]
async fn each_catalog_answers_to_its_own_rules() {
    let e = env().await;
    {
        let mut s = e.sources.lock().unwrap();
        s.pages = vec![vec![d::media(1, "Anime Show")]];
        s.map(1, Some(11), Some(1));
        s.tvmaze = vec![episode(5, 1, Some(77), json!({}))];
    }
    // Rules for anime only: the series is not for them, and TVmaze is not even asked.
    d::add_rule(&e.app.state, 0, d::spec_rule(e.sonarr_id, "propose")).await;
    e.run().await;
    assert_eq!(e.sources.lock().unwrap().tvmaze_calls, 0);
    assert_eq!(e.sources.lock().unwrap().wikidata_calls, 0);

    // A series rule sees the series; the anime rule keeps the anime.
    d::add_rule(&e.app.state, 1, series_rule(e.sonarr_id, "propose")).await;
    e.sonarr.lock().unwrap().known.insert(77, ("Show 5".to_owned(), vec![1]));
    e.sonarr.lock().unwrap().known.insert(11, ("Anime Show".to_owned(), vec![1]));
    e.run().await;
    assert_eq!(e.state(series_id(5, 1)).await.0, "proposed");
    assert_eq!(e.state(1).await.0, "proposed");

    let cookie = e.app.login().await;
    let list = |catalog: &'static str| {
        let app = &e.app;
        let cookie = cookie.clone();
        async move {
            let r = app.send(get(&format!("/api/v1/discovery/candidates?catalog={catalog}")).cookie(&cookie)).await;
            assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
            r.body["items"].as_array().unwrap().iter().map(|c| c["title"].clone()).collect::<Vec<_>>()
        }
    };
    assert_eq!(list("series").await, [json!("Show 5")]);
    assert_eq!(list("anime").await, [json!("Anime Show")]);
    assert_eq!(list("movies").await, Vec::<Value>::new());
}

#[tokio::test]
async fn a_new_season_of_a_series_in_sonarr_is_monitored_and_a_stranger_waits_for_its_id() {
    let e = env().await;
    {
        let mut s = e.sonarr.lock().unwrap();
        s.series.push(d::series(40, 77, true, "standard", &[(1, true), (2, false)]));
    }
    e.sources.lock().unwrap().tvmaze = vec![episode(5, 2, Some(77), json!({})), episode(6, 1, None, json!({}))];
    d::add_rule(&e.app.state, 0, series_rule(e.sonarr_id, "add")).await;
    e.run().await;
    assert_eq!(e.state(series_id(5, 2)).await.0, "season_monitored");
    assert_eq!(e.state(series_id(6, 1)).await.0, "unmapped", "no title match, ever");
}

#[tokio::test]
async fn a_failing_source_costs_only_its_catalog() {
    let e = env().await;
    {
        let mut s = e.sources.lock().unwrap();
        s.tvmaze_down = true;
        s.wikidata = vec![film(603)];
    }
    e.radarr.lock().unwrap().known.insert(603, "Film 603".to_owned());
    d::add_rule(&e.app.state, 0, series_rule(e.sonarr_id, "add")).await;
    d::add_rule(&e.app.state, 1, movies_rule(e.radarr_id, "propose")).await;
    let report = e.run().await;
    assert_eq!(report.outcome, "partial");
    assert!(report.errors.iter().any(|x| x.starts_with("tvmaze:")), "{:?}", report.errors);
    assert_eq!(e.state(MOVIE_ID_BASE + 603).await.0, "proposed");
}

#[tokio::test]
async fn a_stored_choice_survives_a_reevaluation_and_a_picked_id_wins() {
    let e = env().await;
    e.sources.lock().unwrap().tvmaze = vec![episode(6, 1, None, json!({}))];
    d::add_rule(&e.app.state, 0, series_rule(e.sonarr_id, "propose")).await;
    e.run().await;
    assert_eq!(e.state(series_id(6, 1)).await.0, "unmapped");
    predatarr::db::discover::set_manual_mapping(&e.app.state.db, series_id(6, 1), 88, None, "test", 1).await.unwrap();
    e.sonarr.lock().unwrap().known.insert(88, ("Show 6".to_owned(), vec![1]));
    e.app.state.discover.reevaluate().await.unwrap();
    assert_eq!(e.state(series_id(6, 1)).await.0, "proposed");
}

#[tokio::test]
async fn rules_are_checked_against_their_catalog() {
    let e = env().await;
    let cookie = e.app.login().await;
    let save = async |rule: Value| {
        e.app.send(post("/api/v1/discovery/rules", json!({ "definition": rule })).cookie(&cookie)).await
    };
    let mut wrong_dest = series_rule(e.sonarr_id, "add");
    wrong_dest["catalog"] = json!("movies");
    assert_eq!(save(wrong_dest).await.status, StatusCode::BAD_REQUEST);

    let mut anime_genre = series_rule(e.sonarr_id, "add");
    anime_genre["match"]["genres"]["include_any"] = json!(["Mecha"]);
    assert_eq!(save(anime_genre).await.status, StatusCode::BAD_REQUEST, "Mecha is an AniList genre");

    let mut tags = series_rule(e.sonarr_id, "add");
    tags["match"]["tags"] = json!({ "include_any": ["Isekai"] });
    assert_eq!(save(tags).await.status, StatusCode::BAD_REQUEST);

    let mut languages = series_rule(e.sonarr_id, "add");
    languages["match"]["languages"] = json!(["English"]);
    assert_eq!(save(languages).await.status, StatusCode::CREATED);
}

#[tokio::test]
async fn every_action_takes_the_ids_of_series_and_movies() {
    let e = env().await;
    {
        let mut s = e.sources.lock().unwrap();
        s.tvmaze = vec![episode(5, 1, Some(77), json!({})), episode(6, 1, None, json!({}))];
        s.wikidata = vec![film(603), film(604)];
    }
    e.sonarr.lock().unwrap().known.insert(77, ("Show 5".to_owned(), vec![1]));
    e.radarr.lock().unwrap().known.insert(603, "Film 603".to_owned());
    d::add_rule(&e.app.state, 0, series_rule(e.sonarr_id, "propose")).await;
    d::add_rule(&e.app.state, 1, movies_rule(e.radarr_id, "propose")).await;
    e.run().await;
    let cookie = e.app.login().await;
    let act = async |body: Value| {
        let r = e.app.send(post("/api/v1/discovery/actions", body).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        r.body
    };

    let (show, movie) = (series_id(5, 1), MOVIE_ID_BASE + 603);
    for id in [show, movie] {
        assert_eq!(e.state(id).await.0, "proposed");
        let done = json!({ "affected": [id], "skipped": [] });
        assert_eq!(act(json!({ "action": "approve", "ids": [id] })).await, done);
        assert_eq!(e.state(id).await.0, "approved");
        assert_eq!(act(json!({ "action": "reject", "ids": [id] })).await, done);
        assert_eq!(e.state(id).await.0, "rejected");
        assert_eq!(act(json!({ "action": "reset", "ids": [id] })).await, done);
        assert_eq!(e.state(id).await.0, "pending");
    }

    // One call may hold ids of every catalog.
    e.app.state.discover.reevaluate().await.unwrap();
    let both = json!({ "action": "reject", "ids": [show, movie] });
    assert_eq!(act(both).await, json!({ "affected": [show, movie], "skipped": [] }));

    let unmapped = series_id(6, 1);
    e.sonarr.lock().unwrap().known.insert(88, ("Show 6".to_owned(), vec![1]));
    let map = json!({ "action": "map", "ids": [unmapped], "tvdb_id": 88, "tvdb_season": 1 });
    assert_eq!(act(map).await, json!({ "affected": [unmapped], "skipped": [] }));
    e.app.state.discover.reevaluate().await.unwrap();
    assert_eq!(e.state(unmapped).await.0, "proposed");

    let other = MOVIE_ID_BASE + 604;
    e.radarr.lock().unwrap().known.insert(605, "Film 605".to_owned());
    let map = json!({ "action": "map", "ids": [other], "tmdb_id": 605 });
    assert_eq!(act(map).await, json!({ "affected": [other], "skipped": [] }));
    e.app.state.discover.reevaluate().await.unwrap();
    assert_eq!(e.state(other).await.0, "proposed");
    let r = e.app.send(get(&format!("/api/v1/discovery/candidates/{other}")).cookie(&cookie)).await;
    assert_eq!(r.body["mapping"]["tmdb_id"], 605, "{}", r.raw);
}

#[tokio::test]
async fn an_action_refuses_an_id_no_catalog_can_hold() {
    let e = env().await;
    let cookie = e.app.login().await;
    for id in [0, -1, CANDIDATE_ID_MAX + 1] {
        let body = json!({ "action": "reject", "ids": [id] });
        let r = e.app.send(post("/api/v1/discovery/actions", body).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{id}: {}", r.raw);
    }
    let body = json!({ "action": "reject", "ids": [CANDIDATE_ID_MAX] });
    let r = e.app.send(post("/api/v1/discovery/actions", body).cookie(&cookie)).await;
    assert_eq!(r.body["skipped"], json!([CANDIDATE_ID_MAX]), "{}", r.raw);
}

#[tokio::test]
async fn a_preview_counts_the_candidates_of_its_catalog_only() {
    let e = env().await;
    {
        let mut s = e.sources.lock().unwrap();
        s.tvmaze = vec![episode(5, 1, Some(77), json!({})), episode(6, 1, None, json!({}))];
        s.wikidata = vec![film(603)];
    }
    d::add_rule(&e.app.state, 0, series_rule(e.sonarr_id, "propose")).await;
    d::add_rule(&e.app.state, 1, movies_rule(e.radarr_id, "propose")).await;
    e.run().await;
    let cookie = e.app.login().await;
    let preview = async |rule: Value| {
        let body = json!({ "definition": rule });
        let r = e.app.send(post("/api/v1/discovery/rules/preview", body).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        r.body["candidates"].as_i64().unwrap()
    };
    assert_eq!(preview(series_rule(e.sonarr_id, "add")).await, 2);
    assert_eq!(preview(movies_rule(e.radarr_id, "add")).await, 1);
}
