//! The evidence on which languages a title can be had in (docs/specs/dub-availability.md).

use std::collections::HashMap;

use sqlx::{FromRow, QueryBuilder, Sqlite, SqlitePool};

use super::begin_write;
use crate::dub::{Knowledge, Refusal, Searched, WHOLE_TITLE};
use crate::lang::Lang;

/// A title whose evidence changed.
#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct TitleRef {
    pub instance_id: i64,
    pub kind: String,
    pub arr_id: i64,
}

/// How the item's profile judged the releases of a scope in a language (spec §4.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub profile: i64,
    /// The rule that refused it; `None`: the *arr may take it.
    pub rule: Option<&'static str>,
    pub release: String,
    pub at: i64,
}

/// Write what the proxy noticed, in one transaction. Returns the titles it changed something for:
/// a language seen for the first time, a day of searches, or a new verdict. A language seen for the
/// first time also puts the scope's parked items back into the hunt ([`rearm_first_seen`]).
pub async fn write(
    db: &SqlitePool,
    seen: &HashMap<(i64, i64, Lang), (i64, String)>,
    searched: &HashMap<(i64, i64), i64>,
    verdicts: &HashMap<(i64, i64, Lang), Verdict>,
) -> Result<Vec<TitleRef>, sqlx::Error> {
    let mut tx = begin_write(db).await?;
    let mut media: Vec<i64> = Vec::new();
    let mut first_seen: Vec<(i64, i64, Lang)> = Vec::new();
    for (&(media_id, season, lang), (at, release)) in seen {
        let done = sqlx::query(
            "INSERT OR IGNORE INTO dub_seen (media_id, season, lang, first_at, release)
             SELECT id, ?, ?, ?, ? FROM media_title WHERE id = ?",
        )
        .bind(season)
        .bind(lang.as_str())
        .bind(at)
        .bind(release)
        .bind(media_id)
        .execute(&mut *tx)
        .await?;
        if done.rows_affected() > 0 {
            media.push(media_id);
            first_seen.push((media_id, season, lang));
        }
    }
    for (&(media_id, season), &at) in searched {
        let day = at.div_euclid(86_400);
        let done = sqlx::query(
            "INSERT INTO dub_search (media_id, season, days, last_day, last_at)
             SELECT id, ?, 1, ?, ? FROM media_title WHERE id = ?
             ON CONFLICT (media_id, season) DO UPDATE SET
                days = days + 1, last_day = excluded.last_day, last_at = excluded.last_at
             WHERE excluded.last_day > last_day",
        )
        .bind(season)
        .bind(day)
        .bind(at)
        .bind(media_id)
        .execute(&mut *tx)
        .await?;
        if done.rows_affected() > 0 {
            media.push(media_id);
        }
    }
    for (&(media_id, season, lang), v) in verdicts {
        // A refusal never replaces what the same profile already said; a release it may take
        // replaces a refusal. Another profile judges afresh.
        let done = sqlx::query(
            "INSERT INTO dub_refusal (media_id, season, lang, profile_id, rule, release, at)
             SELECT id, ?, ?, ?, ?, ?, ? FROM media_title WHERE id = ?
             ON CONFLICT (media_id, season, lang) DO UPDATE SET
                profile_id = excluded.profile_id, rule = excluded.rule, release = excluded.release, at = excluded.at
             WHERE dub_refusal.profile_id <> excluded.profile_id
                OR (dub_refusal.rule IS NOT NULL AND excluded.rule IS NULL)",
        )
        .bind(season)
        .bind(lang.as_str())
        .bind(v.profile)
        .bind(v.rule)
        .bind(&v.release)
        .bind(v.at)
        .bind(media_id)
        .execute(&mut *tx)
        .await?;
        if done.rows_affected() > 0 {
            media.push(media_id);
        }
    }
    media.sort_unstable();
    media.dedup();
    let mut out = Vec::with_capacity(media.len());
    for chunk in media.chunks(ID_CHUNK) {
        let mut q: QueryBuilder<Sqlite> =
            QueryBuilder::new("SELECT instance_id, kind, arr_id FROM media_title WHERE id IN (");
        let mut sep = q.separated(", ");
        for id in chunk {
            sep.push_bind(*id);
        }
        sep.push_unseparated(")");
        out.extend(q.build_query_as::<TitleRef>().fetch_all(&mut *tx).await?);
    }
    tx.commit().await?;
    rearm_first_seen(db, &first_seen, crate::now()).await?;
    Ok(out)
}

