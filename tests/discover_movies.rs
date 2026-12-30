//! Anime movies → Radarr (docs/specs/anime-discovery.md §5.3, §6.5, §10.1
//! movie rows) against mock sources, a fake Radarr and a fake Sonarr.

use crate::common;

use common::discover::{self as d, PostMode, film, movie, series, with_prequel};
use common::*;
use predatarr::db::discover as ddb;
use serde_json::{Value, json};

struct Env {
    app: TestApp,
    sources: d::SharedSources,
    radarr: d::SharedRadarr,
    sonarr: d::SharedSonarr,
    radarr_id: i64,
    _servers: (wiremock::MockServer, wiremock::MockServer, wiremock::MockServer),
}

async fn env() -> Env {
    let app = app_with_user(&[]).await;
    let (src_server, sources) = d::sources(&app.state).await;
    let (radarr_server, radarr) = d::radarr().await;
    let (sonarr_server, sonarr) = d::sonarr().await;
    let radarr_id = arr::add_instance(&app.state, "radarr", &radarr_server.uri()).await;
    arr::add_instance(&app.state, "sonarr", &sonarr_server.uri()).await;
    Env { app, sources, radarr, sonarr, radarr_id, _servers: (src_server, radarr_server, sonarr_server) }
}

impl Env {
    fn page(&self, media: Vec<Value>) {
        self.sources.lock().unwrap().pages = vec![media];
    }

    fn map_movie(&self, anilist: i64, tmdb: Option<i64>) {
        self.sources.lock().unwrap().map_movie(anilist, tmdb);
    }

    fn known(&self, tmdb: i64) {
        self.radarr.lock().unwrap().known.insert(tmdb, format!("Movie {tmdb}"));
    }

    async fn rule(&self, action: &str) -> i64 {
        d::add_rule(&self.app.state, 0, d::movie_rule(self.radarr_id, action)).await
    }

    async fn run(&self) -> predatarr::discover::RunReport {
        self.app.state.discover.run_once().await.unwrap()
    }

    async fn decision(&self, id: i64) -> (String, Option<String>) {
        d::decision(&self.app.state, id).await
    }

    fn posts(&self) -> Vec<Value> {
        self.radarr.lock().unwrap().posts.clone()
    }

    async fn approve(&self, id: i64) {
        let moved =
            ddb::transition(&self.app.state.db, &[id], &["proposed"], "approved", "user:admin", 5).await.unwrap();
        assert_eq!(moved, [id]);
        self.app.state.discover.act().await.unwrap();
    }
}

