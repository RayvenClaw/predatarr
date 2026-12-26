//! docs/specs/language-titles.md §10 performance budgets. Ignored by default (needs a release build):
//!   docker compose run --rm dev cargo test --release --test bench_titles -- --ignored --nocapture

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use predatarr::indexers::xml::{Page, Release};
use predatarr::titles::index::{AliasInput, Ctx, MediaInput, MediaKind, TitleIndex};
use predatarr::titles::normalize::Scratch;

fn p99(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[(v.len() * 99 / 100).min(v.len() - 1)]
}

const WORDS: [&str; 24] = [
    "Schatten", "Nacht", "Wald", "König", "Herz", "Brücke", "Feuer", "Sturm", "Mädchen", "Haus", "Tür", "Fluss",
    "Berg", "Zeit", "Licht", "Spiegel", "Reise", "Stadt", "Wind", "Stein", "Glück", "Lied", "Tanz", "Tor",
];

/// A title of two to four words, different for every `i`.
fn title(i: usize, salt: usize) -> String {
    let n = 2 + (i + salt) % 3;
    let mut parts: Vec<String> =
        (0..n).map(|k| WORDS[(i / 7usize.pow(k as u32) + salt * 3 + k) % WORDS.len()].to_owned()).collect();
    parts.push(format!("{}", 100 + (i % 9000)));
    parts.join(" ")
}

fn library(items: usize, aliases: usize) -> Vec<MediaInput> {
    (0..items)
        .map(|i| MediaInput {
            media_id: i as i64 + 1,
            instance_id: 1,
            kind: MediaKind::Series,
            tvdb_id: Some(i as u64 + 1),
            tmdb_id: None,
            imdb_id: None,
            title: format!("Series {i} English Title"),
            year: Some(2000 + (i % 24) as i32),
            aliases: (0..aliases)
                .map(|a| AliasInput {
                    title: format!("{} {i}", title(i, a)),
                    source: "imdb".into(),
                    role: "alternative".into(),
                    rank: 0,
                    blocked: false,
                    season_bound: false,
                })
                .collect(),
            left_out: Vec::new(),
        })
        .collect()
}

fn release_names(items: usize, n: usize) -> Vec<String> {
    (0..n)
        .map(|k| {
            let i = (k * 7919) % items;
            match k % 3 {
                // a German release of a library item
                0 => {
                    format!("{}.{i}.S01E{:02}.German.DL.1080p.WEB.h264-GRP", title(i, 0).replace(' ', "."), k % 30 + 1)
                }
                // a release of something that is not in the library
                1 => format!("Irgendein.Anderer.Film.{k}.2021.German.DL.1080p.BluRay.x264-GRP"),
                // an English release
                _ => format!("Some.Show.{k}.S02E05.1080p.WEB-DL.DDP5.1.H.264-GRP"),
            }
        })
        .collect()
}

#[test]
#[ignore = "release-mode benchmark; see the module docs"]
fn matching_a_release_is_a_handful_of_hash_probes() {
    let (items, aliases) = (10_000, 20);
    let built = Instant::now();
    let idx = TitleIndex::build(library(items, aliases)).finish();
    let build = built.elapsed();
    println!("bench: index of {items} items x {aliases} aliases: {} keys, built in {build:?}", idx.key_count());
    assert!(build < Duration::from_secs(2), "index build {build:?}");

    let names = release_names(items, 3000);
    let mut sc = Scratch::default();
    let mut times = Vec::with_capacity(names.len() * 5);
    let mut renamed = 0;
    for _ in 0..5 {
        for n in &names {
            let t = Instant::now();
            let v = idx.find(1, n, Ctx::default(), &mut sc);
            times.push(t.elapsed());
            if matches!(v, predatarr::titles::index::Verdict::Rename { .. }) {
                renamed += 1;
            }
        }
    }
    let p = p99(times);
    println!("bench: match p99 {p:?} over {} lookups, {renamed} renames", names.len() * 5);
    assert!(renamed > 0, "the bench must hit sometimes");
    assert!(p < Duration::from_micros(10), "match p99 {p:?} exceeds 10 us");
}

