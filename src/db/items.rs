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
    "looping",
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
    /// Only findings blocked for one of these reasons.
    pub blocked_reasons: Vec<&'static str>,
    pub q: Option<String>,
    pub series: Option<i64>,
    /// Only items whose status unclear subtitle data alone decides.
    pub subs_unclear: bool,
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
    /// Recently searched only: when the first page was read (0 before this existed). A hunt
    /// rewrites the sort key, so a row searched after it sorts as never searched: it comes at the
    /// end of the list rather than above the pages still to come, where it would be skipped.
    #[serde(default)]
    pub t: i64,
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
    pub series_type: Option<String>,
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
    /// Kinds a waiver took off the finding.
    pub waived: i64,
    /// The stored release check: its verdict and time, and whether it is about the item's current
    /// file and newer than the last change of the *arr's setup.
    pub check_verdict: Option<String>,
    pub check_at: Option<i64>,
    pub check_current: bool,
    /// When the item was taken out of the hunt as an upgrade loop (read by `get` only).
    #[sqlx(default)]
    pub looped_at: Option<i64>,
}

fn push_status(qb: &mut QueryBuilder<Sqlite>, now: i64) {
    qb.push(
        "(CASE WHEN f.status IS NULL THEN 'unknown' WHEN f.status = 'excluded' THEN 'excluded' \
         WHEN h.ignored_until > ",
    );
    qb.push_bind(now);
    qb.push(" THEN 'ignored' ELSE f.status END)");
}

const SELECT: &str = "SELECT i.id, i.instance_id, n.name AS instance_name, n.kind AS instance_kind, i.kind, i.arr_id, \
    i.series_arr_id, i.season, i.episode, i.title, i.episode_title, i.year, i.sort_title, i.monitored, i.available, \
    i.quality_profile_id, i.original_lang, i.original_lang_raw, i.tags_json, i.series_type, i.file_json, i.poster_path, \
    i.added_at, i.air_date, i.quality_name, ";

/// `CROSS JOIN` keeps `item` the outer loop: SQLite never reorders one. A plain join let the planner
/// start from the few `instance` rows, which loses the order of the item indexes `list` walks: every
/// page then sorted the whole library (40 ms in a large library, 140 ms by date added).
const JOINS: &str = " CROSS JOIN instance n ON n.id = i.instance_id \
    LEFT JOIN finding f ON f.item_id = i.id LEFT JOIN item_hunt h ON h.item_id = i.id \
    LEFT JOIN release_check rc ON rc.item_id = i.id";

const COLUMNS: &str = " AS status, COALESCE(f.kinds, 0) AS kinds, COALESCE(f.inferred, 0) AS inferred, f.blocked_reason, \
    f.warnings_json, f.target_id, f.evaluated_at, h.state AS hunt_state, h.attempts, h.last_searched_at, \
    h.cooldown_until, h.ignored_until, h.ignore_reason, h.note AS hunt_note, COALESCE(f.waived, 0) AS waived, \
    rc.verdict AS check_verdict, rc.checked_at AS check_at, \
    COALESCE(rc.file_id = COALESCE(json_extract(i.file_json, '$.file_id'), 0) \
      AND rc.checked_at >= COALESCE((SELECT c.config_changed_at FROM checkpoint c WHERE c.instance_id = i.instance_id), 0), 0) \
      AS check_current";

fn push_from(qb: &mut QueryBuilder<Sqlite>) {
    qb.push(" FROM item i").push(JOINS).push(" WHERE 1 = 1");
}

/// Which filter to leave out (for facet counts of that same dimension).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    None,
    Status,
    Kind,
    Instance,
    /// These three, `blocked` and its reasons: the facets apply them per dimension, in Rust (`facets`).
    Facets,
}

impl Skip {
    fn skips(self, dim: Skip) -> bool {
        self == dim || self == Skip::Facets
    }
}

fn like_lang(lang: Lang) -> String {
    format!("%,{lang},%")
}