/// A dub turned up for a scope for the first time (dub-availability spec §4, "Coming back"): the
/// items of that scope the hunt had parked (exhausted, an upgrade loop, cooling down or stalled)
/// whose finding is missing or an audio violation, and whose file lacks the language, go back into
/// the normal hunt order at once, attempts, waits and empty searches counted afresh
/// ([`super::hunts::reset_items`]). Without this they waited for `exhausted_retry_after`. Returns
/// how many items were re-armed.
pub async fn rearm_first_seen(db: &SqlitePool, first_seen: &[(i64, i64, Lang)], now: i64) -> Result<u64, sqlx::Error> {
    let mut n = 0;
    for &(media_id, season, lang) in first_seen {
        let items: Vec<i64> = sqlx::query_scalar(
            "SELECT i.id FROM media_title m
             JOIN item i ON i.instance_id = m.instance_id
             JOIN finding f ON f.item_id = i.id
             JOIN item_hunt h ON h.item_id = i.id
             WHERE m.id = ?1
               AND ((m.kind = 'movie' AND i.kind = 'movie' AND i.arr_id = m.arr_id)
                 OR (m.kind = 'series' AND i.kind = 'episode' AND i.series_arr_id = m.arr_id
                     AND (?2 < 0 OR i.season = ?2)))
               AND h.state IN ('exhausted', 'looping', 'cooldown', 'stalled')
               AND (f.status = 'missing' OR (f.status = 'violation' AND (f.kinds & ?3) <> 0))
               AND instr(i.audio_langs, ',' || ?4 || ',') = 0",
        )
        .bind(media_id)
        .bind(season)
        .bind(i64::from(crate::rules::kinds::AUDIO))
        .bind(lang.as_str())
        .fetch_all(db)
        .await?;
        n += super::hunts::reset_items(db, &items, now).await?;
    }
    if n > 0 {
        tracing::info!(items = n, "a dub seen for the first time put parked items back into the hunt");
    }
    Ok(n)
}

/// What is known already, so that repeating it costs no write.
pub type Known = (Vec<(i64, i64, Lang)>, Vec<((i64, i64), i64)>, Vec<((i64, i64, Lang), (i64, bool))>);

pub async fn known(db: &SqlitePool) -> Result<Known, sqlx::Error> {
    let seen: Vec<(i64, i64, String)> =
        sqlx::query_as("SELECT media_id, season, lang FROM dub_seen").fetch_all(db).await?;
    let searched: Vec<(i64, i64, i64)> =
        sqlx::query_as("SELECT media_id, season, last_day FROM dub_search").fetch_all(db).await?;
    let verdicts: Vec<(i64, i64, String, i64, bool)> =
        sqlx::query_as("SELECT media_id, season, lang, profile_id, rule IS NOT NULL FROM dub_refusal")
            .fetch_all(db)
            .await?;
    Ok((
        seen.into_iter().filter_map(|(m, s, l)| Some((m, s, Lang::parse(&l)?))).collect(),
        searched.into_iter().map(|(m, s, d)| ((m, s), d)).collect(),
        verdicts.into_iter().filter_map(|(m, s, l, p, r)| Some(((m, s, Lang::parse(&l)?), (p, r)))).collect(),
    ))
}

/// Ids bound per statement.
const ID_CHUNK: usize = 500;
/// A scope of more titles than this reads the whole instance.
const SCOPED_MAX: usize = 2 * ID_CHUNK;

fn in_titles(q: &mut QueryBuilder<Sqlite>, column: &str, titles: &[i64]) {
    q.push(format!(" AND {column} IN ("));
    let mut sep = q.separated(", ");
    for t in titles {
        sep.push_bind(*t);
    }
    sep.push_unseparated(")");
}