#[test]
#[ignore = "release-mode benchmark; see the module docs"]
fn renaming_a_page_of_a_hundred_releases_is_well_under_a_millisecond() {
    let idx = TitleIndex::build(library(10_000, 20)).finish();
    let names = release_names(10_000, 100);
    let mut sc = Scratch::default();
    let mut times = Vec::new();
    for _ in 0..500 {
        let t = Instant::now();
        let mut page = Page {
            offset: 0,
            total: 100,
            releases: names
                .iter()
                .map(|n| Release {
                    title: n.clone(),
                    guid: n.clone(),
                    link: "https://x/y".into(),
                    pub_date: None,
                    size: 1,
                    categories: vec![5040],
                    comments: None,
                    attrs: vec![],
                })
                .collect(),
        };
        for r in &mut page.releases {
            if let predatarr::titles::index::Verdict::Rename { item, orig_start, orig_end, .. } =
                idx.find(1, &r.title, Ctx::default(), &mut sc)
            {
                r.title = idx.renamed(&r.title, item, orig_start, orig_end);
            }
        }
        times.push(t.elapsed());
        std::hint::black_box(&page);
    }
    let p = p99(times);
    println!("bench: rename a 100-release page, p99 {p:?}");
    assert!(p < Duration::from_millis(1), "page rename p99 {p:?} exceeds 1 ms");
}

/// A cache hit of an expanded search must stay within 2 ms of the same hit with the feature off.
#[tokio::test]
#[ignore = "release-mode benchmark; see the module docs"]
async fn an_expanded_cache_hit_costs_at_most_two_milliseconds_more() {
    use predatarr::db::titles as tdb;
    use predatarr::settings::{InstanceSettings, TitleRewrite};
    use predatarr::titles::library::LibraryTitle;
    let dir = predatarr::testutil::tempdir().unwrap();
    let s = Arc::new(common::indexer::setup_on_disk(dir.path()).await);
    let url = s.url("t=movie&cat=2000,2040&extended=1&offset=0&limit=100&tmdbid=603&imdbid=0133093");

    async fn clients(s: &Arc<common::indexer::Setup>, url: &str) -> Duration {
        let barrier = Arc::new(tokio::sync::Barrier::new(100));
        let mut tasks = Vec::new();
        for _ in 0..100 {
            let (s, url, barrier) = (s.clone(), url.to_owned(), barrier.clone());
            tasks.push(tokio::spawn(async move {
                s.app.send(get(&url)).await;
                barrier.wait().await;
                let mut times = Vec::with_capacity(60);
                for _ in 0..60 {
                    let t = Instant::now();
                    let r = s.app.send(get(&url)).await;
                    times.push(t.elapsed());
                    assert_eq!(r.status, axum::http::StatusCode::OK);
                }
                times
            }));
        }
        let mut all = Vec::new();
        for t in tasks {
            all.extend(t.await.unwrap());
        }
        p99(all)
    }

    s.app.send(get(&url)).await;
    let off = clients(&s, &url).await;

    // 10 000 library items, the searched one among them with a German alias.
    let titles: Vec<LibraryTitle> = (0..10_000)
        .map(|i| LibraryTitle {
            kind: MediaKind::Movie,
            arr_id: i + 1,
            tvdb_id: None,
            tmdb_id: Some(if i == 0 { 603 } else { 100_000 + i as u64 }),
            imdb_id: None,
            title: format!("Movie {i} English"),
            year: Some(2000),
            original_title: None,
            original_lang: None,
            season_alternates: vec![],
            alternates: vec![format!("Film {i} Deutsch")],
        })
        .collect();
    tdb::replace_library(&s.app.state.db, s.instance, &titles, 1).await.unwrap();
    let settings = InstanceSettings {
        titles_enabled: true,
        titles_languages: vec!["de".into(), "en".into(), "ja".into()],
        titles_rewrite: TitleRewrite::On,
        ..InstanceSettings::default()
    };
    sqlx::query("UPDATE instance SET settings_json = ?")
        .bind(serde_json::to_string(&settings).unwrap())
        .execute(&s.app.state.db)
        .await
        .unwrap();
    s.app.state.titles.rebuild().await.unwrap();
    s.app.send(get(&url)).await;
    let on = clients(&s, &url).await;
    println!("bench: cache hit p99 with the feature off {off:?}, on {on:?}");
    assert!(on <= off + Duration::from_millis(2), "expanded hit p99 {on:?} vs {off:?} exceeds +2 ms");
}
