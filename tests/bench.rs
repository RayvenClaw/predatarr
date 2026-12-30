//! SPEC §7.7 performance budgets on a synthetic 200 000-item library.
//! Ignored by default (it needs a release build):
//!   docker compose run --rm dev cargo test --release --test bench -- --ignored --nocapture

mod common;

use std::time::{Duration, Instant};

use common::*;
use predatarr::db::library::{self as lib, AssignmentRow, ItemRecord, NewInstance};
use predatarr::lang::parse_track_list;
use predatarr::rules::{FileEvidence, QualityInfo};

const ITEMS: usize = 200_000;
const RUNS: usize = 40;

fn record(i: usize) -> ItemRecord {
    let audio = ["eng", "ger/eng", "fre", "jpn", "und"][i % 5];
    let file = (!i.is_multiple_of(10)).then(|| FileEvidence {
        file_id: i as i64 + 1,
        relative_path: format!("Movie {i}/Movie {i}.mkv"),
        audio: Some(parse_track_list(audio)),
        embedded_subs: Some(parse_track_list(if i.is_multiple_of(3) { "ger" } else { "" })),
        external_subs: Some(vec![]),
        quality: QualityInfo { name: "Bluray-1080p".into(), resolution: 1080, source: "bluray".into() },
        ..FileEvidence::default()
    });
    let rec = ItemRecord {
        kind: if i.is_multiple_of(4) { "movie" } else { "episode" },
        arr_id: i as i64 + 1,
        series_arr_id: (!i.is_multiple_of(4)).then_some((i / 40) as i64 + 1),
        season: (!i.is_multiple_of(4)).then_some(((i / 10) % 5) as i64 + 1),
        episode: (!i.is_multiple_of(4)).then_some((i % 10) as i64 + 1),
        title: format!("Title {:06}", i / 40),
        sort_title: format!("title {:06}", i / 40),
        monitored: true,
        available: true,
        quality_profile_id: Some(1),
        original_lang: Some("eng".into()),
        added_at: Some(1_600_000_000 + i as i64),
        ..ItemRecord::default()
    };
    predatarr_finish(rec, file)
}

/// Mirror of sync::finish (crate-private): fill the denormalized columns.
fn predatarr_finish(mut rec: ItemRecord, file: Option<FileEvidence>) -> ItemRecord {
    if let Some(f) = &file {
        let col = |langs: Vec<predatarr::lang::Lang>| {
            if langs.is_empty() {
                String::new()
            } else {
                format!(",{},", langs.iter().map(|l| l.to_string()).collect::<Vec<_>>().join(","))
            }
        };
        rec.audio_langs = col(f.audio_langs());
        rec.sub_langs = col(f.sub_langs());
        rec.quality_name = Some(f.quality.name.clone());
        rec.file_json = serde_json::to_string(f).ok();
    }
    rec
}

fn p95(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[(v.len() * 95 / 100).min(v.len() - 1)]
}