/// The evidence on `titles` (their *arr ids), or on every title of the instance.
pub async fn knowledge(db: &SqlitePool, instance_id: i64, titles: Option<&[i64]>) -> Result<Knowledge, sqlx::Error> {
    let titles = titles.filter(|t| t.len() <= SCOPED_MAX);
    let mut k = Knowledge::default();
    let chunks: Vec<Option<&[i64]>> = match titles {
        Some(t) => t.chunks(ID_CHUNK).map(Some).collect(),
        None => vec![None],
    };
    for chunk in chunks {
        let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(
            "SELECT m.arr_id, e.season, e.lang FROM dub_seen e JOIN media_title m ON m.id = e.media_id
             WHERE m.instance_id = ",
        );
        q.push_bind(instance_id);
        if let Some(c) = chunk {
            in_titles(&mut q, "m.arr_id", c);
        }
        for (arr, season, lang) in q.build_query_as::<(i64, i64, String)>().fetch_all(db).await? {
            k.seen.extend(Lang::parse(&lang).map(|l| (arr, season, l)));
        }

        let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(
            "SELECT m.arr_id, e.season, e.days, e.last_at FROM dub_search e JOIN media_title m ON m.id = e.media_id
             WHERE m.instance_id = ",
        );
        q.push_bind(instance_id);
        if let Some(c) = chunk {
            in_titles(&mut q, "m.arr_id", c);
        }
        for (arr, season, days, last_at) in q.build_query_as::<(i64, i64, i64, i64)>().fetch_all(db).await? {
            k.searched.insert((arr, season), Searched { days, last_at });
        }

        let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(
            "SELECT m.arr_id, e.season, e.lang, e.available FROM dub_override e JOIN media_title m ON m.id = e.media_id
             WHERE m.instance_id = ",
        );
        q.push_bind(instance_id);
        if let Some(c) = chunk {
            in_titles(&mut q, "m.arr_id", c);
        }
        for (arr, season, lang, available) in q.build_query_as::<(i64, i64, String, bool)>().fetch_all(db).await? {
            if let Some(l) = Lang::parse(&lang) {
                k.marks.insert((arr, season, l), available);
            }
        }

        let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(
            "SELECT m.arr_id, e.season, e.lang, e.profile_id, e.rule, e.release, e.at
             FROM dub_refusal e JOIN media_title m ON m.id = e.media_id
             WHERE e.rule IS NOT NULL AND m.instance_id = ",
        );
        q.push_bind(instance_id);
        if let Some(c) = chunk {
            in_titles(&mut q, "m.arr_id", c);
        }
        type Row = (i64, i64, String, i64, String, String, i64);
        for (arr, season, lang, profile, rule, release, at) in q.build_query_as::<Row>().fetch_all(db).await? {
            if let Some(l) = Lang::parse(&lang) {
                k.refused.insert((arr, season, l), Refusal { profile, rule, release, at });
            }
        }

        let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(
            "SELECT DISTINCT series_arr_id, season, audio_langs FROM item
             WHERE kind = 'episode' AND audio_langs <> '' AND series_arr_id IS NOT NULL AND season IS NOT NULL
               AND instance_id = ",
        );
        q.push_bind(instance_id);
        if let Some(c) = chunk {
            in_titles(&mut q, "series_arr_id", c);
        }
        for (series, season, langs) in q.build_query_as::<(i64, i64, String)>().fetch_all(db).await? {
            k.disk.extend(langs.split(',').filter_map(Lang::parse).map(|l| (series, season, l)));
        }
    }
    Ok(k)
}

/// One title's evidence with what the GUI shows of it.
#[derive(Debug, Default)]
pub struct Detail {
    /// (season, language, first seen, release).
    pub seen: Vec<(i64, String, i64, String)>,
    /// (season, days, last search).
    pub searched: Vec<(i64, i64, i64)>,
    /// The seasons the library has.
    pub seasons: Vec<i64>,
}

