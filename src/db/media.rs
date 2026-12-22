//! The library browser's tables (`library_title`, `library_file`; docs/specs/library-browser.md).

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};

use sqlx::{QueryBuilder, Sqlite, SqliteConnection, SqlitePool};

use super::Bulk;
use crate::media::{CoverRef, FileDetail, FileRecord, LibraryInfo, TitleRecord};

/// Instances whose rows changed since the worker last looked ([`take_changed`]). Single titles
/// are stored deep inside a tracking pass, far from the event channel.
static CHANGED: LazyLock<Mutex<HashSet<i64>>> = LazyLock::new(Mutex::default);

fn changed(instance_id: i64) {
    CHANGED.lock().unwrap_or_else(|e| e.into_inner()).insert(instance_id);
}

/// Whether the instance's rows changed since the last call.
pub fn take_changed(instance_id: i64) -> bool {
    CHANGED.lock().unwrap_or_else(|e| e.into_inner()).remove(&instance_id)
}

fn json<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "null".into())
}

/// Insert the title, or update it if it reads different. True when the row was written.
async fn upsert_title(
    conn: &mut SqliteConnection,
    instance_id: i64,
    t: &TitleRecord,
    now: i64,
    refreshed: bool,
) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "INSERT INTO library_title (instance_id, kind, arr_id, title, sort_title, year, monitored, status, genres,
                                    quality_profile_id, size_on_disk, file_count, wanted_count, rating, released_at,
                                    added_at, images_json, detail_json, synced_at, refreshed_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (instance_id, kind, arr_id) DO UPDATE SET
           title = excluded.title, sort_title = excluded.sort_title, year = excluded.year,
           monitored = excluded.monitored, status = excluded.status, genres = excluded.genres,
           quality_profile_id = excluded.quality_profile_id, size_on_disk = excluded.size_on_disk,
           file_count = excluded.file_count, wanted_count = excluded.wanted_count, rating = excluded.rating,
           released_at = excluded.released_at, added_at = excluded.added_at, images_json = excluded.images_json,
           detail_json = excluded.detail_json, synced_at = excluded.synced_at,
           refreshed_at = coalesce(excluded.refreshed_at, library_title.refreshed_at)
         WHERE excluded.refreshed_at IS NOT NULL
            OR (library_title.title, library_title.sort_title, library_title.year, library_title.monitored,
                library_title.status, library_title.genres, library_title.quality_profile_id,
                library_title.size_on_disk, library_title.file_count, library_title.wanted_count,
                library_title.rating, library_title.released_at, library_title.added_at,
                library_title.images_json, library_title.detail_json)
               IS NOT (excluded.title, excluded.sort_title, excluded.year, excluded.monitored, excluded.status,
                excluded.genres, excluded.quality_profile_id, excluded.size_on_disk, excluded.file_count,
                excluded.wanted_count, excluded.rating, excluded.released_at, excluded.added_at,
                excluded.images_json, excluded.detail_json)",
    )
    .bind(instance_id)
    .bind(t.kind)
    .bind(t.arr_id)
    .bind(&t.title)
    .bind(&t.sort_title)
    .bind(t.year)
    .bind(t.monitored)
    .bind(&t.status)
    .bind(&t.genres)
    .bind(t.quality_profile_id)
    .bind(t.size_on_disk)
    .bind(t.file_count)
    .bind(t.wanted_count)
    .bind(t.rating)
    .bind(t.released_at)
    .bind(t.added_at)
    .bind(json(&t.images))
    .bind(json(&t.detail))
    .bind(now)
    .bind(refreshed.then_some(now))
    .execute(conn)
    .await?;
    Ok(done.rows_affected() > 0)
}