#[tokio::test]
#[ignore = "release-mode benchmark; see the module docs"]
async fn items_api_meets_the_latency_budget_at_200k_items() {
    let app = app_with_user(&[]).await;
    let st = &app.state;
    let def = serde_json::to_string(&common::arr::spec_target()).unwrap();
    let target = lib::insert_target(&st.db, "t", &def, 1).await.unwrap().unwrap();
    let settings = serde_json::to_string(&predatarr::settings::InstanceSettings::default()).unwrap();
    let new = NewInstance {
        kind: "sonarr",
        name: "bench",
        base_url: "http://127.0.0.1:1",
        allow_http: true,
        enabled: false,
        settings_json: &settings,
    };
    let key = st.key.clone();
    let id =
        lib::insert_instance(&st.db, &new, |id| key.encrypt(b"k", &lib::api_key_aad(id)), 1).await.unwrap().unwrap();
    lib::set_assignments(&st.db, id, &[AssignmentRow { arr_tag_id: None, series_type: None, target_id: Some(target) }])
        .await
        .unwrap();

    let t = Instant::now();
    let items: Vec<ItemRecord> = (0..ITEMS).map(record).collect();
    lib::replace_items(&st.db, id, &items, &[], predatarr::now()).await.unwrap();
    drop(items);
    let stored = t.elapsed();
    let t = Instant::now();
    predatarr::hunt::evaluate::instance(st.hunt.deps(), id).await.unwrap();
    let evaluated = t.elapsed();
    println!("bench: stored {ITEMS} items in {stored:?}, evaluated (incl. DB) in {evaluated:?}");

    let cookie = app.login().await;
    let queries = [
        "/api/v1/items?limit=100",
        "/api/v1/items?limit=100&status=violation",
        "/api/v1/items?limit=100&status=violation&kind=audio&sort=-added",
        "/api/v1/items?limit=100&audio_lacks=deu",
        "/api/v1/items?limit=100&q=Title%20004",
        "/api/v1/items?limit=100&media=episode&series=17",
        "/api/v1/items?limit=100&sort=added",
        "/api/v1/items?limit=100&status=violation&sort=-title",
        "/api/v1/items?limit=100&q=t",
    ];
    let mut worst = Duration::ZERO;
    for q in queries {
        let mut times = Vec::with_capacity(RUNS);
        for _ in 0..RUNS {
            let t = Instant::now();
            let r = app.send(get(q).cookie(&cookie)).await;
            times.push(t.elapsed());
            assert_eq!(r.status, axum::http::StatusCode::OK, "{q}: {}", r.raw);
        }
        let p = p95(times);
        worst = worst.max(p);
        println!("bench: p95 {p:>9.2?}  {q}");
    }
    // Facets aggregate over everything: reported, but not part of the §7.7 budget.
    let mut times = Vec::new();
    for _ in 0..10 {
        let t = Instant::now();
        app.send(get("/api/v1/items/facets").cookie(&cookie)).await;
        times.push(t.elapsed());
    }
    println!("bench: p95 {:>9.2?}  /api/v1/items/facets (not budgeted)", p95(times));

    // What the GUI asks on every page and on live events: reported with the answer's size, so a
    // slow or heavy one shows up here before it shows up in production.
    let item_id: i64 = sqlx::query_scalar("SELECT id FROM item LIMIT 1").fetch_one(&st.db).await.unwrap();
    let gui = [
        "/api/v1/stats".to_owned(),
        "/api/v1/items/facets?status=violation".to_owned(),
        "/api/v1/instances".to_owned(),
        format!("/api/v1/items/{item_id}"),
        format!("/api/v1/instances/{id}/preflight"),
        "/api/v1/hunts?limit=50".to_owned(),
        "/api/v1/queue/pending".to_owned(),
        "/api/v1/stats/history?days=30".to_owned(),
        "/api/v1/stats/outcomes?days=30".to_owned(),
    ];
    for q in &gui {
        let mut times = Vec::with_capacity(10);
        let mut bytes = 0;
        for _ in 0..10 {
            let t = Instant::now();
            let r = app.send(get(q).cookie(&cookie)).await;
            times.push(t.elapsed());
            assert_eq!(r.status, axum::http::StatusCode::OK, "{q}: {}", r.raw);
            bytes = r.bytes.len();
        }
        let mut sorted = times.clone();
        sorted.sort();
        // The median shows a repeat request: the counts are kept until the library changes.
        println!(
            "bench: p95 {:>9.2?} p50 {:>9.2?} {:>8} B  {q} (not budgeted)",
            p95(times),
            sorted[sorted.len() / 2],
            bytes
        );
    }
    // Scrolled deep into Findings: the 30th page, and every page before it as a refresh asks again.
    let mut cursor: Option<String> = None;
    let mut pages = Vec::new();
    for _ in 0..30 {
        let q = match &cursor {
            Some(c) => format!("/api/v1/items?limit=100&status=violation&cursor={c}"),
            None => "/api/v1/items?limit=100&status=violation".to_owned(),
        };
        let t = Instant::now();
        let r = app.send(get(&q).cookie(&cookie)).await;
        pages.push(t.elapsed());
        cursor = r.body["next_cursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    println!(
        "bench: {} Findings pages in {:?} (last {:?}, {} B each)",
        pages.len(),
        pages.iter().sum::<Duration>(),
        pages.last().unwrap(),
        app.send(get("/api/v1/items?limit=100&status=violation").cookie(&cookie)).await.bytes.len()
    );
    assert!(worst <= Duration::from_millis(50), "GET /items p95 {worst:?} exceeds the 50 ms budget");
}

/// What one import costs on a large library (SPEC §7.7): the *arr brought in an episode, its series is
/// judged again, and the next cycle plans. Reported with what was written to the database, because a
/// write of the whole library holds the only write lock and wears the disk.
#[tokio::test]
#[ignore = "release-mode benchmark; see the module docs"]
async fn one_import_costs_the_same_on_a_large_library() {
    let dir = predatarr::testutil::tempdir().unwrap();
    let app = app_on_disk(&[], dir.path()).await;
    let st = &app.state;
    let def = serde_json::to_string(&common::arr::spec_target()).unwrap();
    let target = lib::insert_target(&st.db, "t", &def, 1).await.unwrap().unwrap();
    let id = common::arr::add_instance(st, "sonarr", "http://127.0.0.1:1").await;
    lib::set_assignments(&st.db, id, &[AssignmentRow { arr_tag_id: None, series_type: None, target_id: Some(target) }])
        .await
        .unwrap();
    let mut items: Vec<ItemRecord> = (0..ITEMS).map(record).collect();
    lib::replace_items(&st.db, id, &items, &[], predatarr::now()).await.unwrap();
    predatarr::hunt::evaluate::instance(st.hunt.deps(), id).await.unwrap();
    let open: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM item_outcome WHERE closed_at IS NULL")
        .fetch_one(&st.db)
        .await
        .unwrap();
    let wal = dir.path().join("predatarr.db-wal");
    let reset = || async {
        sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)").execute(&st.db).await.unwrap();
    };

    let (mut times, mut written) = (Vec::new(), Vec::new());
    for n in 0..20 {
        // An episode of another series each time gets the wanted audio.
        let i = 1 + n * 4000;
        let file = FileEvidence {
            file_id: 1_000_000 + i as i64,
            relative_path: format!("new {i}.mkv"),
            audio: Some(parse_track_list("ger/eng")),
            embedded_subs: Some(parse_track_list("ger")),
            external_subs: Some(vec![]),
            quality: QualityInfo { name: "Bluray-1080p".into(), resolution: 1080, source: "bluray".into() },
            ..FileEvidence::default()
        };
        items[i] = predatarr_finish(items[i].clone(), Some(file));
        lib::upsert_items(&st.db, id, &items[i..=i], predatarr::now()).await.unwrap();
        let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM item WHERE series_arr_id = ?")
            .bind(items[i].series_arr_id)
            .fetch_all(&st.db)
            .await
            .unwrap();
        reset().await;
        let t = Instant::now();
        predatarr::hunt::evaluate::items(st.hunt.deps(), id, &ids).await.unwrap();
        times.push(t.elapsed());
        written.push(std::fs::metadata(&wal).unwrap().len());
    }
    let t = Instant::now();
    predatarr::db::history::snapshot(&st.db, id, predatarr::now()).await.unwrap();
    println!("bench: of that, recording the counts {:.2?}", t.elapsed());
    let settings = predatarr::settings::InstanceSettings::default();
    let inst = lib::get_instance(&st.db, id).await.unwrap().unwrap();
    let mut plans = Vec::new();
    for _ in 0..10 {
        let t = Instant::now();
        let plan = predatarr::hunt::cycle::plan(st.hunt.deps(), &inst, &settings, predatarr::now()).await.unwrap();
        plans.push(t.elapsed());
        assert!(!plan.is_empty());
    }
    written.sort_unstable();
    println!(
        "bench: one import among {ITEMS} items ({open} open findings): judged in p95 {:.2?}, {} KiB written (median); \
         planning a cycle p95 {:.2?}",
        p95(times),
        written[written.len() / 2] / 1024,
        p95(plans)
    );
}

