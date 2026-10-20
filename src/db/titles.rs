//! Storage for the language titles (docs/specs/language-titles.md §4). Every query binds its
//! parameters.

use std::collections::{HashMap, HashSet};

use sqlx::{Row, SqlitePool};

use crate::titles::index::{AliasInput, MediaInput, MediaKind};
use crate::titles::library::LibraryTitle;
use crate::titles::normalize;

/// Chunk size for statements with many bound ids (SQLite's default limit is 32 766 variables).
const CHUNK: usize = 500;

fn big(n: Option<u64>) -> Option<i64> {
    n.and_then(|n| i64::try_from(n).ok())
}

/// Store the library of one instance: upsert every record, replace its `arr` aliases, remove the
/// records that are gone. Manual aliases and other sources' aliases of a kept record stay.
pub async fn replace_library(
    db: &SqlitePool,
    instance_id: i64,
    titles: &[LibraryTitle],
    now: i64,
) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    let existing: Vec<(i64,)> = sqlx::query_as("SELECT id FROM media_title WHERE instance_id = ?")
        .bind(instance_id)
        .fetch_all(&mut *tx)
        .await?;
    let mut gone: HashSet<i64> = existing.into_iter().map(|r| r.0).collect();
    for t in titles {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO media_title (instance_id, kind, arr_id, tvdb_id, tmdb_id, imdb_id, title, year,
                original_title, original_lang, synced_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (instance_id, kind, arr_id) DO UPDATE SET
                tvdb_id = excluded.tvdb_id, tmdb_id = excluded.tmdb_id, imdb_id = excluded.imdb_id,
                title = excluded.title, year = excluded.year, original_title = excluded.original_title,
                original_lang = excluded.original_lang, synced_at = excluded.synced_at
             RETURNING id",
        )
        .bind(instance_id)
        .bind(t.kind.as_str())
        .bind(t.arr_id)
        .bind(big(t.tvdb_id))
        .bind(big(t.tmdb_id))
        .bind(big(t.imdb_id))
        .bind(&t.title)
        .bind(t.year)
        .bind(&t.original_title)
        .bind(&t.original_lang)
        .bind(now)
        .fetch_one(&mut *tx)
        .await?;
        gone.remove(&id);
        sqlx::query("DELETE FROM title_alias WHERE media_id = ? AND source = 'arr'").bind(id).execute(&mut *tx).await?;
        for alt in &t.alternates {
            sqlx::query(
                "INSERT INTO title_alias (media_id, title, source, role, fetched_at)
                 VALUES (?, ?, 'arr', 'alternative', ?) ON CONFLICT DO NOTHING",
            )
            .bind(id)
            .bind(alt)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
    }
    for id in gone {
        sqlx::query("DELETE FROM media_title WHERE id = ?").bind(id).execute(&mut *tx).await?;
    }
    tx.commit().await
}

#[derive(sqlx::FromRow)]
struct MediaRow {
    id: i64,
    instance_id: i64,
    kind: String,
    tvdb_id: Option<i64>,
    tmdb_id: Option<i64>,
    imdb_id: Option<i64>,
    title: String,
    year: Option<i64>,
    original_title: Option<String>,
}

/// The index input for the given instances: every item with its aliases. A manual block removes
/// the same title (compared after normalising) from every other source.
pub async fn load_inputs(db: &SqlitePool, instances: &[i64]) -> Result<Vec<MediaInput>, sqlx::Error> {
    if instances.is_empty() {
        return Ok(Vec::new());
    }
    let wanted: HashSet<i64> = instances.iter().copied().collect();
    let media: Vec<MediaRow> = sqlx::query_as(
        "SELECT id, instance_id, kind, tvdb_id, tmdb_id, imdb_id, title, year, original_title FROM media_title",
    )
    .fetch_all(db)
    .await?;
    let rows =
        sqlx::query("SELECT media_id, title, source, role, region, blocked FROM title_alias").fetch_all(db).await?;
    let mut aliases: HashMap<i64, Vec<AliasInput>> = HashMap::new();
    for r in rows {
        aliases.entry(r.get(0)).or_default().push(AliasInput {
            title: r.get(1),
            source: r.get(2),
            role: r.get(3),
            region: r.get(4),
            blocked: r.get::<i64, _>(5) != 0,
        });
    }
    let mut out = Vec::new();
    for m in media.into_iter().filter(|m| wanted.contains(&m.instance_id)) {
        let Some(kind) = MediaKind::parse(&m.kind) else { continue };
        let mut list = aliases.remove(&m.id).unwrap_or_default();
        let blocks: HashSet<String> =
            list.iter().filter(|a| a.blocked).filter_map(|a| normalize::normalize(&a.title)).collect();
        // A manual block row is a block, never an alias.
        list.retain(|a| !a.blocked);
        for a in &mut list {
            a.blocked = normalize::normalize(&a.title).is_some_and(|n| blocks.contains(&n));
        }
        if let Some(o) = m.original_title.filter(|o| !o.eq_ignore_ascii_case(&m.title)) {
            list.push(AliasInput {
                title: o,
                source: "arr".into(),
                role: "original".into(),
                region: None,
                blocked: false,
            });
        }
        out.push(MediaInput {
            media_id: m.id,
            instance_id: m.instance_id,
            kind,
            tvdb_id: m.tvdb_id.and_then(|n| u64::try_from(n).ok()),
            tmdb_id: m.tmdb_id.and_then(|n| u64::try_from(n).ok()),
            imdb_id: m.imdb_id.and_then(|n| u64::try_from(n).ok()),
            title: m.title,
            year: m.year.and_then(|y| i32::try_from(y).ok()),
            aliases: list,
        });
    }
    Ok(out)
}

