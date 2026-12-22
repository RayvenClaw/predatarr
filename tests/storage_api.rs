//! `GET /library/storage` (docs/specs/storage.md): the sums, the filters and what the sync and the
//! migration store of a file.

use crate::common;

use axum::http::StatusCode;
use common::*;
use predatarr::db::library as lib;
use predatarr::media::storage::seconds;
use serde_json::Value;

struct Disk {
    app: TestApp,
    cookie: String,
    movies: i64,
    shows: i64,
}

impl Disk {
    async fn new() -> Self {
        let app = app_with_user(&[]).await;
        let cookie = app.login().await;
        let movies = arr::add_instance(&app.state, "radarr", "http://127.0.0.1:9").await;
        let shows = arr::add_instance(&app.state, "sonarr", "http://127.0.0.1:9").await;
        Self { app, cookie, movies, shows }
    }

    /// A title with one file per `(quality, bytes, seconds)`.
    async fn title(&self, instance: i64, kind: &str, arr_id: i64, name: &str, files: &[(&str, i64, Option<i64>)]) {
        let db = &self.app.state.db;
        sqlx::query(
            "INSERT INTO library_title (instance_id, kind, arr_id, title, sort_title, year, monitored, detail_json, synced_at)
             VALUES (?, ?, ?, ?, lower(?4), 2001, 1, '{}', 1)",
        )
        .bind(instance)
        .bind(kind)
        .bind(arr_id)
        .bind(name)
        .execute(db)
        .await
        .unwrap();
        for (n, (quality, size, secs)) in files.iter().enumerate() {
            sqlx::query(
                "INSERT INTO library_file (instance_id, kind, title_arr_id, arr_id, detail_json, synced_at, size, quality, run_seconds)
                 VALUES (?, ?, ?, ?, '{}', 1, ?, ?, ?)",
            )
            .bind(instance)
            .bind(kind)
            .bind(arr_id)
            .bind(arr_id * 100 + n as i64)
            .bind(size)
            .bind(quality)
            .bind(secs)
            .execute(db)
            .await
            .unwrap();
        }
    }

    async fn get(&self, query: &str) -> Value {
        let r = self.app.send(get(&format!("/api/v1/library/storage{query}")).cookie(&self.cookie)).await;
        assert_eq!(r.status, StatusCode::OK, "{query}: {}", r.raw);
        r.body
    }
}

fn names(v: &Value) -> Vec<&str> {
    v["titles"].as_array().unwrap().iter().map(|t| t["title"].as_str().unwrap()).collect()
}

fn group(v: &Value, list: &str) -> Vec<(String, i64)> {
    v[list]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| (g["name"].as_str().unwrap().to_owned(), g["bytes"].as_i64().unwrap()))
        .collect()
}

const GB: i64 = 1_000_000_000;

