//! Full sync + evaluation against mock *arrs (SPEC §5.1, §4.3, §6.2).

mod common;

use common::arr::{self, Row};
use predatarr::db::library as lib;
use predatarr::rules::kinds::{AUDIO, MISSING, SUBTITLE};

fn row(status: &str, kinds: u8, inferred: bool, blocked: Option<&str>) -> Row {
    Row { status: status.into(), kinds: kinds.into(), inferred, blocked: blocked.map(Into::into) }
}

#[tokio::test]
async fn radarr_library_yields_the_expected_findings() {
    let app = common::app_with_user(&[]).await;
    let server = arr::radarr().await;
    let id = arr::add_instance(&app.state, "radarr", &server.uri()).await;
    let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
    let report = app.state.hunt.sync_now(&inst).await.unwrap();
    assert_eq!(report.skipped, 1, "the id-0 record is skipped");
    assert_eq!(report.items, 13);

    let f = arr::findings(&app.state, id).await;
    let expect = [
        ("Eng Only", row("violation", SUBTITLE, false, None)),
        ("Dual", row("ok", 0, false, None)),
        ("Und German Release", row("ok", 0, true, None)),
        ("Und Nothing", row("unknown", 0, false, None)),
        ("External Forced", row("violation", SUBTITLE, false, None)),
        ("External Full", row("ok", 0, false, None)),
        ("Anime", row("ok", 0, false, None)),
        ("French", row("violation", AUDIO, false, None)),
        ("Missing", row("missing", MISSING, false, None)),
        ("Unreleased", row("excluded", 0, false, None)),
        ("Tagged Exclude", row("excluded", 0, false, None)),
        ("French Frozen", row("violation", AUDIO, false, Some("upgrades_disabled"))),
        ("Unmonitored", row("excluded", 0, false, None)),
    ];
    for (title, want) in expect {
        assert_eq!(f.get(title), Some(&want), "{title}");
    }
    assert_eq!(f.len(), 13);

    // The sync recorded today's counts for the History charts.
    let today = predatarr::now() / predatarr::db::history::DAY_SECS;
    let snap = predatarr::db::history::daily_counts(&app.state.db, today, today, Some(id)).await.unwrap();
    let c = &snap[&today];
    assert_eq!((c.total, c.violation, c.missing, c.unknown, c.ok, c.excluded), (13, 4, 1, 1, 4, 3));
    assert_eq!((c.audio, c.subtitle, c.blocked), (2, 2, 1));

    // Read-only: M1 never POSTs.
    for req in server.received_requests().await.unwrap() {
        assert_eq!(req.method.as_str(), "GET", "{}", req.url);
    }
    // Movies whose embedded data already decides the target skip the extrafile call.
    let extra_calls: Vec<String> = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.url.path() == "/api/v3/extrafile")
        .map(|r| r.url.query().unwrap_or("").to_owned())
        .collect();
    assert!(!extra_calls.contains(&"movieId=2".to_owned()), "Dual is already ok: {extra_calls:?}");
    assert!(extra_calls.contains(&"movieId=5".to_owned()));
}

#[tokio::test]
async fn radarr_extrafiles_are_cached_for_a_day() {
    let app = common::app_with_user(&[]).await;
    let server = arr::radarr().await;
    let id = arr::add_instance(&app.state, "radarr", &server.uri()).await;
    let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();
    let count = |reqs: Vec<wiremock::Request>| reqs.iter().filter(|r| r.url.path() == "/api/v3/extrafile").count();
    let first = count(server.received_requests().await.unwrap());
    assert!(first > 0);
    app.state.hunt.sync_now(&inst).await.unwrap();
    assert_eq!(count(server.received_requests().await.unwrap()), first, "second sync reused the cache");
}

