//! Outcomes: how long findings take to fix, what searching them costs, and
//! which indexers' grabs fix them (SPEC §7.10).

use std::collections::HashMap;

use sqlx::{QueryBuilder, Sqlite, SqliteConnection, SqlitePool};

use crate::rules::{FileEvidence, kinds};

/// An import or a Bazarr download is attributed to predatarr when the finding
/// closed no longer than this many seconds before the attribution.
const LABEL_WINDOW: i64 = 900;
/// Rows read to compute the time-to-fix figures; more are ignored (newest kept).
const TTF_ROWS: i64 = 200_000;

/// Why an instance's findings were evaluated again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// The library was read again: a finding that is ok now was fixed.
    Library,
    /// Only the rules changed (a target, an assignment, a setting, the *arr's profiles, a
    /// restore): a finding that is ok now was not fixed, the rule that flagged it went away.
    Policy,
}

/// `fixed_by` of an outcome a rule change closed. Counted apart from fixes.
pub const POLICY: &str = "policy";

/// Open and close outcomes to match the findings just written: those of `items`, or of the whole
/// instance without them. A few items were judged again after every import, and going through every
/// open outcome of a large library for them kept the write lock for a good part of a second.
pub async fn sync_outcomes(
    tx: &mut SqliteConnection,
    instance_id: i64,
    items: Option<&[i64]>,
    now: i64,
    cause: Cause,
) -> Result<(), sqlx::Error> {
    // `?1` is the instance, `?2` the ids as JSON. The `+` keeps SQLite from going through the whole
    // instance by its index where it can look up the few items by theirs.
    let scoped = |instance: &str, item: &str| match items {
        Some(_) => format!("+{instance} = ?1 AND {item} IN (SELECT value FROM json_each(?2))"),
        None => format!("{instance} = ?1 AND ?2 IS NULL"),
    };
    let ids = items.map(|ids| serde_json::to_string(ids).unwrap_or_else(|_| "[]".into()));
    // Fixed (or, after a rule change, no longer flagged): the finding is ok now.
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE item_outcome SET closed_at = ?3, fixed_by = ?4
         WHERE {} AND closed_at IS NULL
           AND EXISTS (SELECT 1 FROM finding f WHERE f.item_id = item_outcome.item_id AND f.status = 'ok')",
        scoped("instance_id", "item_id")
    )))
    .bind(instance_id)
    .bind(&ids)
    .bind(now)
    .bind((cause == Cause::Policy).then_some(POLICY))
    .execute(&mut *tx)
    .await?;
    // Still open: follow the target and kinds the finding has now.
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE item_outcome SET target_id = f.target_id, kinds = f.kinds FROM finding f
         WHERE {} AND closed_at IS NULL AND f.item_id = item_outcome.item_id
           AND f.status IN ('violation', 'missing')
           AND (item_outcome.target_id IS NOT f.target_id OR item_outcome.kinds <> f.kinds)",
        scoped("item_outcome.instance_id", "item_outcome.item_id")
    )))
    .bind(instance_id)
    .bind(&ids)
    .execute(&mut *tx)
    .await?;
    // New violations.
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO item_outcome (item_id, instance_id, target_id, kinds, opened_at)
         SELECT f.item_id, i.instance_id, f.target_id, f.kinds, ?3
         FROM finding f JOIN item i ON i.id = f.item_id
         WHERE {} AND f.status IN ('violation', 'missing')
           AND NOT EXISTS (SELECT 1 FROM item_outcome o WHERE o.item_id = f.item_id AND o.closed_at IS NULL)",
        scoped("i.instance_id", "f.item_id")
    )))
    .bind(instance_id)
    .bind(&ids)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// A search covered these items: count it on their open outcomes.
pub async fn count_search(db: &mut SqliteConnection, item_id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE item_outcome SET searches = searches + 1 WHERE item_id = ? AND closed_at IS NULL")
        .bind(item_id)
        .execute(db)
        .await?;
    Ok(())
}

