//! Storage for the language titles (docs/specs/language-titles.md §4). Every query binds its
//! parameters.

use std::collections::{BTreeMap, HashMap, HashSet};

use sqlx::{QueryBuilder, Row, Sqlite, SqliteConnection, SqliteExecutor, SqlitePool};

use super::Bulk;
use super::library::ItemChanges;
use crate::titles::index::{AliasInput, MediaInput, MediaKind};
use crate::titles::lang::{self, Langs};
use crate::titles::library::LibraryTitle;
use crate::titles::normalize;

fn big(n: Option<u64>) -> Option<i64> {
    n.and_then(|n| i64::try_from(n).ok())
}

/// A record as stored, to tell whether a sync read it unchanged.
#[derive(sqlx::FromRow)]
struct StoredTitle {
    id: i64,
    kind: String,
    arr_id: i64,
    tvdb_id: Option<i64>,
    tmdb_id: Option<i64>,
    imdb_id: Option<i64>,
    title: String,
    year: Option<i64>,
    original_title: Option<String>,
    original_lang: Option<String>,
}

impl StoredTitle {
    fn same(&self, t: &LibraryTitle) -> bool {
        self.tvdb_id == big(t.tvdb_id)
            && self.tmdb_id == big(t.tmdb_id)
            && self.imdb_id == big(t.imdb_id)
            && self.title == t.title
            && self.year == t.year.map(i64::from)
            && self.original_title == t.original_title
            && self.original_lang == t.original_lang
    }
}

/// Store the library of one instance: upsert every record, replace its `arr` aliases, remove the
/// records that are gone. Manual aliases and other sources' aliases of a kept record stay. A
/// library is written in short transactions ([`Bulk`]), each record together with its aliases;
/// the sync holds the instance's lock, so the records read first stay as read. A record read
/// unchanged, aliases included, is not written again (the hourly sync rewrote every one). Returns
/// the movies and series that changed.
pub async fn replace_library(
    db: &SqlitePool,
    instance_id: i64,
    titles: &[LibraryTitle],
    now: i64,
) -> Result<ItemChanges, sqlx::Error> {
    let existing: Vec<StoredTitle> = sqlx::query_as(
        "SELECT id, kind, arr_id, tvdb_id, tmdb_id, imdb_id, title, year, original_title, original_lang
         FROM media_title WHERE instance_id = ?",
    )
    .bind(instance_id)
    .fetch_all(db)
    .await?;
    let rows: Vec<(i64, String, bool)> = sqlx::query_as(
        "SELECT a.media_id, a.title, a.season_bound FROM title_alias a JOIN media_title m ON m.id = a.media_id
         WHERE m.instance_id = ? AND a.source = 'arr'",
    )
    .bind(instance_id)
    .fetch_all(db)
    .await?;
    let mut aliases: HashMap<i64, HashSet<(&str, bool)>> = HashMap::new();
    for (media, title, bound) in &rows {
        aliases.entry(*media).or_default().insert((title, *bound));
    }
    let mut gone: HashMap<(String, i64), StoredTitle> =
        existing.into_iter().map(|r| ((r.kind.clone(), r.arr_id), r)).collect();
    let mut changed = ItemChanges::default();
    let mut bulk = Bulk::new(db);
    for t in titles {
        if let Some(stored) = gone.remove(&(t.kind.as_str().to_owned(), t.arr_id))
            && stored.same(t)
            && aliases.remove(&stored.id).unwrap_or_default()
                == t.alternates.iter().map(|a| (a.as_str(), t.season_alternates.contains(a))).collect::<HashSet<_>>()
        {
            continue;
        }
        changed.add(t.kind.as_str(), t.arr_id);
        let conn = bulk.conn().await?;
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
        .fetch_one(&mut *conn)
        .await?;
        sqlx::query("DELETE FROM title_alias WHERE media_id = ? AND source = 'arr'")
            .bind(id)
            .execute(&mut *conn)
            .await?;
        for alt in &t.alternates {
            sqlx::query(
                "INSERT INTO title_alias (media_id, title, source, role, lang, season_bound, fetched_at)
                 VALUES (?, ?, 'arr', 'alternative', 'und', ?, ?) ON CONFLICT DO NOTHING",
            )
            .bind(id)
            .bind(alt)
            .bind(t.season_alternates.contains(alt))
            .bind(now)
            .execute(&mut *conn)
            .await?;
        }
    }
    for stored in gone.into_values() {
        changed.add(&stored.kind, stored.arr_id);
        sqlx::query("DELETE FROM media_title WHERE id = ?").bind(stored.id).execute(bulk.conn().await?).await?;
    }
    bulk.commit().await?;
    Ok(changed)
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

/// The index input for the given instances, each with its title languages in the order it lists
/// them: every item with its aliases. A manual block removes
/// the same title (compared after normalising) from every other source.
/// An alias is left out when its language is not one the instance asked for
/// ([`lang::wanted`]).
pub async fn load_inputs(db: &SqlitePool, instances: &[(i64, Vec<String>)]) -> Result<Vec<MediaInput>, sqlx::Error> {
    if instances.is_empty() {
        return Ok(Vec::new());
    }
    let wanted: HashMap<i64, &Vec<String>> = instances.iter().map(|(id, codes)| (*id, codes)).collect();
    let media: Vec<MediaRow> = sqlx::query_as(
        "SELECT id, instance_id, kind, tvdb_id, tmdb_id, imdb_id, title, year, original_title FROM media_title",
    )
    .fetch_all(db)
    .await?;
    let rows =
        sqlx::query("SELECT media_id, title, source, role, region, blocked, lang, season_bound FROM title_alias")
            .fetch_all(db)
            .await?;
    let mut aliases: HashMap<i64, Vec<(AliasInput, String, Option<String>)>> = HashMap::new();
    for r in rows {
        aliases.entry(r.get(0)).or_default().push((
            AliasInput {
                title: r.get(1),
                source: r.get(2),
                role: r.get(3),
                rank: u32::MAX,
                blocked: r.get::<i64, _>(5) != 0,
                season_bound: r.get::<i64, _>(7) != 0,
            },
            r.get(6),
            r.get(4),
        ));
    }
    let mut out = Vec::new();
    for m in media {
        let Some(codes) = wanted.get(&m.instance_id) else { continue };
        let langs = Langs::of(codes.as_slice());
        let Some(kind) = MediaKind::parse(&m.kind) else { continue };
        let mut kept = aliases.remove(&m.id).unwrap_or_default();
        let known: Vec<String> =
            kept.iter().filter(|(a, _, _)| a.source == "arr").map(|(a, _, _)| a.title.clone()).collect();
        lang::retain(langs, &mut kept, |(a, l, _)| lang::Judged {
            title: &a.title,
            source: &a.source,
            role: &a.role,
            lang: l,
        });
        let left_out = known.into_iter().filter(|t| !kept.iter().any(|(a, _, _)| a.title == *t)).collect();
        let rank = |l: &str, r: Option<&str>| lang::alias_rank(codes.as_slice(), l, r);
        let list = kept.into_iter().map(|(a, l, r)| AliasInput { rank: rank(&l, r.as_deref()), ..a });
        let mut list: Vec<AliasInput> = list.collect();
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
                rank: u32::MAX,
                blocked: false,
                season_bound: false,
            });
        }
        out.push(MediaInput {
            left_out,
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
    /// `de`, `en`, `ja`, or `und` when the source does not say.
    pub lang: &'static str,
}

/// Replace what `source` knows about the given items (and only theirs). `touched` are the items
/// the source was asked about: those with no alias now lose old ones. Written in short
/// transactions ([`Bulk`]), each item's aliases together.
pub async fn replace_source_aliases(
    db: &SqlitePool,
    source: &str,
    touched: &[i64],
    found: &[FoundAlias],
    now: i64,
) -> Result<(), sqlx::Error> {
    // Per item: whether it was asked about, and what was found for it.
    let mut items: BTreeMap<i64, (bool, Vec<&FoundAlias>)> = BTreeMap::new();
    for &id in touched {
        items.entry(id).or_default().0 = true;
    }
    for f in found {
        items.entry(f.media_id).or_default().1.push(f);
    }
    let mut bulk = Bulk::new(db);
    for (media_id, (asked, aliases)) in items {
        let conn = bulk.conn().await?;
        if asked {
            sqlx::query("DELETE FROM title_alias WHERE source = ? AND media_id = ?")
                .bind(source)
                .bind(media_id)
                .execute(&mut *conn)
                .await?;
        }
        for f in aliases {
            sqlx::query(
                "INSERT INTO title_alias (media_id, title, source, role, region, lang, fetched_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?) ON CONFLICT DO NOTHING",
            )
            .bind(f.media_id)
            .bind(&f.title)
            .bind(source)
            .bind(f.role)
            .bind(&f.region)
            .bind(f.lang)
            .bind(now)
            .execute(&mut *conn)
            .await?;
        }
    }
    bulk.commit().await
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
    pub wanted_hash: Option<String>,
}

pub async fn source_state(db: &SqlitePool, source: &str) -> Result<SourceState, sqlx::Error> {
    let row: Option<SourceState> = sqlx::query_as(
        "SELECT source, etag, last_modified, last_pass_at, last_ok_at, status, last_error, rows_kept, wanted_hash
         FROM title_source_state WHERE source = ?",
    )
    .bind(source)
    .fetch_optional(db)
    .await?;
    Ok(row.unwrap_or_else(|| SourceState { source: source.to_owned(), status: "never".into(), ..Default::default() }))
}

pub async fn put_source_state(db: &SqlitePool, s: &SourceState) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO title_source_state (source, etag, last_modified, last_pass_at, last_ok_at, status, last_error, rows_kept, wanted_hash)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (source) DO UPDATE SET etag = excluded.etag, last_modified = excluded.last_modified,
            last_pass_at = excluded.last_pass_at, last_ok_at = excluded.last_ok_at, status = excluded.status,
            last_error = excluded.last_error, rows_kept = excluded.rows_kept, wanted_hash = excluded.wanted_hash",
    )
    .bind(&s.source)
    .bind(&s.etag)
    .bind(&s.last_modified)
    .bind(s.last_pass_at)
    .bind(s.last_ok_at)
    .bind(&s.status)
    .bind(&s.last_error)
    .bind(s.rows_kept)
    .bind(&s.wanted_hash)
    .execute(db)
    .await?;
    Ok(())
}

