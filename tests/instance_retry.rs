//! An instance paused because the *arr refused the key is tried again on a timer (1 h, 6 h, 24 h),
//! resumes on a good answer, and a pause by hand is never touched (SPEC §7.6).

use crate::common;

use common::arr;
use predatarr::db::library as lib;
use predatarr::notify::{Event, Kind, message};
use predatarr::sysmon;
use wiremock::{Mock, ResponseTemplate, matchers::any};

async fn row(app: &common::TestApp, id: i64) -> lib::InstanceRow {
    lib::get_instance(&app.state.db, id).await.unwrap().unwrap()
}

async fn retries(app: &common::TestApp, id: i64) -> i64 {
    sqlx::query_scalar("SELECT auth_retries FROM instance WHERE id = ?")
        .bind(id)
        .fetch_one(&app.state.db)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_refused_key_is_tried_again_on_a_timer_and_resumes() {
    let app = common::app(&[]).await;
    let server = arr::radarr().await;
    let id = arr::add_instance(&app.state, "radarr", &server.uri()).await;
    let db = &app.state.db;
    let now = 1_000_000;

    // The first refusal pauses it and sets the first retry an hour on.
    assert!(lib::pause_for_auth(db, id, now).await.unwrap(), "a running instance is paused");
    let r = row(&app, id).await;
    assert_eq!((r.paused_reason.as_deref(), r.auth_retry_at), (Some("auth_failed"), Some(now + 3600)));
    assert_eq!(retries(&app, id).await, 1);

    // The *arr still refuses: the next try is 6 h on, then every 24 h.
    server.reset().await;
    Mock::given(any()).respond_with(ResponseTemplate::new(401)).mount(&server).await;
    let sup = &app.state.hunt;
    assert!(!sup.retry_auth(&row(&app, id).await, now + 3600).await);
    assert_eq!(row(&app, id).await.auth_retry_at, Some(now + 3600 + 21_600));
    assert!(!sup.retry_auth(&row(&app, id).await, now + 30_000).await);
    assert_eq!(row(&app, id).await.auth_retry_at, Some(now + 30_000 + 86_400));
    assert!(!sup.retry_auth(&row(&app, id).await, now + 200_000).await);
    assert_eq!(row(&app, id).await.auth_retry_at, Some(now + 200_000 + 86_400));
    assert_eq!(retries(&app, id).await, 4);

    // No answer at all says nothing about the key: an hour on, the step stays.
    server.reset().await;
    Mock::given(any()).respond_with(ResponseTemplate::new(503)).mount(&server).await;
    assert!(!sup.retry_auth(&row(&app, id).await, now + 300_000).await);
    assert_eq!(row(&app, id).await.auth_retry_at, Some(now + 300_000 + 3600));
    assert_eq!(retries(&app, id).await, 4);

    // The problem list shows the pause, and the API the next try.
    let problems = sysmon::problems(db, std::path::Path::new("."), None).await.unwrap();
    assert!(problems.iter().any(|p| p.kind == "instance_paused" && p.detail.as_deref() == Some("auth_failed")));

    // The key works again (rotated back, or a proxy stopped refusing): resumed, count reset.
    server.reset().await;
    let server2 = arr::radarr().await;
    sqlx::query("UPDATE instance SET base_url = ? WHERE id = ?")
        .bind(server2.uri())
        .bind(id)
        .execute(db)
        .await
        .unwrap();
    assert!(sup.retry_auth(&row(&app, id).await, now + 400_000).await);
    let r = row(&app, id).await;
    assert_eq!((r.paused_reason, r.auth_retry_at), (None, None));
    assert_eq!(retries(&app, id).await, 0);
}

#[tokio::test]
async fn a_pause_by_hand_is_never_retried_or_overwritten() {
    let app = common::app(&[]).await;
    let server = arr::radarr().await;
    let id = arr::add_instance(&app.state, "radarr", &server.uri()).await;
    let db = &app.state.db;
    lib::set_paused(db, id, Some("user")).await.unwrap();
    // A refusal seen while paused by hand (a one-off sync) leaves the pause as the user set it.
    assert!(!lib::pause_for_auth(db, id, 10).await.unwrap());
    let r = row(&app, id).await;
    assert_eq!((r.paused_reason.as_deref(), r.auth_retry_at), (Some("user"), None));
    // A retry that comes anyway lifts nothing.
    assert!(!app.state.hunt.retry_auth(&r, 20).await);
    assert_eq!(row(&app, id).await.paused_reason.as_deref(), Some("user"));

    // Resume by hand after a key pause clears the retry state.
    lib::set_paused(db, id, None).await.unwrap();
    assert!(lib::pause_for_auth(db, id, 10).await.unwrap());
    assert!(!lib::pause_for_auth(db, id, 20).await.unwrap(), "already paused for the key: not told twice");
    lib::set_paused(db, id, None).await.unwrap();
    assert_eq!((row(&app, id).await.auth_retry_at, retries(&app, id).await), (None, 0));
}

#[tokio::test]
async fn a_worker_tries_an_old_key_pause_at_once_and_resumes() {
    let app = common::app(&[]).await;
    let server = arr::radarr().await;
    let id = arr::add_instance(&app.state, "radarr", &server.uri()).await;
    // Paused before timed retries existed: no retry time.
    sqlx::query("UPDATE instance SET paused_reason = 'auth_failed' WHERE id = ?")
        .bind(id)
        .execute(&app.state.db)
        .await
        .unwrap();
    app.state.hunt.start(id);
    let mut resumed = false;
    for _ in 0..1200 {
        if row(&app, id).await.paused_reason.is_none() {
            resumed = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    app.state.hunt.stop(id);
    assert!(resumed, "the worker tried the key and lifted the pause");
}

#[test]
fn the_messages_hold_fixed_text_and_the_instance_name_only() {
    let m =
        |k: Kind, d: &'static str, n: u32| message(&Event::new(k).instance(1).detail(d), n, Some("Sonarr"), None, 1);
    let paused = m(Kind::InstancePaused, "auth", 1);
    assert_eq!(
        paused.body,
        "Sonarr refused the API key and is paused. predatarr tries the key again after 1 h, 6 h, then daily."
    );
    assert!(paused.urgent);
    assert_eq!(m(Kind::InstancePaused, "unreachable", 1).body, "Sonarr does not answer. Hunting waits until it does.");
    assert_eq!(m(Kind::InstanceBack, "retry", 1).body, "Sonarr accepted the API key again and is no longer paused.");
    assert_eq!(m(Kind::InstanceBack, "reachable", 1).body, "Sonarr answers again.");
    assert_eq!(
        m(Kind::ArrHealthGate, "download_client", 1).body,
        "Sonarr reports no working download client: automatic searches wait."
    );
    assert_eq!(
        m(Kind::ArrHealthGate, "import", 1).body,
        "Sonarr reports that it cannot import: automatic searches wait."
    );
    assert_eq!(
        m(Kind::LibraryHeld, "files", 1).body,
        "Sonarr reported many files missing at once. The library is not updated until the next sync agrees or you accept it."
    );
    let ix = message(&Event::new(Kind::IndexerDisabled), 2, None, None, 1);
    assert_eq!(ix.body, "2 indexers refused the credentials and are tried again later.");
}

#[tokio::test]
async fn the_problem_list_names_a_health_gate_that_holds_searches_back() {
    let app = common::app(&[]).await;
    let server = arr::radarr().await;
    let id = arr::add_instance(&app.state, "radarr", &server.uri()).await;
    let db = &app.state.db;
    let items = r#"[{"source":"IndexerSearchCheck","type":"warning","message":"No indexers","wiki_url":null}]"#;
    predatarr::db::arrcfg::put_health(db, id, items, 1).await.unwrap();
    let problems = sysmon::problems(db, std::path::Path::new("."), None).await.unwrap();
    let gate = problems.iter().find(|p| p.kind == "arr_health_gate").expect("listed");
    assert_eq!((gate.subject.as_deref(), gate.detail.as_deref()), (Some("radarr"), Some("indexers")));
    // Switched off, the list holds nothing back and is no problem.
    let off = serde_json::to_string(
        &predatarr::settings::InstanceSettings::default()
            .patched(&serde_json::json!({ "health_gate": false }))
            .unwrap(),
    )
    .unwrap();
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?").bind(off).bind(id).execute(db).await.unwrap();
    let problems = sysmon::problems(db, std::path::Path::new("."), None).await.unwrap();
    assert!(!problems.iter().any(|p| p.kind == "arr_health_gate"));
}