/// Credit predatarr (`hunt`, `queue`, `subtitle`) with the fix that just closed
/// these items' outcomes. Outcomes closed longer ago, or already credited, stay as they are.
pub async fn label_fix(db: &SqlitePool, item_ids: &[i64], by: &str, now: i64) -> Result<(), sqlx::Error> {
    if item_ids.is_empty() {
        return Ok(());
    }
    let mut q: QueryBuilder<Sqlite> = QueryBuilder::new("UPDATE item_outcome SET fixed_by = ");
    q.push_bind(by.to_owned());
    q.push(" WHERE fixed_by IS NULL AND closed_at IS NOT NULL AND closed_at >= ").push_bind(now - LABEL_WINDOW);
    q.push(" AND item_id IN (");
    let mut sep = q.separated(", ");
    for id in item_ids {
        sep.push_bind(*id);
    }
    sep.push_unseparated(")");
    q.build().execute(db).await?;
    Ok(())
}

/// A grab event of the *arr's history, as a hunt's grab records it.
pub struct GrabEvent<'a> {
    pub hunt_id: Option<i64>,
    pub indexer: &'a str,
    pub download_id: Option<&'a str>,
    /// The release's name and group, when the event names them.
    pub release: Option<&'a str>,
    pub release_group: Option<&'a str>,
    pub at: i64,
}

/// The *arr grabbed a release for a hunted item. A second grab replaces a
/// pending one (the first never led anywhere). It counts as an automatic
/// upgrade (SPEC §5.2) when the cycle searched it and the item has a file.
pub async fn record_grab(
    db: &SqlitePool,
    instance_id: i64,
    item_id: i64,
    g: &GrabEvent<'_>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO grab (instance_id, item_id, hunt_id, indexer, grabbed_at, upgrade, download_id, release,
                           release_group)
         VALUES (?1, ?2, ?3, ?4, ?5,
                 EXISTS (SELECT 1 FROM hunt WHERE id = ?3 AND trigger = 'auto')
                 AND EXISTS (SELECT 1 FROM finding WHERE item_id = ?2 AND (kinds & ?6) = 0), ?7, ?8, ?9)
         ON CONFLICT (item_id) WHERE result IS NULL DO UPDATE SET hunt_id = excluded.hunt_id,
           indexer = excluded.indexer, grabbed_at = excluded.grabbed_at, upgrade = excluded.upgrade,
           download_id = excluded.download_id, release = excluded.release, release_group = excluded.release_group",
    )
    .bind(instance_id)
    .bind(item_id)
    .bind(g.hunt_id)
    .bind(g.indexer)
    .bind(g.at)
    .bind(i64::from(kinds::MISSING))
    .bind(g.download_id)
    .bind(g.release)
    .bind(g.release_group)
    .execute(db)
    .await?;
    Ok(())
}

/// The download each item's pending grab started, by item id. `None` for a grab recorded before
/// downloads were told apart, or one the *arr's history gave no id for.
pub async fn pending_downloads(
    db: &SqlitePool,
    instance_id: i64,
) -> Result<std::collections::HashMap<i64, Option<String>>, sqlx::Error> {
    let rows: Vec<(i64, Option<String>)> =
        sqlx::query_as("SELECT item_id, download_id FROM grab WHERE instance_id = ? AND result IS NULL")
            .bind(instance_id)
            .fetch_all(db)
            .await?;
    Ok(rows.into_iter().collect())
}

/// How many of a hunt's grabs there were, and how many of those were imported.
pub async fn hunt_grabs(db: &SqlitePool, hunt_id: i64) -> Result<(i64, i64), sqlx::Error> {
    sqlx::query_as(
        "SELECT COUNT(*), COALESCE(SUM(result IN ('fixed', 'no_fix', 'unverified')), 0) FROM grab WHERE hunt_id = ?",
    )
    .bind(hunt_id)
    .fetch_one(db)
    .await
}