/// Items a Wikidata pass should ask about: they have a public id and no title from the IMDb
/// data or the user, and were not asked lately (30 days after "nothing", 7 after an error).
pub async fn wikidata_candidates(
    db: &SqlitePool,
    instances: &[i64],
    now: i64,
    limit: usize,
) -> Result<Vec<crate::titles::sources::wikidata::Candidate>, sqlx::Error> {
    let wanted: HashSet<i64> = instances.iter().copied().collect();
    let rows = sqlx::query(
        "SELECT m.id, m.instance_id, m.kind, m.imdb_id, m.tvdb_id, m.tmdb_id FROM media_title m
         WHERE (m.imdb_id IS NOT NULL OR m.tvdb_id IS NOT NULL OR m.tmdb_id IS NOT NULL)
           AND NOT EXISTS (SELECT 1 FROM title_alias a WHERE a.media_id = m.id AND a.blocked = 0
                           AND a.source IN ('imdb', 'wikidata', 'manual') AND a.role != 'original')
           AND NOT EXISTS (SELECT 1 FROM title_gap g WHERE g.media_id = m.id AND g.source = 'wikidata'
                           AND g.checked_at > CASE g.result WHEN 'none' THEN ?1 - 2592000 ELSE ?1 - 604800 END)
         ORDER BY m.id",
    )
    .bind(now)
    .fetch_all(db)
    .await?;
    let id = |r: &sqlx::sqlite::SqliteRow, i: usize| r.get::<Option<i64>, _>(i).and_then(|n| u64::try_from(n).ok());
    let mut out = Vec::new();
    for r in rows {
        if !wanted.contains(&r.get::<i64, _>(1)) {
            continue;
        }
        let Some(kind) = MediaKind::parse(r.get::<&str, _>(2)) else { continue };
        out.push(crate::titles::sources::wikidata::Candidate {
            media_id: r.get(0),
            kind,
            imdb: id(&r, 3),
            tvdb: id(&r, 4),
            tmdb: id(&r, 5),
        });
        if out.len() >= limit {
            break;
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
    let mut bulk = Bulk::new(db);
    for id in media_ids {
        sqlx::query(
            "INSERT INTO title_gap (media_id, source, checked_at, result) VALUES (?, ?, ?, ?)
             ON CONFLICT (media_id, source) DO UPDATE SET checked_at = excluded.checked_at, result = excluded.result",
        )
        .bind(id)
        .bind(source)
        .bind(now)
        .bind(result)
        .execute(bulk.conn().await?)
        .await?;
    }
    bulk.commit().await
}

// ---- the API's reads and writes -----------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct MediaListRow {
    pub id: i64,
    pub instance_id: i64,
    pub kind: String,
    pub title: String,
    pub year: Option<i64>,
    pub tvdb_id: Option<i64>,
    pub tmdb_id: Option<i64>,
    pub imdb_id: Option<i64>,
    /// Filled from the item's aliases in its instance's languages ([`summarize`]).
    #[sqlx(default)]
    pub alias_count: i64,
    #[sqlx(default)]
    pub best: Option<String>,
}

const MEDIA_COLS: &str = "m.id, m.instance_id, m.kind, m.title, m.year, m.tvdb_id, m.tmdb_id, m.imdb_id";
const ALIAS_COLS: &str = "id, title, source, role, region, blocked, lang";

fn like(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('%');
    for c in s.chars() {
        if matches!(c, '%' | '_' | '\\') {
            o.push('\\');
        }
        o.push(c);
    }
    o.push('%');
    o
}

fn judge(a: &AliasRow) -> lang::Judged<'_> {
    lang::Judged { title: &a.title, source: &a.source, role: &a.role, lang: &a.lang }
}

