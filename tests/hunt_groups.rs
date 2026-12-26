//! Season searches (SPEC §5.2, §6.4): a release check of one episode cannot rule out a season pack,
//! and a person can hunt a whole season or series from the Findings group rows. And what else goes
//! out once for many episodes: a rescan, which Sonarr runs for the series as a whole (§5.3).

use crate::common;

use common::arr;
use predatarr::db::hunts as hdb;
use predatarr::db::library as lib;
use predatarr::db::probes;
use predatarr::hunt::cycle::{self, Planned, Spec};
use predatarr::settings::InstanceSettings;
use serde_json::json;

/// A Sonarr instance with `(series, season, episodes)` groups of violating episodes (audio),
/// seeded straight into the database. Item ids count up from 1 in the order given.
async fn library(groups: &[(i64, i64, i64)]) -> (common::TestApp, i64) {
    let app = common::app(&[]).await;
    // Nothing listens there: the tests plan cycles, they never sync or dispatch.
    let id = arr::add_instance(&app.state, "sonarr", "http://127.0.0.1:9").await;
    let mut item = 0;
    for &(series, season, n) in groups {
        for e in 1..=n {
            item += 1;
            sqlx::query(
                "INSERT INTO item (id, instance_id, kind, arr_id, series_arr_id, season, episode, title, sort_title,
                                   monitored, available, synced_at)
                 VALUES (?, ?, 'episode', ?, ?, ?, ?, 'Show', 'show', 1, 1, 1)",
            )
            .bind(item)
            .bind(id)
            .bind(item * 10)
            .bind(series)
            .bind(season)
            .bind(e)
            .execute(&app.state.db)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO finding (item_id, status, kinds, inferred, evaluated_at) VALUES (?, 'violation', 4, 0, 1)",
            )
            .bind(item)
            .execute(&app.state.db)
            .await
            .unwrap();
        }
    }
    (app, id)
}

/// Episodes that already meet the target, so that a season is not all violating (which would make
/// a season pack of it).
async fn pad(app: &common::TestApp, instance: i64, series: i64, season: i64, n: i64) {
    for e in 0..n {
        let item = 1000 + series * 100 + e;
        sqlx::query(
            "INSERT INTO item (id, instance_id, kind, arr_id, series_arr_id, season, episode, title, sort_title,
                               monitored, available, synced_at)
             VALUES (?, ?, 'episode', ?, ?, ?, ?, 'Show', 'show', 1, 1, 1)",
        )
        .bind(item)
        .bind(instance)
        .bind(item * 10)
        .bind(series)
        .bind(season)
        .bind(50 + e)
        .execute(&app.state.db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO finding (item_id, status, kinds, inferred, evaluated_at) VALUES (?, 'ok', 0, 0, 1)")
            .bind(item)
            .execute(&app.state.db)
            .await
            .unwrap();
    }
}

async fn plan(app: &common::TestApp, id: i64, patch: serde_json::Value) -> Vec<Planned> {
    let settings = InstanceSettings::default().patched(&patch).unwrap();
    let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
    cycle::plan(app.state.hunt.deps(), &inst, &settings, predatarr::now()).await.unwrap()
}