/// The cycle's upgrades in a sliding window (SPEC §5.2, `daily_upgrade_cap`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Upgrades {
    /// Upgrade grabs the *arr has imported.
    pub imported: i64,
    /// Upgrade grabs still on their way (neither imported nor failed yet).
    pub downloading: i64,
    /// Upgrade items an automatic search is looking for right now: each may still grab.
    pub searching: i64,
}

impl Upgrades {
    /// Real upgrades: imported or downloading.
    pub fn done(&self) -> i64 {
        self.imported + self.downloading
    }

    /// What the cap has to allow for before searching more.
    pub fn reserved(&self) -> i64 {
        self.done() + self.searching
    }
}

/// Upgrade grabs since `since`, as (imported, downloading): [`upgrades_since`] without the
/// searches, a join over the running items that `GET /instances` would pay on every read.
pub async fn upgrade_grabs(db: &SqlitePool, instance_id: i64, since: i64) -> Result<(i64, i64), sqlx::Error> {
    sqlx::query_as(
        "SELECT COALESCE(SUM(result IN ('fixed', 'no_fix', 'unverified')), 0), COALESCE(SUM(result IS NULL), 0)
         FROM grab WHERE instance_id = ? AND upgrade = 1 AND grabbed_at > ?",
    )
    .bind(instance_id)
    .bind(since)
    .fetch_one(db)
    .await
}

/// Upgrades grabbed since `since`; failed and stalled downloads don't count.
pub async fn upgrades_since(db: &SqlitePool, instance_id: i64, since: i64) -> Result<Upgrades, sqlx::Error> {
    let (imported, downloading) = upgrade_grabs(db, instance_id, since).await?;
    let searching: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM item_hunt ih
         JOIN item i ON i.id = ih.item_id
         JOIN hunt h ON h.id = ih.hunt_id
         JOIN finding f ON f.item_id = ih.item_id
         WHERE i.instance_id = ? AND ih.state IN ('dispatched', 'searched') AND h.trigger = 'auto'
           AND (f.kinds & ?) = 0",
    )
    .bind(instance_id)
    .bind(i64::from(kinds::MISSING))
    .fetch_one(db)
    .await?;
    Ok(Upgrades { imported, downloading, searching })
}

/// Close the item's pending grab with `result` (fixed, no_fix, failed, stalled). Returns the hunt
/// the grab belonged to, whose outcome may now be told differently.
pub async fn finish_grab(db: &SqlitePool, item_id: i64, result: &str, now: i64) -> Result<Option<i64>, sqlx::Error> {
    let hunt: Option<Option<i64>> = sqlx::query_scalar(
        "UPDATE grab SET result = ?, finished_at = ? WHERE item_id = ? AND result IS NULL RETURNING hunt_id",
    )
    .bind(result)
    .bind(now)
    .bind(item_id)
    .fetch_optional(db)
    .await?;
    Ok(hunt.flatten())
}

/// `grab.result` of an import whose file could not be judged (finding `unknown`, e.g. no mediaInfo
/// yet): neither a fix nor a failure. A later evaluation that can judge it settles it as `fixed`
/// or `no_fix` ([`judged_unverified`]).
pub const UNVERIFIED: &str = "unverified";

/// Close the item's pending grab as imported without a fix, keeping what the import left: the
/// finding's violation kinds and the audio languages of the file (`None` without mediaInfo).
pub async fn finish_no_fix(db: &SqlitePool, item_id: i64, now: i64) -> Result<Option<i64>, sqlx::Error> {
    close_no_fix(db, item_id, None, now).await
}