#[tokio::test]
async fn re_evaluation_writes_only_the_findings_that_changed() {
    let app = common::app_with_user(&[]).await;
    let db = &app.state.db;
    let server = arr::radarr().await;
    let id = arr::add_instance(&app.state, "radarr", &server.uri()).await;
    let inst = lib::get_instance(db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();
    let mut want = arr::findings(&app.state, id).await;
    want.remove("Eng Only");

    // Every row written long ago; one spoilt, one lost, one item no longer evaluable.
    sqlx::query("UPDATE finding SET evaluated_at = 0").execute(db).await.unwrap();
    let item = |title: &'static str| async move {
        sqlx::query_scalar::<_, i64>("SELECT id FROM item WHERE title = ?").bind(title).fetch_one(db).await.unwrap()
    };
    sqlx::query("UPDATE finding SET status = 'ok', kinds = 0 WHERE item_id = ?")
        .bind(item("French").await)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM finding WHERE item_id = ?").bind(item("Dual").await).execute(db).await.unwrap();
    sqlx::query("UPDATE item SET file_json = '{' WHERE id = ?").bind(item("Eng Only").await).execute(db).await.unwrap();
    app.state.hunt.evaluate(id).await.unwrap();

    assert_eq!(arr::findings(&app.state, id).await, want, "repaired, and the unevaluable item's finding is gone");
    let written: Vec<String> = sqlx::query_scalar(
        "SELECT i.title FROM finding f JOIN item i ON i.id = f.item_id WHERE f.evaluated_at > 0 ORDER BY i.title",
    )
    .fetch_all(db)
    .await
    .unwrap();
    assert_eq!(written, ["Dual", "French"], "unchanged findings are not rewritten");
}

/// The hourly sync of an unchanged library writes no item and no title again: rewriting them
/// all cost a large library tens of MB of WAL per hour.
#[tokio::test]
async fn an_unchanged_library_is_not_written_again() {
    let app = common::app_with_user(&[]).await;
    let db = &app.state.db;
    let server = arr::radarr().await;
    let id = arr::add_instance(&app.state, "radarr", &server.uri()).await;
    let inst = lib::get_instance(db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();
    sqlx::query("UPDATE item SET synced_at = 0").execute(db).await.unwrap();
    sqlx::query("UPDATE media_title SET synced_at = 0").execute(db).await.unwrap();
    sqlx::query("UPDATE title_alias SET fetched_at = 0 WHERE source = 'arr'").execute(db).await.unwrap();
    let items = lib::item_count(db, id).await.unwrap();

    app.state.hunt.sync_now(&inst).await.unwrap();
    let rewritten = |sql: &'static str| async move { sqlx::query_scalar::<_, i64>(sql).fetch_one(db).await.unwrap() };
    assert_eq!(rewritten("SELECT COUNT(*) FROM item WHERE synced_at > 0").await, 0);
    assert_eq!(rewritten("SELECT COUNT(*) FROM media_title WHERE synced_at > 0").await, 0);
    assert_eq!(rewritten("SELECT COUNT(*) FROM title_alias WHERE fetched_at > 0 AND source = 'arr'").await, 0);
    assert_eq!(lib::item_count(db, id).await.unwrap(), items, "nothing was deleted either");
}

#[tokio::test]
async fn sonarr_library_and_partial_failures() {
    let app = common::app_with_user(&[]).await;
    let server = arr::sonarr(false).await;
    let id = arr::add_instance(&app.state, "sonarr", &server.uri()).await;
    let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();

    let f = arr::findings(&app.state, id).await;
    assert_eq!(f.get("The Show S01E01"), Some(&row("ok", 0, false, None)), "eng + external de.srt");
    assert_eq!(f.get("The Show S01E02"), Some(&row("missing", MISSING, false, None)));
    assert_eq!(f.get("The Show S01E03"), Some(&row("excluded", 0, false, None)), "airs in the future");
    assert_eq!(f.get("The Show S01E04"), Some(&row("violation", AUDIO, false, None)));
    assert_eq!(f.get("Other Show S01E01"), Some(&row("ok", 0, false, None)));

    // Series 2 now fails: its episodes must survive the next full sync.
    let failing = arr::sonarr(true).await;
    sqlx::query("UPDATE instance SET base_url = ? WHERE id = ?")
        .bind(failing.uri())
        .bind(id)
        .execute(&app.state.db)
        .await
        .unwrap();
    let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
    let report = app.state.hunt.sync_now(&inst).await.unwrap();
    assert_eq!(report.failed_series, 1);
    let f = arr::findings(&app.state, id).await;
    assert!(f.contains_key("Other Show S01E01"), "kept despite the failed fetch");
    assert_eq!(f.len(), 5);
}

#[tokio::test]
async fn auth_failure_pauses_the_instance() {
    let app = common::app_with_user(&[]).await;
    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::any())
        .respond_with(wiremock::ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let id = arr::add_instance(&app.state, "radarr", &server.uri()).await;
    let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
    let err = app.state.hunt.sync_now(&inst).await.unwrap_err();
    assert_eq!(err.code(), "instance_auth_failed");
    let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
    assert_eq!(inst.paused_reason.as_deref(), Some("auth_failed"));
    let cp = lib::get_checkpoint(&app.state.db, id).await.unwrap();
    assert_eq!((cp.last_sync_ok, cp.last_sync_error.as_deref()), (Some(false), Some("instance_auth_failed")));
}

#[tokio::test]
async fn wrong_app_and_old_versions_are_rejected() {
    let app = common::app_with_user(&[]).await;
    for (status, code) in [
        (serde_json::json!({ "appName": "Sonarr", "version": "4.0.0" }), "unsupported_version"),
        (serde_json::json!({ "appName": "Radarr", "version": "4.7.5" }), "unsupported_version"),
    ] {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::path("/api/v3/system/status"))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(status))
            .mount(&server)
            .await;
        let id = arr::add_instance(&app.state, "radarr", &server.uri()).await;
        let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
        assert_eq!(app.state.hunt.sync_now(&inst).await.unwrap_err().code(), code);
        lib::delete_instance(&app.state.db, id).await.unwrap();
    }
}