/// How many alternative titles an item shows (the original-language title, blocks and whatever a
/// block suppresses are not counted) and the best of them: the user's own, else an official
/// one from a home region. `aliases` are what [`aliases_of`] returns, already reduced to the
/// instance's languages.
pub fn summarize(aliases: &[AliasRow]) -> (i64, Option<String>) {
    // A block keeps a title of any source from matching (`title_alias`, 0015), so it must not count
    // here either, or the list calls an item resolved by a title it will never use.
    let blocked: HashSet<String> = aliases.iter().filter(|a| a.blocked).map(|a| a.title.to_lowercase()).collect();
    let mut shown: Vec<&AliasRow> = aliases
        .iter()
        .filter(|a| !a.blocked && a.role != "original" && !blocked.contains(&a.title.to_lowercase()))
        .collect();
    shown.sort_by_key(|a| {
        (a.source != "manual", a.role != "official", lang::region_rank(&a.lang, a.region.as_deref()), a.id)
    });
    (shown.len() as i64, shown.first().map(|a| a.title.clone()))
}

/// Which items of the Titles page a list shows: `?1` the instance, `?2` a title or alias pattern.
/// A blocked title finds nothing: a block is the user's own row beside the source's, which stays
/// unblocked (see [`remove_alias`]).
const SHOWN: &str = "(?1 IS NULL OR m.instance_id = ?1)
    AND (?2 IS NULL OR m.title LIKE ?2 ESCAPE '\\' OR EXISTS (SELECT 1 FROM title_alias x WHERE x.media_id = m.id AND x.blocked = 0 AND x.title LIKE ?2 ESCAPE '\\'
        AND NOT EXISTS (SELECT 1 FROM title_alias b WHERE b.media_id = x.media_id AND b.blocked = 1 AND lower(b.title) = lower(x.title))))";

/// The items of the Titles page, each with its counts in the languages its instance asks for
/// (`langs`; an instance missing there asks for all), so the list counts what an item's dialog
/// shows and the index uses. `q` matches the title or any alias.
async fn shown_media(
    db: &SqlitePool,
    langs: &HashMap<i64, Langs>,
    instance_id: Option<i64>,
    q: Option<&str>,
) -> Result<Vec<MediaListRow>, sqlx::Error> {
    let pattern = q.map(like);
    let mut rows: Vec<MediaListRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {MEDIA_COLS} FROM media_title m WHERE {SHOWN} ORDER BY m.title COLLATE NOCASE, m.id"
    )))
    .bind(instance_id)
    .bind(&pattern)
    .fetch_all(db)
    .await?;
    let aliases = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT media_id, {ALIAS_COLS} FROM title_alias WHERE media_id IN (SELECT m.id FROM media_title m WHERE {SHOWN})"
    )))
    .bind(instance_id)
    .bind(&pattern)
    .fetch_all(db)
    .await?;
    summarize_aliases(&mut rows, aliases, langs);
    Ok(rows)
}

/// Fill in each item's counts from `(media_id, ALIAS_COLS)` rows.
fn summarize_aliases(rows: &mut [MediaListRow], aliases: Vec<sqlx::sqlite::SqliteRow>, langs: &HashMap<i64, Langs>) {
    let aliases: Vec<(i64, AliasRow)> = aliases
        .into_iter()
        .map(|r| {
            (
                r.get(0),
                AliasRow {
                    id: r.get(1),
                    title: r.get(2),
                    source: r.get(3),
                    role: r.get(4),
                    region: r.get(5),
                    blocked: r.get(6),
                    lang: r.get(7),
                },
            )
        })
        .collect();
    let mut by_media: HashMap<i64, Vec<AliasRow>> = HashMap::new();
    for (media, a) in aliases {
        by_media.entry(media).or_default().push(a);
    }
    for m in rows {
        let mut list = by_media.remove(&m.id).unwrap_or_default();
        lang::retain(langs.get(&m.instance_id).copied().unwrap_or(Langs::ALL), &mut list, judge);
        (m.alias_count, m.best) = summarize(&list);
    }
}

