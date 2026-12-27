//! Migration 0142 on a database with dub evidence: what was filed under the scene's seasons is
//! forgotten, that of every other title and a person's marks stay.

const MIGRATION: &str = include_str!("../migrations/0142_dub_scene_seasons.sql");

const TABLES: [&str; 5] = ["dub_seen", "dub_search", "dub_refusal", "dub_check", "dub_override"];

/// How many rows each of [`TABLES`] has for the title.
async fn rows(db: &sqlx::SqlitePool, media: i64) -> Vec<i64> {
    let mut out = Vec::new();
    for table in TABLES {
        let sql = format!("SELECT COUNT(*) FROM {table} WHERE media_id = {media}");
        out.push(sqlx::query_scalar(sqlx::AssertSqlSafe(sql)).fetch_one(db).await.unwrap());
    }
    out
}

#[tokio::test]
async fn evidence_of_series_with_scene_numbers_is_learned_again() {
    let db = predatarr::db::open_memory().await.unwrap();
    // The migration ran on the empty database already; here it meets rows.
    sqlx::raw_sql(
        "DROP TRIGGER dub_search_numbers_changed;
         INSERT INTO instance (id, kind, name, base_url, api_key_enc, settings_json, created_at, updated_at) VALUES
           (1, 'sonarr', 'S', 'http://s', x'00', '{}', 1, 1);
         INSERT INTO item (id, instance_id, kind, arr_id, series_arr_id, season, episode, title, sort_title, monitored,
                           available, search_numbers, synced_at) VALUES
           (10, 1, 'episode', 100, 7, 1, 1, 'Scene', 'scene', 1, 1, NULL, 1),
           (11, 1, 'episode', 101, 7, 1, 2, 'Scene', 'scene', 1, 1, '[[2,1]]', 1),
           (12, 1, 'episode', 102, 8, 1, 1, 'Plain', 'plain', 1, 1, NULL, 1);
         INSERT INTO media_title (id, instance_id, kind, arr_id, title, synced_at) VALUES
           (1, 1, 'series', 7, 'Scene', 1), (2, 1, 'series', 8, 'Plain', 1);
         INSERT INTO dub_seen (media_id, season, lang, first_at, release)
           SELECT m.id, s.value, 'deu', 1, 'r' FROM media_title m, json_each('[-1,1]') s;
         INSERT INTO dub_search (media_id, season, days, last_day, last_at)
           SELECT m.id, s.value, 3, 1, 1 FROM media_title m, json_each('[-1,1]') s;
         INSERT INTO dub_refusal (media_id, season, lang, profile_id, rule, release, at)
           SELECT id, 1, 'deu', 1, 'quality_not_allowed', 'r', 1 FROM media_title;
         INSERT INTO dub_check (media_id, checks, at) SELECT id, 3, 1 FROM media_title;
         INSERT INTO dub_override (media_id, season, lang, available, set_at) SELECT id, 1, 'deu', 0, 1 FROM media_title;",
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::raw_sql(MIGRATION).execute(&db).await.unwrap();
    assert_eq!(rows(&db, 1).await, [1, 0, 0, 0, 1], "what names no season, and the mark");
    assert_eq!(rows(&db, 2).await, [2, 2, 1, 1, 1]);

    // A sync that changes nothing forgets nothing; new numbers forget what can hold a hunt back.
    let set = |v: &'static str| sqlx::query("UPDATE item SET search_numbers = ? WHERE id = 12").bind(v).execute(&db);
    sqlx::query("UPDATE item SET search_numbers = NULL WHERE id = 12").execute(&db).await.unwrap();
    assert_eq!(rows(&db, 2).await, [2, 2, 1, 1, 1]);
    set("[[3,1]]").await.unwrap();
    assert_eq!(rows(&db, 2).await, [2, 0, 0, 0, 1]);
}