#[tokio::test]
async fn film_is_proposed_then_added_to_radarr() {
    let e = env().await;
    e.page(vec![film(2001, "Brand New Film")]);
    e.map_movie(2001, Some(916224));
    e.known(916224);
    e.rule("propose").await;

    let r = e.run().await;
    assert_eq!((r.outcome.as_str(), r.fetched, r.mapped, r.proposed, r.added), ("ok", 1, 1, 1, 0), "{r:?}");
    assert_eq!(e.decision(2001).await, ("proposed".into(), None));
    let row = ddb::get_decision(&e.app.state.db, 2001).await.unwrap().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&row.plan_json.unwrap()).unwrap(),
        json!({ "kind": "add_movie", "tmdb_id": 916224 })
    );
    assert_eq!(row.instance_id, Some(e.radarr_id));
    let m = ddb::get_mapping(&e.app.state.db, 2001).await.unwrap().unwrap();
    assert_eq!((m.tmdb_id, m.tvdb_id, m.via.as_str(), m.confidence.as_str()), (Some(916224), None, "arm", "confirmed"));
    assert!(e.posts().is_empty(), "propose never writes");

    e.approve(2001).await;
    let posts = e.posts();
    assert_eq!(posts.len(), 1);
    let body = &posts[0];
    assert_eq!(body["tmdbId"], 916224);
    assert_eq!(body["qualityProfileId"], 4);
    assert_eq!(body["rootFolderPath"], "/movies/anime");
    assert_eq!(body["monitored"], true);
    assert_eq!(body["minimumAvailability"], "released");
    assert_eq!(body["addOptions"], json!({ "monitor": "movieOnly", "searchForMovie": false }));
    assert!(body.get("id").is_none() && body.get("seriesType").is_none());
    let tags = e.radarr.lock().unwrap().tags.clone();
    let created = tags.iter().find(|(_, l)| l == "predatarr-discover").unwrap().0;
    assert_eq!(body["tags"], json!([created]));

    let row = ddb::get_decision(&e.app.state.db, 2001).await.unwrap().unwrap();
    assert_eq!(row.state, "added");
    assert!(row.sonarr_series_id.unwrap() > 500, "holds the Radarr movie id");
    assert!(e.app.audit_actions().await.contains(&"discovery_movie_added".to_owned()));
    assert!(e.sonarr.lock().unwrap().posts.is_empty(), "Sonarr is never written for a film");

    // The API reports it as a Radarr movie.
    let cookie = e.app.login().await;
    let got = e.app.send(get("/api/v1/discovery/candidates/2001").cookie(&cookie)).await;
    assert_eq!(got.status, axum::http::StatusCode::OK, "{}", got.raw);
    assert_eq!(got.body["mapping"]["tmdb_id"], 916224);
    assert_eq!(got.body["decision"]["radarr_movie_id"], row.sonarr_series_id.unwrap());
    assert_eq!(got.body["decision"]["sonarr_series_id"], Value::Null);
    assert_eq!(got.body["evidence"]["movie"]["arm"], 916224);

    // The next run leaves it alone.
    let r = e.run().await;
    assert_eq!(r.added, 0);
    assert_eq!(e.posts().len(), 1);
}

#[tokio::test]
async fn confirmed_films_are_auto_added_inferred_ones_only_proposed() {
    let e = env().await;
    e.page(vec![film(2001, "Confirmed Film"), film(2002, "Fribb Only Film"), film(2003, "Disputed Film")]);
    e.map_movie(2001, Some(11));
    e.map_movie(2003, Some(13));
    e.sources.lock().unwrap().fribb = json!([
        { "type": "MOVIE", "anilist_id": 2002, "themoviedb_id": { "movie": [12] } },
        { "type": "MOVIE", "anilist_id": 2003, "themoviedb_id": { "movie": [99] } }
    ]);
    for t in [11, 12, 13, 99] {
        e.known(t);
    }
    e.rule("add").await;

    let r = e.run().await;
    assert_eq!((r.auto_approved, r.added, r.proposed), (1, 1, 2), "{r:?}");
    assert_eq!(e.decision(2001).await.0, "added");
    assert_eq!(e.decision(2002).await, ("proposed".into(), None), "Fribb alone is inferred");
    assert_eq!(e.decision(2003).await, ("proposed".into(), Some("conflict".into())));
    let posts = e.posts();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0]["tmdbId"], 11);
    let row = ddb::get_decision(&e.app.state.db, 2001).await.unwrap().unwrap();
    assert_eq!(row.decided_by.as_deref(), Some("discover:Anime films (add)"));
}

#[tokio::test]
async fn films_in_radarr_or_excluded_are_never_touched() {
    let e = env().await;
    e.page(vec![film(2001, "Have It"), film(2002, "Unmonitored"), film(2003, "Excluded"), film(2004, "Unmapped")]);
    e.map_movie(2001, Some(21));
    e.map_movie(2002, Some(22));
    e.map_movie(2003, Some(23));
    e.map_movie(2004, None);
    {
        let mut r = e.radarr.lock().unwrap();
        r.movies = vec![movie(1, 21, true), movie(2, 22, false)];
        r.excluded = vec![23];
    }
    e.rule("add").await;

    e.run().await;
    assert_eq!(e.decision(2001).await, ("skipped".into(), Some("already_in_radarr".into())));
    assert_eq!(e.decision(2002).await, ("skipped".into(), Some("unmonitored_in_radarr".into())));
    assert_eq!(e.decision(2003).await, ("skipped".into(), Some("excluded_in_radarr".into())));
    assert_eq!(e.decision(2004).await.0, "unmapped");
    assert!(e.posts().is_empty());
}

