//! The figures of the backlog forecast (SPEC §7.12).

use sqlx::SqlitePool;

use super::hunts::state;

/// An open finding, with what decides whether the cycle would search it.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct OpenItem {
    pub item_id: i64,
    pub kinds: i64,
    pub blocked: bool,
    pub ignored: bool,
    /// Waiting out its cooldown.
    pub cooling: bool,
    /// No search has covered it yet.
    pub never_searched: bool,
    pub hunt_state: String,
    /// In a fresh read of the *arr's queue: downloading already.
    pub downloading: bool,
    /// The target the finding is judged against: its hunt policy decides what is searched.
    pub target_id: Option<i64>,
}

impl OpenItem {
    pub fn given_up(&self) -> bool {
        self.hunt_state == state::EXHAUSTED
    }

    pub fn looping(&self) -> bool {
        self.hunt_state == state::LOOPING
    }

    /// A search or a download is under way: the cycle leaves it alone until that ends.
    pub fn in_progress(&self) -> bool {
        self.downloading
            || [state::QUEUED, state::DISPATCHED, state::SEARCHED, state::GRABBED].contains(&&*self.hunt_state)
    }
}

pub async fn open_items(db: &SqlitePool, instance_id: i64, now: i64) -> Result<Vec<OpenItem>, sqlx::Error> {
    sqlx::query_as(
        "SELECT f.item_id, f.kinds, f.blocked_reason IS NOT NULL AS blocked,
                COALESCE(h.ignored_until > ?1, 0) AS ignored,
                COALESCE(h.cooldown_until > ?1, 0) AS cooling,
                h.last_searched_at IS NULL AS never_searched,
                COALESCE(h.state, 'idle') AS hunt_state,
                EXISTS (SELECT 1 FROM queue_item d WHERE d.instance_id = i.instance_id AND d.kind = i.kind
                        AND d.arr_id = i.arr_id AND d.seen_at >= ?3) AS downloading,
                f.target_id
         FROM item i JOIN finding f ON f.item_id = i.id LEFT JOIN item_hunt h ON h.item_id = i.id
         WHERE i.instance_id = ?2 AND f.status IN ('violation', 'missing')",
    )
    .bind(now)
    .bind(instance_id)
    .bind(now - super::hunts::DOWNLOADING_FRESH)
    .fetch_all(db)
    .await
}

/// Searches sent since a moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, sqlx::FromRow)]
pub struct Searches {
    /// Search units, what the caps count.
    pub units: i64,
    /// Items those units covered: a season search is one unit for many.
    pub items: i64,
    /// Upgrade items among the cycle's own searches.
    pub upgrade_items: i64,
}

pub async fn searches(db: &SqlitePool, instance_id: i64, since: i64) -> Result<Searches, sqlx::Error> {
    sqlx::query_as(
        "SELECT COALESCE(SUM(search_units), 0) AS units,
                COALESCE(SUM(json_array_length(item_ids_json)), 0) AS items,
                COALESCE(SUM(CASE WHEN trigger = 'auto' THEN upgrade_items ELSE 0 END), 0) AS upgrade_items
         FROM hunt
         WHERE instance_id = ? AND created_at >= ? AND search_units > 0 AND state <> 'dispatch_failed'",
    )
    .bind(instance_id)
    .bind(since)
    .fetch_one(db)
    .await
}

/// Search units per UTC day since a moment, days without any left out, oldest first.
pub async fn search_days(db: &SqlitePool, instance_id: i64, since: i64) -> Result<Vec<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT SUM(search_units) FROM hunt
         WHERE instance_id = ? AND created_at >= ? AND search_units > 0 AND state <> 'dispatch_failed'
         GROUP BY created_at / 86400 ORDER BY created_at / 86400",
    )
    .bind(instance_id)
    .bind(since)
    .fetch_all(db)
    .await
}

/// Real upgrades since a moment, the way the daily limit counts them (SPEC §5.2).
pub async fn upgrade_grabs(db: &SqlitePool, instance_id: i64, since: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM grab WHERE instance_id = ? AND upgrade = 1 AND grabbed_at >= ?
           AND (result IS NULL OR result IN ('fixed', 'no_fix', 'unverified'))",
    )
    .bind(instance_id)
    .bind(since)
    .fetch_one(db)
    .await
}

