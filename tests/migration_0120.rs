//! Migration 0120 on a database that has instances and upgrade loops: the group block is switched
//! on everywhere, and the items that are loops already get the block the cycle would have made.

const MIGRATION: &str = include_str!("../migrations/0120_loop_block_group_on.sql");

/// Instance, kind, the *arr's id, group, item, imports, days it lasts.
type Block = (i64, String, i64, String, Option<i64>, i64, i64);

#[tokio::test]
async fn existing_instances_get_the_group_block_and_their_loops_a_block() {
    let db = predatarr::db::open_memory().await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO instance (id, kind, name, base_url, api_key_enc, settings_json, created_at, updated_at) VALUES
           (1, 'sonarr', 'S', 'http://s', x'00', '{\"loop_block_group\":false,\"loop_block_days\":10}', 1, 1),
           (2, 'radarr', 'R', 'http://r', x'00', '{}', 1, 1);
         INSERT INTO item (id, instance_id, kind, arr_id, series_arr_id, season, episode, title, sort_title, monitored,
                           available, synced_at) VALUES
           (10, 1, 'episode', 100, 7, 1, 1, 'Show', 'show', 1, 1, 1),
           (11, 1, 'episode', 101, 7, 1, 2, 'Show', 'show', 1, 1, 1),
           (12, 1, 'episode', 102, 8, 1, 1, 'Other', 'other', 1, 1, 1),
           (20, 2, 'movie', 5, NULL, NULL, NULL, 'Film', 'film', 1, 1, 1),
           (21, 2, 'movie', 6, NULL, NULL, NULL, 'Film 2', 'film 2', 1, 1, 1);
         INSERT INTO item_hunt (item_id, state, attempts, looped_at, loop_since) VALUES
           (10, 'looping', 3, 500, NULL), (11, 'cooldown', 2, NULL, NULL), (12, 'looping', 3, 500, NULL),
           (20, 'looping', 3, 500, 300), (21, 'looping', 3, 500, NULL);
         INSERT INTO item_outcome (item_id, instance_id, kinds, opened_at) VALUES
           (10, 1, 4, 100), (11, 1, 4, 100), (12, 1, 4, 100), (20, 2, 4, 100), (21, 2, 4, 100);
         INSERT INTO grab (instance_id, item_id, indexer, grabbed_at, result, finished_at, release_group) VALUES
           -- A loop on one group, however it is cased; the third import names none.
           (1, 10, 'ix', 200, 'no_fix', 210, 'GRP'), (1, 10, 'ix', 220, 'no_fix', 230, ' grp '), (1, 10, 'ix', 240, 'no_fix', 250, NULL),
           -- Not a loop: its group is not blocked.
           (1, 11, 'ix', 200, 'no_fix', 210, 'Solo'), (1, 11, 'ix', 220, 'no_fix', 230, 'Solo'),
           -- A loop without a group most imports share.
           (1, 12, 'ix', 200, 'no_fix', 210, 'A'), (1, 12, 'ix', 220, 'no_fix', 230, 'B'), (1, 12, 'ix', 240, 'no_fix', 250, 'A'), (1, 12, 'ix', 260, 'no_fix', 270, 'C'),
           -- A movie's loop: only the imports since the last retry count, and a fix or a grab from
           -- before the finding never does.
           (2, 20, 'ix', 200, 'no_fix', 210, 'Old'), (2, 20, 'ix', 220, 'no_fix', 230, 'Old'), (2, 20, 'ix', 240, 'no_fix', 250, 'Old'),
           (2, 20, 'ix', 310, 'no_fix', 320, 'New'), (2, 20, 'ix', 330, 'no_fix', 340, 'New'), (2, 20, 'ix', 350, 'fixed', 360, 'Other'),
           (2, 21, 'ix', 50, 'no_fix', 60, 'Early'), (2, 21, 'ix', 70, 'no_fix', 80, 'Early');",
    )
    .execute(&db)
    .await
    .unwrap();
    // The migration ran on the empty database already; here it meets rows. Twice: it can repeat.
    for _ in 0..2 {
        sqlx::raw_sql(MIGRATION).execute(&db).await.unwrap();
    }

    let on: Vec<(i64, bool)> =
        sqlx::query_as("SELECT id, json_extract(settings_json, '$.loop_block_group') FROM instance ORDER BY id")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(on, vec![(1, true), (2, true)]);
    let blocks: Vec<Block> = sqlx::query_as(
        "SELECT instance_id, kind, arr_id, release_group, item_id, imports, (expires_at - created_at) / 86400
         FROM group_block ORDER BY instance_id",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(
        blocks,
        vec![
            (1, "series".to_owned(), 7, "grp".to_owned(), Some(10), 3, 10),
            (2, "movie".to_owned(), 5, "new".to_owned(), Some(20), 2, 30),
        ]
    );
}