fn push_filters(qb: &mut QueryBuilder<Sqlite>, f: &ItemFilter, now: i64, skip: Skip) {
    if let (Some(id), false) = (f.instance, skip.skips(Skip::Instance)) {
        qb.push(" AND i.instance_id = ").push_bind(id);
    }
    if !f.statuses.is_empty() && !skip.skips(Skip::Status) {
        qb.push(" AND ");
        push_status(qb, now);
        qb.push(" IN (");
        let mut sep = qb.separated(", ");
        for s in &f.statuses {
            sep.push_bind(*s);
        }
        sep.push_unseparated(")");
    }
    if f.kinds != 0 && !skip.skips(Skip::Kind) {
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
    match f.blocked.filter(|_| skip != Skip::Facets) {
        Some(true) => {
            qb.push(" AND f.blocked_reason IS NOT NULL");
        }
        Some(false) => {
            qb.push(" AND f.blocked_reason IS NULL");
        }
        None => {}
    }
    if !f.blocked_reasons.is_empty() && skip != Skip::Facets {
        qb.push(" AND f.blocked_reason IN (");
        let mut sep = qb.separated(", ");
        for r in &f.blocked_reasons {
            sep.push_bind(*r);
        }
        sep.push_unseparated(")");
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
    if f.subs_unclear {
        qb.push(" AND f.subs_unclear = 1");
    }
}

/// Sort key columns as (text, int a, int b) for the keyset cursor. `as_of` is the cursor's
/// [`Cursor::t`] (see there); 0 reads the keys as they are now.
fn key_exprs(sort: Sort, as_of: i64) -> (&'static str, String, &'static str) {
    match sort {
        Sort::Title | Sort::TitleDesc => ("i.sort_title", "COALESCE(i.season, -1)".into(), "COALESCE(i.episode, -1)"),
        Sort::Added | Sort::AddedDesc => ("''", "i.added_at".into(), "0"),
        Sort::LastSearched if as_of > 0 => (
            "''",
            // An integer, formatted: nothing from the request reaches the SQL as text.
            format!(
                "CASE WHEN COALESCE(h.last_searched_at, 0) > {as_of} THEN 0 ELSE COALESCE(h.last_searched_at, 0) END"
            ),
            "0",
        ),
        Sort::LastSearched => ("''", "COALESCE(h.last_searched_at, 0)".into(), "0"),
    }
}

/// The snapshot time a page reads its keys at: the cursor's, never later than now.
fn as_of(sort: Sort, cursor: Option<&Cursor>, now: i64) -> i64 {
    match cursor {
        Some(c) if sort == Sort::LastSearched && c.t > 0 => c.t.min(now),
        _ => 0,
    }
}

fn descending(sort: Sort) -> bool {
    matches!(sort, Sort::TitleDesc | Sort::AddedDesc | Sort::LastSearched)
}

pub struct Page {
    pub rows: Vec<ItemRow>,
    pub next: Option<Cursor>,
}

/// `FROM` to `LIMIT` of one page.
fn push_page(qb: &mut QueryBuilder<Sqlite>, f: &ItemFilter, sort: Sort, cursor: Option<&Cursor>, limit: u32, now: i64) {
    let (s, a, b) = key_exprs(sort, as_of(sort, cursor, now));
    push_from(qb);
    push_filters(qb, f, now, Skip::None);
    let op = if descending(sort) { " < " } else { " > " };
    let dir = if descending(sort) { " DESC" } else { " ASC" };
    // Number sorts have constant text and tie-break keys; leaving them out lets
    // SQLite walk an index (item_added) instead of sorting every match.
    let numeric = s == "''";
    if let Some(c) = cursor {
        if numeric {
            qb.push(" AND (").push(&a).push(", i.id)").push(op).push("(");
            qb.push_bind(c.a).push(", ").push_bind(c.id).push(")");
        } else {
            qb.push(" AND (").push(s).push(", ").push(&a).push(", ").push(b).push(", i.id)").push(op).push("(");
            qb.push_bind(c.s.clone()).push(", ").push_bind(c.a).push(", ").push_bind(c.b).push(", ").push_bind(c.id);
            qb.push(")");
        }
    }
    // Order by the aliases: a literal key like `0` would mean "column 0" here. The title sort names
    // the columns instead, in the order of `item_sort` and `item_instance_sort`, which an expression
    // would hide from the planner: a NULL sorts below every number, as the cursor's -1 does.
    if numeric {
        qb.push(" ORDER BY k_a").push(dir);
    } else {
        qb.push(" ORDER BY i.sort_title").push(dir).push(", i.season").push(dir).push(", i.episode").push(dir);
    }
    qb.push(", i.id").push(dir);
    qb.push(" LIMIT ").push_bind(i64::from(limit) + 1);
}

/// `prefix` is empty, or `EXPLAIN QUERY PLAN ` in a test. Last searched lives in `item_hunt`, so no
/// item index holds its order and every match gets sorted: that sort takes only the ids and keys, and
/// the page's rows are read after it. With whole rows, `file_json` and all, it took six times as long.
fn list_query(
    prefix: &str,
    f: &ItemFilter,
    sort: Sort,
    cursor: Option<&Cursor>,
    limit: u32,
    now: i64,
) -> QueryBuilder<Sqlite> {
    let (s, a, b) = key_exprs(sort, as_of(sort, cursor, now));
    let keys = format!("{s} AS k_s, {a} AS k_a, {b} AS k_b");
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(prefix);
    if sort == Sort::LastSearched {
        qb.push("WITH page AS NOT MATERIALIZED (SELECT i.id AS page_id, ").push(&keys);
        push_page(&mut qb, f, sort, cursor, limit, now);
        qb.push(") ").push(SELECT);
        push_status(&mut qb, now);
        qb.push(COLUMNS).push(", k_s, k_a, k_b FROM page CROSS JOIN item i ON i.id = page_id").push(JOINS);
        qb.push(" ORDER BY k_a DESC, i.id DESC");
    } else {
        qb.push(SELECT);
        push_status(&mut qb, now);
        qb.push(COLUMNS).push(", ").push(&keys);
        push_page(&mut qb, f, sort, cursor, limit, now);
    }
    qb
}

pub async fn list(
    db: &SqlitePool,
    f: &ItemFilter,
    sort: Sort,
    cursor: Option<&Cursor>,
    limit: u32,
    now: i64,
) -> Result<Page, sqlx::Error> {
    let mut qb = list_query("", f, sort, cursor, limit, now);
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
        // Recently searched: every later page reads the keys as the first one did.
        let t = match cursor {
            _ if sort != Sort::LastSearched => 0,
            Some(c) if c.t > 0 => c.t.min(now),
            _ => now,
        };
        Some(Cursor { s, a, b, id: last, t })
    } else {
        None
    };
    Ok(Page { rows, next })
}

pub async fn get(db: &SqlitePool, id: i64, now: i64) -> Result<Option<ItemRow>, sqlx::Error> {
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(SELECT);
    push_status(&mut qb, now);
    qb.push(COLUMNS).push(", h.looped_at");
    push_from(&mut qb);
    qb.push(" AND i.id = ").push_bind(id);
    qb.build_query_as::<ItemRow>().fetch_optional(db).await
}

/// `(value, count)` pairs for one facet dimension.
pub type Counts = Vec<(String, i64)>;

pub struct Facets {
    pub status: Counts,
    pub kind: Counts,
    pub instance: Counts,
    pub blocked: i64,
    /// Blocked items per reason, whatever the filter says about `blocked` and its reasons.
    pub blocked_reasons: Counts,
    pub total: i64,
    /// Items that pass every filter and whose status unclear subtitle data alone decides.
    pub subs_unclear: i64,
}

/// Every count the facets need, in one pass over the library: the rows are grouped by the three
/// dimensions a facet leaves its own filter out of (status, kinds, instance) plus the blocked reason, with
/// every other filter applied. Each facet then sums the groups that pass the other two filters.
/// (One query per dimension and kind scanned the library eight times.)
pub async fn facets(db: &SqlitePool, f: &ItemFilter, now: i64) -> Result<Facets, sqlx::Error> {
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT i.instance_id, ");
    push_status(&mut qb, now);
    qb.push(
        " AS s, COALESCE(f.kinds, 0) AS k, f.blocked_reason AS b, COUNT(*), \
         COALESCE(SUM(f.subs_unclear), 0)",
    );
    push_from(&mut qb);
    push_filters(&mut qb, f, now, Skip::Facets);
    qb.push(" GROUP BY i.instance_id, s, k, b");
    let groups: Vec<Group> = qb.build_query_as().fetch_all(db).await?;
    Ok(facets_of(&groups, f))
}

/// `(instance, status, kinds, blocked reason, count, of them with unclear subtitle data)`.
type Group = (i64, String, i64, Option<String>, i64, i64);

/// The facets from the groups `facets` reads.
fn facets_of(groups: &[Group], f: &ItemFilter) -> Facets {
    let instance_ok = |id: i64| f.instance.is_none_or(|want| want == id);
    let status_ok = |s: &str| f.statuses.is_empty() || f.statuses.contains(&s);
    let kind_ok = |k: i64| f.kinds == 0 || k & i64::from(f.kinds) != 0;
    let blocked_ok = |b: Option<&str>| {
        f.blocked.is_none_or(|want| want == b.is_some())
            && (f.blocked_reasons.is_empty() || b.is_some_and(|b| f.blocked_reasons.contains(&b)))
    };
    // A kind only matters while the item is actionable.
    let actionable = |s: &str| s == "violation" || s == "missing";

    let mut status = std::collections::BTreeMap::<String, i64>::new();
    let mut kind = [("missing", 1, 0), ("quality", 2, 0), ("audio", 4, 0), ("subtitle", 8, 0)];
    let mut instance = std::collections::BTreeMap::<i64, i64>::new();
    let mut blocked_reasons = std::collections::BTreeMap::<String, i64>::new();
    let (mut blocked, mut total, mut subs_unclear) = (0, 0, 0);
    for (id, s, k, b, n, u) in groups {
        let (i_ok, s_ok, k_ok, b_ok) = (instance_ok(*id), status_ok(s), kind_ok(*k), blocked_ok(b.as_deref()));
        if i_ok && k_ok && b_ok {
            *status.entry(s.clone()).or_default() += n;
        }
        if i_ok && s_ok && b_ok && actionable(s) {
            for (_, bit, count) in &mut kind {
                if k & *bit != 0 {
                    *count += n;
                }
            }
        }
        if s_ok && k_ok && b_ok {
            *instance.entry(*id).or_default() += n;
        }
        if i_ok && s_ok && k_ok {
            // What `blocked=true` returns, of any status: an ignored finding stays blocked.
            if let Some(reason) = b {
                blocked += n;
                *blocked_reasons.entry(reason.clone()).or_default() += n;
            }
            if b_ok {
                total += n;
                subs_unclear += u;
            }
        }
    }
    Facets {
        status: status.into_iter().collect(),
        kind: kind.into_iter().map(|(name, _, n)| (name.to_owned(), n)).collect(),
        instance: instance.into_iter().map(|(id, n)| (id.to_string(), n)).collect(),
        blocked,
        blocked_reasons: blocked_reasons.into_iter().collect(),
        total,
        subs_unclear,
    }
}

/// Quality names of the items, most common first, from the index `item_instance_quality` alone
/// (migration 0104). Names longer than the 64 bytes the `quality` filter takes are left out:
/// `length` of text counts characters, so the name is measured as a blob.
pub async fn qualities(db: &SqlitePool, instance: Option<i64>) -> Result<Vec<(String, i64)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT quality_name, COUNT(*) AS n FROM item
         WHERE quality_name IS NOT NULL AND length(CAST(quality_name AS BLOB)) <= 64 AND (?1 IS NULL OR instance_id = ?1)
         GROUP BY quality_name ORDER BY n DESC, quality_name LIMIT 200",
    )
    .bind(instance)
    .fetch_all(db)
    .await
}