/// Which items a status filter of the Titles page shows.
pub enum TitleStatus<'a> {
    /// Has an alias.
    Resolved,
    /// Has none.
    Gap,
    /// Shares a title with another item of its instance (the title index knows which).
    Ambiguous(&'a HashSet<i64>),
}

impl TitleStatus<'_> {
    fn keeps(&self, m: &MediaListRow) -> bool {
        match self {
            Self::Resolved => m.alias_count > 0,
            Self::Gap => m.alias_count == 0,
            Self::Ambiguous(shared) => shared.contains(&m.id),
        }
    }
}

/// Items for the Titles page.
pub async fn list_media(
    db: &SqlitePool,
    langs: &HashMap<i64, Langs>,
    instance_id: Option<i64>,
    q: Option<&str>,
    status: Option<&TitleStatus<'_>>,
    limit: i64,
    offset: i64,
) -> Result<(Vec<MediaListRow>, i64), sqlx::Error> {
    // Without a status the page is known before any alias is judged: this runs for every page of
    // the list, and the language judge needs each item's aliases in Rust.
    let Some(status) = status else {
        let pattern = q.map(like);
        let mut rows: Vec<MediaListRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT {MEDIA_COLS} FROM media_title m WHERE {SHOWN} ORDER BY m.title COLLATE NOCASE, m.id LIMIT ?3 OFFSET ?4"
        )))
        .bind(instance_id)
        .bind(&pattern)
        .bind(limit)
        .bind(offset)
        .fetch_all(db)
        .await?;
        let total = match crate::db::media::list_end(offset, limit, rows.len()) {
            Some(total) => total,
            None => {
                sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM media_title m WHERE {SHOWN}")))
                    .bind(instance_id)
                    .bind(&pattern)
                    .fetch_one(db)
                    .await?
            }
        };
        if !rows.is_empty() {
            let mut query: QueryBuilder<Sqlite> =
                QueryBuilder::new(format!("SELECT media_id, {ALIAS_COLS} FROM title_alias WHERE media_id IN ("));
            let mut ids = query.separated(", ");
            for m in &rows {
                ids.push_bind(m.id);
            }
            ids.push_unseparated(")");
            let aliases = query.build().fetch_all(db).await?;
            summarize_aliases(&mut rows, aliases, langs);
        }
        return Ok((rows, total));
    };
    let mut rows = shown_media(db, langs, instance_id, q).await?;
    rows.retain(|m| status.keeps(m));
    let total = rows.len() as i64;
    let skip = usize::try_from(offset).unwrap_or(usize::MAX);
    let take = usize::try_from(limit).unwrap_or(0);
    Ok((rows.into_iter().skip(skip).take(take).collect(), total))
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AliasRow {
    pub id: i64,
    pub title: String,
    pub source: String,
    pub role: String,
    pub region: Option<String>,
    pub blocked: bool,
    pub lang: String,
}

/// One item, without its counts: [`summarize`] its [`aliases_of`] for them.
pub async fn get_media(db: &SqlitePool, id: i64) -> Result<Option<MediaListRow>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {MEDIA_COLS} FROM media_title m WHERE m.id = ?")))
        .bind(id)
        .fetch_optional(db)
        .await
}

/// The aliases of an item that an instance asking for `langs` would use, and its blocks.
pub async fn aliases_of(db: &SqlitePool, media_id: i64, langs: Langs) -> Result<Vec<AliasRow>, sqlx::Error> {
    let mut rows: Vec<AliasRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {ALIAS_COLS} FROM title_alias WHERE media_id = ?
         ORDER BY blocked DESC, (source = 'manual') DESC, CASE role WHEN 'official' THEN 0 WHEN 'alternative' THEN 1 ELSE 2 END, id"
    )))
    .bind(media_id)
    .fetch_all(db)
    .await?;
    lang::retain(langs, &mut rows, judge);
    Ok(rows)
}

/// The most manual aliases and blocks an item may carry.
pub const MAX_MANUAL: i64 = 64;
/// The most manual aliases and blocks of all items together: what a configuration restore takes,
/// so every export of this install restores.
pub const MAX_MANUAL_TOTAL: i64 = 5000;

/// Whether one more manual row would pass [`MAX_MANUAL_TOTAL`].
async fn manual_full(tx: &mut SqliteConnection) -> Result<bool, sqlx::Error> {
    let n: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM title_alias WHERE source = 'manual'").fetch_one(&mut *tx).await?;
    Ok(n >= MAX_MANUAL_TOTAL)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Added {
    Created(i64),
    /// The same title was a block; it is an alias now.
    Replaced(i64),
    TooMany,
}

/// Add the user's own alias. A manual block of the same title is replaced by it.
pub async fn add_manual_alias(db: &SqlitePool, media_id: i64, title: &str, now: i64) -> Result<Added, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let out = add_manual_alias_in(&mut tx, media_id, title, now).await?;
    tx.commit().await?;
    Ok(out)
}

/// [`add_manual_alias`] inside the caller's transaction.
async fn add_manual_alias_in(
    tx: &mut SqliteConnection,
    media_id: i64,
    title: &str,
    now: i64,
) -> Result<Added, sqlx::Error> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM title_alias WHERE media_id = ? AND source = 'manual'")
        .bind(media_id)
        .fetch_one(&mut *tx)
        .await?;
    let existing: Option<(i64, bool)> = sqlx::query_as(
        "SELECT id, blocked FROM title_alias WHERE media_id = ? AND source = 'manual' AND lower(title) = lower(?)",
    )
    .bind(media_id)
    .bind(title)
    .fetch_optional(&mut *tx)
    .await?;
    let out = match existing {
        Some((id, true)) => {
            sqlx::query("UPDATE title_alias SET blocked = 0, role = 'official', fetched_at = ? WHERE id = ?")
                .bind(now)
                .bind(id)
                .execute(&mut *tx)
                .await?;
            Added::Replaced(id)
        }
        Some((id, false)) => Added::Created(id),
        None if n >= MAX_MANUAL || manual_full(&mut *tx).await? => Added::TooMany,
        None => {
            let id = sqlx::query_scalar(
                "INSERT INTO title_alias (media_id, title, source, role, blocked, fetched_at)
                 VALUES (?, ?, 'manual', 'official', 0, ?) RETURNING id",
            )
            .bind(media_id)
            .bind(title)
            .bind(now)
            .fetch_one(&mut *tx)
            .await?;
            Added::Created(id)
        }
    };
    Ok(out)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Removed {
    /// A manual alias or a manual block was deleted.
    Deleted,
    /// A fetched alias is now blocked.
    Blocked,
    NotFound,
    TooMany,
}