/// `finish_no_fix` of the grab in state `from` (`None`: the pending one).
async fn close_no_fix(db: &SqlitePool, item_id: i64, from: Option<&str>, now: i64) -> Result<Option<i64>, sqlx::Error> {
    let file: Option<Option<String>> =
        sqlx::query_scalar("SELECT file_json FROM item WHERE id = ?").bind(item_id).fetch_optional(db).await?;
    let file: Option<FileEvidence> = file.flatten().and_then(|f| serde_json::from_str(&f).ok());
    let audio = file
        .filter(|f| f.audio.is_some())
        .map(|f| f.audio_langs().iter().map(ToString::to_string).collect::<Vec<_>>().join(","));
    let hunts: Vec<Option<i64>> = sqlx::query_scalar(
        "UPDATE grab SET result = 'no_fix', finished_at = ?1, audio = ?2,
           kinds = (SELECT kinds FROM finding WHERE item_id = grab.item_id)
         WHERE item_id = ?3 AND result IS ?4 RETURNING hunt_id",
    )
    .bind(now)
    .bind(audio)
    .bind(item_id)
    .bind(from)
    .fetch_all(db)
    .await?;
    Ok(hunts.into_iter().flatten().max())
}

/// Items of the instance with an `unverified` import whose finding can be judged now:
/// `(item id, finding status, hunt state)`, status `ok`, `violation` or `missing`.
pub async fn judged_unverified(db: &SqlitePool, instance_id: i64) -> Result<Vec<(i64, String, String)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT DISTINCT g.item_id, f.status, COALESCE(h.state, 'idle')
         FROM grab g JOIN finding f ON f.item_id = g.item_id LEFT JOIN item_hunt h ON h.item_id = g.item_id
         WHERE g.instance_id = ? AND g.result = 'unverified' AND f.status IN ('ok', 'violation', 'missing')",
    )
    .bind(instance_id)
    .fetch_all(db)
    .await
}

/// The item's `unverified` import turned out to fix it: the grab counts as `fixed` and the outcome
/// the evaluation closed is credited to the hunt (unless a rule change closed it, or it was credited
/// already). Returns the hunt the grab belonged to.
///
/// Any closure since the grab finished counts, with no upper bound: the evaluation that closed
/// the outcome stamps it with its own clock (`hunt::evaluate`), which can be a second or more past
/// the cycle's `now`. Bounding by `now` lost the credit whenever a second ticked over between
/// the two (CI run #110).
pub async fn settle_unverified_fix(db: &SqlitePool, item_id: i64) -> Result<Option<i64>, sqlx::Error> {
    let hunts: Vec<(Option<i64>, i64)> = sqlx::query_as(
        "UPDATE grab SET result = 'fixed' WHERE item_id = ? AND result = 'unverified'
         RETURNING hunt_id, finished_at",
    )
    .bind(item_id)
    .fetch_all(db)
    .await?;
    if let Some(since) = hunts.iter().map(|(_, at)| *at).min() {
        sqlx::query(
            "UPDATE item_outcome SET fixed_by = 'hunt'
             WHERE item_id = ? AND fixed_by IS NULL AND closed_at IS NOT NULL AND closed_at >= ?",
        )
        .bind(item_id)
        .bind(since)
        .execute(db)
        .await?;
    }
    Ok(hunts.into_iter().filter_map(|(h, _)| h).max())
}

/// The item's `unverified` import turned out to leave it violating: the grab counts as `no_fix`,
/// with what the file has now, and towards an upgrade loop like any other import without a fix.
pub async fn settle_unverified_no_fix(db: &SqlitePool, item_id: i64, now: i64) -> Result<Option<i64>, sqlx::Error> {
    close_no_fix(db, item_id, Some(UNVERIFIED), now).await
}

/// A hunt's grab that was imported and left the item still violating its target.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct NoFix {
    pub release: Option<String>,
    pub release_group: Option<String>,
    pub indexer: String,
    pub grabbed_at: i64,
    pub finished_at: i64,
    /// Violation kinds after the import (bitmask as in `finding`); `None` for one from before.
    pub kinds: Option<i64>,
    /// The imported file's audio languages, comma-separated; `None` without mediaInfo.
    pub audio: Option<String>,
}