async fn upsert_file(
    conn: &mut SqliteConnection,
    instance_id: i64,
    f: &FileRecord,
    now: i64,
) -> Result<bool, sqlx::Error> {
    let format = crate::media::formats::FileFormat::of(&f.detail);
    let done = sqlx::query(
        "INSERT INTO library_file (instance_id, kind, title_arr_id, arr_id, detail_json, synced_at, video_codec,
                                   dynamic_range, resolution, audio_codec, container, size, quality, run_seconds)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (instance_id, kind, arr_id) DO UPDATE SET
           title_arr_id = excluded.title_arr_id, detail_json = excluded.detail_json, synced_at = excluded.synced_at,
           video_codec = excluded.video_codec, dynamic_range = excluded.dynamic_range,
           resolution = excluded.resolution, audio_codec = excluded.audio_codec, container = excluded.container,
           size = excluded.size, quality = excluded.quality, run_seconds = excluded.run_seconds
         WHERE (library_file.title_arr_id, library_file.detail_json, library_file.video_codec,
                library_file.dynamic_range, library_file.resolution, library_file.audio_codec, library_file.container,
                library_file.size, library_file.quality, library_file.run_seconds)
               IS NOT (excluded.title_arr_id, excluded.detail_json, excluded.video_codec, excluded.dynamic_range,
                       excluded.resolution, excluded.audio_codec, excluded.container, excluded.size,
                       excluded.quality, excluded.run_seconds)",
    )
    .bind(instance_id)
    .bind(f.kind)
    .bind(f.title_arr_id)
    .bind(f.detail.id)
    .bind(json(&f.detail))
    .bind(now)
    .bind(&format.video_codec)
    .bind(&format.dynamic_range)
    .bind(format.resolution)
    .bind(&format.audio_codec)
    .bind(&format.container)
    .bind(f.detail.size.max(0))
    .bind(Some(&f.detail.quality).filter(|q| !q.is_empty()))
    .bind(f.detail.run_time.as_deref().and_then(crate::media::storage::seconds))
    .execute(conn)
    .await?;
    Ok(done.rows_affected() > 0)
}

/// Replace the instance's library with what a full sync read; rows that read the same are left
/// alone. Files of `keep_series` (series whose episodes could not be read this time) stay.
/// Returns how many rows were written or deleted.
pub async fn replace(
    db: &SqlitePool,
    instance_id: i64,
    titles: &[TitleRecord],
    files: &[FileRecord],
    keep_series: &[i64],
    now: i64,
) -> Result<usize, sqlx::Error> {
    let stored_titles: Vec<(i64, String, i64)> =
        sqlx::query_as("SELECT id, kind, arr_id FROM library_title WHERE instance_id = ?")
            .bind(instance_id)
            .fetch_all(db)
            .await?;
    let stored_files: Vec<(i64, String, i64, i64)> =
        sqlx::query_as("SELECT id, kind, title_arr_id, arr_id FROM library_file WHERE instance_id = ?")
            .bind(instance_id)
            .fetch_all(db)
            .await?;
    let mut changed_rows = 0;
    let mut bulk = Bulk::new(db);
    for t in titles {
        changed_rows += usize::from(upsert_title(bulk.conn().await?, instance_id, t, now, false).await?);
    }
    for f in files {
        changed_rows += usize::from(upsert_file(bulk.conn().await?, instance_id, f, now).await?);
    }
    let seen: HashSet<(&str, i64)> = titles.iter().map(|t| (t.kind, t.arr_id)).collect();
    for (id, kind, arr_id) in stored_titles {
        if !seen.contains(&(kind.as_str(), arr_id)) {
            sqlx::query("DELETE FROM library_title WHERE id = ?").bind(id).execute(bulk.conn().await?).await?;
            changed_rows += 1;
        }
    }
    let seen: HashSet<(&str, i64)> = files.iter().map(|f| (f.kind, f.detail.id)).collect();
    let keep: HashSet<i64> = keep_series.iter().copied().collect();
    for (id, kind, title, arr_id) in stored_files {
        if seen.contains(&(kind.as_str(), arr_id)) || (kind == "series" && keep.contains(&title)) {
            continue;
        }
        sqlx::query("DELETE FROM library_file WHERE id = ?").bind(id).execute(bulk.conn().await?).await?;
        changed_rows += 1;
    }
    bulk.commit().await?;
    if changed_rows > 0 {
        changed(instance_id);
    }
    Ok(changed_rows)
}