fn p99(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[(v.len() * 99 / 100).min(v.len() - 1)]
}

/// docs/specs/indexer-proxy.md §13: a cache hit, 100 clients at once, 100 000 cached entries.
#[tokio::test]
#[ignore = "release-mode benchmark; see the module docs"]
async fn the_indexer_cache_answers_hits_within_the_budget() {
    use std::sync::Arc;
    let dir = predatarr::testutil::tempdir().unwrap();
    let s = Arc::new(common::indexer::setup_on_disk(dir.path()).await);
    let now = predatarr::now();
    sqlx::query(
        "WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < 100000)
         INSERT INTO cache_entry (key, indexer_id, kind, bytes, created_at, fresh_until, stale_until, last_hit_at, terms)
         SELECT randomblob(32), ?, 'search', 2, ?, ?, ?, ?, '' FROM c",
    )
    .bind(s.indexer)
    .bind(now)
    .bind(now + 3600)
    .bind(now + 7200)
    .bind(now)
    .execute(&s.app.state.db)
    .await
    .unwrap();
    let url = s.url("t=movie&cat=2000,2040&extended=1&offset=0&limit=100&tmdbid=603&imdbid=0133093");
    assert_eq!(s.app.send(get(&url)).await.status, axum::http::StatusCode::OK, "prime the entry");

    // 100 clients, each asking again as soon as it is answered. The first round is the burst of
    // 100 requests arriving at once; it is a warm-up, not the steady state the budget is about.
    let barrier = Arc::new(tokio::sync::Barrier::new(100));
    let started = Instant::now();
    let mut tasks = Vec::new();
    for _ in 0..100 {
        let (s, url, barrier) = (s.clone(), url.clone(), barrier.clone());
        tasks.push(tokio::spawn(async move {
            s.app.send(get(&url)).await;
            barrier.wait().await;
            let mut times = Vec::with_capacity(100);
            for _ in 0..100 {
                let t = Instant::now();
                let r = s.app.send(get(&url)).await;
                times.push(t.elapsed());
                assert_eq!(r.headers["x-predatarr-cache"], "hit");
            }
            times
        }));
    }
    let mut all = Vec::new();
    for t in tasks {
        all.extend(t.await.unwrap());
    }
    let p = p99(all.clone());
    println!("bench: {} cache hits from 100 clients in {:?}, p99 {p:?}", all.len(), started.elapsed());
    assert_eq!(common::indexer::searches(&s.upstream).await, 1, "only the priming request reached the indexer");
    assert!(p <= Duration::from_millis(20), "cache hit p99 {p:?} exceeds the 20 ms budget");
}

