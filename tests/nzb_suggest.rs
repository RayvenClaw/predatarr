//! Suggested names, folders and posters for saved NZBs (docs/specs/nzb-library.md, Suggestions).
//! Entries are stored directly: the rest of the chain is covered by `nzb_library_api.rs`.

use crate::common;

use axum::http::StatusCode;
use common::*;
use predatarr::db::nzb_library::{self as db, NewEntry};
use serde_json::{Value, json};

const JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10, b'J', b'F', b'I', b'F', 0, 1];

async fn save(app: &TestApp, name: &str, n: u8) -> i64 {
    let digest = [n; 32];
    let new = NewEntry {
        name,
        indexer: Some("idx"),
        digest: &digest,
        files: 1,
        posted_bytes: 1,
        nzb_bytes: 1,
        password_enc: None,
        body_enc: b"x",
    };
    match db::insert(&app.state.db, &new, 1).await.unwrap() {
        db::Inserted::New(id) | db::Inserted::Existing(id) => id,
        db::Inserted::Full => panic!("library full"),
    }
}

async fn preview(app: &TestApp, cookie: &str, body: Value) -> Value {
    let r = app.send(post("/api/v1/nzb-library/suggest", body).cookie(cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    r.body
}

#[tokio::test]
async fn the_preview_proposes_and_changes_nothing() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let a = save(&app, "The.Show.2019.S01E02.German.DL.1080p.WEB.h264-GRP", 1).await;
    let b = save(&app, "The.Great.Film.2019.GERMAN.2160p.UHD.BluRay.x265-GRP", 2).await;
    save(&app, "Already Clean (2010) 1080p BluRay", 3).await;
    save(&app, "some.random.upload.x264", 4).await;

    let p = preview(&app, &cookie, json!({})).await;
    let items = p["items"].as_array().unwrap();
    let find = |id: i64| items.iter().find(|i| i["id"] == id).unwrap();
    assert_eq!(find(a)["suggested_name"], "The Show S01E02 1080p WEB-DL");
    assert_eq!(find(a)["folder_name"], "The Show");
    assert_eq!(find(a)["folder_id"], Value::Null, "a new folder");
    assert_eq!(find(b)["suggested_name"], "The Great Film (2019) 2160p BluRay");
    assert_eq!(find(b)["folder_name"], Value::Null, "movies stay put by default");
    assert_eq!(items.len(), 2, "clean and unreadable names propose nothing");
    assert_eq!(p["recognised"], 3);
    assert_eq!(p["new_folders"], 1);

    let by_year = preview(&app, &cookie, json!({ "movie_folders": "year" })).await;
    let fb = by_year["items"].as_array().unwrap().iter().find(|i| i["id"] == b).unwrap().clone();
    assert_eq!(fb["folder_name"], "Movies 2019");
    // The clean one is filed too (Movies 2010): a clean name needs no rename, not no folder.
    assert_eq!(by_year["new_folders"], 3);

    let names: Vec<String> = db::list(&app.state.db).await.unwrap().into_iter().map(|e| e.name).collect();
    assert!(names.contains(&"The.Show.2019.S01E02.German.DL.1080p.WEB.h264-GRP".to_owned()));
    let none = app.send(post("/api/v1/nzb-library/suggest", json!({ "ids": [a] })).cookie(&cookie)).await;
    assert_eq!(none.body["items"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn apply_renames_files_one_folder_per_series_and_is_audited_without_names() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let a = save(&app, "The.Show.S01E01.1080p.WEB.h264-GRP", 1).await;
    let b = save(&app, "The.Show.S01E02.1080p.WEB.h264-GRP", 2).await;
    let c = save(&app, "Other.Show.S02E05.720p.HDTV.x264-X", 3).await;
    let kept = save(&app, "Third.Show.S01E01.720p.HDTV.x264-X", 4).await;
    let mine = app
        .send(post("/api/v1/nzb-library/folders", json!({ "name": "Mine", "parent_id": null })).cookie(&cookie))
        .await
        .body["id"]
        .as_i64()
        .unwrap();
    let moved =
        app.send(post(&format!("/api/v1/nzb-library/{kept}/move"), json!({ "folder_id": mine })).cookie(&cookie)).await;
    assert_eq!(moved.status, StatusCode::OK);
    // A folder that exists already is reused, whatever its case or punctuation.
    let existing = app
        .send(post("/api/v1/nzb-library/folders", json!({ "name": "other show", "parent_id": null })).cookie(&cookie))
        .await
        .body["id"]
        .as_i64()
        .unwrap();

    let body = json!({ "ids": [a, b, c, kept], "rename": true, "folders": true, "posters": false });
    let r = app.send(post("/api/v1/nzb-library/suggest/apply", body.clone()).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(
        (r.body["renamed"].as_i64(), r.body["moved"].as_i64(), r.body["folders_created"].as_i64()),
        (Some(4), Some(3), Some(1))
    );
    let entries = db::list(&app.state.db).await.unwrap();
    let e = |id: i64| entries.iter().find(|e| e.id == id).unwrap().clone();
    assert_eq!(e(a).name, "The Show S01E01 1080p WEB-DL");
    assert_eq!(e(a).folder_id, e(b).folder_id, "one folder per series");
    assert_ne!(e(a).folder_id, db::UNSORTED);
    assert_eq!(e(c).folder_id, existing);
    assert_eq!(e(kept).folder_id, mine, "a folder the user chose is left alone");

    let again = preview(&app, &cookie, json!({})).await;
    assert!(again["items"].as_array().unwrap().is_empty(), "applied suggestions do not come back");
    let log = app.audit_actions().await;
    assert!(log.iter().any(|a| a == "nzb_library.suggest_apply"));
    let details: String =
        sqlx::query_scalar("SELECT group_concat(detail_json) FROM audit WHERE action = 'nzb_library.suggest_apply'")
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    assert!(!details.contains("Show"), "{details}");
}

#[tokio::test]
async fn rename_and_folders_can_be_left_out_and_input_is_checked() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let a = save(&app, "The.Show.S01E01.1080p.WEB.h264-GRP", 1).await;
    let only_folder = json!({ "ids": [a], "rename": false, "folders": true, "posters": false });
    let r = app.send(post("/api/v1/nzb-library/suggest/apply", only_folder).cookie(&cookie)).await;
    assert_eq!((r.body["renamed"].as_i64(), r.body["moved"].as_i64()), (Some(0), Some(1)));
    assert_eq!(db::get(&app.state.db, a).await.unwrap().unwrap().name, "The.Show.S01E01.1080p.WEB.h264-GRP");

    for bad in [
        json!({ "ids": [], "rename": true, "folders": true, "posters": true }),
        json!({ "ids": [0], "rename": true, "folders": true, "posters": true }),
        json!({ "ids": [1], "rename": true, "folders": true, "posters": true, "extra": 1 }),
        json!({ "ids": [1], "rename": true }),
    ] {
        let r = app.send(post("/api/v1/nzb-library/suggest/apply", bad).cookie(&cookie)).await;
        assert!(r.status.is_client_error(), "{}", r.raw);
    }
    for call in [
        post("/api/v1/nzb-library/suggest", json!({})),
        post(
            "/api/v1/nzb-library/suggest/apply",
            json!({ "ids": [1], "rename": true, "folders": true, "posters": true }),
        ),
    ] {
        assert_eq!(app.send(call).await.status, StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
async fn a_poster_comes_from_the_library_title_that_matches() {
    let dir = predatarr::testutil::tempdir().unwrap();
    let data = dir.path().to_str().unwrap().to_owned();
    let app = app_with_user(&[("PREDATARR_DATA_DIR", &data)]).await;
    let cookie = app.login().await;
    let radarr = arr::radarr().await;
    let instance = arr::add_instance(&app.state, "radarr", &radarr.uri()).await;
    for (arr_id, title, year) in [(1, "The Great Film", 2019), (2, "The Great Film", 1980)] {
        sqlx::query(
            "INSERT INTO library_title (instance_id, kind, arr_id, title, sort_title, year, monitored, images_json, detail_json, synced_at)
             VALUES (?, 'movie', ?, ?, lower(?), ?, 1, ?, '{}', 1)",
        )
        .bind(instance)
        .bind(arr_id)
        .bind(title)
        .bind(title)
        .bind(year)
        .bind(format!(r#"[{{"type":"poster","path":"/MediaCover/{arr_id}/poster.jpg","version":"v{arr_id}"}}]"#))
        .execute(&app.state.db)
        .await
        .unwrap();
        let folder = dir.path().join(format!("library-images/{instance}"));
        std::fs::create_dir_all(&folder).unwrap();
        let mut bytes = JPEG.to_vec();
        bytes.push(arr_id as u8);
        std::fs::write(folder.join(format!("m{arr_id}-poster-v{arr_id}")), bytes).unwrap();
    }
    let id = save(&app, "The.Great.Film.2019.GERMAN.2160p.UHD.BluRay.x265-GRP", 1).await;
    let other = save(&app, "No.Such.Film.2001.1080p.BluRay.x264-GRP", 2).await;

    let p = preview(&app, &cookie, json!({})).await;
    let item = p["items"].as_array().unwrap().iter().find(|i| i["id"] == id).unwrap().clone();
    assert!(item["poster_title_id"].is_i64(), "{p}");
    let r = app
        .send(
            post(
                "/api/v1/nzb-library/suggest/apply",
                json!({ "ids": [id, other], "rename": false, "folders": false, "posters": true }),
            )
            .cookie(&cookie),
        )
        .await;
    assert_eq!((r.body["posters"].as_i64(), r.body["skipped"].as_i64()), (Some(1), Some(0)), "{}", r.raw);
    let list = app.send(get("/api/v1/nzb-library").cookie(&cookie)).await.body;
    let row = |i: i64| list.as_array().unwrap().iter().find(|e| e["id"] == i).unwrap().clone();
    assert!(row(id)["poster_version"].is_string());
    assert!(row(other)["poster_version"].is_null());
    let poster = db::poster(&app.state.db, id).await.unwrap().unwrap();
    assert_eq!(poster.image_type, "image/jpeg");
    assert_eq!(*poster.image.last().unwrap(), 1, "the 2019 film's cover, not the 1980 one");
    let again = preview(&app, &cookie, json!({})).await;
    assert!(again["items"].as_array().unwrap().iter().all(|i| i["poster_title_id"].is_null()));
}
