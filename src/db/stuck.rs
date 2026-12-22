//! The open findings with what decides why each is still open (SPEC §7.12.1).

use sqlx::SqlitePool;

/// One open finding nobody ignored.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct StuckRow {
    pub item_id: i64,
    pub kind: String,
    pub arr_id: i64,
    pub series_arr_id: Option<i64>,
    pub season: Option<i64>,
    pub title: String,
    pub year: Option<i64>,
    pub kinds: i64,
    pub blocked_reason: Option<String>,
    pub target_id: Option<i64>,
    pub original_lang: Option<String>,
    pub hunt_state: String,
    pub cooldown_until: Option<i64>,
    pub last_searched_at: Option<i64>,
    /// In a fresh read of the *arr's queue: downloading already.
    pub downloading: bool,
    /// The file has audio, and none of it names a language.
    pub untagged: bool,
    /// Searches spent on the finding since it opened.
    pub searches: i64,
}

pub async fn rows(db: &SqlitePool, instance_id: i64, now: i64) -> Result<Vec<StuckRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT i.id AS item_id, i.kind, i.arr_id, i.series_arr_id, i.season, i.title, i.year, f.kinds, f.blocked_reason,
                f.target_id, i.original_lang, COALESCE(h.state, 'idle') AS hunt_state, h.cooldown_until,
                h.last_searched_at,
                EXISTS (SELECT 1 FROM queue_item d WHERE d.instance_id = i.instance_id AND d.kind = i.kind
                        AND d.arr_id = i.arr_id AND d.seen_at >= ?3) AS downloading,
                i.audio_langs = '' AND COALESCE(json_type(i.file_json, '$.audio') = 'array', 0) AS untagged,
                COALESCE(o.searches, 0) AS searches
         FROM item i JOIN finding f ON f.item_id = i.id
         LEFT JOIN item_hunt h ON h.item_id = i.id
         LEFT JOIN item_outcome o ON o.item_id = i.id AND o.closed_at IS NULL
         WHERE i.instance_id = ?1 AND f.status IN ('violation', 'missing')
           AND (h.ignored_until IS NULL OR h.ignored_until <= ?2)
         ORDER BY i.sort_title, i.season, i.episode, i.id",
    )
    .bind(instance_id)
    .bind(now)
    .bind(now - super::hunts::DOWNLOADING_FRESH)
    .fetch_all(db)
    .await
}