/// A miss costs the upstream round trip plus parsing and re-emitting a full page.
#[tokio::test]
#[ignore = "release-mode benchmark; see the module docs"]
async fn parsing_and_re_emitting_a_page_stays_within_the_budget() {
    use predatarr::indexers::xml::{page_xml, parse_page};
    let page = common::indexer::results("https://idx.example", 100);
    let mut times = Vec::new();
    for _ in 0..50 {
        let t = Instant::now();
        let parsed = parse_page(page.as_bytes()).unwrap();
        let out = page_xml(&parsed, true, |r| format!("https://predatarr/dl/{}", r.guid));
        times.push(t.elapsed());
        assert_eq!(parsed.releases.len(), 100);
        assert!(out.len() > page.len() / 2);
    }
    let p = p99(times);
    println!("bench: parse + re-emit of 100 releases p99 {p:?}");
    assert!(p <= Duration::from_millis(30), "page handling p99 {p:?} exceeds the 30 ms budget");
}

/// docs/specs/release-filter.md §10: judging a page of 100 releases against 46 custom formats (the
/// corpus formats twice, lookarounds included), with one profile and with six (RSS).
#[test]
#[ignore = "release-mode benchmark; see the module docs"]
fn release_filter_judges_a_page_within_budget() {
    use predatarr::arr::MainKind;
    use predatarr::arr::models::{ArrLimits, ReleaseProfile, SizeLimit};
    use predatarr::arr::models::{CustomFormat, QualityProfile};
    use predatarr::filter::facts::Source;
    use predatarr::filter::formats::{Formats, Release};
    use predatarr::filter::judge::{self, Subject};
    use predatarr::filter::limits::{Bounds, Length, Limits, Named};

    let corpus: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/filter-corpus.json")).unwrap(),
    )
    .unwrap();
    let mut formats: Vec<CustomFormat> = serde_json::from_value(corpus["radarr"]["custom_formats"].clone()).unwrap();
    let doubled: Vec<CustomFormat> = formats
        .iter()
        .cloned()
        .map(|mut f| {
            f.id += 1000;
            f
        })
        .collect();
    formats.extend(doubled);
    let started = Instant::now();
    let engine = Formats::build(MainKind::Radarr, &formats);
    let build = started.elapsed();
    let items: Vec<serde_json::Value> = formats
        .iter()
        .enumerate()
        .map(|(i, f)| serde_json::json!({ "format": f.id, "score": if i % 3 == 0 { -50 } else { 25 } }))
        .collect();
    let profile = |id: i64| -> QualityProfile {
        serde_json::from_value(serde_json::json!({
            "id": id, "upgradeAllowed": true, "minFormatScore": 0, "formatItems": items,
            "items": [ { "quality": { "id": 7, "name": "Bluray-1080p", "resolution": 1080 }, "allowed": true, "items": [] },
                       { "quality": { "id": 6, "name": "Bluray-720p", "resolution": 720 }, "allowed": id % 2 == 0, "items": [] } ]
        }))
        .unwrap()
    };
    let six: Vec<QualityProfile> = (1..=6).map(profile).collect();
    let titles: Vec<String> = corpus["radarr"]["titles"]
        .as_array()
        .unwrap()
        .iter()
        .take(100)
        .map(|t| t["title"].as_str().unwrap().to_owned())
        .collect();
    // Release profiles with 50 words and patterns, none of which the titles hold.
    let words = |id: i64| ReleaseProfile {
        id,
        ignored: (0..20).map(|i| format!("word{i}")).chain((0..5).map(|i| format!("/\\bword[{i}x]\\b/i"))).collect(),
        ..ReleaseProfile::default()
    };
    let limits = Limits::build(&ArrLimits {
        sizes: Some(vec![SizeLimit { quality: "Bluray-1080p".into(), min: Some(1.0), max: Some(400.0) }]),
        maximum_size: Some(100_000),
        release_profiles: Some(vec![words(1), words(2)]),
    });
    let page = |engine: &Formats, subject: &Subject<'_>| {
        let t = Instant::now();
        for title in &titles {
            // As the proxy does it (no library item here).
            let (parsed, facts) = engine.read(&Source {
                kind: MainKind::Radarr,
                version: None,
                title,
                attrs: &[],
                torrent: true,
                media: None,
                episode_titles: None,
                multi: None,
            });
            let release = Release { title, size: 4_000_000_000, parsed: &parsed, facts: &facts };
            let quality = parsed.quality.map(|q| q.name(MainKind::Radarr));
            let bounds = Bounds {
                size: limits.size(release.size, quality, Some(Length::Movie(Some(120))), None),
                words: limits.words(Named { title, tags: None, entries: &[] }),
            };
            std::hint::black_box(judge::judge(subject, engine, &release, bounds));
        }
        t.elapsed()
    };
    let p99 = |mut times: Vec<Duration>| {
        times.sort();
        times[times.len() * 99 / 100]
    };
    let one = Subject { kind: MainKind::Radarr, profiles: vec![&six[0]], file: None };
    let all = Subject { kind: MainKind::Radarr, profiles: six.iter().collect(), file: None };
    // Warm the process up (allocator, page faults) with one page that is not measured.
    page(&Formats::build(MainKind::Radarr, &formats), &all);
    // Cold: releases never seen before, every format evaluated (a fresh engine per page).
    let cold = |subject: &Subject<'_>| {
        p99((0..50).map(|_| page(&Formats::build(MainKind::Radarr, &formats), subject)).collect())
    };
    let (cold_one, cold_all) = (cold(&one), cold(&all));
    // Warm: the same releases again (RSS polls, cache hits).
    let (warm_one, warm_all) =
        (p99((0..200).map(|_| page(&engine, &one)).collect()), p99((0..200).map(|_| page(&engine, &all)).collect()));
    eprintln!(
        "release filter: build {build:?}; 100 releases p99 cold {cold_one:?} / {cold_all:?}, warm {warm_one:?} / \
         {warm_all:?} (1 / 6 profiles)"
    );
    assert!(build < Duration::from_millis(200), "build {build:?}");
    assert!(
        cold_one < Duration::from_millis(10) && cold_all < Duration::from_millis(10),
        "cold {cold_one:?} {cold_all:?}"
    );
    assert!(
        warm_one < Duration::from_millis(2) && warm_all < Duration::from_millis(2),
        "warm {warm_one:?} {warm_all:?}"
    );
}