/// Remove an alias for the user: their own is deleted (a block of theirs is lifted); one a source
/// found is blocked, since a refresh would bring it back.
pub async fn remove_alias(db: &SqlitePool, media_id: i64, alias_id: i64, now: i64) -> Result<Removed, sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT title, source FROM title_alias WHERE id = ? AND media_id = ?")
            .bind(alias_id)
            .bind(media_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((title, source)) = row else { return Ok(Removed::NotFound) };
    let out = if source == "manual" {
        sqlx::query("DELETE FROM title_alias WHERE id = ?").bind(alias_id).execute(&mut *tx).await?;
        Removed::Deleted
    } else {
        // A title the user already has as their own only gets that row marked: it takes no room.
        let (n, own): (i64, bool) = sqlx::query_as(
            "SELECT COUNT(*), COALESCE(MAX(lower(title) = lower(?)), 0) FROM title_alias
             WHERE media_id = ? AND source = 'manual'",
        )
        .bind(&title)
        .bind(media_id)
        .fetch_one(&mut *tx)
        .await?;
        if !own && (n >= MAX_MANUAL || manual_full(&mut tx).await?) {
            return Ok(Removed::TooMany);
        }
        sqlx::query(
            "INSERT INTO title_alias (media_id, title, source, role, blocked, fetched_at)
             VALUES (?, ?, 'manual', 'alternative', 1, ?)
             ON CONFLICT (media_id, lower(title), source) DO UPDATE SET blocked = 1",
        )
        .bind(media_id)
        .bind(&title)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        Removed::Blocked
    };
    tx.commit().await?;
    Ok(out)
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct StatRow {
    pub day: i64,
    pub instance_id: i64,
    pub expanded: i64,
    pub extra_queries: i64,
    pub renamed: i64,
    pub would_rename: i64,
    pub ambiguous: i64,
}

pub async fn stats(db: &SqlitePool, from_day: i64, instance_id: Option<i64>) -> Result<Vec<StatRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT day, instance_id, SUM(expanded) AS expanded, SUM(extra_queries) AS extra_queries,
            SUM(renamed) AS renamed, SUM(would_rename) AS would_rename, SUM(ambiguous) AS ambiguous
         FROM title_stat WHERE day >= ? AND (? IS NULL OR instance_id = ?)
         GROUP BY day, instance_id ORDER BY day, instance_id",
    )
    .bind(from_day)
    .bind(instance_id)
    .bind(instance_id)
    .fetch_all(db)
    .await
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct LogRow {
    pub id: i64,
    pub instance_id: i64,
    pub media_id: Option<i64>,
    pub at: i64,
    pub applied: bool,
    pub original: String,
    pub renamed: String,
}

/// Which renames [`rename_log`] returns; `None` is no filter.
#[derive(Default)]
pub struct RenameFilter<'a> {
    pub instance_id: Option<i64>,
    pub media_id: Option<i64>,
    pub applied: Option<bool>,
    /// Text in the original or the new name.
    pub text: Option<&'a str>,
    pub before: Option<i64>,
}

pub async fn rename_log(db: &SqlitePool, f: &RenameFilter<'_>, limit: i64) -> Result<Vec<LogRow>, sqlx::Error> {
    let pattern = f.text.map(|t| format!("%{}%", t.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")));
    sqlx::query_as(
        "SELECT id, instance_id, media_id, at, applied, original, renamed FROM title_rename_log
         WHERE id < ?1 AND (?2 IS NULL OR instance_id = ?2) AND (?3 IS NULL OR media_id = ?3)
           AND (?4 IS NULL OR applied = ?4)
           AND (?5 IS NULL OR original LIKE ?5 ESCAPE '\\' OR renamed LIKE ?5 ESCAPE '\\')
         ORDER BY id DESC LIMIT ?6",
    )
    .bind(f.before.unwrap_or(i64::MAX))
    .bind(f.instance_id)
    .bind(f.media_id)
    .bind(f.applied)
    .bind(pattern)
    .bind(limit)
    .fetch_all(db)
    .await
}

/// Moves whenever a row [`judged_media`] reads changes: any write adds or removes an id or stamps
/// `fetched_at`, and a block flips `blocked`. Read from one pass over the alias table, so asking is
/// far cheaper than the count itself, and no writer can forget to announce a change.
pub type CoverageVersion = (i64, i64, i64, i64, i64, i64);

pub async fn coverage_version(db: &SqlitePool) -> Result<CoverageVersion, sqlx::Error> {
    sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM media_title), (SELECT COALESCE(MAX(id), 0) FROM media_title),
                COUNT(*), COALESCE(MAX(id), 0), COALESCE(MAX(fetched_at), 0), COALESCE(SUM(blocked), 0)
         FROM title_alias",
    )
    .fetch_one(db)
    .await
}

/// Every item of the Titles page with its counts: what a status filter and the coverage tiles read.
pub async fn judged_media(db: &SqlitePool, langs: &HashMap<i64, Langs>) -> Result<Vec<MediaListRow>, sqlx::Error> {
    shown_media(db, langs, None, None).await
}