pub async fn detail(
    db: &SqlitePool,
    media_id: i64,
    instance_id: i64,
    series: Option<i64>,
) -> Result<Detail, sqlx::Error> {
    let seen =
        sqlx::query_as("SELECT season, lang, first_at, release FROM dub_seen WHERE media_id = ? ORDER BY season, lang")
            .bind(media_id)
            .fetch_all(db)
            .await?;
    let searched = sqlx::query_as("SELECT season, days, last_at FROM dub_search WHERE media_id = ? ORDER BY season")
        .bind(media_id)
        .fetch_all(db)
        .await?;
    let seasons = match series {
        Some(s) => {
            sqlx::query_scalar(
                "SELECT DISTINCT season FROM item
                 WHERE instance_id = ? AND series_arr_id = ? AND kind = 'episode' AND season IS NOT NULL ORDER BY season",
            )
            .bind(instance_id)
            .bind(s)
            .fetch_all(db)
            .await?
        }
        None => vec![WHOLE_TITLE],
    };
    Ok(Detail { seen, searched, seasons })
}

/// The `media_title` row of a library title.
pub async fn media_of(db: &SqlitePool, instance_id: i64, kind: &str, arr_id: i64) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT id FROM media_title WHERE instance_id = ? AND kind = ? AND arr_id = ?")
        .bind(instance_id)
        .bind(kind)
        .bind(arr_id)
        .fetch_optional(db)
        .await
}

/// Mark a language, or clear the mark with `None`.
pub async fn set_override(
    db: &SqlitePool,
    media_id: i64,
    season: i64,
    lang: Lang,
    available: Option<bool>,
    now: i64,
) -> Result<(), sqlx::Error> {
    match available {
        Some(a) => {
            sqlx::query(
                "INSERT INTO dub_override (media_id, season, lang, available, set_at) VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT (media_id, season, lang) DO UPDATE SET available = excluded.available, set_at = excluded.set_at",
            )
            .bind(media_id)
            .bind(season)
            .bind(lang.as_str())
            .bind(a)
            .bind(now)
            .execute(db)
            .await?;
        }
        None => {
            sqlx::query("DELETE FROM dub_override WHERE media_id = ? AND season = ? AND lang = ?")
                .bind(media_id)
                .bind(season)
                .bind(lang.as_str())
                .execute(db)
                .await?;
        }
    }
    Ok(())
}

/// A title due a lookup of its own.
#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct Due {
    pub media_id: i64,
    pub kind: String,
    pub tvdb_id: Option<i64>,
    pub tmdb_id: Option<i64>,
    pub imdb_id: Option<i64>,
}

/// Hours between two lookups of a title, so that they fall on separate days.
const CHECK_GAP: i64 = 20 * 3600;

/// The next title to look up: the least asked first and among them the unmonitored, which no hunt
/// ever searches. `rounds` lookups settle a title until `retry_after` has passed (0 = for ever).
pub async fn next_check(
    db: &SqlitePool,
    instance_id: i64,
    rounds: i64,
    retry_after: i64,
    now: i64,
) -> Result<Option<Due>, sqlx::Error> {
    sqlx::query_as(
        "SELECT m.id AS media_id, m.kind, m.tvdb_id, m.tmdb_id, m.imdb_id
         FROM media_title m
         LEFT JOIN dub_check c ON c.media_id = m.id
         LEFT JOIN library_title l ON l.instance_id = m.instance_id AND l.kind = m.kind AND l.arr_id = m.arr_id
         WHERE m.instance_id = ?1
           AND (m.tvdb_id IS NOT NULL OR m.tmdb_id IS NOT NULL OR m.imdb_id IS NOT NULL)
           AND (c.media_id IS NULL
                OR (c.checks < ?2 AND c.at <= ?3 - ?4)
                OR (?5 > 0 AND c.at <= ?3 - ?5))
         ORDER BY CASE WHEN c.checks >= ?2 THEN 0 ELSE COALESCE(c.checks, 0) END,
                  COALESCE(l.monitored, 0), m.id
         LIMIT 1",
    )
    .bind(instance_id)
    .bind(rounds)
    .bind(now)
    .bind(CHECK_GAP)
    .bind(retry_after)
    .fetch_optional(db)
    .await
}

/// A lookup of the title is done. One after `retry_after` starts the round over.
pub async fn checked(db: &SqlitePool, media_id: i64, rounds: i64, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO dub_check (media_id, checks, at) VALUES (?1, 1, ?3)
         ON CONFLICT (media_id) DO UPDATE SET
            checks = CASE WHEN checks >= ?2 THEN 1 ELSE checks + 1 END, at = ?3",
    )
    .bind(media_id)
    .bind(rounds)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}
