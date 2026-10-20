//! Findings browsing: filters, facets and keyset pagination (SPEC §7.5 `/items`).
//! Every value is bound; only fixed SQL fragments are concatenated.

use sqlx::{QueryBuilder, Sqlite, SqlitePool};

use crate::hex;
use crate::lang::Lang;

pub const STATUSES: &[&str] = &["excluded", "ignored", "missing", "violation", "unknown", "ok"];
pub const HUNT_STATES: &[&str] = &[
    "idle",
    "queued",
    "dispatched",
    "searched",
    "grabbed",
    "imported",
    "resolved",
    "cooldown",
    "stalled",
    "exhausted",
];

/// Validated filters. Empty vectors and `None` mean "no constraint".
#[derive(Debug, Clone, Default)]
pub struct ItemFilter {
    pub instance: Option<i64>,
    pub statuses: Vec<&'static str>,
    /// Violation kind bitmask; matches items with any of these bits.
    pub kinds: u8,
    pub media: Option<&'static str>,
    pub audio_has: Option<Lang>,
    pub audio_lacks: Option<Lang>,
    pub sub_has: Option<Lang>,
    pub sub_lacks: Option<Lang>,
    pub quality: Option<String>,
    pub target: Option<i64>,
    pub hunt_states: Vec<&'static str>,
    pub blocked: Option<bool>,
    pub q: Option<String>,
    pub series: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Title,
    TitleDesc,
    Added,
    AddedDesc,
    LastSearched,
}

impl Sort {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "title" => Some(Self::Title),
            "-title" => Some(Self::TitleDesc),
            "added" => Some(Self::Added),
            "-added" => Some(Self::AddedDesc),
            "last_searched" => Some(Self::LastSearched),
            _ => None,
        }
    }
}

/// The position after the last row of a page.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct Cursor {
    pub s: String,
    pub a: i64,
    pub b: i64,
    pub id: i64,
}

impl Cursor {
    pub fn encode(&self) -> String {
        hex::encode(serde_json::to_vec(self).unwrap_or_default())
    }

