//! Full sync + evaluation against mock *arrs (SPEC §5.1, §4.3, §6.2).

use crate::common;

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

/// The same for Sonarr, whose external subtitles are read with every sync: a date kept with them
/// changed every episode of the library every time.
#[tokio::test]
async fn an_unchanged_series_library_is_not_written_again() {
    let app = common::app_with_user(&[]).await;
    let db = &app.state.db;
    let server = arr::sonarr(false).await;
    let id = arr::add_instance(&app.state, "sonarr", &server.uri()).await;
    let inst = lib::get_instance(db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();
    sqlx::query("UPDATE item SET synced_at = 0").execute(db).await.unwrap();
    // The next sync comes in another second.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    app.state.hunt.sync_now(&inst).await.unwrap();
    let rewritten: Vec<(String, i64)> =
        sqlx::query_as("SELECT title, episode FROM item WHERE synced_at > 0").fetch_all(db).await.unwrap();
    assert!(rewritten.is_empty(), "{rewritten:?}");
    assert_eq!(
        arr::findings(&app.state, id).await["The Show S01E01"],
        row("ok", 0, false, None),
        "eng + external de.srt"
    );
}

/// A new target takes subtitles it cannot see for missing ones. A request that fails once must not
/// turn a file with its subtitle beside it into one the hunt replaces.
#[tokio::test]
async fn subtitles_that_cannot_be_read_stay_as_last_known() {
    for (kind, path, title) in
        [("radarr", "/api/v3/extrafile", "External Full"), ("sonarr", "/api/v3/filesystem", "The Show S01E01")]
    {
        let app = common::app_with_user(&[]).await;
        let db = &app.state.db;
        let server = if kind == "radarr" { arr::radarr().await } else { arr::sonarr(false).await };
        let id = arr::add_instance(&app.state, kind, &server.uri()).await;
        sqlx::query(
            "UPDATE target SET definition_json = json_set(definition_json, '$.undetermined_subtitles', 'fail')",
        )
        .execute(db)
        .await
        .unwrap();
        let inst = lib::get_instance(db, id).await.unwrap().unwrap();
        app.state.hunt.sync_now(&inst).await.unwrap();
        assert_eq!(arr::findings(&app.state, id).await[title], row("ok", 0, false, None), "{kind}");

        // A day later (the movies' lists are kept that long) the *arr fails to list them.
        let again = arr::broken_at(kind, path).await;
        sqlx::query("UPDATE instance SET base_url = ?").bind(again.uri()).execute(db).await.unwrap();
        sqlx::query(
            "UPDATE item SET file_json = json_set(file_json, '$.external_fetched_at', 1)
             WHERE json_extract(file_json, '$.external_fetched_at') IS NOT NULL",
        )
        .execute(db)
        .await
        .unwrap();
        let inst = lib::get_instance(db, id).await.unwrap().unwrap();
        let report = app.state.hunt.sync_now(&inst).await.unwrap();
        assert!(report.extras_failed > 0, "{kind}: {report:?}");
        assert_eq!(arr::findings(&app.state, id).await[title], row("ok", 0, false, None), "{kind}: known before");
        // Another file is another matter: nothing is known of the subtitles beside it.
        sqlx::query("UPDATE item SET file_json = json_set(file_json, '$.file_id', 999999) WHERE file_json IS NOT NULL")
            .execute(db)
            .await
            .unwrap();
        app.state.hunt.sync_now(&inst).await.unwrap();
        assert_eq!(arr::findings(&app.state, id).await[title].status, "violation", "{kind}: a new file");
    }
}

/// Sonarr on Windows: the folder of a file ends in a backslash, for its listing as well.
#[tokio::test]
async fn external_subtitles_are_found_on_windows() {
    let app = common::app_with_user(&[]).await;
    let server = wiremock::MockServer::start().await;
    let get = |path: &'static str, key: &'static str, value: &'static str| {
        wiremock::Mock::given(wiremock::matchers::method("GET"))
            .and(wiremock::matchers::path(path))
            .and(wiremock::matchers::query_param(key, value))
    };
    let mut files = arr::fixture("sonarr", "episodefile_1");
    for f in files.as_array_mut().unwrap() {
        let name = f["relativePath"].as_str().unwrap().rsplit('/').next().unwrap().to_owned();
        f["relativePath"] = format!(r"Season 01\{name}").into();
        f["path"] = format!(r"D:\TV\The Show\Season 01\{name}").into();
    }
    let ok = |body: serde_json::Value| wiremock::ResponseTemplate::new(200).set_body_json(body);
    arr::meta(&server, "sonarr").await;
    let mut series = arr::fixture("sonarr", "series");
    series.as_array_mut().unwrap().truncate(1);
    wiremock::Mock::given(wiremock::matchers::path("/api/v3/series")).respond_with(ok(series)).mount(&server).await;
    get("/api/v3/episode", "seriesId", "1").respond_with(ok(arr::fixture("sonarr", "episode_1"))).mount(&server).await;
    get("/api/v3/episodefile", "seriesId", "1").respond_with(ok(files)).mount(&server).await;
    get("/api/v3/filesystem", "path", r"D:\TV\The Show\Season 01\")
        .respond_with(ok(arr::fixture("sonarr", "filesystem_1")))
        .mount(&server)
        .await;
    let id = arr::add_instance(&app.state, "sonarr", &server.uri()).await;
    let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();
    let f = arr::findings(&app.state, id).await;
    assert_eq!(f["The Show S01E01"], row("ok", 0, false, None), "eng + external de.srt");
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

/// What the release filter judges sizes and words with (docs/specs/release-filter.md §4.4, §4.5).
#[tokio::test]
async fn runtimes_and_the_limits_of_the_arr_are_kept() {
    use serde_json::json;
    use wiremock::matchers::{method, path};
    let app = common::app_with_user(&[]).await;
    let db = &app.state.db;
    let (radarr, sonarr) = (arr::radarr().await, arr::sonarr(false).await);
    for (at, body) in [
        (
            "/api/v3/qualitydefinition",
            json!([{ "id": 1, "quality": { "id": 3, "name": "WEBDL-1080p" }, "minSize": 10.3, "maxSize": null }]),
        ),
        ("/api/v3/config/indexer", json!({ "id": 1, "maximumSize": 9000 })),
        (
            "/api/v3/releaseprofile",
            json!([{ "id": 2, "name": "Words", "enabled": true, "required": [], "ignored": ["cam"], "indexerId": 0, "tags": [] }]),
        ),
    ] {
        wiremock::Mock::given(method("GET"))
            .and(path(at))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(body))
            .mount(&radarr)
            .await;
    }
    let mut limits = Vec::new();
    for (kind, server) in [("radarr", &radarr), ("sonarr", &sonarr)] {
        let id = arr::add_instance(&app.state, kind, &server.uri()).await;
        let inst = lib::get_instance(db, id).await.unwrap().unwrap();
        app.state.hunt.sync_now(&inst).await.unwrap();
        let raw: String = sqlx::query_scalar("SELECT limits_json FROM arr_cache WHERE instance_id = ?")
            .bind(id)
            .fetch_one(db)
            .await
            .unwrap();
        limits.push(serde_json::from_str::<serde_json::Value>(&raw).unwrap());
    }
    assert_eq!(limits[0]["sizes"], json!([{ "quality": "WEBDL-1080p", "min": 10.3, "max": null }]));
    assert_eq!(limits[0]["maximum_size"], 9000);
    assert_eq!(limits[0]["release_profiles"][0]["ignored"], json!(["cam"]));
    // An *arr that does not answer: nothing is judged by them.
    assert_eq!(limits[1], json!({ "sizes": null, "maximum_size": null, "release_profiles": null }));

    let known = async |title: &str| -> (Option<i64>, bool) {
        sqlx::query_as("SELECT runtime, renumbered FROM item WHERE ? IN (title, episode_title)")
            .bind(title)
            .fetch_one(db)
            .await
            .unwrap()
    };
    assert_eq!(known("Eng Only").await.0, Some(97));
    assert_eq!(known("French").await.0, None, "the *arr lists none");
    assert_eq!(known("Pilot").await, (Some(50), false));
    assert_eq!(known("Second").await, (Some(45), false), "the series' runtime");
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
    for _ in 0..600 {
        if used().await.iter().all(|r| r.2 == Some(default)) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the anime was not moved to the default target: {:?}", used().await);
}

/// Fillers that make the stored library much larger than the mock's 13 items.
async fn add_fillers(db: &sqlx::SqlitePool, instance: i64, n: i64) {
    for i in 0..n {
        sqlx::query(
            "INSERT INTO item (instance_id, kind, arr_id, title, sort_title, monitored, available, synced_at)
             VALUES (?, 'movie', ?, 'Filler', 'filler', 1, 1, 0)",
        )
        .bind(instance)
        .bind(10_000 + i)
        .execute(db)
        .await
        .unwrap();
    }
}

#[test]
fn only_a_big_and_large_loss_counts_as_shrunk() {
    use predatarr::hunt::sync::shrunk;
    assert!(shrunk(56_000, 0));
    assert!(shrunk(100, 49));
    assert!(!shrunk(100, 50), "half is a clean-up, not a failed read");
    assert!(!shrunk(24, 5), "a small library may change freely");
    assert!(!shrunk(0, 0));
}

#[tokio::test]
async fn a_far_smaller_library_answer_is_held_until_it_repeats_or_is_accepted() {
    let app = common::app_with_user(&[]).await;
    let db = &app.state.db;
    let server = arr::radarr().await;
    let id = arr::add_instance(&app.state, "radarr", &server.uri()).await;
    let inst = lib::get_instance(db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();
    add_fillers(db, id, 60).await;
    assert_eq!(lib::item_count(db, id).await.unwrap(), 73);

    // First short answer: nothing is applied and the report says so.
    let report = app.state.hunt.sync_now(&inst).await.unwrap();
    let held = report.held.expect("held");
    assert_eq!((held.returned, held.stored), (13, 73));
    assert_eq!(lib::item_count(db, id).await.unwrap(), 73);
    let cp = lib::get_checkpoint(db, id).await.unwrap();
    assert!(cp.last_sync_report.unwrap().contains("\"held\":{"));

    // The same answer again is believed.
    let report = app.state.hunt.sync_now(&inst).await.unwrap();
    assert!(report.held.is_none());
    assert_eq!(lib::item_count(db, id).await.unwrap(), 13);
    assert!(lib::get_held(db, id).await.unwrap().held_items.is_none());

    // A person can accept a held answer at once.
    add_fillers(db, id, 60).await;
    app.state.hunt.sync_now(&inst).await.unwrap();
    assert_eq!(lib::item_count(db, id).await.unwrap(), 73);
    assert!(lib::confirm_held(db, id).await.unwrap());
    app.state.hunt.sync_now(&inst).await.unwrap();
    assert_eq!(lib::item_count(db, id).await.unwrap(), 13);
    assert!(!lib::confirm_held(db, id).await.unwrap(), "nothing held any more");
}

/// The list `GET /api/v3/downloadclient` answers, changed by the test between syncs.
struct Clients(std::sync::Arc<std::sync::Mutex<serde_json::Value>>);
impl wiremock::Respond for Clients {
    fn respond(&self, _: &wiremock::Request) -> wiremock::ResponseTemplate {
        wiremock::ResponseTemplate::new(200).set_body_json(self.0.lock().unwrap().clone())
    }
}

#[tokio::test]
async fn a_changed_setup_makes_old_release_checks_stale_and_rearms_given_up_items() {
    use wiremock::matchers::{method, path};
    let app = common::app_with_user(&[]).await;
    let db = &app.state.db;
    let server = arr::radarr().await;
    let clients = std::sync::Arc::new(std::sync::Mutex::new(serde_json::json!([
        { "id": 1, "name": "SAB", "enable": true, "protocol": "usenet", "priority": 1 }
    ])));
    wiremock::Mock::given(method("GET"))
        .and(path("/api/v3/indexer"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(serde_json::json!([
            { "id": 1, "name": "Predatarr", "enableRss": true, "enableAutomaticSearch": true, "priority": 25,
              "protocol": "usenet", "implementation": "Newznab", "fields": [] }
        ])))
        .mount(&server)
        .await;
    wiremock::Mock::given(method("GET"))
        .and(path("/api/v3/downloadclient"))
        .respond_with(Clients(clients.clone()))
        .mount(&server)
        .await;
    let id = arr::add_instance(&app.state, "radarr", &server.uri()).await;
    let inst = lib::get_instance(db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();
    let first = lib::get_config(db, id).await.unwrap();
    assert!(first.config_print.is_some() && first.config_changed_at.is_none(), "{first:?}");

    // One exhausted item, one looping, and a release check of the exhausted one.
    let item: i64 = sqlx::query_scalar("SELECT id FROM item WHERE title = 'French'").fetch_one(db).await.unwrap();
    let other: i64 = sqlx::query_scalar("SELECT id FROM item WHERE title = 'Missing'").fetch_one(db).await.unwrap();
    for (i, state) in [(item, "exhausted"), (other, "looping")] {
        sqlx::query("INSERT OR REPLACE INTO item_hunt (item_id, state, attempts, looped_at) VALUES (?, ?, 3, 5)")
            .bind(i)
            .bind(state)
            .execute(db)
            .await
            .unwrap();
    }
    let now = predatarr::now();
    predatarr::db::probes::put(
        db,
        &predatarr::db::probes::CheckRow {
            item_id: item,
            checked_at: now - 5,
            file_id: sqlx::query_scalar(
                "SELECT COALESCE(json_extract(file_json, '$.file_id'), 0) FROM item WHERE id = ?",
            )
            .bind(item)
            .fetch_one(db)
            .await
            .unwrap(),
            verdict: "no_releases".into(),
            total: 0,
            better: 0,
            grabbable: 0,
            unverifiable: 0,
            detail_json: "{}".into(),
        },
    )
    .await
    .unwrap();
    let fresh = || async { predatarr::db::probes::fresh(db, id, now - 100).await.unwrap().len() };
    assert_eq!(fresh().await, 1);

    // The same setup again changes nothing.
    app.state.hunt.sync_now(&inst).await.unwrap();
    assert!(lib::get_config(db, id).await.unwrap().config_changed_at.is_none());
    assert_eq!(fresh().await, 1);

    // A download client's priority changes: automatic re-arm (on for a new instance).
    *clients.lock().unwrap() = serde_json::json!([
        { "id": 1, "name": "SAB", "enable": true, "protocol": "usenet", "priority": 5 }
    ]);
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    app.state.hunt.sync_now(&inst).await.unwrap();
    let changed = lib::get_config(db, id).await.unwrap();
    assert!(changed.config_changed_at.is_some() && !changed.rearm_pending);
    assert_eq!(fresh().await, 0, "a check from before the change is stale");
    let states: Vec<String> = sqlx::query_scalar("SELECT state FROM item_hunt WHERE item_id IN (?, ?)")
        .bind(item)
        .bind(other)
        .fetch_all(db)
        .await
        .unwrap();
    assert_eq!(states, ["idle", "idle"], "exhausted and looping items are armed again");
    let audit: String = sqlx::query_scalar("SELECT detail_json FROM audit WHERE action = 'instance_setup_changed'")
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(audit, r#"{"automatic":true,"rearmed":2}"#, "counts only");

    // With the option off the change waits for a person, who re-arms from the instance page.
    sqlx::query("UPDATE instance SET settings_json = json_set(settings_json, '$.rearm_on_config_change', json('false')) WHERE id = ?")
        .bind(id)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("UPDATE item_hunt SET state = 'exhausted' WHERE item_id = ?").bind(item).execute(db).await.unwrap();
    *clients.lock().unwrap() = serde_json::json!([]);
    let inst = lib::get_instance(db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();
    assert!(lib::get_config(db, id).await.unwrap().rearm_pending);
    let cookie = app.login().await;
    let list = app.send(common::get("/api/v1/instances").cookie(&cookie)).await;
    assert_eq!(list.body[0]["setup_change"]["pending"], true);
    assert_eq!(list.body[0]["setup_change"]["given_up"], 1);
    let reset = app
        .send(common::post(&format!("/api/v1/instances/{id}/reset-exhausted"), serde_json::json!({})).cookie(&cookie))
        .await;
    assert_eq!(reset.body["affected"], 1);
    assert!(!lib::get_config(db, id).await.unwrap().rearm_pending);
}

#[test]
fn only_many_files_gone_at_once_count_as_a_loss() {
    use predatarr::hunt::sync::files_lost_many;
    assert!(!files_lost_many(1000, 19), "a few deleted files change freely");
    assert!(files_lost_many(400, 20), "1 in 20 of the files");
    assert!(!files_lost_many(1000, 49));
    assert!(files_lost_many(1000, 50));
    assert!(files_lost_many(100_000, 500), "a large absolute number counts in a large library");
    assert!(!files_lost_many(100_000, 499));
    assert!(!files_lost_many(0, 0));
}

/// A Radarr whose movie list is `n` copies of the fixture's movie 1; ids up to `no_file` have no file.
async fn radarr_with_files(server: &wiremock::MockServer, n: i64, no_file: i64) {
    use wiremock::matchers::{method, path};
    server.reset().await;
    arr::meta(server, "radarr").await;
    let base = arr::fixture("radarr", "movie").as_array().unwrap().iter().find(|m| m["id"] == 1).unwrap().clone();
    let movies: Vec<serde_json::Value> = (1..=n)
        .map(|id| {
            let mut m = base.clone();
            m["id"] = id.into();
            m["title"] = format!("Film {id}").into();
            m["sortTitle"] = format!("film {id}").into();
            let with_file = id > no_file;
            m["hasFile"] = with_file.into();
            if with_file {
                m["movieFile"]["id"] = (1000 + id).into();
                m["movieFile"]["movieId"] = id.into();
            } else {
                m.as_object_mut().unwrap().remove("movieFile");
            }
            m
        })
        .collect();
    wiremock::Mock::given(method("GET"))
        .and(path("/api/v3/movie"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(movies))
        .mount(server)
        .await;
    wiremock::Mock::given(method("GET"))
        .and(path("/api/v3/extrafile"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(serde_json::json!([])))
        .mount(server)
        .await;
}

async fn with_file(db: &sqlx::SqlitePool, instance: i64) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM item WHERE instance_id = ? AND file_json IS NOT NULL")
        .bind(instance)
        .fetch_one(db)
        .await
        .unwrap()
}

#[tokio::test]
async fn many_files_gone_at_once_are_held_until_the_next_sync_agrees_or_it_is_accepted() {
    let app = common::app_with_user(&[]).await;
    let db = &app.state.db;
    let server = wiremock::MockServer::start().await;
    radarr_with_files(&server, 30, 0).await;
    let id = arr::add_instance(&app.state, "radarr", &server.uri()).await;
    let inst = lib::get_instance(db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();
    assert_eq!(with_file(db, id).await, 30);

    // The disk with every file is gone: the same 30 movies, none with a file. Held.
    radarr_with_files(&server, 30, 30).await;
    let report = app.state.hunt.sync_now(&inst).await.unwrap();
    let held = report.held.expect("held");
    assert_eq!((held.returned, held.stored, held.lost_files), (30, 30, 30));
    assert_eq!(with_file(db, id).await, 30, "nothing turned into a missing item");
    let problems = predatarr::sysmon::problems(db, std::path::Path::new("."), None).await.unwrap();
    let p = problems.iter().find(|p| p.kind == "library_held").expect("listed");
    assert_eq!(p.detail.as_deref(), Some("files"));

    // The next sync agrees: applied.
    let report = app.state.hunt.sync_now(&inst).await.unwrap();
    assert!(report.held.is_none());
    assert_eq!(with_file(db, id).await, 0);
    assert!(lib::get_held(db, id).await.unwrap().held_items.is_none());

    // Back, and gone again: a person accepts it at once.
    radarr_with_files(&server, 30, 0).await;
    app.state.hunt.sync_now(&inst).await.unwrap();
    assert_eq!(with_file(db, id).await, 30);
    radarr_with_files(&server, 30, 30).await;
    assert!(app.state.hunt.sync_now(&inst).await.unwrap().held.is_some());
    assert!(lib::confirm_held(db, id).await.unwrap());
    assert!(app.state.hunt.sync_now(&inst).await.unwrap().held.is_none());
    assert_eq!(with_file(db, id).await, 0);
}

#[tokio::test]
async fn a_few_files_gone_change_freely() {
    let app = common::app_with_user(&[]).await;
    let db = &app.state.db;
    let server = wiremock::MockServer::start().await;
    radarr_with_files(&server, 30, 0).await;
    let id = arr::add_instance(&app.state, "radarr", &server.uri()).await;
    let inst = lib::get_instance(db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();
    // 19 files gone: below the floor, applied at once.
    radarr_with_files(&server, 30, 19).await;
    let report = app.state.hunt.sync_now(&inst).await.unwrap();
    assert!(report.held.is_none());
    assert_eq!(with_file(db, id).await, 11);
}