#[tokio::test]
async fn the_largest_titles_come_first_and_every_filter_narrows_the_sums() {
    let d = Disk::new().await;
    for n in 1..=5 {
        d.title(d.movies, "movie", n, &format!("Usual {n}"), &[("Bluray-1080p", 12 * GB, Some(7200))]).await;
    }
    d.title(d.movies, "movie", 6, "Huge", &[("Bluray-1080p", 60 * GB, Some(7200))]).await;
    d.title(d.shows, "series", 1, "Show", &[("HDTV-720p", 50 * GB, Some(180_000)), ("WEBDL-1080p", 25 * GB, None)])
        .await;
    d.title(d.movies, "movie", 7, "No file", &[]).await;
    let target: i64 = sqlx::query_scalar(
        "INSERT INTO target (name, definition_json, updated_at) VALUES ('German', '{}', 1) RETURNING id",
    )
    .fetch_one(&d.app.state.db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO item (id, instance_id, kind, arr_id, title, sort_title, monitored, available, synced_at)
         VALUES (1, ?, 'movie', 6, 'Huge', 'huge', 1, 1, 1)",
    )
    .bind(d.movies)
    .execute(&d.app.state.db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO finding (item_id, target_id, status, kinds, inferred, evaluated_at) VALUES (1, ?, 'ok', 0, 0, 1)",
    )
    .bind(target)
    .execute(&d.app.state.db)
    .await
    .unwrap();

    let all = d.get("").await;
    assert_eq!(
        (all["bytes"].as_i64(), all["files"].as_i64(), all["total"].as_i64()),
        (Some(195 * GB), Some(8), Some(7))
    );
    assert_eq!(&names(&all)[..2], ["Show", "Huge"]);
    assert_eq!(
        group(&all, "qualities"),
        [("Bluray-1080p".into(), 120 * GB), ("HDTV-720p".into(), 50 * GB), ("WEBDL-1080p".into(), 25 * GB)]
    );
    assert_eq!(group(&all, "targets"), [("No target".into(), 135 * GB), ("German".into(), 60 * GB)]);
    let show = &all["titles"][0];
    assert_eq!(show["qualities"], serde_json::json!(["HDTV-720p", "WEBDL-1080p"]));
    assert_eq!(show["bytes_per_hour"], GB, "only the file with a length counts");
    assert_eq!(show["times_usual"], Value::Null, "one file is no usual size");

    // The film that takes five times what its quality usually does.
    let extra = d.get("?sort=extra").await;
    let huge = &extra["titles"][0];
    assert_eq!((huge["title"].as_str(), huge["times_usual"].as_f64()), (Some("Huge"), Some(5.0)));
    assert_eq!(huge["extra_bytes"], 48 * GB);
    assert_eq!(names(&d.get("?sort=rate&limit=1").await), ["Huge"]);

    // A filter narrows the titles and the other lists, and leaves its own list whole.
    let hd = d.get("?quality=HDTV-720p").await;
    assert_eq!((names(&hd), hd["bytes"].as_i64()), (vec!["Show"], Some(50 * GB)));
    assert_eq!(hd["qualities"].as_array().unwrap().len(), 3);
    assert_eq!(hd["instances"].as_array().unwrap().len(), 1);
    assert_eq!(names(&d.get(&format!("?target={target}")).await), ["Huge"]);
    assert_eq!(d.get("?target=0").await["total"], 6);
    assert_eq!(names(&d.get(&format!("?instance={}", d.shows)).await), ["Show"]);
    assert_eq!(names(&d.get("?media=movie&q=HUG").await), ["Huge"]);

    let mut seen = Vec::new();
    let mut offset = 0;
    loop {
        let page = d.get(&format!("?limit=3&offset={offset}")).await;
        seen.extend(names(&page).into_iter().map(str::to_owned));
        match page["next_offset"].as_i64() {
            Some(n) => offset = n,
            None => break,
        }
    }
    assert_eq!(seen, names(&all));

    for bad in ["media=episode", "sort=name", "limit=0", "limit=201", "target=-1", "x=1"] {
        let r = d.app.send(get(&format!("/api/v1/library/storage?{bad}")).cookie(&d.cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let missing = d.app.send(get("/api/v1/library/storage?instance=999").cookie(&d.cookie)).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(d.app.send(get("/api/v1/library/storage")).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_sync_stores_size_and_quality_and_the_page_follows_it() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let radarr = arr::radarr().await;
    let id = arr::add_instance(&app.state, "radarr", &radarr.uri()).await;
    let read = || async { app.send(get("/api/v1/library/storage").cookie(&cookie)).await.body };
    assert_eq!(read().await["files"], 0);
    let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();
    let after = read().await;
    let (files, bytes): (i64, i64) = sqlx::query_as(
        "SELECT count(*), sum(json_extract(detail_json, '$.size')) FROM library_file WHERE quality = json_extract(detail_json, '$.quality')",
    )
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    assert!(files > 0);
    assert_eq!((after["files"].as_i64(), after["bytes"].as_i64()), (Some(files), Some(bytes)));
}

#[tokio::test]
async fn the_migration_reads_a_length_as_the_sync_does() {
    let d = Disk::new().await;
    let lengths = [
        "1:58:22",
        "47:12",
        "01:00",
        "0:59",
        "0:30",
        "90",
        "1:60",
        "1:2:3",
        "1:00:00:00",
        "",
        "-1:00",
        "49:00:00",
        "48:00:00",
        "12:34:56",
        "1:0a",
        "100:00",
    ];
    d.title(d.movies, "movie", 1, "Film", &lengths.map(|_| ("x", 0, None))).await;
    let db = &d.app.state.db;
    for (n, l) in lengths.iter().enumerate() {
        sqlx::query("UPDATE library_file SET detail_json = json_object('size', 7, 'quality', 'DVD', 'run_time', ?) WHERE arr_id = ?")
            .bind(l)
            .bind(100 + n as i64)
            .execute(db)
            .await
            .unwrap();
    }
    let sql = include_str!("../migrations/0134_file_sizes.sql");
    let fill = &sql[sql.find("UPDATE library_file").unwrap()..];
    let fill = &fill[..=fill.find(';').unwrap()];
    sqlx::query(sqlx::AssertSqlSafe(fill)).execute(db).await.unwrap();
    let rows: Vec<(i64, String, Option<i64>)> =
        sqlx::query_as("SELECT size, quality, run_seconds FROM library_file ORDER BY arr_id")
            .fetch_all(db)
            .await
            .unwrap();
    for (l, (size, quality, secs)) in lengths.iter().zip(rows) {
        assert_eq!((size, quality.as_str(), secs), (7, "DVD", seconds(l)), "{l}");
    }
}