    pub fn decode(raw: &str) -> Option<Self> {
        if raw.len() > 2048 {
            return None;
        }
        serde_json::from_slice(&hex::decode(raw)?).ok()
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ItemRow {
    pub id: i64,
    pub instance_id: i64,
    pub instance_name: String,
    pub instance_kind: String,
    pub kind: String,
    pub arr_id: i64,
    pub series_arr_id: Option<i64>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub title: String,
    pub episode_title: Option<String>,
    pub year: Option<i64>,
    pub sort_title: String,
    pub monitored: bool,
    pub available: bool,
    pub quality_profile_id: Option<i64>,
    pub original_lang: Option<String>,
    pub original_lang_raw: Option<String>,
    pub tags_json: String,
    pub file_json: Option<String>,
    pub poster_path: Option<String>,
    pub added_at: Option<i64>,
    pub air_date: Option<i64>,
    pub quality_name: Option<String>,
    pub status: String,
    pub kinds: i64,
    pub inferred: bool,
    pub blocked_reason: Option<String>,
    pub warnings_json: Option<String>,
    pub target_id: Option<i64>,
    pub evaluated_at: Option<i64>,
    pub hunt_state: Option<String>,
    pub attempts: Option<i64>,
    pub last_searched_at: Option<i64>,
    pub cooldown_until: Option<i64>,
    pub ignored_until: Option<i64>,
    pub ignore_reason: Option<String>,
    pub hunt_note: Option<String>,
}

fn push_status(qb: &mut QueryBuilder<'_, Sqlite>, now: i64) {
    qb.push(
        "(CASE WHEN f.status IS NULL THEN 'unknown' WHEN f.status = 'excluded' THEN 'excluded' \
         WHEN h.ignored_until > ",
    );
    qb.push_bind(now);
    qb.push(" THEN 'ignored' ELSE f.status END)");
}

const SELECT: &str = "SELECT i.id, i.instance_id, n.name AS instance_name, n.kind AS instance_kind, i.kind, i.arr_id, \
    i.series_arr_id, i.season, i.episode, i.title, i.episode_title, i.year, i.sort_title, i.monitored, i.available, \
    i.quality_profile_id, i.original_lang, i.original_lang_raw, i.tags_json, i.file_json, i.poster_path, \
    i.added_at, i.air_date, i.quality_name, ";

const FROM: &str = " FROM item i JOIN instance n ON n.id = i.instance_id \
    LEFT JOIN finding f ON f.item_id = i.id LEFT JOIN item_hunt h ON h.item_id = i.id WHERE 1 = 1";

/// Which filter to leave out (for facet counts of that same dimension).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    None,
    Status,
    Kind,
    Instance,
}

fn like_lang(lang: Lang) -> String {
    format!("%,{lang},%")
}

fn push_filters(qb: &mut QueryBuilder<'_, Sqlite>, f: &ItemFilter, now: i64, skip: Skip) {
    if let (Some(id), true) = (f.instance, skip != Skip::Instance) {
        qb.push(" AND i.instance_id = ").push_bind(id);
    }
    if !f.statuses.is_empty() && skip != Skip::Status {
        qb.push(" AND ");
        push_status(qb, now);
        qb.push(" IN (");
        let mut sep = qb.separated(", ");
        for s in &f.statuses {
            sep.push_bind(*s);
        }
        sep.push_unseparated(")");
    }
    if f.kinds != 0 && skip != Skip::Kind {
        qb.push(" AND (COALESCE(f.kinds, 0) & ").push_bind(i64::from(f.kinds)).push(") != 0");
    }
    if let Some(m) = f.media {
        qb.push(" AND i.kind = ").push_bind(m);
    }
    if let Some(l) = f.audio_has {
        qb.push(" AND i.audio_langs LIKE ").push_bind(like_lang(l));
    }
    if let Some(l) = f.audio_lacks {
        qb.push(" AND i.file_json IS NOT NULL AND i.audio_langs NOT LIKE ").push_bind(like_lang(l));
    }
    if let Some(l) = f.sub_has {
        qb.push(" AND i.sub_langs LIKE ").push_bind(like_lang(l));
    }
    if let Some(l) = f.sub_lacks {
        qb.push(" AND i.file_json IS NOT NULL AND i.sub_langs NOT LIKE ").push_bind(like_lang(l));
    }
    if let Some(q) = &f.quality {
        qb.push(" AND i.quality_name = ").push_bind(q.clone());
    }
    if let Some(t) = f.target {
        qb.push(" AND f.target_id = ").push_bind(t);
    }
    if !f.hunt_states.is_empty() {
        qb.push(" AND COALESCE(h.state, 'idle') IN (");
        let mut sep = qb.separated(", ");
        for s in &f.hunt_states {
            sep.push_bind(*s);
        }
        sep.push_unseparated(")");
    }
    match f.blocked {
        Some(true) => {
            qb.push(" AND f.blocked_reason IS NOT NULL");
        }
        Some(false) => {
            qb.push(" AND f.blocked_reason IS NULL");
        }
        None => {}
    }
    if let Some(q) = &f.q {
        if q.chars().count() >= 3 {
            // Trigram index (migration 0005); the phrase is quoted, `"` doubled.
            let phrase = format!("\"{}\"", q.replace('"', "\"\""));
            qb.push(" AND i.id IN (SELECT rowid FROM item_fts WHERE item_fts MATCH ").push_bind(phrase).push(")");
        } else {
            // Too short for trigrams: scan.
            let escaped = q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
            let pattern = format!("%{escaped}%");
            qb.push(" AND (i.title LIKE ").push_bind(pattern.clone()).push(" ESCAPE '\\'");
            qb.push(" OR i.episode_title LIKE ").push_bind(pattern).push(" ESCAPE '\\')");
        }
    }
    if let Some(s) = f.series {
        qb.push(" AND i.series_arr_id = ").push_bind(s);
    }
}

/// Sort key columns as (text, int a, int b) for the keyset cursor.
fn key_exprs(sort: Sort) -> (&'static str, &'static str, &'static str) {
    match sort {
        Sort::Title | Sort::TitleDesc => ("i.sort_title", "COALESCE(i.season, -1)", "COALESCE(i.episode, -1)"),
        Sort::Added | Sort::AddedDesc => ("''", "i.added_at", "0"),
        Sort::LastSearched => ("''", "COALESCE(h.last_searched_at, 0)", "0"),
    }
}

fn descending(sort: Sort) -> bool {
    matches!(sort, Sort::TitleDesc | Sort::AddedDesc | Sort::LastSearched)
}

pub struct Page {
    pub rows: Vec<ItemRow>,
    pub next: Option<Cursor>,
}

pub async fn list(
    db: &SqlitePool,
    f: &ItemFilter,
    sort: Sort,
    cursor: Option<&Cursor>,
    limit: u32,
    now: i64,
) -> Result<Page, sqlx::Error> {
    let (s, a, b) = key_exprs(sort);
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(SELECT);
    push_status(&mut qb, now);
    qb.push(
        " AS status, COALESCE(f.kinds, 0) AS kinds, COALESCE(f.inferred, 0) AS inferred, f.blocked_reason, \
         f.warnings_json, f.target_id, f.evaluated_at, h.state AS hunt_state, h.attempts, h.last_searched_at, \
         h.cooldown_until, h.ignored_until, h.ignore_reason, h.note AS hunt_note, ",
    );
    qb.push(s).push(" AS k_s, ").push(a).push(" AS k_a, ").push(b).push(" AS k_b");
    qb.push(FROM);
    push_filters(&mut qb, f, now, Skip::None);
    let op = if descending(sort) { " < " } else { " > " };
    let dir = if descending(sort) { " DESC" } else { " ASC" };
    // Number sorts have constant text and tie-break keys; leaving them out lets
    // SQLite walk an index (item_added) instead of sorting every match.
    let numeric = s == "''";
    if let Some(c) = cursor {
        if numeric {
            qb.push(" AND (").push(a).push(", i.id)").push(op).push("(");
            qb.push_bind(c.a).push(", ").push_bind(c.id).push(")");
        } else {
            qb.push(" AND (").push(s).push(", ").push(a).push(", ").push(b).push(", i.id)").push(op).push("(");
            qb.push_bind(c.s.clone()).push(", ").push_bind(c.a).push(", ").push_bind(c.b).push(", ").push_bind(c.id);
            qb.push(")");
        }
    }
    // Order by the aliases: a literal key like `0` would mean "column 0" here.
    if numeric {
        qb.push(" ORDER BY k_a").push(dir);
    } else {
        qb.push(" ORDER BY k_s").push(dir).push(", k_a").push(dir).push(", k_b").push(dir);
    }
    qb.push(", i.id").push(dir);
    qb.push(" LIMIT ").push_bind(i64::from(limit) + 1);

    let raw: Vec<sqlx::sqlite::SqliteRow> = qb.build().fetch_all(db).await?;
    let mut rows = Vec::with_capacity(raw.len());
    let mut keys = Vec::with_capacity(raw.len());
    for r in &raw {
        use sqlx::{FromRow, Row};
        rows.push(ItemRow::from_row(r)?);
        keys.push((r.try_get::<String, _>("k_s")?, r.try_get::<i64, _>("k_a")?, r.try_get::<i64, _>("k_b")?));
    }
    let next = if rows.len() > limit as usize {
        rows.truncate(limit as usize);
        let last = rows.last().map(|r| r.id).unwrap_or(0);
        let (s, a, b) = keys[limit as usize - 1].clone();
        Some(Cursor { s, a, b, id: last })
    } else {
        None
    };
    Ok(Page { rows, next })
}

pub async fn get(db: &SqlitePool, id: i64, now: i64) -> Result<Option<ItemRow>, sqlx::Error> {
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(SELECT);
    push_status(&mut qb, now);
    qb.push(
        " AS status, COALESCE(f.kinds, 0) AS kinds, COALESCE(f.inferred, 0) AS inferred, f.blocked_reason, \
         f.warnings_json, f.target_id, f.evaluated_at, h.state AS hunt_state, h.attempts, h.last_searched_at, \
         h.cooldown_until, h.ignored_until, h.ignore_reason, h.note AS hunt_note",
    );
    qb.push(FROM).push(" AND i.id = ").push_bind(id);
    qb.build_query_as::<ItemRow>().fetch_optional(db).await
}

/// `(value, count)` pairs for one facet dimension.
pub type Counts = Vec<(String, i64)>;

pub struct Facets {
    pub status: Counts,
    pub kind: Counts,
    pub instance: Counts,
    pub blocked: i64,
    pub total: i64,
}

pub async fn facets(db: &SqlitePool, f: &ItemFilter, now: i64) -> Result<Facets, sqlx::Error> {
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT ");
    push_status(&mut qb, now);
    qb.push(" AS s, COUNT(*)").push(FROM);
    push_filters(&mut qb, f, now, Skip::Status);
    qb.push(" GROUP BY s ORDER BY s");
    let status: Counts = qb.build_query_as().fetch_all(db).await?;

    let mut kind = Vec::new();
    for (bit, name) in [(1u8, "missing"), (2, "quality"), (4, "audio"), (8, "subtitle")] {
        let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT COUNT(*)");
        qb.push(FROM);
        push_filters(&mut qb, f, now, Skip::Kind);
        qb.push(" AND (COALESCE(f.kinds, 0) & ").push_bind(i64::from(bit)).push(") != 0");
        // A kind only matters while the item is actionable.
        qb.push(" AND ");
        push_status(&mut qb, now);
        qb.push(" IN ('violation', 'missing')");
        let n: i64 = qb.build_query_scalar().fetch_one(db).await?;
        kind.push((name.to_owned(), n));
    }

    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT CAST(i.instance_id AS TEXT), COUNT(*)");
    qb.push(FROM);
    push_filters(&mut qb, f, now, Skip::Instance);
    qb.push(" GROUP BY i.instance_id");
    let instance: Counts = qb.build_query_as().fetch_all(db).await?;

    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT COUNT(*)");
    qb.push(FROM);
    push_filters(&mut qb, f, now, Skip::None);
    qb.push(" AND f.blocked_reason IS NOT NULL AND ");
    push_status(&mut qb, now);
    qb.push(" = 'violation'");
    let blocked: i64 = qb.build_query_scalar().fetch_one(db).await?;

    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT COUNT(*)");
    qb.push(FROM);
    push_filters(&mut qb, f, now, Skip::None);
    let total: i64 = qb.build_query_scalar().fetch_one(db).await?;

    Ok(Facets { status, kind, instance, blocked, total })
}

/// Items on each quality profile (for the preflight matrix).
pub async fn profile_counts(db: &SqlitePool, instance_id: i64) -> Result<Vec<(i64, i64)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT quality_profile_id, COUNT(*) FROM item WHERE instance_id = ? AND quality_profile_id IS NOT NULL
         GROUP BY quality_profile_id",
    )
    .bind(instance_id)
    .fetch_all(db)
    .await
}