/// Findings of the kinds in `mask` opened per UTC day since a moment, days without any left out.
pub async fn opened_days(db: &SqlitePool, instance_id: i64, since: i64, mask: i64) -> Result<Vec<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM item_outcome WHERE instance_id = ? AND opened_at >= ? AND (kinds & ?) <> 0
         GROUP BY opened_at / 86400",
    )
    .bind(instance_id)
    .bind(since)
    .bind(mask)
    .fetch_all(db)
    .await
}

/// The largest daily query limit of the indexers linked to the instance. `None` without any limit:
/// no indexer is linked (the *arr's own may be in use), or one of them has none.
pub async fn indexer_query_limit(db: &SqlitePool, instance_id: i64) -> Result<Option<i64>, sqlx::Error> {
    let (links, limited, most): (i64, i64, Option<i64>) = sqlx::query_as(
        "SELECT COUNT(*), COUNT(i.queries_per_day),
                MAX(CASE i.queries_unit WHEN 'hour' THEN i.queries_per_day * 24 ELSE i.queries_per_day END)
         FROM indexer_link l JOIN indexer i ON i.id = l.indexer_id
         WHERE l.instance_id = ? AND l.enabled = 1 AND i.enabled = 1 AND i.state <> 'disabled'",
    )
    .bind(instance_id)
    .fetch_one(db)
    .await?;
    Ok(most.filter(|_| links > 0 && links == limited))
}

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct TargetBudget {
    pub target_id: Option<i64>,
    pub name: Option<String>,
    /// Search units, each hunt's split evenly over its items.
    pub searches: f64,
    /// Findings hunts fixed since the moment asked for.
    pub fixed: i64,
    /// Findings open now.
    pub open: i64,
    /// Search units of every target, the listed ones and the rest.
    pub all_searches: f64,
}

/// Search units per target since a moment, largest first. An item counts under the target it has
/// now, so a target's past searches move with its items.
pub async fn target_budget(
    db: &SqlitePool,
    since: i64,
    instance: Option<i64>,
) -> Result<Vec<TargetBudget>, sqlx::Error> {
    sqlx::query_as(
        "WITH spent AS (
           SELECT f.target_id, SUM(CAST(h.search_units AS REAL) / json_array_length(h.item_ids_json)) AS searches
           FROM hunt h, json_each(h.item_ids_json) j JOIN finding f ON f.item_id = j.value
           WHERE h.created_at >= ?1 AND h.search_units > 0 AND h.state <> 'dispatch_failed'
             AND (?2 IS NULL OR h.instance_id = ?2)
           GROUP BY f.target_id),
         outcome AS (
           SELECT target_id,
                  COALESCE(SUM(closed_at >= ?1 AND fixed_by = 'hunt'), 0) AS fixed,
                  COALESCE(SUM(closed_at IS NULL), 0) AS open
           FROM item_outcome
           WHERE (closed_at IS NULL OR closed_at >= ?1) AND (?2 IS NULL OR instance_id = ?2)
           GROUP BY target_id)
         SELECT s.target_id, t.name AS name, s.searches AS searches,
                COALESCE(o.fixed, 0) AS fixed, COALESCE(o.open, 0) AS open,
                SUM(s.searches) OVER () AS all_searches
         FROM spent s
         LEFT JOIN target t ON t.id = s.target_id
         LEFT JOIN outcome o ON o.target_id IS s.target_id
         ORDER BY s.searches DESC, s.target_id
         LIMIT 20",
    )
    .bind(since)
    .bind(instance)
    .fetch_all(db)
    .await
}

/// Open findings (below target or without a file) per UTC day from `since` to `now`, oldest first,
/// from the daily snapshots; days before the first snapshot are left out.
pub async fn open_by_day(db: &SqlitePool, instance_id: i64, since: i64, now: i64) -> Result<Vec<i64>, sqlx::Error> {
    let day = super::history::DAY_SECS;
    let counts = super::history::daily_counts(db, since / day, now / day, Some(instance_id)).await?;
    Ok(counts.values().map(|c| c.violation + c.missing).collect())
}