/// Store one title read on its own, with all its files: the others it had are gone.
pub async fn put_title(
    db: &SqlitePool,
    instance_id: i64,
    title: &TitleRecord,
    files: &[FileRecord],
    now: i64,
) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    upsert_title(&mut tx, instance_id, title, now, true).await?;
    for f in files {
        upsert_file(&mut tx, instance_id, f, now).await?;
    }
    let mut q: QueryBuilder<Sqlite> = QueryBuilder::new("DELETE FROM library_file WHERE instance_id = ");
    q.push_bind(instance_id).push(" AND kind = ").push_bind(title.kind);
    q.push(" AND title_arr_id = ").push_bind(title.arr_id);
    if !files.is_empty() {
        q.push(" AND arr_id NOT IN (");
        let mut sep = q.separated(", ");
        for f in files {
            sep.push_bind(f.detail.id);
        }
        sep.push_unseparated(")");
    }
    q.build().execute(&mut *tx).await?;
    tx.commit().await?;
    changed(instance_id);
    Ok(())
}

/// Forget a title the *arr no longer has, with its files.
pub async fn delete_title(db: &SqlitePool, instance_id: i64, kind: &str, arr_id: i64) -> Result<(), sqlx::Error> {
    let mut tx = super::begin_write(db).await?;
    for table in ["library_title", "library_file"] {
        let key = if table == "library_title" { "arr_id" } else { "title_arr_id" };
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DELETE FROM {table} WHERE instance_id = ? AND kind = ? AND {key} = ?"
        )))
        .bind(instance_id)
        .bind(kind)
        .bind(arr_id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    changed(instance_id);
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn the_title_order_walks_its_index() {
    let db = crate::db::open_memory().await.unwrap();
    let plan: Vec<(i64, i64, i64, String)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "EXPLAIN QUERY PLAN SELECT {COLUMNS} FROM library_title t JOIN instance i ON i.id = t.instance_id
         WHERE 1 = 1 ORDER BY t.sort_title ASC, t.id ASC LIMIT 120 OFFSET 0"
    )))
    .fetch_all(&db)
    .await
    .unwrap();
    assert!(plan.iter().any(|r| r.3.contains("library_title_sort")), "{plan:?}");
    assert!(!plan.iter().any(|r| r.3.contains("TEMP B-TREE")), "{plan:?}");
}

/// `files` filter of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Files {
    /// Every wanted file is on disk (and there is at least one).
    Complete,
    /// Monitored, and some wanted file is not on disk.
    Missing,
    /// Nothing on disk.
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Title,
    Added,
    Year,
    Released,
    Size,
    Rating,
    /// Titles that start with the search first, then by title. Plain title order without one.
    Match,
}

impl Sort {
    fn column(self) -> &'static str {
        match self {
            Self::Title | Self::Match => "t.sort_title",
            Self::Added => "t.added_at",
            Self::Year => "t.year",
            Self::Released => "t.released_at",
            Self::Size => "t.size_on_disk",
            Self::Rating => "t.rating",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub instance: Option<i64>,
    /// `movie` or `series`.
    pub kind: Option<&'static str>,
    pub q: Option<String>,
    pub monitored: Option<bool>,
    pub statuses: Vec<&'static str>,
    pub genre: Option<String>,
    pub files: Option<Files>,
    pub profile: Option<i64>,
}

/// One title of the grid.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct TitleRow {
    pub id: i64,
    pub instance_id: i64,
    pub instance_name: String,
    pub kind: String,
    pub arr_id: i64,
    pub title: String,
    pub sort_title: String,
    pub year: Option<i64>,
    pub monitored: bool,
    pub status: Option<String>,
    pub genres: String,
    pub quality_profile_id: Option<i64>,
    pub size_on_disk: i64,
    pub file_count: i64,
    pub wanted_count: i64,
    pub rating: Option<f64>,
    pub released_at: Option<i64>,
    pub added_at: Option<i64>,
    pub images_json: String,
    pub synced_at: i64,
    pub refreshed_at: Option<i64>,
}

impl TitleRow {
    pub fn images(&self) -> Vec<CoverRef> {
        serde_json::from_str(&self.images_json).unwrap_or_default()
    }
}

