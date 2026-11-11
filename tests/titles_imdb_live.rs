//! The IMDb pass against the real dataset (docs/specs/language-titles.md §14 P2/P6): download time,
//! CPU, peak memory and what a few well-known titles get. Needs internet and about 0.5 GB of traffic.
//!
//!   docker compose run --rm dev cargo test --release --test titles_imdb_live -- --ignored --nocapture

mod common;

use std::time::Instant;

use common::arr;
use predatarr::db::titles as tdb;
use predatarr::settings::InstanceSettings;
use predatarr::titles::index::MediaKind;
use predatarr::titles::library::LibraryTitle;

fn lt(arr_id: i64, kind: MediaKind, title: &str, imdb: u64, year: i32) -> LibraryTitle {
    LibraryTitle {
        kind,
        arr_id,
        tvdb_id: None,
        tmdb_id: None,
        imdb_id: Some(imdb),
        title: title.into(),
        year: Some(year),
        original_title: None,
        original_lang: None,
        season_alternates: vec![],
        alternates: vec![],
    }
}

fn peak_rss_mib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("VmHWM:")).map(str::to_owned))
        .and_then(|l| l.split_whitespace().nth(1).and_then(|n| n.parse::<u64>().ok()))
        .map_or(0, |kb| kb / 1024)
}

#[tokio::test]
#[ignore = "downloads the real IMDb dataset"]
async fn the_real_dataset_gives_german_titles_in_bounded_time_and_memory() {
    let app = common::app_with_user(&[]).await;
    let server = arr::radarr().await;
    let id = arr::add_instance(&app.state, "radarr", &server.uri()).await;
    let settings = InstanceSettings {
        titles_enabled: true,
        titles_languages: vec!["de".into(), "en".into(), "ja".into()],
        titles_imdb: true,
        ..InstanceSettings::default()
    };
    sqlx::query("UPDATE instance SET settings_json = ?")
        .bind(serde_json::to_string(&settings).unwrap())
        .execute(&app.state.db)
        .await
        .unwrap();
    let library = [
        lt(1, MediaKind::Movie, "The Godfather", 68646, 1972),
        lt(2, MediaKind::Series, "Dark", 5753856, 2017),
        lt(3, MediaKind::Series, "Babylon Berlin", 4378376, 2017),
        lt(4, MediaKind::Movie, "Dune", 1160419, 2021),
        lt(5, MediaKind::Movie, "Once Upon a Time in America", 87843, 1984),
        lt(6, MediaKind::Movie, "Das Boot", 82096, 1981),
        lt(7, MediaKind::Series, "Money Heist", 6468322, 2017),
        lt(8, MediaKind::Series, "Game of Thrones", 944947, 2011),
    ];
    tdb::replace_library(&app.state.db, id, &library, 1).await.unwrap();

    let started = Instant::now();
    let outcome = predatarr::titles::sources::pass::run(&app.state.titles).await.expect("the pass");
    let took = started.elapsed();
    println!("bench: IMDb pass took {took:?}, peak memory {} MiB, outcome {outcome:?}", peak_rss_mib());

    let rows: Vec<(String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT m.title, a.title, a.role, a.region FROM title_alias a JOIN media_title m ON m.id = a.media_id
         WHERE a.source = 'imdb' ORDER BY m.title, a.role, a.title",
    )
    .fetch_all(&app.state.db)
    .await
    .unwrap();
    for (item, alias, role, region) in &rows {
        println!("  {item}: {alias} [{role}, {}]", region.as_deref().unwrap_or("-"));
    }
    assert!(
        rows.iter().any(|(item, alias, ..)| item == "The Godfather" && alias == "Der Pate"),
        "Der Pate for The Godfather"
    );
    assert!(rows.iter().any(|(item, alias, ..)| item == "Money Heist" && alias == "Haus des Geldes"));
    assert!(took.as_secs() < 30 * 60, "a pass must end within 30 minutes");
}
