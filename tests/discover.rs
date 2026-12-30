//! Discovery end to end against mocks: the acceptance table of
//! docs/specs/anime-discovery.md §10.1, source failure handling (§9) and
//! the id-list guards (§7.2).

use crate::common;

use common::discover::{self as d, PostMode, media, series, with_prequel};
use common::*;
use predatarr::db::discover as ddb;
use serde_json::{Value, json};
use wiremock::ResponseTemplate;

struct Env {
    app: TestApp,
    sources: d::SharedSources,
    sonarr: d::SharedSonarr,
    instance: i64,
    _servers: (wiremock::MockServer, wiremock::MockServer),
}

async fn env() -> Env {
    let app = app_with_user(&[]).await;
    let (src_server, sources) = d::sources(&app.state).await;
    let (sonarr_server, sonarr) = d::sonarr().await;
    let instance = arr::add_instance(&app.state, "sonarr", &sonarr_server.uri()).await;
    Env { app, sources, sonarr, instance, _servers: (src_server, sonarr_server) }
}

impl Env {
    fn page(&self, media: Vec<Value>) {
        self.sources.lock().unwrap().pages = vec![media];
    }

    fn map(&self, anilist: i64, tvdb: Option<i64>, season: Option<i64>) {
        self.sources.lock().unwrap().map(anilist, tvdb, season);
    }

    fn known(&self, tvdb: i64, seasons: &[i64]) {
        self.sonarr.lock().unwrap().known.insert(tvdb, (format!("Series {tvdb}"), seasons.to_vec()));
    }

    fn library(&self, s: Value) {
        self.sonarr.lock().unwrap().series.push(s);
    }

    async fn rule(&self, action: &str) -> i64 {
        d::add_rule(&self.app.state, 0, d::spec_rule(self.instance, action)).await
    }

    async fn run(&self) -> predatarr::discover::RunReport {
        self.app.state.discover.run_once().await.unwrap()
    }

    async fn decision(&self, id: i64) -> (String, Option<String>) {
        d::decision(&self.app.state, id).await
    }

    fn posts(&self) -> Vec<Value> {
        self.sonarr.lock().unwrap().posts.clone()
    }

    fn puts(&self) -> Vec<(i64, Value)> {
        self.sonarr.lock().unwrap().puts.clone()
    }
}

#[tokio::test]
async fn new_show_is_proposed_then_added_on_approval() {
    let e = env().await;
    e.page(vec![media(1001, "Brand New Show")]);
    e.map(1001, Some(400001), Some(1));
    e.known(400001, &[1]);
    e.rule("propose").await;

    let r = e.run().await;
    assert_eq!((r.outcome.as_str(), r.fetched, r.proposed, r.added), ("ok", 1, 1, 0), "{r:?}");
    assert_eq!(e.decision(1001).await, ("proposed".into(), None));
    assert!(e.posts().is_empty(), "propose never writes");
    let plan = ddb::get_decision(&e.app.state.db, 1001).await.unwrap().unwrap().plan_json.unwrap();
    assert_eq!(serde_json::from_str::<Value>(&plan).unwrap(), json!({ "kind": "add_series", "tvdb_id": 400001 }));

    // A human approves; the act phase adds it.
    let moved = ddb::transition(&e.app.state.db, &[1001], &["proposed"], "approved", "user:admin", 5).await.unwrap();
    assert_eq!(moved, [1001]);
    let r = e.app.state.discover.act().await.unwrap();
    assert_eq!(r.added, 1, "{r:?}");
    let (state, _) = e.decision(1001).await;
    assert_eq!(state, "added");
    assert_eq!(e.posts().len(), 1);
    assert!(e.app.audit_actions().await.contains(&"discovery_series_added".to_owned()));
}