/// One page of [`judged_media`] by status, with the total.
pub fn page_by_status(
    all: &[MediaListRow],
    instance_id: Option<i64>,
    status: &TitleStatus<'_>,
    limit: i64,
    offset: i64,
) -> (Vec<MediaListRow>, i64) {
    let shown: Vec<&MediaListRow> =
        all.iter().filter(|m| instance_id.is_none_or(|id| id == m.instance_id) && status.keeps(m)).collect();
    let skip = usize::try_from(offset).unwrap_or(usize::MAX);
    let take = usize::try_from(limit).unwrap_or(0);
    (shown.iter().skip(skip).take(take).map(|m| (*m).clone()).collect(), shown.len() as i64)
}

// ---- backup ---------------------------------------------------------------------------------------

/// A manual alias or block with the item it belongs to, identified by what survives a reinstall.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ManualExport {
    pub instance_id: i64,
    pub kind: String,
    pub tvdb_id: Option<i64>,
    pub tmdb_id: Option<i64>,
    pub imdb_id: Option<i64>,
    pub item_title: String,
    pub alias: String,
    pub blocked: bool,
}

pub async fn export_manual(db: &SqlitePool) -> Result<Vec<ManualExport>, sqlx::Error> {
    sqlx::query_as(
        "SELECT m.instance_id, m.kind, m.tvdb_id, m.tmdb_id, m.imdb_id, m.title AS item_title, a.title AS alias, a.blocked
         FROM title_alias a JOIN media_title m ON m.id = a.media_id WHERE a.source = 'manual' ORDER BY m.id, a.id",
    )
    .fetch_all(db)
    .await
}

#[derive(sqlx::FromRow)]
struct MediaKey {
    id: i64,
    tvdb_id: Option<i64>,
    tmdb_id: Option<i64>,
    imdb_id: Option<i64>,
    title: String,
}

/// The stored items of one instance and kind, by external id and by title, to find the item each
/// backed-up alias belongs to. A query per alias could narrow only by instance and kind (the title
/// comparison ignores case and the ids are OR-ed), so it read the whole library every time: tens of
/// seconds for thousands of aliases on a large one.
#[derive(Default)]
pub struct MediaMatcher {
    rows: Vec<MediaKey>,
    by_tvdb: HashMap<i64, Vec<usize>>,
    by_tmdb: HashMap<i64, Vec<usize>>,
    by_imdb: HashMap<i64, Vec<usize>>,
    /// By title, ASCII letters lowercased (SQLite's `NOCASE`).
    by_title: HashMap<String, Vec<usize>>,
}

impl MediaMatcher {
    pub async fn load(db: impl SqliteExecutor<'_>, instance_id: i64, kind: &str) -> Result<Self, sqlx::Error> {
        let rows: Vec<MediaKey> = sqlx::query_as(
            "SELECT id, tvdb_id, tmdb_id, imdb_id, title FROM media_title WHERE instance_id = ? AND kind = ?",
        )
        .bind(instance_id)
        .bind(kind)
        .fetch_all(db)
        .await?;
        let mut m = Self::default();
        for (i, r) in rows.iter().enumerate() {
            for (map, id) in [(&mut m.by_tvdb, r.tvdb_id), (&mut m.by_tmdb, r.tmdb_id), (&mut m.by_imdb, r.imdb_id)] {
                if let Some(id) = id {
                    map.entry(id).or_default().push(i);
                }
            }
            m.by_title.entry(r.title.to_ascii_lowercase()).or_default().push(i);
        }
        m.rows = rows;
        Ok(m)
    }

    /// The item a backed-up one means: one with any of its external ids `(tvdb, tmdb, imdb)`, or
    /// with its title (ASCII case ignored). The best has the same TVDB id, then the same TMDB id,
    /// then the same IMDb id (a different id ranks above none), then the lowest id.
    pub fn find(&self, ids: (Option<i64>, Option<i64>, Option<i64>), title: &str) -> Option<i64> {
        fn with(map: &HashMap<i64, Vec<usize>>, id: Option<i64>) -> impl Iterator<Item = &usize> {
            id.and_then(|id| map.get(&id)).into_iter().flatten()
        }
        let same = |stored: Option<i64>, wanted: Option<i64>| -> Option<bool> { Some(stored? == wanted?) };
        with(&self.by_tvdb, ids.0)
            .chain(with(&self.by_tmdb, ids.1))
            .chain(with(&self.by_imdb, ids.2))
            .chain(self.by_title.get(&title.to_ascii_lowercase()).into_iter().flatten())
            .map(|&i| &self.rows[i])
            .max_by_key(|r| {
                (same(r.tvdb_id, ids.0), same(r.tmdb_id, ids.1), same(r.imdb_id, ids.2), std::cmp::Reverse(r.id))
            })
            .map(|r| r.id)
    }
}

/// Put a backed-up manual alias or block back, inside the restore's transaction. Returns false
/// when the item has too many already.
pub async fn put_manual(
    tx: &mut SqliteConnection,
    media_id: i64,
    title: &str,
    blocked: bool,
    now: i64,
) -> Result<bool, sqlx::Error> {
    if !blocked {
        return Ok(add_manual_alias_in(tx, media_id, title, now).await? != Added::TooMany);
    }
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM title_alias WHERE media_id = ? AND source = 'manual'")
        .bind(media_id)
        .fetch_one(&mut *tx)
        .await?;
    let exists: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM title_alias WHERE media_id = ? AND source = 'manual' AND lower(title) = lower(?)",
    )
    .bind(media_id)
    .bind(title)
    .fetch_one(&mut *tx)
    .await?;
    if exists == 0 && (n >= MAX_MANUAL || manual_full(&mut *tx).await?) {
        return Ok(false);
    }
    sqlx::query(
        "INSERT INTO title_alias (media_id, title, source, role, blocked, fetched_at)
         VALUES (?, ?, 'manual', 'alternative', 1, ?)
         ON CONFLICT (media_id, lower(title), source) DO UPDATE SET blocked = 1",
    )
    .bind(media_id)
    .bind(title)
    .bind(now)
    .execute(tx)
    .await?;
    Ok(true)
}