const COLUMNS: &str = "t.id, t.instance_id, i.name AS instance_name, t.kind, t.arr_id, t.title, t.sort_title, t.year,
    t.monitored, t.status, t.genres, t.quality_profile_id, t.size_on_disk, t.file_count, t.wanted_count, t.rating,
    t.released_at, t.added_at, t.images_json, t.synced_at, t.refreshed_at";

/// `%` and `_` match themselves in a search.
fn like_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn push_where(q: &mut QueryBuilder<Sqlite>, f: &Filter) {
    q.push(" WHERE 1 = 1");
    if let Some(id) = f.instance {
        q.push(" AND t.instance_id = ").push_bind(id);
    }
    if let Some(kind) = f.kind {
        q.push(" AND t.kind = ").push_bind(kind);
    }
    if let Some(m) = f.monitored {
        q.push(" AND t.monitored = ").push_bind(m);
    }
    if !f.statuses.is_empty() {
        q.push(" AND t.status IN (");
        let mut sep = q.separated(", ");
        for s in &f.statuses {
            sep.push_bind(*s);
        }
        sep.push_unseparated(")");
    }
    if let Some(g) = &f.genre {
        q.push(" AND t.genres LIKE ").push_bind(format!("%,{},%", like_escape(g))).push(" ESCAPE '\\'");
    }
    if let Some(p) = f.profile {
        q.push(" AND t.quality_profile_id = ").push_bind(p);
    }
    match f.files {
        Some(Files::Complete) => q.push(" AND t.file_count > 0 AND t.file_count >= t.wanted_count"),
        Some(Files::Missing) => q.push(" AND t.monitored = 1 AND t.file_count < t.wanted_count"),
        Some(Files::None) => q.push(" AND t.file_count = 0"),
        None => q,
    };
    if let Some(text) = &f.q {
        let pattern = format!("%{}%", like_escape(text));
        // The title, or any title a release may carry (the *arr's alternates, local titles,
        // the user's aliases): a German title finds the movie too.
        q.push(" AND (t.title LIKE ").push_bind(pattern.clone()).push(" ESCAPE '\\'");
        q.push(
            " OR EXISTS (SELECT 1 FROM media_title m JOIN title_alias a ON a.media_id = m.id
               WHERE m.instance_id = t.instance_id AND m.kind = t.kind AND m.arr_id = t.arr_id
                 AND a.blocked = 0
                 AND NOT EXISTS (SELECT 1 FROM title_alias b
                   WHERE b.media_id = a.media_id AND b.blocked = 1 AND lower(b.title) = lower(a.title))
                 AND a.title LIKE ",
        )
        .push_bind(pattern)
        .push(" ESCAPE '\\'))");
    }
}

/// The Library's row of a movie or series.
pub async fn title_id(db: &SqlitePool, instance_id: i64, kind: &str, arr_id: i64) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT id FROM library_title WHERE instance_id = ? AND kind = ? AND arr_id = ?")
        .bind(instance_id)
        .bind(kind)
        .bind(arr_id)
        .fetch_optional(db)
        .await
}

/// A film an instance has, by its TMDB id.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct OwnedFilm {
    pub tmdb_id: i64,
    pub arr_id: i64,
    pub library_id: i64,
    pub has_file: bool,
    pub tags_json: String,
}

pub async fn owned_films(db: &SqlitePool, instance_id: i64) -> Result<Vec<OwnedFilm>, sqlx::Error> {
    sqlx::query_as(
        "SELECT i.tmdb_id, i.arr_id, t.id AS library_id, t.file_count > 0 AS has_file, i.tags_json
         FROM item i JOIN library_title t ON t.instance_id = i.instance_id AND t.kind = 'movie' AND t.arr_id = i.arr_id
         WHERE i.instance_id = ? AND i.kind = 'movie' AND i.tmdb_id IS NOT NULL",
    )
    .bind(instance_id)
    .fetch_all(db)
    .await
}

/// How many rows a list has, when its page shows the end: a short page that is not past it.
pub(crate) fn list_end(offset: i64, limit: i64, rows: usize) -> Option<i64> {
    let rows = rows as i64;
    (rows < limit && (rows > 0 || offset == 0)).then_some(offset + rows)
}