/// Settings saves and bulk actions queue requests while a long run holds the worker; a "Run now"
/// asked for after them must still happen, not be dropped because the queue was full.
#[tokio::test]
async fn a_run_asked_for_during_a_long_run_is_not_dropped() {
    use predatarr::discover::Control;
    let e = env().await;
    e.page(vec![media(1001, "Brand New Show")]);
    e.rule("propose").await;
    // The first run waits two seconds on AniList.
    e.sources.lock().unwrap().anilist_first.push_back(
        ResponseTemplate::new(200)
            .set_body_json(json!({ "data": { "Page": { "pageInfo": { "hasNextPage": false }, "media": [] } } }))
            .set_delay(std::time::Duration::from_secs(2)),
    );
    let discover = &e.app.state.discover;
    discover.start();
    discover.trigger(Control::Run);
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    for _ in 0..10 {
        discover.trigger(Control::Wake);
    }
    discover.trigger(Control::Run);

    let runs = || async {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM discovery_run WHERE finished_at IS NOT NULL")
            .fetch_one(&e.app.state.db)
            .await
            .unwrap()
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while runs().await < 2 && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(runs().await, 2, "the second Run ran once, the Wakes merged into it");
}

#[tokio::test]
async fn a_reject_during_the_act_phase_stops_the_add() {
    let e = env().await;
    e.page(vec![media(1001, "Brand New Show")]);
    e.map(1001, Some(400001), Some(1));
    e.known(400001, &[1]);
    e.rule("propose").await;
    e.run().await;
    ddb::transition(&e.app.state.db, &[1001], &["proposed"], "approved", "user:admin", 5).await.unwrap();

    // The human cancels the approval while the act phase waits on Sonarr's lookup.
    e.sonarr.lock().unwrap().lookup_delay = std::time::Duration::from_millis(1500);
    let discover = e.app.state.discover.clone();
    let act = tokio::spawn(async move { discover.act().await.unwrap() });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let moved = ddb::transition(&e.app.state.db, &[1001], &["approved"], "rejected", "user:admin", 6).await.unwrap();
    assert_eq!(moved, [1001], "the act phase had not claimed it yet");
    let r = act.await.unwrap();

    assert!(e.posts().is_empty(), "nothing is added after a reject");
    assert_eq!((r.added, r.failed), (0, 0), "{r:?}");
    assert_eq!(e.decision(1001).await.0, "rejected", "the reject stays");
    assert!(!e.app.audit_actions().await.iter().any(|a| a.starts_with("discovery_write")));
}

#[tokio::test]
async fn auto_add_posts_the_spec_body() {
    let e = env().await;
    e.page(vec![media(1001, "Brand New Show")]);
    e.map(1001, Some(400001), Some(1));
    e.known(400001, &[1]);
    e.rule("add").await;

    let r = e.run().await;
    assert_eq!((r.auto_approved, r.added), (1, 1), "{r:?}");
    let posts = e.posts();
    assert_eq!(posts.len(), 1);
    let body = &posts[0];
    assert_eq!(body["tvdbId"], 400001);
    assert_eq!(body["seriesType"], "anime");
    assert_eq!(body["qualityProfileId"], 4);
    assert_eq!(body["rootFolderPath"], "/tv/anime");
    assert_eq!(body["monitored"], true);
    assert_eq!(body["monitorNewItems"], "all");
    assert_eq!(body["seasonFolder"], true);
    assert_eq!(
        body["addOptions"],
        json!({ "monitor": "future", "searchForMissingEpisodes": false, "searchForCutoffUnmetEpisodes": false })
    );
    // The missing tag was created, and its id used.
    let tags = e.sonarr.lock().unwrap().tags.clone();
    let created = tags.iter().find(|(_, l)| l == "predatarr-discover").unwrap().0;
    assert_eq!(body["tags"], json!([created]));
    let row = ddb::get_decision(&e.app.state.db, 1001).await.unwrap().unwrap();
    assert_eq!(row.state, "added");
    assert_eq!(row.decided_by.as_deref(), Some("discover:Seasonal TV (add)"));
    assert!(row.sonarr_series_id.unwrap() > 0);

    // The next run leaves it alone.
    let r = e.run().await;
    assert_eq!(r.added, 0);
    assert_eq!(e.posts().len(), 1);
}

fn frieren() -> Value {
    let mut m = with_prequel(media(209939, "Sousou no Frieren 3rd Season"), 182255);
    m["popularity"] = json!(300);
    m
}

#[tokio::test]
async fn library_sequel_monitors_the_new_season_only() {
    let e = env().await;
    e.page(vec![frieren()]);
    e.map(209939, Some(424536), Some(3));
    e.library(series(7, 424536, true, "anime", &[(0, false), (1, true), (2, true), (3, false)]));
    e.rule("add").await;

    let r = e.run().await;
    assert_eq!(r.season_monitored, 1, "{r:?}");
    assert_eq!(e.decision(209939).await.0, "season_monitored");
    let puts = e.puts();
    assert_eq!(puts.len(), 1);
    let before = series(7, 424536, true, "anime", &[(0, false), (1, true), (2, true), (3, false)]);
    let mut expected = before.clone();
    expected["seasons"][3]["monitored"] = json!(true);
    assert_eq!(puts[0], (7, expected), "only seasons[3].monitored changes; popularity 300 < 5000 is ignored");
    assert!(e.posts().is_empty());
}

#[tokio::test]
async fn library_sequel_without_the_season_on_tvdb_sets_new_items() {
    let e = env().await;
    e.page(vec![frieren()]);
    e.map(209939, Some(424536), Some(3));
    e.library(series(7, 424536, true, "anime", &[(1, true), (2, true)]));
    e.rule("add").await;

    e.run().await;
    assert_eq!(e.decision(209939).await.0, "season_monitored");
    let (_, body) = e.puts().pop().unwrap();
    assert_eq!(body["monitorNewItems"], "all");
    let mut before = series(7, 424536, true, "anime", &[(1, true), (2, true)]);
    before["monitorNewItems"] = json!("all");
    assert_eq!(body, before);
}

#[tokio::test]
async fn unmonitored_series_and_exclusions_are_never_touched() {
    let e = env().await;
    e.page(vec![frieren(), media(1002, "Excluded Show")]);
    e.map(209939, Some(424536), Some(3));
    e.map(1002, Some(400003), Some(1));
    e.library(series(7, 424536, false, "anime", &[(1, true), (3, false)]));
    e.sonarr.lock().unwrap().excluded.push(400003);
    e.rule("add").await;

    e.run().await;
    assert_eq!(e.decision(209939).await, ("skipped".into(), Some("unmonitored_in_sonarr".into())));
    assert_eq!(e.decision(1002).await, ("skipped".into(), Some("excluded_in_sonarr".into())));
    assert!(e.posts().is_empty() && e.puts().is_empty());
}

#[tokio::test]
async fn sequels_of_shows_not_in_the_library_are_filtered() {
    let e = env().await;
    e.page(vec![with_prequel(media(1003, "Other Show Season 2"), 900)]);
    e.map(1003, Some(500001), Some(2));
    e.rule("add").await;

    e.run().await;
    assert_eq!(e.decision(1003).await, ("filtered_out".into(), Some("sequel_not_in_library".into())));
}

#[tokio::test]
async fn prequel_walk_finds_the_franchise() {
    // Dandadan-like: the new season is unmapped everywhere, its prequel
    // (two hops back, via the relations query) is mapped.
    let e = env().await;
    e.page(vec![
        with_prequel(media(198966, "Dandadan 3rd Season"), 185660),
        with_prequel(media(1004, "Unknown S2"), 950),
    ]);
    e.map(198966, None, None);
    e.map(185660, None, None);
    e.map(171018, Some(500002), Some(1));
    e.map(950, Some(400002), Some(1));
    e.sources.lock().unwrap().relations.insert(185660, vec![171018]);
    e.library(series(8, 500002, true, "anime", &[(1, true), (2, true)]));
    e.rule("add").await;

    e.run().await;
    let m = ddb::get_mapping(&e.app.state.db, 198966).await.unwrap().unwrap();
    assert_eq!(
        (m.tvdb_id, m.tvdb_season, m.via.as_str(), m.confidence.as_str()),
        (Some(500002), None, "prequel", "inferred")
    );
    // Inferred franchise, existing series: acted on automatically (new items).
    assert_eq!(e.decision(198966).await.0, "season_monitored");
    assert_eq!(e.puts()[0].1["monitorNewItems"], "all");
    // The relations were cached for the next run.
    assert!(!ddb::prequels(&e.app.state.db, &[185660], 0).await.unwrap().is_empty());
    // Inferred franchise not in the library: a sequel in library_only mode is filtered.
    assert_eq!(e.decision(1004).await.1.as_deref(), Some("sequel_not_in_library"));
}

#[tokio::test]
async fn inferred_new_series_is_only_proposed() {
    let e = env().await;
    let mut rule = d::spec_rule(e.instance, "add");
    rule["match"]["sequels"] = json!("filter");
    d::add_rule(&e.app.state, 0, rule).await;
    e.page(vec![with_prequel(media(1005, "Spin-off"), 951)]);
    e.map(1005, None, None);
    e.map(951, Some(400005), Some(1));
    e.known(400005, &[1, 2]);

    let r = e.run().await;
    assert_eq!(e.decision(1005).await, ("proposed".into(), None));
    assert_eq!(r.auto_approved, 0);
    assert!(e.posts().is_empty());
}

#[tokio::test]
async fn unmapped_conflict_and_expiry() {
    let e = env().await;
    let mut past = media(1007, "Old Unmapped");
    past["startDate"] = json!({ "year": 2020, "month": 1, "day": 1 });
    e.page(vec![media(1006, "Unmapped"), past, media(1008, "Conflicted")]);
    e.map(1008, Some(1), None);
    e.sources.lock().unwrap().kometa = json!({ "x": { "anilist_id": 1008, "tvdb_id": 2, "tvdb_season": 1 } });
    e.rule("add").await;

    e.run().await;
    assert_eq!(e.decision(1006).await, ("unmapped".into(), None));
    assert_eq!(e.decision(1007).await, ("expired".into(), None));
    assert_eq!(e.decision(1008).await, ("proposed".into(), Some("conflict".into())));
    assert!(e.posts().is_empty(), "nothing auto-added without a confirmed mapping");
}

#[tokio::test]
async fn taste_filters_explain_every_miss() {
    let e = env().await;
    let mut adult = media(1011, "Adult");
    adult["isAdult"] = json!(true);
    let mut movie = media(1012, "Movie");
    movie["format"] = json!("MOVIE");
    let mut ecchi = media(1013, "Ecchi");
    ecchi["genres"] = json!(["Ecchi"]);
    let recap = media(1014, "Show Recap Special");
    let mut niche = media(1015, "Niche");
    niche["popularity"] = json!(10);
    e.page(vec![adult, movie, ecchi, recap, niche]);
    e.rule("propose").await;

    e.run().await;
    for (id, reason) in
        [(1011, "adult"), (1012, "format"), (1013, "genres"), (1014, "title_exclude"), (1015, "popularity")]
    {
        assert_eq!(e.decision(id).await, ("filtered_out".into(), Some(reason.into())), "{id}");
    }
    let trace = ddb::get_decision(&e.app.state.db, 1015).await.unwrap().unwrap().trace_json;
    let trace: Value = serde_json::from_str(&trace).unwrap();
    assert_eq!(trace[0]["result"], "popularity");
    assert_eq!(trace[0]["rule"], "Seasonal TV (propose)");
}

#[tokio::test]
async fn caps_limit_auto_adds_per_run_and_day() {
    let e = env().await;
    let shows: Vec<Value> = (0..12).map(|i| media(2000 + i, &format!("Show {i}"))).collect();
    e.page(shows);
    for i in 0..12 {
        e.map(2000 + i, Some(410000 + i), Some(1));
        e.known(410000 + i, &[1]);
    }
    e.rule("add").await;

    let r = e.run().await;
    assert_eq!((r.auto_approved, r.added), (10, 10), "{r:?}");
    let mut capped = 0;
    for i in 0..12 {
        if e.decision(2000 + i).await == ("proposed".into(), Some("cap_reached".into())) {
            capped += 1;
        }
    }
    assert_eq!(capped, 2);

    // The daily cap (25 by default) counts approvals too.
    let db = &e.app.state.db;
    ddb::put_settings(db, r#"{"max_adds_per_day": 11}"#).await.unwrap();
    let r = e.run().await;
    assert_eq!((r.added, r.waiting_for_cap), (1, 1), "{r:?}");
    assert_eq!(e.posts().len(), 11);
}

#[tokio::test]
async fn unknown_post_outcome_is_reconciled_not_resent() {
    let e = env().await;
    e.page(vec![media(1020, "Flaky")]);
    e.map(1020, Some(400020), Some(1));
    e.known(400020, &[1]);
    e.sonarr.lock().unwrap().post_mode = PostMode::CreatedButFails;
    e.rule("add").await;

    e.run().await;
    let (state, reason) = e.decision(1020).await;
    assert_eq!((state.as_str(), reason.as_deref()), ("adding", Some("instance_error")));
    e.sonarr.lock().unwrap().post_mode = PostMode::Ok;

    let r = e.run().await;
    assert_eq!(r.added, 1, "{r:?}");
    let row = ddb::get_decision(&e.app.state.db, 1020).await.unwrap().unwrap();
    assert_eq!(row.state, "added");
    assert!(row.sonarr_series_id.is_some());
    assert_eq!(e.posts().len(), 1, "exactly one POST");
}

#[tokio::test]
async fn titles_a_busy_sonarr_could_not_take_are_added_later() {
    let e = env().await;
    e.page(vec![media(1030, "First"), media(1031, "Second")]);
    for (id, tvdb) in [(1030, 400030), (1031, 400031)] {
        e.map(id, Some(tvdb), Some(1));
        e.known(tvdb, &[1]);
    }
    e.sonarr.lock().unwrap().post_mode = PostMode::Busy;
    e.rule("add").await;
    e.run().await;
    let row = |id| {
        let db = e.app.state.db.clone();
        async move { ddb::get_decision(&db, id).await.unwrap().unwrap() }
    };
    let (a, b) = (row(1030).await, row(1031).await);
    let (sent, waits) = if a.state == "adding" { (a, b) } else { (b, a) };
    assert_eq!((sent.state.as_str(), sent.attempts), ("adding", 1));
    assert_eq!((waits.state.as_str(), waits.attempts), ("approved", 0), "not even sent while Sonarr is busy");
    let now = predatarr::now();
    assert!(ddb::next_retry(&e.app.state.db).await.unwrap().is_some_and(|t| (now..=now + 40).contains(&t)));

    // Not before its time, then both.
    e.sonarr.lock().unwrap().post_mode = PostMode::Ok;
    assert_eq!(e.app.state.discover.act().await.unwrap().added, 0);
    sqlx::query("UPDATE discovery_decision SET retry_at = 1 WHERE retry_at IS NOT NULL")
        .execute(&e.app.state.db)
        .await
        .unwrap();
    assert_eq!(e.app.state.discover.act().await.unwrap().added, 2);
    assert_eq!(e.sonarr.lock().unwrap().series.len(), 2, "each once");
    assert_eq!(ddb::next_retry(&e.app.state.db).await.unwrap(), None);
}

#[tokio::test]
async fn a_title_sonarr_never_takes_ends_as_failed() {
    let e = env().await;
    e.page(vec![media(1032, "Never")]);
    e.map(1032, Some(400032), Some(1));
    e.known(400032, &[1]);
    e.sonarr.lock().unwrap().post_mode = PostMode::Busy;
    e.rule("add").await;
    for _ in 0..11 {
        e.run().await;
    }
    assert_eq!(e.decision(1032).await, ("failed".into(), Some("add_unknown".into())));
    assert_eq!(e.posts().len(), 10);
    assert_eq!(ddb::next_retry(&e.app.state.db).await.unwrap(), None);
}

#[tokio::test]
async fn already_added_400_counts_as_added() {
    let e = env().await;
    e.page(vec![media(1021, "Race")]);
    e.map(1021, Some(400021), Some(1));
    e.known(400021, &[1]);
    e.sonarr.lock().unwrap().post_mode = PostMode::AlreadyAdded;
    e.rule("add").await;

    e.run().await;
    let row = ddb::get_decision(&e.app.state.db, 1021).await.unwrap().unwrap();
    assert_eq!(row.state, "added");
    assert!(row.sonarr_series_id.unwrap() > 0);
}

#[tokio::test]
async fn standard_series_get_a_warning_and_keep_their_type() {
    let e = env().await;
    e.page(vec![frieren()]);
    e.map(209939, Some(424536), Some(3));
    e.library(series(7, 424536, true, "standard", &[(1, true), (3, false)]));
    e.rule("add").await;

    e.run().await;
    let row = ddb::get_decision(&e.app.state.db, 209939).await.unwrap().unwrap();
    assert_eq!(row.state, "season_monitored");
    assert_eq!(row.warnings_json, r#"["series_type_mismatch"]"#);
    assert_eq!(e.puts()[0].1["seriesType"], "standard");
}

#[tokio::test]
async fn rejected_stays_rejected_and_bad_destinations_fail_safely() {
    let e = env().await;
    e.page(vec![media(1030, "Nope"), media(1031, "Bad Root")]);
    e.map(1030, Some(400030), Some(1));
    e.map(1031, Some(400031), Some(1));
    e.known(400031, &[1]);
    e.rule("propose").await;
    e.run().await;
    ddb::transition(&e.app.state.db, &[1030], &["proposed"], "rejected", "user:admin", 5).await.unwrap();
    e.run().await;
    assert_eq!(e.decision(1030).await.0, "rejected");

    // The root folder disappeared from Sonarr after the rule was saved.
    let mut rule = d::spec_rule(e.instance, "propose");
    rule["name"] = json!("Gone root");
    rule["sonarr"]["root_folder"] = json!("/gone");
    let rule_id = d::add_rule(&e.app.state, 1, rule).await;
    sqlx::query("UPDATE discovery_decision SET rule_id = ?, state = 'approved' WHERE anilist_id = 1031")
        .bind(rule_id)
        .execute(&e.app.state.db)
        .await
        .unwrap();
    e.app.state.discover.act().await.unwrap();
    assert_eq!(e.decision(1031).await, ("failed".into(), Some("root_folder_missing".into())));
    assert!(e.posts().is_empty());
}

#[tokio::test]
async fn anilist_rate_limit_waits_and_errors_fail_the_page() {
    let e = env().await;
    e.page(vec![media(1040, "Patience")]);
    e.rule("propose").await;
    e.sources.lock().unwrap().anilist_first.push_back(ResponseTemplate::new(429).insert_header("Retry-After", "1"));
    let r = e.run().await;
    assert_eq!((r.outcome.as_str(), r.fetched), ("ok", 1), "{r:?}");

    // GraphQL errors with HTTP 200 fail the run (no fallback yet: AniList only just started failing).
    e.sources.lock().unwrap().anilist_first.push_back(
        ResponseTemplate::new(200).set_body_json(json!({ "data": null, "errors": [{ "message": "boom" }] })),
    );
    let r = e.run().await;
    assert_eq!((r.outcome.as_str(), r.fetched), ("failed", 0), "{r:?}");
    assert!(r.errors.contains(&"anilist:source_invalid_response".to_owned()), "{r:?}");
    assert_eq!(e.app.state.discover.health().anilist.last_error.as_deref(), Some("source_invalid_response"));
    // The earlier candidate's decision is kept.
    assert_eq!(e.decision(1040).await.0, "unmapped");
}

#[tokio::test]
async fn a_long_anilist_outage_fails_the_run_and_keeps_what_is_stored() {
    let e = env().await;
    e.page(vec![media(1070, "Kept")]);
    e.rule("propose").await;
    e.run().await;
    for _ in 0..3 {
        e.sources.lock().unwrap().anilist_first.push_back(ResponseTemplate::new(400));
    }
    let r = e.run().await;
    assert_eq!((r.source.as_deref(), r.fetched, r.outcome.as_str()), (None, 0, "failed"), "{r:?}");
    assert!(ddb::get_candidate(&e.app.state.db, 1070).await.unwrap().is_some());
    assert!(e.posts().is_empty());
}

#[tokio::test]
async fn the_migration_keeps_the_settings_and_drops_the_old_sources_shows() {
    let e = env().await;
    let db = &e.app.state.db;
    let old = json!({ "discovery_enabled": true, "max_pages": 7, "max_adds_per_day": 40,
        "source_failover_after": 86_400, "kitsu_fallback": false, "jikan_fallback": false });
    sqlx::query(
        "INSERT INTO discovery_settings (id, settings_json) VALUES (1, ?)
                 ON CONFLICT (id) DO UPDATE SET settings_json = excluded.settings_json",
    )
    .bind(old.to_string())
    .execute(db)
    .await
    .unwrap();
    let before = e.app.state.discover.settings().await.unwrap();
    assert!(!before.discovery_enabled, "without the migration a stored file with these keys reads as the defaults");

    e.page(vec![media(1080, "On AniList"), media(1081, "From Kitsu")]);
    e.rule("propose").await;
    e.run().await;
    let row = |id: i64| ddb::get_candidate(db, id);
    assert!(row(1081).await.unwrap().is_some());
    for (id, source) in [(1081, "kitsu"), (1082, "jikan")] {
        let payload = json!({ "source": source }).to_string();
        sqlx::query(
            "INSERT INTO anime_candidate (anilist_id, source, payload_json, start_key, title, format, first_seen_at, fetched_at)
             VALUES (?, ?, ?, 0, 't', 'TV', 0, 0)
             ON CONFLICT (anilist_id) DO UPDATE SET source = excluded.source, payload_json = excluded.payload_json",
        )
        .bind(id)
        .bind(source)
        .bind(&payload)
        .execute(db)
        .await
        .unwrap();
    }
    sqlx::raw_sql(include_str!("../migrations/0066_drop_kitsu_jikan.sql")).execute(db).await.unwrap();

    let after = e.app.state.discover.settings().await.unwrap();
    assert!(after.discovery_enabled);
    assert_eq!((after.max_pages, after.max_adds_per_day), (7, 40));
    let left: Vec<i64> =
        sqlx::query_scalar("SELECT anilist_id FROM anime_candidate ORDER BY anilist_id").fetch_all(db).await.unwrap();
    assert_eq!(left, [1080]);
    let orphans: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM discovery_decision WHERE anilist_id = 1081")
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(orphans, 0);
}

#[tokio::test]
async fn id_lists_are_used_when_arm_is_down_and_truncation_is_refused() {
    let e = env().await;
    e.page(vec![media(1050, "Listed")]);
    {
        let mut s = e.sources.lock().unwrap();
        s.arm_down = true;
        s.kometa =
            json!({ "a": { "anilist_id": 1050, "tvdb_id": 400050, "tvdb_season": 1 }, "b": { "anilist_id": 9 } });
        s.fribb = json!([{ "anilist_id": 1050, "tvdb_id": 400050, "season": { "tvdb": 1 } }, { "anilist_id": 9 }]);
    }
    e.rule("propose").await;
    let r = e.run().await;
    assert!(r.errors.contains(&"arm:source_error".to_owned()), "{r:?}");
    let m = ddb::get_mapping(&e.app.state.db, 1050).await.unwrap().unwrap();
    assert_eq!((m.tvdb_id, m.confidence.as_str(), m.via.as_str()), (Some(400050), "confirmed", "kometa"));
    let lists = ddb::id_lists(&e.app.state.db).await.unwrap();
    assert_eq!(lists.iter().map(|l| (l.name.as_str(), l.entries)).collect::<Vec<_>>(), [("fribb", 2), ("kometa", 2)]);

    let health = e.app.state.discover.health();
    assert!(health.kometa.last_ok_at.is_some() && health.fribb.last_ok_at.is_some(), "{health:?}");

    // A much smaller download is refused; the previous list stays in use.
    e.sources.lock().unwrap().fribb = json!([{ "anilist_id": 1 }]);
    sqlx::query("UPDATE id_list SET fetched_at = 0").execute(&e.app.state.db).await.unwrap();
    let r = e.run().await;
    assert!(r.errors.contains(&"fribb:source_invalid_response".to_owned()), "{r:?}");
    assert_eq!(e.app.state.discover.list_entries()[&predatarr::discover::idlists::ListName::Fribb], 2);
}

#[tokio::test]
async fn a_run_never_overwrites_a_decision_made_meanwhile() {
    // The run decides from a snapshot; the row changes before it writes.
    let e = env().await;
    e.page(vec![media(1060, "Contested")]);
    e.map(1060, Some(400060), Some(1));
    e.known(400060, &[1]);
    e.rule("propose").await;
    e.run().await;
    let db = &e.app.state.db;
    let mut stale = ddb::get_decision(db, 1060).await.unwrap().unwrap();
    ddb::transition(db, &[1060], &["proposed"], "rejected", "user:admin", 9).await.unwrap();
    stale.state = "proposed".into();
    assert!(!ddb::put_decision_if_open(db, &stale).await.unwrap());
    assert_eq!(e.decision(1060).await.0, "rejected");
    // Open rows are overwritten as usual.
    ddb::transition(db, &[1060], &["rejected"], "pending", "user:admin", 10).await.unwrap();
    assert!(ddb::put_decision_if_open(db, &stale).await.unwrap());
    assert_eq!(e.decision(1060).await.0, "proposed");
}