/// Answered from the index `item_instance_profile` alone (migration 0041), not the item rows.
const PROFILE_COUNTS: &str = "SELECT quality_profile_id, COUNT(*) FROM item
    WHERE instance_id = ? AND quality_profile_id IS NOT NULL GROUP BY quality_profile_id";

/// Items on each quality profile (for the preflight matrix).
pub async fn profile_counts(db: &SqlitePool, instance_id: i64) -> Result<Vec<(i64, i64)>, sqlx::Error> {
    sqlx::query_as(PROFILE_COUNTS).bind(instance_id).fetch_all(db).await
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

/// Items of an instance with an audio violation whose file the *arr holds to be a revision of its
/// quality (a PROPER, REPACK or v2: `FileEvidence::revised`).
pub async fn revised_audio_violations(db: &SqlitePool, instance_id: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM item i JOIN finding f ON f.item_id = i.id
         WHERE i.instance_id = ? AND f.status = 'violation' AND (f.kinds & 4) != 0
           AND json_extract(i.file_json, '$.revised') = 1",
    )
    .bind(instance_id)
    .fetch_one(db)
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

/// One row of [`stats_with_target`]: status, kinds, blocked, target, items.
pub type SnapshotRow = (String, i64, i64, Option<i64>, i64);

/// What a snapshot of an instance needs, in one scan of its library: items per status (an ignored
/// item is told apart as in [`stats_of`]), violation kinds, whether blocked, and the target that
/// judged them. The counts per target come from the same rows, so the library is read once.
pub async fn stats_with_target(db: &SqlitePool, now: i64, instance: i64) -> Result<Vec<SnapshotRow>, sqlx::Error> {
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT ");
    push_status(&mut qb, now);
    qb.push(
        " AS s, COALESCE(f.kinds, 0) AS k, (f.blocked_reason IS NOT NULL) AS b, f.target_id, COUNT(*) FROM item i \
         LEFT JOIN finding f ON f.item_id = i.id LEFT JOIN item_hunt h ON h.item_id = i.id WHERE i.instance_id = ",
    );
    qb.push_bind(instance);
    qb.push(" GROUP BY s, k, b, f.target_id");
    qb.build_query_as().fetch_all(db).await
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PreviewRow {
    pub id: i64,
    pub instance_id: i64,
    pub quality_profile_id: Option<i64>,
    pub kind: String,
    /// The target the item is judged against now.
    pub target_id: Option<i64>,
    pub series_arr_id: Option<i64>,
    pub title: String,
    pub episode_title: Option<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub monitored: bool,
    pub available: bool,
    pub original_lang: Option<String>,
    pub file_json: Option<String>,
    pub audio_langs: String,
    pub sub_langs: String,
    /// The item's waiver (SPEC §4.4), as the evaluation reads it.
    pub waiver_kinds: i64,
    pub waiver_file_key: Option<String>,
    pub waiver_file_kinds: i64,
}

/// Every item (optionally of one instance) with what a target preview needs, one at a time: their
/// file facts together run to tens of megabytes.
pub fn preview_rows(
    db: &SqlitePool,
    instance: Option<i64>,
) -> impl futures_util::Stream<Item = Result<PreviewRow, sqlx::Error>> + Send + '_ {
    sqlx::query_as(
        "SELECT i.id, i.instance_id, i.quality_profile_id, i.kind, f.target_id, i.series_arr_id, i.title, i.episode_title, i.season, i.episode, i.monitored, i.available, \
         i.original_lang, i.file_json, i.audio_langs, i.sub_langs, COALESCE(w.kinds, 0) AS waiver_kinds, \
         w.file_key AS waiver_file_key, COALESCE(w.file_kinds, 0) AS waiver_file_kinds \
         FROM item i LEFT JOIN item_waiver w ON w.item_id = i.id LEFT JOIN finding f ON f.item_id = i.id \
         WHERE (?1 IS NULL OR i.instance_id = ?1) \
         ORDER BY i.sort_title, i.season, i.episode, i.id",
    )
    .bind(instance)
    .fetch(db)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn g(instance: i64, status: &str, kinds: i64, blocked: bool, n: i64) -> Group {
        (instance, status.to_owned(), kinds, blocked.then(|| "no_dub".to_owned()), n, 0)
    }

    /// A season and episode of NULL must keep sorting as the cursor's -1 in both directions, or a
    /// page boundary would skip or repeat rows.
    #[tokio::test]
    async fn pages_walk_every_item_once_in_the_order_of_their_keys() {
        use crate::db::library::{self as lib, ItemRecord, NewInstance};
        let db = crate::db::open_memory().await.unwrap();
        let new = NewInstance {
            kind: "sonarr",
            name: "t",
            base_url: "http://127.0.0.1:1",
            allow_http: true,
            enabled: false,
            settings_json: "{}",
        };
        let id = lib::insert_instance(&db, &new, |_| vec![0], 1).await.unwrap().unwrap();
        let mut records = Vec::new();
        for (n, (title, season, episode)) in [
            ("a", None, None),
            ("a", Some(0), Some(0)),
            ("a", Some(1), None),
            ("a", Some(1), Some(2)),
            ("b", None, Some(4)),
            ("b", Some(2), Some(1)),
            ("c", None, None),
            ("c", None, None),
        ]
        .into_iter()
        .enumerate()
        {
            records.push(ItemRecord {
                kind: if season.is_some() { "episode" } else { "movie" },
                arr_id: n as i64 + 1,
                series_arr_id: season.map(|_| 1),
                season,
                episode,
                title: title.to_owned(),
                sort_title: title.to_owned(),
                ..ItemRecord::default()
            });
        }
        lib::replace_items(&db, id, &records, &[], 1).await.unwrap();
        for sort in [Sort::Title, Sort::TitleDesc] {
            let mut seen: Vec<(String, Option<i64>, Option<i64>, i64)> = Vec::new();
            let mut cursor = None;
            loop {
                let page = list(&db, &ItemFilter::default(), sort, cursor.as_ref(), 3, 0).await.unwrap();
                seen.extend(page.rows.iter().map(|r| (r.sort_title.clone(), r.season, r.episode, r.id)));
                cursor = page.next;
                if cursor.is_none() {
                    break;
                }
            }
            let mut sorted = seen.clone();
            sorted.sort_by_key(|r| (r.0.clone(), r.1.unwrap_or(-1), r.2.unwrap_or(-1), r.3));
            if sort == Sort::TitleDesc {
                sorted.reverse();
            }
            assert_eq!(seen, sorted, "{sort:?}");
            assert_eq!(seen.len(), 8, "{sort:?}");
        }
    }

    /// Two instances and the statistics `PRAGMA optimize` leaves: this is what
    /// made the planner start from `instance`.
    async fn planned() -> SqlitePool {
        let db = crate::db::open_memory().await.unwrap();
        for id in [1, 2] {
            sqlx::query(
                "INSERT INTO instance (id, kind, name, base_url, api_key_enc, settings_json, created_at, updated_at)
                 VALUES (?1, 'sonarr', 'i' || ?1, 'http://x', x'00', '{}', 0, 0)",
            )
            .bind(id)
            .execute(&db)
            .await
            .unwrap();
        }
        sqlx::query(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 5000)
             INSERT INTO item (id, instance_id, kind, arr_id, series_arr_id, season, episode, title, sort_title,
                               monitored, available, added_at, synced_at)
             SELECT i, 1 + (i % 10 = 0), 'episode', i, i / 40, i / 8 % 6, i % 24, 't' || i, 't' || (i / 40), 1, 1, i, 0
             FROM n",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO finding (item_id, status, kinds, inferred, evaluated_at) SELECT id, 'ok', 0, 0, 0 FROM item",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("ANALYZE").execute(&db).await.unwrap();
        db
    }

    async fn plan_of(db: &SqlitePool, f: &ItemFilter, sort: Sort, cursor: Option<&Cursor>) -> Vec<String> {
        let rows: Vec<(i64, i64, i64, String)> =
            list_query("EXPLAIN QUERY PLAN ", f, sort, cursor, 100, 0).build_query_as().fetch_all(db).await.unwrap();
        rows.into_iter().map(|r| r.3).collect()
    }

    #[tokio::test]
    async fn pages_walk_an_index_instead_of_sorting_the_library() {
        let db = planned().await;
        let all = ItemFilter::default();
        let one = ItemFilter { instance: Some(2), ..ItemFilter::default() };
        let cursor = Cursor { s: "t50".to_owned(), a: 1, b: 2, id: 3, t: 0 };
        for (f, sort, cursor, index) in [
            (&all, Sort::Title, None, "item_sort"),
            (&all, Sort::TitleDesc, None, "item_sort"),
            (&all, Sort::Title, Some(&cursor), "item_sort"),
            (&all, Sort::TitleDesc, Some(&cursor), "item_sort"),
            (&all, Sort::Added, None, "item_added"),
            (&all, Sort::AddedDesc, None, "item_added"),
            (&one, Sort::Title, None, "item_instance_sort"),
            (&one, Sort::TitleDesc, None, "item_instance_sort"),
            (&one, Sort::Title, Some(&cursor), "item_instance_sort"),
        ] {
            let plan = plan_of(&db, f, sort, cursor).await;
            assert!(plan.first().is_some_and(|d| d.contains(index)), "{sort:?} {plan:?}");
            assert!(!plan.iter().any(|d| d.contains("TEMP B-TREE")), "{sort:?} {plan:?}");
        }
    }

    #[tokio::test]
    async fn the_last_searched_sort_leaves_the_rows_out_of_it() {
        let db = planned().await;
        let plan = plan_of(&db, &ItemFilter::default(), Sort::LastSearched, None).await;
        assert!(plan.iter().any(|d| d.contains("page")), "{plan:?}");

        // Ties on "never searched" and real times, across pages, newest first, as the single
        // statement it replaced returned them.
        sqlx::query("INSERT INTO item_hunt (item_id, last_searched_at) VALUES (5, 100), (6, 300), (7, 200)")
            .execute(&db)
            .await
            .unwrap();
        let f = ItemFilter { series: Some(0), ..ItemFilter::default() };
        let mut seen = Vec::new();
        let mut cursor = None;
        loop {
            let page = list(&db, &f, Sort::LastSearched, cursor.as_ref(), 4, 0).await.unwrap();
            seen.extend(page.rows.iter().map(|r| (r.id, r.status.clone(), r.last_searched_at)));
            cursor = page.next;
            if cursor.is_none() {
                break;
            }
        }
        let ids: Vec<i64> = seen.iter().map(|r| r.0).collect();
        assert_eq!(ids[..3], [6, 7, 5]);
        assert_eq!(ids[3..], (1..40).rev().filter(|i| ![5, 6, 7].contains(i)).collect::<Vec<i64>>()[..]);
        assert_eq!(seen[0], (6, "ok".to_owned(), Some(300)));
    }

    #[tokio::test]
    async fn a_row_searched_while_paging_by_last_searched_is_not_skipped() {
        let db = planned().await;
        sqlx::query("INSERT INTO item_hunt (item_id, last_searched_at) VALUES (5, 100), (6, 300), (7, 200)")
            .execute(&db)
            .await
            .unwrap();
        let f = ItemFilter { series: Some(0), ..ItemFilter::default() };
        let first = list(&db, &f, Sort::LastSearched, None, 4, 1000).await.unwrap();
        assert_eq!(first.rows.iter().map(|r| r.id).collect::<Vec<_>>(), [6, 7, 5, 39]);
        // A hunt searches item 10, still on a later page, and item 6, already shown.
        sqlx::query("INSERT INTO item_hunt (item_id, last_searched_at) VALUES (10, 1500)").execute(&db).await.unwrap();
        sqlx::query("UPDATE item_hunt SET last_searched_at = 1600 WHERE item_id = 6").execute(&db).await.unwrap();
        let mut seen = Vec::new();
        let mut cursor = first.next;
        while let Some(c) = cursor {
            assert_eq!(c.t, 1000, "every page reads the keys as the first did");
            let page = list(&db, &f, Sort::LastSearched, Some(&c), 4, 2000).await.unwrap();
            seen.extend(page.rows.iter().map(|r| r.id));
            cursor = page.next;
        }
        // Every row not shown yet comes, item 10 in its place among the never searched; the one
        // shown already may come again (the GUI keeps the first), none goes missing.
        let mut want: Vec<i64> = (1..39).rev().filter(|i| ![5, 6, 7].contains(i)).collect();
        want.insert(want.iter().position(|&i| i < 6).unwrap(), 6);
        assert_eq!(seen, want);
        // A cursor from before the snapshot existed still pages, at the keys as they are now.
        let old = Cursor { t: 0, ..list(&db, &f, Sort::LastSearched, None, 1, 2000).await.unwrap().next.unwrap() };
        assert!(list(&db, &f, Sort::LastSearched, Some(&old), 4, 2000).await.is_ok());
    }

    #[tokio::test]
    async fn profile_counts_read_an_index_not_the_items() {
        let db = crate::db::open_memory().await.unwrap();
        let plan: Vec<(i64, i64, i64, String)> =
            sqlx::query_as(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {PROFILE_COUNTS}")))
                .bind(1)
                .fetch_all(&db)
                .await
                .unwrap();
        let plan: Vec<_> = plan.into_iter().map(|r| r.3).collect();
        assert!(plan.iter().any(|d| d.contains("COVERING INDEX item_instance_profile")), "{plan:?}");
    }

    #[test]
    fn each_facet_leaves_out_only_its_own_filter() {
        let groups = [
            g(1, "violation", 4, false, 10),   // audio
            g(1, "violation", 4 | 8, true, 2), // audio + subtitle, blocked
            g(1, "missing", 1, false, 3),
            g(1, "ok", 0, false, 50),
            g(2, "violation", 8, false, 7), // subtitle
            g(2, "ignored", 4, false, 5),   // audio, but not actionable
            g(2, "ok", 0, false, 40),
            (2, "unknown".to_owned(), 0, None, 6, 4), // 4 only for unclear subtitle data
        ];
        let none = facets_of(&groups, &ItemFilter::default());
        assert_eq!(none.total, 123);
        assert_eq!(none.subs_unclear, 4);
        assert_eq!(none.blocked_reasons, [("no_dub".to_owned(), 2)]);
        assert_eq!(
            none.status,
            [("ignored", 5), ("missing", 3), ("ok", 90), ("unknown", 6), ("violation", 19)]
                .map(|(s, n)| (s.to_owned(), n))
                .to_vec()
        );
        assert_eq!(
            none.kind,
            [("missing", 3), ("quality", 0), ("audio", 12), ("subtitle", 9)].map(|(s, n)| (s.to_owned(), n)).to_vec()
        );
        assert_eq!(none.instance, vec![("1".to_owned(), 65), ("2".to_owned(), 58)]);
        assert_eq!(none.blocked, 2);

        // Instance 1, violations, audio.
        let f = ItemFilter { instance: Some(1), statuses: vec!["violation"], kinds: 4, ..ItemFilter::default() };
        let one = facets_of(&groups, &f);
        assert_eq!(one.total, 12);
        assert_eq!(one.subs_unclear, 0);
        assert_eq!(one.blocked, 2);
        // Status: instance 1 and audio, any status.
        assert_eq!(one.status, vec![("violation".to_owned(), 12)]);
        // Kind: instance 1 and violations, any kind.
        assert_eq!(
            one.kind,
            [("missing", 0), ("quality", 0), ("audio", 12), ("subtitle", 2)].map(|(s, n)| (s.to_owned(), n)).to_vec()
        );
        // Instance: violations with audio, any instance (instance 2's audio item is ignored).
        assert_eq!(one.instance, vec![("1".to_owned(), 12)]);
    }
}