/// A page of titles and how many match in all.
pub async fn list(
    db: &SqlitePool,
    f: &Filter,
    sort: Sort,
    descending: bool,
    offset: i64,
    limit: i64,
) -> Result<(Vec<TitleRow>, i64), sqlx::Error> {
    let mut q: QueryBuilder<Sqlite> = QueryBuilder::new(format!("SELECT {COLUMNS} FROM library_title t"));
    q.push(" JOIN instance i ON i.id = t.instance_id");
    push_where(&mut q, f);
    let dir = if descending { "DESC" } else { "ASC" };
    // Titles without the value sort last either way; ties go by title. Every title has a sort
    // title, and leaving the rest out lets SQLite walk its index instead of sorting every match.
    if let (Sort::Match, Some(text)) = (sort, &f.q) {
        // "The Matrix" sorts as "Matrix": either spelling of its start counts.
        let start = format!("{}%", like_escape(text));
        q.push(" ORDER BY (t.sort_title LIKE ").push_bind(start.clone()).push(" ESCAPE '\\' OR t.title LIKE ");
        q.push_bind(start).push(" ESCAPE '\\') DESC, t.sort_title ASC, t.id ASC");
    } else if matches!(sort, Sort::Title | Sort::Match) {
        q.push(format!(" ORDER BY t.sort_title {dir}, t.id {dir}"));
    } else {
        q.push(format!(" ORDER BY {col} IS NULL, {col} {dir}, t.sort_title ASC, t.id ASC", col = sort.column()));
    }
    q.push(" LIMIT ").push_bind(limit).push(" OFFSET ").push_bind(offset);
    let rows: Vec<TitleRow> = q.build_query_as().fetch_all(db).await?;
    // A page that did not fill ended the list, which spares a text search its second pass over
    // every alias: the usual case, and the last page of any list.
    if let Some(total) = list_end(offset, limit, rows.len()) {
        return Ok((rows, total));
    }
    let mut count: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT count(*) FROM library_title t");
    push_where(&mut count, f);
    Ok((rows, count.build_query_scalar().fetch_one(db).await?))
}

/// One combination of what the grid's filters offer, and how many titles have it.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct FacetRow {
    pub instance_id: i64,
    pub kind: String,
    pub status: Option<String>,
    pub genres: String,
    pub quality_profile_id: Option<i64>,
    pub monitored: bool,
    pub missing: bool,
    pub titles: i64,
}

/// The grid's filter choices. Grouped here: a library repeats few combinations, so the rows that
/// reach Rust are far fewer than its titles.
pub async fn facet_rows(db: &SqlitePool) -> Result<Vec<FacetRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT instance_id, kind, status, genres, quality_profile_id, monitored,
                file_count < wanted_count AS missing, count(*) AS titles
         FROM library_title
         GROUP BY instance_id, kind, status, genres, quality_profile_id, monitored, missing",
    )
    .fetch_all(db)
    .await
}

pub struct TitleFull {
    pub row: TitleRow,
    pub detail: LibraryInfo,
}

pub async fn get(db: &SqlitePool, id: i64) -> Result<Option<TitleFull>, sqlx::Error> {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT detail_json FROM library_title WHERE id = ?").bind(id).fetch_optional(db).await?;
    let Some((detail_json,)) = row else { return Ok(None) };
    let row: Option<TitleRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM library_title t JOIN instance i ON i.id = t.instance_id WHERE t.id = ?"
    )))
    .bind(id)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|row| TitleFull { row, detail: serde_json::from_str(&detail_json).unwrap_or_default() }))
}