/// The *arr's title and year of the library item with one of these ids (`kind`: `movie` or
/// `series`), for a text search where an indexer takes no id search (indexer-proxy spec §5.6).
pub async fn title_by_ids(
    db: &SqlitePool,
    instance_id: i64,
    kind: &str,
    tmdb: Option<i64>,
    tvdb: Option<i64>,
    imdb: Option<i64>,
) -> Result<Option<(String, Option<i64>)>, sqlx::Error> {
    if tmdb.is_none() && tvdb.is_none() && imdb.is_none() {
        return Ok(None);
    }
    sqlx::query_as(
        "SELECT title, year FROM media_title
         WHERE instance_id = ? AND kind = ? AND (tmdb_id = ? OR tvdb_id = ? OR imdb_id = ?)
         ORDER BY id LIMIT 1",
    )
    .bind(instance_id)
    .bind(kind)
    .bind(tmdb)
    .bind(tvdb)
    .bind(imdb)
    .fetch_optional(db)
    .await
}

/// The *arr's names of the original languages of these library titles (`media_title` ids).
pub async fn original_languages(
    db: &SqlitePool,
    instance_id: i64,
    media: &[i64],
) -> Result<std::collections::HashMap<i64, String>, sqlx::Error> {
    let json = serde_json::to_string(media).unwrap_or_else(|_| "[]".to_owned());
    let rows: Vec<(i64, Option<String>)> = sqlx::query_as(
        "SELECT m.id, CASE m.kind
             WHEN 'movie' THEN (SELECT i.original_lang_raw FROM item i
                                WHERE i.instance_id = m.instance_id AND i.kind = 'movie' AND i.arr_id = m.arr_id)
             ELSE (SELECT i.original_lang_raw FROM item i
                   WHERE i.instance_id = m.instance_id AND i.series_arr_id = m.arr_id LIMIT 1) END
         FROM media_title m WHERE m.instance_id = ? AND m.id IN (SELECT value FROM json_each(?))",
    )
    .bind(instance_id)
    .bind(json)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().filter_map(|(id, lang)| Some((id, lang?))).collect())
}

/// Every name of the library item with one of these ids, for telling an id search's releases of
/// other titles apart (indexer-proxy spec §5.7): the *arr's title and original title and every
/// alias, blocked ones too (a block stops renaming and searching by a name, but a release under it
/// may still be the item), with its `media_title` id. `None` when no item has them.
pub async fn names_by_ids(
    db: &SqlitePool,
    instance_id: i64,
    kind: MediaKind,
    tmdb: Option<i64>,
    tvdb: Option<i64>,
    imdb: Option<i64>,
) -> Result<Option<(i64, Vec<String>)>, sqlx::Error> {
    if tmdb.is_none() && tvdb.is_none() && imdb.is_none() {
        return Ok(None);
    }
    let Some((id, title, original)): Option<(i64, String, Option<String>)> = sqlx::query_as(
        "SELECT id, title, original_title FROM media_title
         WHERE instance_id = ? AND kind = ? AND (tmdb_id = ? OR tvdb_id = ? OR imdb_id = ?)
         ORDER BY id LIMIT 1",
    )
    .bind(instance_id)
    .bind(kind.as_str())
    .bind(tmdb)
    .bind(tvdb)
    .bind(imdb)
    .fetch_optional(db)
    .await?
    else {
        return Ok(None);
    };
    let aliases: Vec<String> =
        sqlx::query_scalar("SELECT title FROM title_alias WHERE media_id = ?").bind(id).fetch_all(db).await?;
    let mut names = vec![title];
    names.extend(original);
    names.extend(aliases);
    Ok(Some((id, names)))
}

/// Every name the movie or series `arr_id` of an instance is known by, whatever its language: the
/// *arr's title and original title, its alternate titles and the stored aliases. A title any
/// manual block suppresses is left out. Empty when the library's titles were never stored.
pub async fn names_of(
    db: &SqlitePool,
    instance_id: i64,
    kind: MediaKind,
    arr_id: i64,
) -> Result<Vec<String>, sqlx::Error> {
    let Some((id, title, original)): Option<(i64, String, Option<String>)> = sqlx::query_as(
        "SELECT id, title, original_title FROM media_title WHERE instance_id = ? AND kind = ? AND arr_id = ?",
    )
    .bind(instance_id)
    .bind(kind.as_str())
    .bind(arr_id)
    .fetch_optional(db)
    .await?
    else {
        return Ok(Vec::new());
    };
    let aliases: Vec<(String, bool)> =
        sqlx::query_as("SELECT title, blocked FROM title_alias WHERE media_id = ?").bind(id).fetch_all(db).await?;
    let blocks: HashSet<String> =
        aliases.iter().filter(|(_, b)| *b).filter_map(|(t, _)| normalize::normalize_name(t)).collect();
    let mut names = vec![title];
    names.extend(original);
    names.extend(aliases.into_iter().filter(|(_, b)| !b).map(|(t, _)| t));
    names.retain(|t| normalize::normalize_name(t).is_none_or(|n| !blocks.contains(&n)));
    Ok(names)
}

/// The year the *arr gives the movie or series `arr_id` of an instance, when the library's titles
/// were stored with one.
pub async fn year_of(
    db: &SqlitePool,
    instance_id: i64,
    kind: MediaKind,
    arr_id: i64,
) -> Result<Option<i64>, sqlx::Error> {
    let year: Option<Option<i64>> =
        sqlx::query_scalar("SELECT year FROM media_title WHERE instance_id = ? AND kind = ? AND arr_id = ?")
            .bind(instance_id)
            .bind(kind.as_str())
            .bind(arr_id)
            .fetch_optional(db)
            .await?;
    Ok(year.flatten())
}

// ---- what the extra searches bring (language-titles spec §7.3) ----------------------------------

/// The sources an extra search's title can come from.
pub const YIELD_SOURCES: [&str; 5] = ["library", "arr", "imdb", "wikidata", "manual"];