/// Imports that count towards an upgrade loop: the item's hunt grabs imported without a fix
/// while its finding has been open, since the hunt last started counting (a retry or a reset),
/// newest first.
const LOOP_WHERE: &str = "FROM grab g
     JOIN item_outcome o ON o.item_id = g.item_id AND o.closed_at IS NULL
     LEFT JOIN item_hunt h ON h.item_id = g.item_id
     WHERE g.item_id = ? AND g.result = 'no_fix' AND g.grabbed_at >= o.opened_at
       AND g.finished_at > COALESCE(h.loop_since, -1)";

/// How many imports count towards the item's upgrade loop.
pub async fn loop_imports(db: &SqlitePool, item_id: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT COUNT(*) {LOOP_WHERE}"))).bind(item_id).fetch_one(db).await
}

/// The newest `limit` imports that count towards the item's upgrade loop.
pub async fn loop_grabs(db: &SqlitePool, item_id: i64, limit: i64) -> Result<Vec<NoFix>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT g.release, g.release_group, g.indexer, g.grabbed_at, g.finished_at, g.kinds, g.audio {LOOP_WHERE}
         ORDER BY g.finished_at DESC, g.id DESC LIMIT ?"
    )))
    .bind(item_id)
    .bind(limit)
    .fetch_all(db)
    .await
}

/// How many of the instance's items are upgrade loops, and the release group most of their counted
/// imports came from, with how many.
pub async fn looping_summary(db: &SqlitePool, instance_id: i64) -> Result<(i64, Option<(String, i64)>), sqlx::Error> {
    let items: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM item_hunt h JOIN item i ON i.id = h.item_id WHERE i.instance_id = ? AND h.state = 'looping'",
    )
    .bind(instance_id)
    .fetch_one(db)
    .await?;
    if items == 0 {
        return Ok((0, None));
    }
    let group: Option<(String, i64)> = sqlx::query_as(
        "SELECT g.release_group, COUNT(*) AS n FROM grab g JOIN item_hunt h ON h.item_id = g.item_id
         WHERE g.instance_id = ? AND h.state = 'looping' AND g.result = 'no_fix' AND g.release_group IS NOT NULL
           AND g.finished_at > COALESCE(h.loop_since, -1)
         GROUP BY g.release_group ORDER BY n DESC, g.release_group LIMIT 1",
    )
    .bind(instance_id)
    .fetch_optional(db)
    .await?;
    Ok((items, group))
}

/// One import that counts towards an upgrade loop, with the item it went to.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct LoopImport {
    pub item_id: i64,
    /// The movie's or the series' title.
    pub title: String,
    pub series_arr_id: Option<i64>,
    pub release_group: Option<String>,
    pub indexer: String,
    /// The imported file's audio languages, comma-separated; `None` without mediaInfo.
    pub audio: Option<String>,
}

/// The newest `limit` imports that count towards the instance's upgrade loops (the ones
/// [`looping_summary`] counts), newest first.
pub async fn looping_imports(db: &SqlitePool, instance_id: i64, limit: i64) -> Result<Vec<LoopImport>, sqlx::Error> {
    sqlx::query_as(
        "SELECT g.item_id, i.title, i.series_arr_id, g.release_group, g.indexer, g.audio
         FROM grab g JOIN item_hunt h ON h.item_id = g.item_id JOIN item i ON i.id = g.item_id
         WHERE g.instance_id = ? AND h.state = 'looping' AND g.result = 'no_fix'
           AND g.finished_at > COALESCE(h.loop_since, -1)
         ORDER BY g.id DESC LIMIT ?",
    )
    .bind(instance_id)
    .bind(limit)
    .fetch_all(db)
    .await
}