/// Just what the image cache needs of a title.
pub async fn images_of(db: &SqlitePool, id: i64) -> Result<Option<(i64, String, i64, String)>, sqlx::Error> {
    sqlx::query_as("SELECT instance_id, kind, arr_id, images_json FROM library_title WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await
}

/// Every title's images of an instance: `(kind, arr_id, images_json)`.
pub async fn instance_images(db: &SqlitePool, instance_id: i64) -> Result<Vec<(String, i64, String)>, sqlx::Error> {
    sqlx::query_as("SELECT kind, arr_id, images_json FROM library_title WHERE instance_id = ? ORDER BY sort_title")
        .bind(instance_id)
        .fetch_all(db)
        .await
}

pub async fn files_of(
    db: &SqlitePool,
    instance_id: i64,
    kind: &str,
    title_arr_id: i64,
) -> Result<Vec<FileDetail>, sqlx::Error> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT detail_json FROM library_file WHERE instance_id = ? AND kind = ? AND title_arr_id = ? ORDER BY arr_id",
    )
    .bind(instance_id)
    .bind(kind)
    .bind(title_arr_id)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().filter_map(|(j,)| serde_json::from_str(&j).ok()).collect())
}

/// The targets that judge a title: its movie's, or those of its episodes.
pub async fn targets_of(
    db: &SqlitePool,
    instance_id: i64,
    kind: &str,
    title_arr_id: i64,
) -> Result<Vec<(i64, String)>, sqlx::Error> {
    let sql = if kind == "series" {
        "SELECT DISTINCT t.id, t.name FROM item i JOIN finding f ON f.item_id = i.id JOIN target t ON t.id = f.target_id
         WHERE i.instance_id = ? AND i.kind = 'episode' AND i.series_arr_id = ? ORDER BY t.name"
    } else {
        "SELECT t.id, t.name FROM item i JOIN finding f ON f.item_id = i.id JOIN target t ON t.id = f.target_id
         WHERE i.instance_id = ? AND i.kind = 'movie' AND i.arr_id = ?"
    };
    sqlx::query_as(sql).bind(instance_id).bind(title_arr_id).fetch_all(db).await
}

/// An episode of a series as the hunt's `item` table has it, with its finding.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct EpisodeRow {
    pub item_id: i64,
    pub arr_id: i64,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub episode_title: Option<String>,
    pub air_date: Option<i64>,
    pub monitored: bool,
    pub file_id: Option<i64>,
    pub quality_name: Option<String>,
    pub status: Option<String>,
}

pub async fn episodes_of(
    db: &SqlitePool,
    instance_id: i64,
    series_arr_id: i64,
) -> Result<Vec<EpisodeRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT i.id AS item_id, i.arr_id, i.season, i.episode, i.episode_title, i.air_date, i.monitored,
                json_extract(i.file_json, '$.file_id') AS file_id, i.quality_name, f.status
         FROM item i LEFT JOIN finding f ON f.item_id = i.id
         WHERE i.instance_id = ? AND i.kind = 'episode' AND i.series_arr_id = ?
         ORDER BY i.season DESC, i.episode ASC",
    )
    .bind(instance_id)
    .bind(series_arr_id)
    .fetch_all(db)
    .await
}

/// The hunt's item and finding status of a movie.
pub async fn movie_item(
    db: &SqlitePool,
    instance_id: i64,
    arr_id: i64,
) -> Result<Option<(i64, Option<String>)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT i.id, f.status FROM item i LEFT JOIN finding f ON f.item_id = i.id
         WHERE i.instance_id = ? AND i.kind = 'movie' AND i.arr_id = ?",
    )
    .bind(instance_id)
    .bind(arr_id)
    .fetch_optional(db)
    .await
}

/// When the instance's last full sync finished.
pub async fn last_full_sync(db: &SqlitePool, instance_id: i64) -> Result<Option<i64>, sqlx::Error> {
    let at: Option<(Option<i64>,)> = sqlx::query_as("SELECT last_full_sync_at FROM checkpoint WHERE instance_id = ?")
        .bind(instance_id)
        .fetch_optional(db)
        .await?;
    Ok(at.and_then(|(t,)| t))
}

#[cfg(test)]
mod list_end_tests {
    use super::list_end;

    #[test]
    fn a_short_page_tells_the_total_and_a_full_or_empty_late_one_does_not() {
        assert_eq!(list_end(0, 120, 7), Some(7));
        assert_eq!(list_end(0, 120, 0), Some(0));
        assert_eq!(list_end(240, 120, 3), Some(243));
        assert_eq!(list_end(0, 120, 120), None);
        // Past the end, nothing says where it was.
        assert_eq!(list_end(240, 120, 0), None);
    }
}