/// Distinct original languages of items with an audio violation.
pub async fn violating_originals(db: &SqlitePool, instance_id: i64) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT DISTINCT i.original_lang FROM item i JOIN finding f ON f.item_id = i.id
         WHERE i.instance_id = ? AND f.status = 'violation' AND (f.kinds & 4) != 0 AND i.original_lang IS NOT NULL",
    )
    .bind(instance_id)
    .fetch_all(db)
    .await
}

/// Item ids that exist, out of `ids`.
pub async fn existing_ids(db: &SqlitePool, ids: &[i64]) -> Result<Vec<i64>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT id FROM item WHERE id IN (");
    let mut sep = qb.separated(", ");
    for id in ids {
        sep.push_bind(*id);
    }
    sep.push_unseparated(")");
    qb.build_query_scalar().fetch_all(db).await
}

/// Per-instance status and kind counts for the dashboard.
pub async fn stats(db: &SqlitePool, now: i64) -> Result<Vec<(i64, String, i64, i64, i64)>, sqlx::Error> {
    stats_of(db, now, None).await
}

/// `stats`, optionally for one instance.
pub async fn stats_of(
    db: &SqlitePool,
    now: i64,
    instance: Option<i64>,
) -> Result<Vec<(i64, String, i64, i64, i64)>, sqlx::Error> {
    // (instance_id, status, kinds, blocked, count)
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT i.instance_id, ");
    push_status(&mut qb, now);
    qb.push(
        " AS s, COALESCE(f.kinds, 0) AS k, (f.blocked_reason IS NOT NULL) AS b, COUNT(*) FROM item i \
         LEFT JOIN finding f ON f.item_id = i.id LEFT JOIN item_hunt h ON h.item_id = i.id WHERE 1 = 1",
    );
    if let Some(id) = instance {
        qb.push(" AND i.instance_id = ").push_bind(id);
    }
    qb.push(" GROUP BY i.instance_id, s, k, b");
    qb.build_query_as().fetch_all(db).await
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PreviewRow {
    pub id: i64,
    pub instance_id: i64,
    pub kind: String,
    pub title: String,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub monitored: bool,
    pub available: bool,
    pub original_lang: Option<String>,
    pub file_json: Option<String>,
    pub audio_langs: String,
    pub sub_langs: String,
}

/// Every item (optionally of one instance) with what a target preview needs.
pub async fn preview_rows(db: &SqlitePool, instance: Option<i64>) -> Result<Vec<PreviewRow>, sqlx::Error> {
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(
        "SELECT id, instance_id, kind, title, season, episode, monitored, available, original_lang, file_json, \
         audio_langs, sub_langs FROM item",
    );
    if let Some(id) = instance {
        qb.push(" WHERE instance_id = ").push_bind(id);
    }
    qb.push(" ORDER BY sort_title, season, episode, id");
    qb.build_query_as().fetch_all(db).await
}

/// Distinct instances owning `ids`.
pub async fn instances_of(db: &SqlitePool, ids: &[i64]) -> Result<Vec<i64>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT DISTINCT instance_id FROM item WHERE id IN (");
    let mut sep = qb.separated(", ");
    for id in ids {
        sep.push_bind(*id);
    }
    sep.push_unseparated(")");
    qb.build_query_scalar().fetch_all(db).await
}