#[tokio::test]
async fn a_series_type_picks_the_target_of_its_episodes() {
    let app = common::app_with_user(&[]).await;
    let server = arr::sonarr(false).await;
    // Series 2 is an anime; priority 1 beats the fixture listing.
    let mut series = arr::fixture("sonarr", "series");
    series[0]["seriesType"] = "standard".into();
    series[1]["seriesType"] = "Anime".into();
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/api/v3/series"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(series))
        .with_priority(1)
        .mount(&server)
        .await;
    let id = arr::add_instance(&app.state, "sonarr", &server.uri()).await;
    let default = lib::list_targets(&app.state.db).await.unwrap()[0].id;
    let anime_def = serde_json::json!({ "name": "Anime", "accept": [{ "audio": { "any_of": ["jpn"] } }] });
    let anime = lib::insert_target(&app.state.db, "Anime", &anime_def.to_string(), 1).await.unwrap().unwrap();
    let rows = |anime_type: Option<&str>| {
        vec![
            lib::AssignmentRow { arr_tag_id: None, series_type: anime_type.map(Into::into), target_id: Some(anime) },
            lib::AssignmentRow { arr_tag_id: None, series_type: None, target_id: Some(default) },
        ]
    };
    lib::set_assignments(&app.state.db, id, &rows(Some("anime"))).await.unwrap();
    let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();

    let used = || async {
        sqlx::query_as::<_, (String, Option<String>, Option<i64>)>(
            "SELECT i.title, i.series_type, f.target_id FROM item i JOIN finding f ON f.item_id = i.id
             WHERE i.instance_id = ? GROUP BY i.title ORDER BY i.title",
        )
        .bind(id)
        .fetch_all(&app.state.db)
        .await
        .unwrap()
    };
    assert_eq!(
        used().await,
        [
            ("Other Show".to_owned(), Some("anime".to_owned()), Some(anime)),
            ("The Show".to_owned(), Some("standard".to_owned()), Some(default)),
        ]
    );

    // Items synced before the column existed take the type from the library browser's copy.
    sqlx::query("UPDATE item SET series_type = NULL").execute(&app.state.db).await.unwrap();
    let migration = include_str!("../migrations/0049_assignment_series_type.sql");
    let backfill = &migration[migration.find("UPDATE item").unwrap()..];
    sqlx::query(backfill).execute(&app.state.db).await.unwrap();
    assert_eq!(used().await[0].1.as_deref(), Some("anime"));

    // The rule limited to another type leaves the anime on the default; evaluating again moves it.
    lib::set_assignments(&app.state.db, id, &rows(Some("daily"))).await.unwrap();
    app.state.hunt.evaluate_soon(vec![id]).await.unwrap();
    for _ in 0..100 {
        if used().await.iter().all(|r| r.2 == Some(default)) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the anime was not moved to the default target: {:?}", used().await);
}