/// One group of the format counts: the raw values of the files it holds.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct FormatGroup {
    pub instance_id: i64,
    pub video_codec: Option<String>,
    pub dynamic_range: Option<String>,
    pub resolution: Option<i64>,
    pub audio_codec: Option<String>,
    pub container: Option<String>,
    pub files: i64,
}

/// Files grouped by their format, for one instance or all. Read from the covering index
/// `library_file_formats` alone, so it does not touch the file documents.
pub const FORMAT_GROUPS: &str = "SELECT instance_id, video_codec, dynamic_range, resolution, audio_codec, container,
        COUNT(*) AS files
    FROM library_file WHERE (?1 IS NULL OR instance_id = ?1)
    GROUP BY instance_id, video_codec, dynamic_range, resolution, audio_codec, container";

pub async fn format_groups(db: &SqlitePool, instance: Option<i64>) -> Result<Vec<FormatGroup>, sqlx::Error> {
    sqlx::query_as(FORMAT_GROUPS).bind(instance).fetch_all(db).await
}

/// Every file's size, quality and length, from the covering index `library_file_title` alone.
pub const STORAGE_FILES: &str = "SELECT instance_id, kind, title_arr_id, quality, size, run_seconds FROM library_file";

/// Every title with the target that judges it. A target is chosen by tag and series type, so all the
/// episodes of a series have the same one, and the first judged is enough.
const STORAGE_TITLES: &str = "SELECT t.id, t.instance_id, t.kind, t.arr_id, t.title, t.sort_title, t.year,
        CASE t.kind
          WHEN 'series' THEN (SELECT f.target_id FROM item i JOIN finding f ON f.item_id = i.id
            WHERE i.instance_id = t.instance_id AND i.series_arr_id = t.arr_id AND f.target_id IS NOT NULL LIMIT 1)
          ELSE (SELECT f.target_id FROM item i JOIN finding f ON f.item_id = i.id
            WHERE i.instance_id = t.instance_id AND i.kind = 'movie' AND i.arr_id = t.arr_id)
        END AS target_id
    FROM library_title t";

/// The rows the Storage page adds up.
pub async fn storage_rows(
    db: &SqlitePool,
) -> Result<(Vec<crate::media::storage::TitleRow>, Vec<crate::media::storage::FileRow>), sqlx::Error> {
    let titles = sqlx::query_as(STORAGE_TITLES).fetch_all(db).await?;
    Ok((titles, sqlx::query_as(STORAGE_FILES).fetch_all(db).await?))
}

#[cfg(test)]
mod format_tests {
    use super::*;

    #[tokio::test]
    async fn the_format_counts_read_a_covering_index_only() {
        let db = crate::db::open_memory().await.unwrap();
        let plan: Vec<(i64, i64, i64, String)> =
            sqlx::query_as(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {FORMAT_GROUPS}")))
                .bind(1)
                .fetch_all(&db)
                .await
                .unwrap();
        let plan: Vec<_> = plan.into_iter().map(|r| r.3).collect();
        assert!(plan.iter().any(|d| d.contains("COVERING INDEX library_file_formats")), "{plan:?}");
        assert!(!plan.iter().any(|d| d.contains("TEMP B-TREE")), "no sort needed: {plan:?}");
    }

    async fn plan(db: &SqlitePool, sql: &str) -> Vec<String> {
        let rows: Vec<(i64, i64, i64, String)> =
            sqlx::query_as(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}"))).fetch_all(db).await.unwrap();
        rows.into_iter().map(|r| r.3).collect()
    }

    #[tokio::test]
    async fn the_storage_rows_never_read_a_file_document_or_every_item() {
        let db = crate::db::open_memory().await.unwrap();
        let files = plan(&db, STORAGE_FILES).await;
        assert!(files.iter().any(|d| d.contains("COVERING INDEX library_file_title")), "{files:?}");
        let titles = plan(&db, STORAGE_TITLES).await;
        assert!(!titles.iter().any(|d| d.starts_with("SCAN i") || d.starts_with("SCAN f")), "{titles:?}");
    }
}
