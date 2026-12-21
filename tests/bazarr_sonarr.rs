//! Subtitles through Bazarr for Sonarr episodes: Bazarr is asked per episode and
//! language, and Sonarr needs no rescan because predatarr reads the folder.

use crate::common;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use common::arr::{self, fixture};
use common::bazarr;
use predatarr::db::hunts as hdb;
use predatarr::db::library as lib;
use predatarr::settings::InstanceSettings;
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn an_episode_gets_its_subtitle_through_bazarr() {
    let app = common::app_with_user(&[]).await;
    let has_srt = Arc::new(Mutex::new(false));
    let server = arr::sonarr_with(false, Some(has_srt.clone())).await;
    let series = fixture("sonarr", "series").as_array().unwrap()[0].clone();
    Mock::given(method("GET"))
        .and(path("/api/v3/series/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(series))
        .mount(&server)
        .await;
    let id = arr::add_instance(&app.state, "sonarr", &server.uri()).await;

    let bz_server = MockServer::start().await;
    let bz = bazarr::mount(&bz_server).await;
    bz.set(|s| {
        s.episodes.insert(11, (1, 1, vec!["de"]));
    });
    let enc = app.state.key.encrypt(bazarr::KEY.as_bytes(), &predatarr::db::bazarr::api_key_aad(id));
    predatarr::db::bazarr::put(&app.state.db, id, &format!("{}/", bz_server.uri()), &enc, true, predatarr::now())
        .await
        .unwrap();
    let settings = InstanceSettings::default()
        .patched(&json!({ "subtitle_fix": "bazarr", "batch_missing": 0, "batch_upgrade": 0, "hunt_quality": false }))
        .unwrap();
    sqlx::query("UPDATE instance SET settings_json = ? WHERE id = ?")
        .bind(serde_json::to_string(&settings).unwrap())
        .bind(id)
        .execute(&app.state.db)
        .await
        .unwrap();
    let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();

    let pilot: i64 = sqlx::query_scalar("SELECT id FROM item WHERE kind = 'episode' AND arr_id = 11")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    let status = |item: i64| {
        let db = app.state.db.clone();
        async move {
            sqlx::query_scalar::<_, String>("SELECT status FROM finding WHERE item_id = ?")
                .bind(item)
                .fetch_one(&db)
                .await
                .unwrap()
        }
    };
    assert_eq!(status(pilot).await, "violation", "no German subtitle next to the pilot yet");

    let mut plan = VecDeque::new();
    app.state.hunt.tick(&inst, &settings, &mut plan, true).await.unwrap();
    assert_eq!(bz.patches(), ["/api/episodes/subtitles?seriesid=1&episodeid=11&language=de&forced=False&hi=False"]);
    let hunts = hdb::list_hunts(&app.state.db, &hdb::HuntFilter { instance: Some(id), ..Default::default() }, 10)
        .await
        .unwrap();
    assert_eq!((hunts[0].command.as_str(), hunts[0].state.as_str()), ("BazarrSearch", "dispatched"));

    // Bazarr wrote the subtitle next to the file; Sonarr's folder listing shows it.
    *has_srt.lock().unwrap() = true;
    sqlx::query("UPDATE hunt SET dispatched_at = dispatched_at - 120").execute(&app.state.db).await.unwrap();
    app.state.hunt.tick(&inst, &settings, &mut plan, false).await.unwrap();
    assert_eq!(status(pilot).await, "ok");
    let hunts = hdb::list_hunts(&app.state.db, &hdb::HuntFilter { instance: Some(id), ..Default::default() }, 10)
        .await
        .unwrap();
    assert_eq!(hunts[0].state, "completed");
    assert_eq!(hunts[0].outcome()["still_violating"], 0);
    let state: String = sqlx::query_scalar("SELECT state FROM item_hunt WHERE item_id = ?")
        .bind(pilot)
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(state, "resolved");
    let commands: Vec<serde_json::Value> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.method.as_str() == "POST")
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect();
    assert!(commands.is_empty(), "Sonarr was sent no command: {commands:?}");
}