/// Releases a hunt's grab imported since `since` without a fix, for items that still violate their
/// target with a file and whose finding has been open since before the grab (indexer-proxy §5.12):
/// `(instance id, item kind, release name)`, each once. A missing item is left out: the same
/// release may fill it again.
pub async fn imported_without_fix(db: &SqlitePool, since: i64) -> Result<Vec<(i64, String, String)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT DISTINCT g.instance_id, i.kind, g.release
         FROM grab g
         JOIN item i ON i.id = g.item_id
         JOIN item_outcome o ON o.item_id = g.item_id AND o.closed_at IS NULL
         JOIN finding f ON f.item_id = g.item_id
         WHERE g.result = 'no_fix' AND g.release IS NOT NULL AND g.grabbed_at >= ?1
           AND g.grabbed_at >= o.opened_at AND f.status = 'violation' AND (f.kinds & ?2) = 0",
    )
    .bind(since)
    .bind(i64::from(kinds::MISSING))
    .fetch_all(db)
    .await
}

/// The release name of the file of every item that violates its target with a file (indexer-proxy
/// §5.12): `(instance id, item kind, release name)`. Taking that release again brings the same file.
pub async fn violating_files(db: &SqlitePool) -> Result<Vec<(i64, String, String)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT i.instance_id, i.kind, json_extract(i.file_json, '$.release_name')
         FROM finding f JOIN item i ON i.id = f.item_id
         WHERE f.status = 'violation' AND (f.kinds & ?) = 0
           AND json_extract(i.file_json, '$.release_name') IS NOT NULL",
    )
    .bind(i64::from(kinds::MISSING))
    .fetch_all(db)
    .await
}

/// Seconds → (median, 90th percentile) by nearest rank. `None` when empty.
pub fn percentiles(mut secs: Vec<i64>) -> Option<(i64, i64)> {
    if secs.is_empty() {
        return None;
    }
    secs.sort_unstable();
    let rank = |p: f64| secs[(((secs.len() as f64) * p).ceil() as usize).clamp(1, secs.len()) - 1];
    Some((rank(0.5), rank(0.9)))
}

#[derive(Debug, Clone, Default, PartialEq, sqlx::FromRow)]
pub struct Summary {
    /// Stretches that began in the range.
    pub opened: i64,
    /// Stretches that ended in the range because the item was fixed.
    pub fixed: i64,
    pub fixed_by_hunt: i64,
    pub fixed_by_queue: i64,
    pub fixed_by_subtitle: i64,
    /// Stretches a rule change ended in the range (not fixes).
    pub reassessed: i64,
    /// Violating now (whatever the range).
    pub open_now: i64,
}

pub async fn summary(db: &SqlitePool, from: i64, to: i64, instance: Option<i64>) -> Result<Summary, sqlx::Error> {
    sqlx::query_as(
        "SELECT
           COALESCE(SUM(opened_at >= ?1 AND opened_at < ?2), 0) AS opened,
           COALESCE(SUM(closed_at >= ?1 AND closed_at < ?2 AND fixed_by IS NOT 'policy'), 0) AS fixed,
           COALESCE(SUM(closed_at >= ?1 AND closed_at < ?2 AND fixed_by = 'hunt'), 0) AS fixed_by_hunt,
           COALESCE(SUM(closed_at >= ?1 AND closed_at < ?2 AND fixed_by = 'queue'), 0) AS fixed_by_queue,
           COALESCE(SUM(closed_at >= ?1 AND closed_at < ?2 AND fixed_by = 'subtitle'), 0) AS fixed_by_subtitle,
           COALESCE(SUM(closed_at >= ?1 AND closed_at < ?2 AND fixed_by = 'policy'), 0) AS reassessed,
           COALESCE(SUM(closed_at IS NULL), 0) AS open_now
         FROM item_outcome WHERE (?3 IS NULL OR instance_id = ?3)",
    )
    .bind(from)
    .bind(to)
    .bind(instance)
    .fetch_one(db)
    .await
}

