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
    lib::set_assignments(&st.db, id, &[AssignmentRow { arr_tag_id: None, target_id: Some(target) }]).await.unwrap();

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
    assert!(worst <= Duration::from_millis(50), "GET /items p95 {worst:?} exceeds the 50 ms budget");
}