#[tokio::test]
async fn sequel_films_match_when_the_franchise_is_in_sonarr() {
    let e = env().await;
    // A film after a TV season whose series is in Sonarr, and one after a show nobody has.
    let mut kept = with_prequel(film(2001, "Franchise Movie"), 1001);
    kept["popularity"] = json!(300);
    let other = with_prequel(film(2002, "Other Movie"), 1002);
    e.page(vec![kept, other]);
    e.map_movie(2001, Some(31));
    e.map_movie(2002, Some(32));
    {
        let mut s = e.sources.lock().unwrap();
        s.map(1001, Some(424536), Some(1));
        s.map(1002, Some(777), Some(1));
    }
    e.sonarr.lock().unwrap().series.push(series(1, 424536, true, "anime", &[(1, true)]));
    e.rule("propose").await;

    let r = e.run().await;
    assert_eq!(r.proposed, 1, "{r:?}");
    assert_eq!(e.decision(2001).await, ("proposed".into(), None), "unpopular, but its franchise is in Sonarr");
    assert_eq!(e.decision(2002).await, ("filtered_out".into(), Some("sequel_not_in_library".into())));
    // The film keeps its own mapping; the franchise answer is evidence only.
    let m = ddb::get_mapping(&e.app.state.db, 2001).await.unwrap().unwrap();
    assert_eq!((m.tmdb_id, m.tvdb_id), (Some(31), None));
    assert!(m.detail_json.contains("424536"), "{}", m.detail_json);
}

#[tokio::test]
async fn unknown_post_outcome_is_reconciled_and_already_added_counts() {
    let e = env().await;
    e.page(vec![film(2001, "Lost Answer"), film(2002, "Raced")]);
    e.map_movie(2001, Some(41));
    e.map_movie(2002, Some(42));
    e.known(41);
    e.known(42);
    e.radarr.lock().unwrap().post_mode = PostMode::CreatedButFails;
    d::add_rule(&e.app.state, 0, {
        let mut r = d::movie_rule(e.radarr_id, "propose");
        r["match"]["min_popularity"] = json!(0);
        r
    })
    .await;
    e.run().await;
    e.approve(2001).await;
    assert_eq!(e.decision(2001).await.0, "adding", "no answer: never re-sent blind");
    e.app.state.discover.act().await.unwrap();
    assert_eq!(e.decision(2001).await.0, "adding", "Radarr gets half a minute first");
    sqlx::query("UPDATE discovery_decision SET retry_at = 1 WHERE state = 'adding'")
        .execute(&e.app.state.db)
        .await
        .unwrap();
    e.app.state.discover.act().await.unwrap();
    assert_eq!(e.decision(2001).await.0, "added", "settled by lookup");
    assert_eq!(e.posts().len(), 1, "exactly one POST");

    e.radarr.lock().unwrap().post_mode = PostMode::AlreadyAdded;
    e.approve(2002).await;
    let row = ddb::get_decision(&e.app.state.db, 2002).await.unwrap().unwrap();
    assert_eq!(row.state, "added");
    assert!(row.sonarr_series_id.is_some());
}

#[tokio::test]
async fn a_radarr_that_is_down_leaves_films_pending() {
    let e = env().await;
    e.page(vec![film(2001, "Waiting")]);
    e.map_movie(2001, Some(51));
    // A rule pointing at the Sonarr instance id as if it were Radarr never loads.
    let sonarr_id = predatarr::db::library::list_instances(&e.app.state.db)
        .await
        .unwrap()
        .into_iter()
        .find(|i| i.kind == "sonarr")
        .unwrap()
        .id;
    d::add_rule(&e.app.state, 0, d::movie_rule(sonarr_id, "add")).await;
    e.run().await;
    assert_eq!(e.decision(2001).await, ("pending".into(), Some("radarr_unavailable".into())));
    assert!(e.posts().is_empty());
}