/// Time to fix over the outcomes that were fixed in the range.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TimeToFix {
    pub count: i64,
    pub median_secs: Option<i64>,
    pub p90_secs: Option<i64>,
    /// Per violation kind (an item with several counts in each).
    pub by_kind: Vec<KindTime>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KindTime {
    pub kind: &'static str,
    pub count: i64,
    pub median_secs: i64,
}

pub async fn time_to_fix(db: &SqlitePool, from: i64, to: i64, instance: Option<i64>) -> Result<TimeToFix, sqlx::Error> {
    let rows: Vec<(i64, i64, i64)> = sqlx::query_as(
        "SELECT kinds, opened_at, closed_at FROM item_outcome
         WHERE closed_at >= ?1 AND closed_at < ?2 AND fixed_by IS NOT 'policy' AND (?3 IS NULL OR instance_id = ?3)
         ORDER BY closed_at DESC LIMIT ?4",
    )
    .bind(from)
    .bind(to)
    .bind(instance)
    .bind(TTF_ROWS)
    .fetch_all(db)
    .await?;
    let secs = |opened: i64, closed: i64| (closed - opened).max(0);
    let all: Vec<i64> = rows.iter().map(|&(_, o, c)| secs(o, c)).collect();
    let mut out = TimeToFix { count: all.len() as i64, ..TimeToFix::default() };
    if let Some((median, p90)) = percentiles(all) {
        out.median_secs = Some(median);
        out.p90_secs = Some(p90);
    }
    let mut per_kind: HashMap<&'static str, Vec<i64>> = HashMap::new();
    for &(mask, opened, closed) in &rows {
        for name in kinds::names(mask as u8) {
            per_kind.entry(name).or_default().push(secs(opened, closed));
        }
    }
    for kind in ["missing", "audio", "subtitle", "quality"] {
        if let Some(v) = per_kind.remove(kind) {
            let count = v.len() as i64;
            if let Some((median, _)) = percentiles(v) {
                out.by_kind.push(KindTime { kind, count, median_secs: median });
            }
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct IndexerRow {
    pub indexer: String,
    pub grabs: i64,
    pub fixed: i64,
    pub no_fix: i64,
    pub unverified: i64,
    pub failed: i64,
    pub stalled: i64,
    pub pending: i64,
}

/// Grabs per indexer in the range, busiest first.
pub async fn indexers(
    db: &SqlitePool,
    from: i64,
    to: i64,
    instance: Option<i64>,
) -> Result<Vec<IndexerRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT indexer, COUNT(*) AS grabs,
                COALESCE(SUM(result = 'fixed'), 0) AS fixed,
                COALESCE(SUM(result = 'no_fix'), 0) AS no_fix,
                COALESCE(SUM(result = 'unverified'), 0) AS unverified,
                COALESCE(SUM(result = 'failed'), 0) AS failed,
                COALESCE(SUM(result = 'stalled'), 0) AS stalled,
                COALESCE(SUM(result IS NULL), 0) AS pending
         FROM grab WHERE grabbed_at >= ?1 AND grabbed_at < ?2 AND (?3 IS NULL OR instance_id = ?3)
         GROUP BY indexer ORDER BY grabs DESC, indexer LIMIT 50",
    )
    .bind(from)
    .bind(to)
    .bind(instance)
    .fetch_all(db)
    .await
}

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct TargetRow {
    pub target_id: Option<i64>,
    pub name: Option<String>,
    /// Outcomes still open.
    pub open: i64,
    /// Outcomes that closed because the item was fixed.
    pub fixed: i64,
    /// Searches over all these outcomes.
    pub searches: i64,
    /// Searches spent on outcomes that are still open.
    pub unresolved_searches: i64,
    /// Items of this target the hunt has given up on.
    pub exhausted: i64,
    /// Items of this target the hunt leaves alone as upgrade loops.
    pub looping: i64,
}

/// Targets ranked by searches spent on findings that are still open. Counts the
/// outcomes that were open at some point in the range.
pub async fn targets(
    db: &SqlitePool,
    from: i64,
    to: i64,
    instance: Option<i64>,
) -> Result<Vec<TargetRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT o.target_id, t.name AS name,
                COALESCE(SUM(o.closed_at IS NULL), 0) AS open,
                COALESCE(SUM(o.closed_at IS NOT NULL AND o.fixed_by IS NOT 'policy'), 0) AS fixed,
                COALESCE(SUM(o.searches), 0) AS searches,
                COALESCE(SUM(CASE WHEN o.closed_at IS NULL THEN o.searches ELSE 0 END), 0) AS unresolved_searches,
                COALESCE(SUM(o.closed_at IS NULL AND h.state = 'exhausted'), 0) AS exhausted,
                COALESCE(SUM(o.closed_at IS NULL AND h.state = 'looping'), 0) AS looping
         FROM item_outcome o
         LEFT JOIN target t ON t.id = o.target_id
         LEFT JOIN item_hunt h ON h.item_id = o.item_id
         WHERE o.opened_at < ?2 AND (o.closed_at IS NULL OR o.closed_at >= ?1) AND (?3 IS NULL OR o.instance_id = ?3)
         GROUP BY o.target_id
         ORDER BY unresolved_searches DESC, searches DESC, o.target_id
         LIMIT 20",
    )
    .bind(from)
    .bind(to)
    .bind(instance)
    .fetch_all(db)
    .await
}