/// The switches on the extra searches by what they bring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YieldSettings {
    /// Stop a source on a link where it never paid off.
    pub trim: bool,
    /// Extra searches a source on a link must have run before it can be stopped.
    pub min_queries: i64,
    /// Releases grabbed below which it counts as never paying off.
    pub min_grabs: i64,
    /// Days the numbers cover.
    pub window_days: i64,
    /// Sources whose extra searches never run.
    pub off_sources: Vec<String>,
}

impl Default for YieldSettings {
    fn default() -> Self {
        YieldSettings { trim: false, min_queries: 300, min_grabs: 1, window_days: 30, off_sources: Vec::new() }
    }
}

pub async fn yield_settings(db: &SqlitePool) -> Result<YieldSettings, sqlx::Error> {
    let row: Option<(i64, i64, i64, i64, String)> = sqlx::query_as(
        "SELECT trim, min_queries, min_grabs, window_days, off_sources FROM title_yield_settings WHERE id = 1",
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map_or_else(YieldSettings::default, |(trim, min_queries, min_grabs, window_days, off)| YieldSettings {
        trim: trim != 0,
        min_queries,
        min_grabs,
        window_days,
        off_sources: serde_json::from_str(&off).unwrap_or_default(),
    }))
}

pub async fn set_yield_settings(db: &SqlitePool, s: &YieldSettings) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO title_yield_settings (id, trim, min_queries, min_grabs, window_days, off_sources)
         VALUES (1, ?, ?, ?, ?, ?)
         ON CONFLICT (id) DO UPDATE SET trim = excluded.trim, min_queries = excluded.min_queries,
           min_grabs = excluded.min_grabs, window_days = excluded.window_days, off_sources = excluded.off_sources",
    )
    .bind(i64::from(s.trim))
    .bind(s.min_queries)
    .bind(s.min_grabs)
    .bind(s.window_days)
    .bind(serde_json::to_string(&s.off_sources).unwrap_or_else(|_| "[]".to_owned()))
    .execute(db)
    .await?;
    Ok(())
}

/// What to add to one `title_yield` row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct YieldAdd {
    pub queries: i64,
    pub fresh: i64,
    pub sent: i64,
    pub grabs: i64,
}

/// Add counted numbers to the rows of `(instance, indexer, source, day)`, in the caller's transaction.
pub async fn yield_add_many(
    tx: &mut SqliteConnection,
    rows: &HashMap<(i64, i64, String, i64), YieldAdd>,
) -> Result<(), sqlx::Error> {
    for ((instance, indexer, source, day), a) in rows {
        // An instance or indexer deleted meanwhile has no row to count for.
        sqlx::query(
            "INSERT INTO title_yield (instance_id, indexer_id, source, day, queries, fresh, sent, grabs)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8
             WHERE EXISTS (SELECT 1 FROM instance WHERE id = ?1) AND EXISTS (SELECT 1 FROM indexer WHERE id = ?2)
             ON CONFLICT (instance_id, indexer_id, source, day) DO UPDATE SET queries = queries + excluded.queries,
               fresh = fresh + excluded.fresh, sent = sent + excluded.sent, grabs = grabs + excluded.grabs",
        )
        .bind(instance)
        .bind(indexer)
        .bind(source)
        .bind(day)
        .bind(a.queries)
        .bind(a.fresh)
        .bind(a.sent)
        .bind(a.grabs)
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct YieldRow {
    pub instance_id: i64,
    pub indexer_id: i64,
    pub source: String,
    pub queries: i64,
    pub fresh: i64,
    pub sent: i64,
    pub grabs: i64,
}

/// Per link and source, the numbers since `from_day`. One range read of a table of a few rows per
/// link, source and day.
pub async fn yield_rows(
    db: &SqlitePool,
    from_day: i64,
    instance_id: Option<i64>,
) -> Result<Vec<YieldRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT instance_id, indexer_id, source, SUM(queries) AS queries, SUM(fresh) AS fresh, SUM(sent) AS sent,
            SUM(grabs) AS grabs
         FROM title_yield WHERE day >= ? AND (? IS NULL OR instance_id = ?)
         GROUP BY instance_id, indexer_id, source ORDER BY instance_id, indexer_id, source",
    )
    .bind(from_day)
    .bind(instance_id)
    .bind(instance_id)
    .fetch_all(db)
    .await
}

/// The links and sources that ran at least `min_queries` extra searches since `from_day` and got
/// fewer than `min_grabs` releases grabbed from them.
pub async fn yield_never_paid(
    db: &SqlitePool,
    from_day: i64,
    min_queries: i64,
    min_grabs: i64,
) -> Result<Vec<(i64, i64, String)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT instance_id, indexer_id, source FROM title_yield WHERE day >= ?
         GROUP BY instance_id, indexer_id, source HAVING SUM(queries) >= ? AND SUM(grabs) < ?",
    )
    .bind(from_day)
    .bind(min_queries)
    .bind(min_grabs)
    .fetch_all(db)
    .await
}

/// Forget yield numbers older than `before_day`.
pub async fn yield_trim_old(db: &SqlitePool, before_day: i64) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM title_yield WHERE day < ?").bind(before_day).execute(db).await?.rows_affected())
}

/// The season and episode an anime search's absolute number stands for, in the series with this
/// TVDB id: `None` unless exactly one episode has it.
pub async fn episode_by_absolute(
    db: &SqlitePool,
    instance_id: i64,
    tvdb: i64,
    absolute: i64,
) -> Result<Option<(i64, i64)>, sqlx::Error> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT season, episode FROM item
         WHERE instance_id = ? AND tvdb_id = ? AND kind = 'episode' AND absolute_episode = ?
           AND season IS NOT NULL AND episode IS NOT NULL
         LIMIT 2",
    )
    .bind(instance_id)
    .bind(tvdb)
    .bind(absolute)
    .fetch_all(db)
    .await?;
    Ok(match rows.as_slice() {
        [one] => Some(*one),
        _ => None,
    })
}