/// IMDb ids of the items of the given instances, with the item they belong to (one id can belong
/// to the same title in several instances).
pub async fn imdb_wanted(db: &SqlitePool, instances: &[i64]) -> Result<HashMap<u64, Vec<i64>>, sqlx::Error> {
    let wanted: HashSet<i64> = instances.iter().copied().collect();
    let rows =
        sqlx::query("SELECT id, instance_id, imdb_id FROM media_title WHERE imdb_id IS NOT NULL").fetch_all(db).await?;
    let mut out: HashMap<u64, Vec<i64>> = HashMap::new();
    for r in rows {
        if wanted.contains(&r.get::<i64, _>(1))
            && let Ok(imdb) = u64::try_from(r.get::<i64, _>(2))
        {
            out.entry(imdb).or_default().push(r.get(0));
        }
    }
    Ok(out)
}

/// One alias found by a source, for one item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundAlias {
    pub media_id: i64,
    pub title: String,
    pub role: &'static str,
    pub region: Option<String>,
}

/// Replace what `source` knows about the given items (and only theirs) in one transaction.
/// `touched` are the items the source was asked about: those with no alias now lose old ones.
pub async fn replace_source_aliases(
    db: &SqlitePool,
    source: &str,
    touched: &[i64],
    found: &[FoundAlias],
    now: i64,
) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    for chunk in touched.chunks(CHUNK) {
        let marks = vec!["?"; chunk.len()].join(",");
        let sql = format!("DELETE FROM title_alias WHERE source = ? AND media_id IN ({marks})");
        let mut q = sqlx::query(&sql).bind(source);
        for id in chunk {
            q = q.bind(id);
        }
        q.execute(&mut *tx).await?;
    }
    for f in found {
        sqlx::query(
            "INSERT INTO title_alias (media_id, title, source, role, region, fetched_at)
             VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT DO NOTHING",
        )
        .bind(f.media_id)
        .bind(&f.title)
        .bind(source)
        .bind(f.role)
        .bind(&f.region)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct SourceState {
    pub source: String,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub last_pass_at: Option<i64>,
    pub last_ok_at: Option<i64>,
    pub status: String,
    pub last_error: Option<String>,
    pub rows_kept: i64,
}

pub async fn source_state(db: &SqlitePool, source: &str) -> Result<SourceState, sqlx::Error> {
    let row: Option<SourceState> = sqlx::query_as(
        "SELECT source, etag, last_modified, last_pass_at, last_ok_at, status, last_error, rows_kept
         FROM title_source_state WHERE source = ?",
    )
    .bind(source)
    .fetch_optional(db)
    .await?;
    Ok(row.unwrap_or_else(|| SourceState { source: source.to_owned(), status: "never".into(), ..Default::default() }))
}

pub async fn put_source_state(db: &SqlitePool, s: &SourceState) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO title_source_state (source, etag, last_modified, last_pass_at, last_ok_at, status, last_error, rows_kept)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (source) DO UPDATE SET etag = excluded.etag, last_modified = excluded.last_modified,
            last_pass_at = excluded.last_pass_at, last_ok_at = excluded.last_ok_at, status = excluded.status,
            last_error = excluded.last_error, rows_kept = excluded.rows_kept",
    )
    .bind(&s.source)
    .bind(&s.etag)
    .bind(&s.last_modified)
    .bind(s.last_pass_at)
    .bind(s.last_ok_at)
    .bind(&s.status)
    .bind(&s.last_error)
    .bind(s.rows_kept)
    .execute(db)
    .await?;
    Ok(())
}

/// Items that no source has asked about recently, for the Wikidata pass: have an id, no alias
/// besides the *arr's own, and no gap newer than `since`.
pub async fn wikidata_candidates(
    db: &SqlitePool,
    instances: &[i64],
    since: i64,
    limit: i64,
) -> Result<Vec<(i64, Option<i64>, Option<i64>, Option<i64>)>, sqlx::Error> {
    let wanted: HashSet<i64> = instances.iter().copied().collect();
    let rows = sqlx::query(
        "SELECT m.id, m.instance_id, m.imdb_id, m.tvdb_id, m.tmdb_id, m.kind FROM media_title m
         WHERE (m.imdb_id IS NOT NULL OR m.tvdb_id IS NOT NULL OR m.tmdb_id IS NOT NULL)
           AND NOT EXISTS (SELECT 1 FROM title_alias a WHERE a.media_id = m.id AND a.source IN ('imdb', 'wikidata', 'manual'))
           AND NOT EXISTS (SELECT 1 FROM title_gap g WHERE g.media_id = m.id AND g.source = 'wikidata' AND g.checked_at > ?)
         ORDER BY m.id LIMIT ?",
    )
    .bind(since)
    .bind(limit.saturating_mul(4))
    .fetch_all(db)
    .await?;
    let mut out = Vec::new();
    for r in rows {
        if wanted.contains(&r.get::<i64, _>(1)) && out.len() < limit as usize {
            // movies are looked up by TMDB movie id, series by TVDB or TMDB TV id
            out.push((r.get(0), r.get(2), r.get(3), r.get(4)));
        }
    }
    Ok(out)
}

pub async fn put_gaps(
    db: &SqlitePool,
    source: &str,
    media_ids: &[i64],
    result: &str,
    now: i64,
) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    for id in media_ids {
        sqlx::query(
            "INSERT INTO title_gap (media_id, source, checked_at, result) VALUES (?, ?, ?, ?)
             ON CONFLICT (media_id, source) DO UPDATE SET checked_at = excluded.checked_at, result = excluded.result",
        )
        .bind(id)
        .bind(source)
        .bind(now)
        .bind(result)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}