/// When the oldest outcome still on record began.
pub async fn recorded_since(db: &SqlitePool, instance: Option<i64>) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT MIN(opened_at) FROM item_outcome WHERE (?1 IS NULL OR instance_id = ?1)")
        .bind(instance)
        .fetch_one(db)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank_percentiles() {
        assert_eq!(percentiles(vec![]), None);
        assert_eq!(percentiles(vec![7]), Some((7, 7)));
        assert_eq!(percentiles(vec![40, 10, 30, 20]), Some((20, 40)));
        let ten: Vec<i64> = (1..=10).collect();
        assert_eq!(percentiles(ten), Some((5, 9)));
    }

    #[tokio::test]
    async fn a_settled_fix_is_the_hunts_even_when_the_evaluation_closed_it_later() {
        let db = crate::db::open_memory().await.unwrap();
        for sql in [
            "INSERT INTO instance (id, kind, name, base_url, api_key_enc, settings_json, created_at, updated_at)
             VALUES (1, 'radarr', 'r', 'http://r', x'', '{}', 0, 0)",
            "INSERT INTO item (id, instance_id, kind, arr_id, title, sort_title, monitored, available, synced_at)
             VALUES (1, 1, 'movie', 1, 'A', 'a', 1, 1, 1)",
            // The grab finished unjudged at 100; the outcome closed before it stays the user's.
            "INSERT INTO grab (instance_id, item_id, hunt_id, indexer, grabbed_at, result, finished_at)
             VALUES (1, 1, 7, 'x', 90, 'unverified', 100)",
            "INSERT INTO item_outcome (item_id, instance_id, kinds, opened_at, closed_at)
             VALUES (1, 1, 4, 10, 50), (1, 1, 4, 60, 105)",
        ] {
            sqlx::query(sql).execute(&db).await.unwrap();
        }
        // The cycle's clock read 103; the evaluation that closed the outcome read 105.
        assert_eq!(settle_unverified_fix(&db, 1).await.unwrap(), Some(7));
        let by: Vec<(i64, Option<String>)> =
            sqlx::query_as("SELECT closed_at, fixed_by FROM item_outcome ORDER BY closed_at")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(by, [(50, None), (105, Some("hunt".to_owned()))]);
        let result: String = sqlx::query_scalar("SELECT result FROM grab").fetch_one(&db).await.unwrap();
        assert_eq!(result, "fixed");
    }
}