async fn check(app: &common::TestApp, item: i64, verdict: &str) {
    let file_id: i64 =
        sqlx::query_scalar("SELECT COALESCE(json_extract(file_json, '$.file_id'), 0) FROM item WHERE id = ?")
            .bind(item)
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    probes::put(
        &app.state.db,
        &probes::CheckRow {
            item_id: item,
            checked_at: predatarr::now() - 60,
            file_id,
            verdict: verdict.into(),
            total: 0,
            better: 0,
            grabbable: 0,
            unverifiable: 0,
            detail_json: "{}".into(),
        },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn a_futile_episode_check_does_not_block_the_season_pack() {
    // Season 1 of series 1: four episodes, three checked "no releases" (items 1-3). Season 1 of
    // series 2: one episode (item 5), checked too, so nothing groups it.
    let (app, id) = library(&[(1, 1, 4), (2, 1, 1)]).await;
    for item in [1, 2, 3, 5] {
        check(&app, item, "no_releases").await;
    }
    let p = plan(&app, id, json!({ "batch_missing": 0, "batch_upgrade": 5 })).await;
    let season: Vec<_> = p.iter().filter(|p| matches!(p.spec, Spec::SeasonSearch { .. })).collect();
    assert_eq!(season.len(), 1, "{p:?}");
    assert_eq!(season[0].spec, Spec::SeasonSearch { series: 1, season: 1 });
    assert_eq!(season[0].items, [1, 2, 3, 4], "the checked episodes ride along");
    assert!(
        !p.iter().any(|p| matches!(p.spec, Spec::EpisodeSearch(_))),
        "a lone episode whose check found nothing is still left out: {p:?}"
    );
}

#[tokio::test]
async fn a_whole_season_is_hunted_with_one_season_search() {
    let (app, id) = library(&[(1, 1, 3), (1, 2, 2), (2, 1, 2)]).await;
    let now = predatarr::now();
    // Series 1, both seasons: 5 episodes, 2 searches.
    let found = hdb::group_items(&app.state.db, id, 1, None, now).await.unwrap();
    assert_eq!(found.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [1, 2, 3, 4, 5]);
    assert_eq!(hdb::group_items(&app.state.db, id, 1, Some(2), now).await.unwrap().len(), 2);

    let ids: Vec<i64> = found.iter().map(|(i, _)| *i).collect();
    assert_eq!(hdb::queue_items_scoped(&app.state.db, &ids, now, Some("season")).await.unwrap(), 5);
    // Queued as a season, they no longer count as hunted candidates for the group again.
    let p = plan(&app, id, json!({ "batch_missing": 0, "batch_upgrade": 0 })).await;
    let manual: Vec<_> = p.iter().filter(|p| p.trigger == "manual").collect();
    assert_eq!(manual.len(), 2, "{p:?}");
    assert!(manual.iter().all(|p| matches!(p.spec, Spec::SeasonSearch { series: 1, .. })));
    assert_eq!(manual.iter().map(|p| p.spec.units()).sum::<i64>(), 2, "one search unit per season");
    let mut items: Vec<Vec<i64>> = manual.iter().map(|p| p.items.clone()).collect();
    items.sort();
    assert_eq!(items, [vec![1, 2, 3], vec![4, 5]]);

    // A plain queue of the same items is still one EpisodeSearch.
    sqlx::query("UPDATE item_hunt SET state = 'idle', queued_scope = NULL").execute(&app.state.db).await.unwrap();
    hdb::queue_items(&app.state.db, &[1, 2], now).await.unwrap();
    let p = plan(&app, id, json!({ "batch_missing": 0, "batch_upgrade": 0 })).await;
    assert!(matches!(&p[0].spec, Spec::EpisodeSearch(ids) if ids.len() == 2), "{p:?}");
}

/// Give items the episode files in `files`: `(item id, file id)`.
async fn files(app: &common::TestApp, files: &[(i64, i64)]) {
    for (item, file) in files {
        sqlx::query("UPDATE item SET file_json = ? WHERE id = ?")
            .bind(format!("{{\"file_id\":{file}}}"))
            .bind(item)
            .execute(&app.state.db)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn the_episodes_of_one_file_cost_one_search_unit() {
    // Items 1 and 2 are one file; 3 and 4 have their own.
    let (app, id) = library(&[(1, 1, 4)]).await;
    pad(&app, id, 1, 1, 4).await;
    files(&app, &[(1, 500), (2, 500), (3, 501), (4, 502)]).await;
    // A batch of 3 units: the file counts once, so all four episodes fit.
    let p = plan(&app, id, json!({ "batch_missing": 0, "batch_upgrade": 3, "season_pack_threshold": 1.0 })).await;
    assert_eq!(p.len(), 1, "{p:?}");
    let Spec::EpisodeSearch(ids) = &p[0].spec else { panic!("{p:?}") };
    assert_eq!(ids, &[10, 30, 40], "one episode id for the file of items 1 and 2");
    assert_eq!(p[0].spec.units(), 3);
    assert_eq!(p[0].items, [1, 3, 4, 2], "the file's other episode follows the searched ones");

    // A batch of 2 takes the file (both episodes) and one more.
    let p = plan(&app, id, json!({ "batch_missing": 0, "batch_upgrade": 2, "season_pack_threshold": 1.0 })).await;
    assert_eq!(p[0].spec.units(), 2);
    assert_eq!(p[0].items.len(), 3);
}

#[tokio::test]
async fn ignoring_an_episode_ignores_the_others_of_its_file() {
    let (app, _id) = library(&[(1, 1, 4)]).await;
    files(&app, &[(1, 500), (2, 500), (3, 501), (4, 0)]).await;
    assert_eq!(hdb::with_file_mates(&app.state.db, &[2]).await.unwrap(), [1, 2]);
    assert_eq!(hdb::with_file_mates(&app.state.db, &[3]).await.unwrap(), [3]);
    assert_eq!(hdb::with_file_mates(&app.state.db, &[4, 1]).await.unwrap(), [1, 2, 4], "no file is no mate");
}

#[tokio::test]
async fn what_the_arr_is_downloading_is_not_searched_for() {
    let (app, id) = library(&[(1, 1, 3)]).await;
    pad(&app, id, 1, 1, 6).await;
    let now = predatarr::now();
    hdb::replace_downloading(&app.state.db, id, &[("episode", 20)], now).await.unwrap();
    let picked = |p: &[Planned]| p.iter().flat_map(|p| p.items.clone()).collect::<Vec<_>>();
    let settings = json!({ "batch_missing": 0, "batch_upgrade": 5, "season_pack_threshold": 1.0 });
    assert_eq!(picked(&plan(&app, id, settings.clone()).await), [1, 3], "episode 20 (item 2) is on its way");
    // A read the cycle made long ago counts for nothing.
    hdb::replace_downloading(&app.state.db, id, &[("episode", 20)], now - 2 * hdb::DOWNLOADING_FRESH).await.unwrap();
    assert_eq!(picked(&plan(&app, id, settings.clone()).await), [1, 2, 3]);
    // A person's request still goes out.
    hdb::replace_downloading(&app.state.db, id, &[("episode", 20)], now).await.unwrap();
    hdb::queue_items(&app.state.db, &[2], now).await.unwrap();
    assert!(picked(&plan(&app, id, settings).await).contains(&2));
}

/// Record the planned commands as sent, as a dispatch would.
async fn sent(app: &common::TestApp, id: i64, plan: &[Planned], now: i64) {
    for p in plan {
        let series_arr_id = if let Spec::RescanSeries(s) = p.spec { Some(s) } else { None };
        let hunt = hdb::NewHunt {
            instance_id: id,
            command: p.spec.name(),
            trigger: p.trigger,
            item_ids: &p.items,
            series_arr_id,
            season: None,
            search_units: p.spec.units(),
            upgrade_items: 0,
            long_shots: 0,
        };
        hdb::begin_hunt(&app.state.db, &hunt, now).await.unwrap();
    }
}

#[tokio::test]
async fn a_series_is_rescanned_once_for_all_the_episodes_asked_for() {
    let (app, id) = library(&[(1, 1, 24), (2, 1, 2)]).await;
    let (db, now) = (&app.state.db, predatarr::now());
    let idle = json!({ "batch_missing": 0, "batch_upgrade": 0 });
    // A person ticks a whole season, and one episode of another series.
    hdb::request_rescan(db, &(1..=25).collect::<Vec<_>>(), now).await.unwrap();
    let p = plan(&app, id, idle.clone()).await;
    let specs: Vec<_> = p.iter().map(|p| p.spec.clone()).collect();
    assert_eq!(specs, [Spec::RescanSeries(1), Spec::RescanSeries(2)]);
    assert_eq!(p[0].items, (1..=24).collect::<Vec<_>>(), "every episode asked for is answered by it");
    assert!(p.iter().all(|p| p.trigger == "manual"), "{p:?}");
    sent(&app, id, &p, now).await;
    let again = plan(&app, id, idle).await;
    assert!(again.is_empty(), "the next cycle scans the same series again: {again:?}");
}

#[tokio::test]
async fn an_episode_scanned_with_its_series_is_not_due_on_its_own_date() {
    let (app, id) = library(&[(1, 1, 6)]).await;
    let (db, now) = (&app.state.db, predatarr::now());
    let settings = InstanceSettings::default().patched(&json!({ "batch_missing": 0, "batch_upgrade": 0 })).unwrap();
    let inst = lib::get_instance(db, id).await.unwrap().unwrap();
    let due = |at: i64| cycle::plan(app.state.hunt.deps(), &inst, &settings, at);
    // Nothing is known of the files' tracks. Two were scanned five days ago, the rest came since.
    sqlx::query("UPDATE finding SET status = 'unknown', kinds = 0, media_info_missing = 1").execute(db).await.unwrap();
    for item in [1, 2] {
        hdb::ensure_row(db, item, now).await.unwrap();
    }
    sqlx::query("UPDATE item_hunt SET last_rescan_at = ?").bind(now - 5 * 86_400).execute(db).await.unwrap();
    let p = due(now).await.unwrap();
    assert_eq!((p.len(), &p[0].spec, p[0].trigger), (1, &Spec::RescanSeries(1), "auto"));
    assert_eq!(p[0].items, [3, 4, 5, 6]);
    sent(&app, id, &p, now).await;
    // The scan read the files of episodes 1 and 2 as well.
    let early = due(now + 3 * 86_400).await.unwrap();
    assert!(early.is_empty(), "scanned again after three days: {early:?}");
    let next = due(now + cycle::RESCAN_INTERVAL).await.unwrap();
    assert_eq!((next.len(), next[0].items.len()), (1, 6), "a week later, all of them together");
}

#[tokio::test]
async fn a_season_larger_than_a_days_upgrades_is_searched_episode_by_episode() {
    let (app, id) = library(&[(1, 1, 12), (2, 1, 3)]).await;
    let cap = |n: i64| json!({ "batch_missing": 0, "batch_upgrade": 5, "daily_upgrade_cap": n });
    // Twelve upgrades in one search can never fit a limit of ten a day: as one search the season
    // would wait forever.
    let p = plan(&app, id, cap(10)).await;
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!((&p[0].spec, p[0].items.len()), (&Spec::EpisodeSearch(vec![10, 20, 30, 40, 50]), 5));
    // One that fits an unspent day stays one search, and waits when the day is partly spent.
    let p = plan(&app, id, cap(12)).await;
    assert_eq!(p.iter().map(|p| p.spec.clone()).collect::<Vec<_>>(), [Spec::SeasonSearch { series: 1, season: 1 }]);
    sqlx::query(
        "INSERT INTO grab (instance_id, item_id, indexer, grabbed_at, upgrade, result, finished_at)
         VALUES (?, 13, 'x', ?2, 1, 'fixed', ?2)",
    )
    .bind(id)
    .bind(predatarr::now() - 60)
    .execute(&app.state.db)
    .await
    .unwrap();
    let p = plan(&app, id, cap(12)).await;
    assert_eq!(p.iter().map(|p| p.spec.clone()).collect::<Vec<_>>(), [Spec::SeasonSearch { series: 2, season: 1 }]);
}