/// `/titles/sources` at the size of a large library (5 000 titles, 50 000 aliases). The Titles
/// page asks every 2 s while a source pass runs.
#[tokio::test]
#[ignore = "needs a release build"]
async fn title_sources_at_large_library_size() {
    let app = app_with_user(&[]).await;
    let st = &app.state;
    let settings = serde_json::to_string(&predatarr::settings::InstanceSettings::default()).unwrap();
    let new = NewInstance {
        kind: "radarr",
        name: "bench",
        base_url: "http://127.0.0.1:1",
        allow_http: true,
        enabled: false,
        settings_json: &settings,
    };
    let key = st.key.clone();
    let id =
        lib::insert_instance(&st.db, &new, |id| key.encrypt(b"k", &lib::api_key_aad(id)), 1).await.unwrap().unwrap();
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 5000)
         INSERT INTO media_title (instance_id, kind, arr_id, title, synced_at) SELECT ?, 'movie', i, 'Title ' || i, 1 FROM n",
    )
    .bind(id)
    .execute(&st.db)
    .await
    .unwrap();
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 50000)
         INSERT INTO title_alias (media_id, title, source, role, lang, fetched_at)
         SELECT 1 + i % 5000, 'Alias ' || i, 'imdb', 'official', CASE i % 3 WHEN 0 THEN 'de' WHEN 1 THEN 'en' ELSE 'fr' END, 1
         FROM n",
    )
    .execute(&st.db)
    .await
    .unwrap();
    let cookie = app.login().await;
    let mut times = Vec::new();
    for _ in 0..RUNS {
        let t = Instant::now();
        let r = app.send(get("/api/v1/titles/sources").cookie(&cookie)).await;
        times.push(t.elapsed());
        assert_eq!(r.body["items"], 5000, "{}", r.raw);
    }
    let first = times[0];
    let mid = {
        let mut sorted = times.clone();
        sorted.sort();
        sorted[RUNS / 2]
    };
    println!("bench: /titles/sources first {first:?}, p50 {mid:?}, p95 {:?}", p95(times));
}
