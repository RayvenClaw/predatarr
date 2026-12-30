//! What the database and the data directory hold, part by part: size, the limit of that part if it
//! has one, and what happens when it is reached (`GET /system/storage`, Settings → Database).
//!
//! Sizes of the database's tables come from `dbstat` (pages each b-tree uses, indexes included),
//! sizes of files from the directory itself. The limits are the constants the trimming code uses,
//! so this report and the behaviour cannot drift apart without a compile error or a test.

use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;
use sqlx::SqlitePool;
use utoipa::ToSchema;

use crate::retention::Retention;

/// One kind of data and what it takes.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Part {
    pub id: &'static str,
    pub label: &'static str,
    /// What is stored here, one sentence.
    pub what: &'static str,
    /// `database` (inside the database file) or `files` (on the data volume, beside it).
    pub place: &'static str,
    /// What the part takes on disk, indexes included.
    pub bytes: i64,
    /// Rows of the part's main table; `null` for files.
    pub rows: Option<i64>,
    /// The size the byte limit counts, when that differs from `bytes` (cached answers count their
    /// own size, not the pages around them).
    pub counted_bytes: Option<i64>,
    /// The limit in bytes, if there is one.
    pub limit_bytes: Option<i64>,
    /// The limit in rows or entries, if there is one.
    pub limit_rows: Option<i64>,
    /// The limit in words, with how it is changed; `No limit of its own.` when there is none.
    pub limit: String,
    /// What happens when the limit (or the disk) is reached.
    pub when_full: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Storage {
    /// The data volume; `null` when the system does not say.
    pub disk: Option<crate::sysmon::Disk>,
    /// The database file (its pages) and its write-ahead log.
    pub database_bytes: i64,
    /// Pages of the file kept for reuse: no data, given back to the disk in steps.
    pub reusable_bytes: i64,
    /// Everything predatarr keeps in the data directory: the database and every file part.
    pub total_bytes: i64,
    /// What happens when the whole volume runs out of room.
    pub when_disk_full: String,
    pub parts: Vec<Part>,
}

/// A group of tables reported as one part.
struct Group {
    id: &'static str,
    label: &'static str,
    what: &'static str,
    /// The table whose rows are counted.
    main: Option<&'static str>,
    tables: &'static [&'static str],
}

const GROUPS: &[Group] = &[
    Group {
        id: "indexer_cache",
        label: "Indexer answers",
        what: "Searches and feeds answered by your indexers, kept so the same question is not asked twice.",
        main: Some("cache_entry"),
        tables: &["cache_entry", "cache_body", "file_cache"],
    },
    Group {
        id: "kept_nzbs",
        label: "Kept search NZBs",
        what: "NZB files fetched by the manual search, kept (sealed) so Play, Download and Send need no new fetch.",
        main: Some("search_nzb"),
        tables: &["search_nzb", "search_nzb_info"],
    },
    Group {
        id: "nzb_library",
        label: "NZB Library",
        what: "The NZBs you saved, with their folders, posters, subtitles and remembered stream starts.",
        main: Some("nzb_library"),
        tables: &["nzb_library", "nzb_folder", "nzb_poster", "nzb_start", "nzb_subtitle", "nzb_offline"],
    },
    Group {
        id: "request_log",
        label: "Indexer requests and call statistics",
        what: "Every request to an indexer and from an *arr, with timings and daily and hourly counts.",
        main: Some("indexer_request"),
        tables: &[
            "indexer_request",
            "indexer_call",
            "indexer_call_hour",
            "indexer_usage",
            "indexer_usage_hour",
            "indexer_take_hour",
            "proxy_answer",
            "arr_request",
            "arr_request_release",
        ],
    },
    Group {
        id: "statistics",
        label: "Statistics and history",
        what: "Daily counts for the History page, release filter and title statistics, quality claims and client usage.",
        main: None,
        tables: &[
            "stats_snapshot",
            "stats_snapshot_hour",
            "stats_snapshot_target",
            "version_seen",
            "filter_day",
            "title_stat",
            "title_yield",
            "quality_claim",
            "client_usage",
        ],
    },
    Group {
        id: "hunts",
        label: "Findings, hunts and downloads",
        what: "What predatarr found, searched for, grabbed and did with your download queues.",
        main: Some("finding"),
        tables: &[
            "finding",
            "hunt",
            "item_hunt",
            "item_outcome",
            "item_waiver",
            "item_ghost",
            "grab",
            "grab_offer",
            "queue_action",
            "queue_item",
            "queue_seen",
            "queue_left",
            "episode_offset",
            "release_check",
            "checkpoint",
        ],
    },
    Group {
        id: "library",
        label: "Library and titles",
        what: "Your *arr libraries as predatarr last read them, title names and dub lookups.",
        main: Some("library_title"),
        tables: &[
            "item",
            "item_fts",
            "item_fts_config",
            "item_fts_data",
            "item_fts_docsize",
            "item_fts_idx",
            "library_title",
            "library_file",
            "media_title",
            "title_alias",
            "title_gap",
            "title_original",
            "title_audio",
            "title_rename_log",
            "title_source_state",
            "arr_cache",
            "arr_change",
            "arr_formats",
            "arr_delay",
            "arr_health",
            "dub_check",
            "dub_seen",
            "dub_search",
            "dub_refusal",
        ],
    },
    Group {
        id: "discovery",
        label: "Discovery",
        what: "Rules, runs and decisions of discovery, and the id and anime mappings it works with.",
        main: Some("discovery_decision"),
        tables: &[
            "discovery_decision",
            "discovery_rule",
            "discovery_run",
            "discovery_settings",
            "id_list",
            "anime_candidate",
            "anime_manual_mapping",
            "anime_manual_movie_mapping",
            "anime_mapping",
            "anime_relation",
        ],
    },
    Group {
        id: "positions",
        label: "Watch positions and moments",
        what: "Where each film or episode was left off, for every device, and the moments people saved.",
        main: Some("stream_position"),
        tables: &["stream_position", "moment"],
    },
    Group {
        id: "logs",
        label: "Stored warnings and errors",
        what: "The warnings and errors of the log, kept across restarts.",
        main: Some("log_stored"),
        tables: &["log_stored"],
    },
    Group {
        id: "audit",
        label: "Audit log",
        what: "What was changed, and by whom.",
        main: Some("audit"),
        tables: &["audit"],
    },
    Group {
        id: "settings",
        label: "Settings, accounts and keys",
        what: "Instances, indexers, providers, proxies, rules, users, sessions, keys and every other setting.",
        main: None,
        tables: &[
            "_sqlx_migrations",
            "ai_key",
            "api_key",
            "client_key",
            "user",
            "saved_view",
            "user_recovery_code",
            "user_totp",
            "former_viewer",
            "session",
            "login_challenge",
            "passkey",
            "passkey_challenge_used",
            "instance",
            "indexer",
            "indexer_link",
            "indexer_sync",
            "proxy_key",
            "proxy_server",
            "usenet_provider",
            "download_client",
            "notify_channel",
            "media_server",
            "target",
            "group_block",
            "series_ignore",
            "assignment",
            "bazarr",
            "arr_webhook",
            "rss_feed",
            "backup_schedule",
            "update_check",
            "retention_settings",
            "cache_settings",
            "integrity_check",
            "title_yield_settings",
            "stream_settings",
            "dub_override",
        ],
    },
];

/// The tables of the release pictures, reported with their files rather than as a group.
const PICTURE_TABLES: [&str; 2] = ["search_image", "search_image_set"];

/// Every table some part accounts for.
fn listed() -> std::collections::HashSet<&'static str> {
    GROUPS.iter().flat_map(|g| g.tables.iter().copied()).chain(PICTURE_TABLES).collect()
}

/// Where tables that no group lists go, so a new table shows up instead of being left out.
const OTHER: Group = Group {
    id: "other_tables",
    label: "Other tables",
    what: "Tables this page has no name for yet.",
    main: None,
    tables: &[],
};

/// Bytes each table and its indexes take, by table name.
async fn table_sizes(db: &SqlitePool) -> Result<HashMap<String, i64>, sqlx::Error> {
    // `dbstat` aggregated per b-tree, summed per table.
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT m.tbl_name, COALESCE(SUM(s.pgsize), 0)
         FROM dbstat('main', 1) s JOIN sqlite_schema m ON m.name = s.name GROUP BY m.tbl_name",
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().collect())
}

/// Bytes of every regular file under `path`, symbolic links not followed. Depth and entry counts
/// are bounded, so a directory somebody filled with links or a deep tree costs a bounded walk.
pub fn dir_bytes(path: &Path) -> u64 {
    dir_bytes_by_child(path, &[]).0
}

/// Bytes under `path` as [`dir_bytes`] counts them, and the share of each child directory in
/// `children` (names directly under `path`), from one walk: walking each child again on its own
/// read the largest folders of the data directory twice. A child's tree may go as deep below the
/// child as [`dir_bytes`] would go below it.
fn dir_bytes_by_child<const N: usize>(path: &Path, children: &[&str; N]) -> (u64, [u64; N]) {
    const MAX_DEPTH: usize = 6;
    const MAX_ENTRIES: usize = 2_000_000;
    let mut total = 0u64;
    let mut each = [0u64; N];
    let mut seen = 0usize;
    // (directory, its depth below the walk's root or below its child, the child it lies in)
    let mut stack: Vec<(std::path::PathBuf, usize, Option<usize>)> = vec![(path.to_path_buf(), 0, None)];
    while let Some((dir, depth, child)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            seen += 1;
            if seen > MAX_ENTRIES {
                return (total, each);
            }
            // The entry's type comes with the listing; only files need their metadata.
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_file() {
                let Ok(meta) = entry.metadata() else { continue };
                total = total.saturating_add(meta.len());
                if let Some(c) = child {
                    each[c] = each[c].saturating_add(meta.len());
                }
            } else if kind.is_dir() {
                let top = (child.is_none() && depth == 0)
                    .then(|| children.iter().position(|c| entry.file_name() == std::ffi::OsStr::new(c)))
                    .flatten();
                match (child, top) {
                    (None, Some(c)) => stack.push((entry.path(), 0, Some(c))),
                    _ if depth < MAX_DEPTH => stack.push((entry.path(), depth + 1, child)),
                    _ => {}
                }
            }
        }
    }
    (total, each)
}

fn file_bytes(path: &Path) -> i64 {
    std::fs::symlink_metadata(path).ok().filter(|m| m.is_file()).map_or(0, |m| m.len() as i64)
}

fn clamp(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn kept(days: Option<i64>) -> String {
    match days {
        Some(1) => "kept for 1 day".to_owned(),
        Some(d) => format!("kept for {d} days"),
        None => "kept forever".to_owned(),
    }
}

/// 100000 → "100,000", as the GUI writes its own numbers.
fn count_text(n: i64) -> String {
    let digits = n.to_string();
    let groups: Vec<_> = digits.as_bytes().rchunks(3).rev().map(String::from_utf8_lossy).collect();
    groups.join(",")
}

fn size_text(bytes: i64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64 / 1024.0;
    let mut unit = 0;
    while v >= 1024.0 && unit + 1 < UNITS.len() {
        v /= 1024.0;
        unit += 1;
    }
    if (v - v.round()).abs() < 0.05 {
        format!("{} {}", v.round(), UNITS[unit])
    } else {
        format!("{v:.1} {}", UNITS[unit])
    }
}

/// The report. `data_dir` is the data directory the database lives in.
pub async fn report(db: &SqlitePool, data_dir: &Path) -> Result<Storage, sqlx::Error> {
    // Walking the directories blocks, so it runs off the async threads.
    let dirs = {
        let data_dir = data_dir.to_path_buf();
        tokio::task::spawn_blocking(move || {
            let (all, [pictures, covers, backups, migration, offline]) = dir_bytes_by_child(
                &data_dir,
                &["search-images", "library-images", crate::backup::DIR, crate::db::snapshot::DIR, "offline"],
            );
            (clamp(pictures), clamp(covers), clamp(backups), clamp(migration), clamp(offline), clamp(all))
        })
        .await
        .map_err(|e| sqlx::Error::Protocol(e.to_string()))?
    };
    let (pictures_files, covers, backups, migration, offline_files, known) = dirs;
    let retention = Retention::load(db).await?;
    let schedule = crate::backup::State::load(db).await?.schedule;
    let cache_max_age = crate::db::indexers::cache_max_age(db).await?;
    let sizes = table_sizes(db).await?;
    let names: Vec<String> =
        sqlx::query_scalar("SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
            .fetch_all(db)
            .await?;

    let (pages, page_size, free_pages): (i64, i64, i64) = sqlx::query_as(
        "SELECT page_count, page_size, freelist_count FROM pragma_page_count(), pragma_page_size(), pragma_freelist_count()",
    )
    .fetch_one(db)
    .await?;
    let reusable_bytes = free_pages * page_size;

    let cache_counted: i64 =
        sqlx::query_scalar("SELECT COALESCE(SUM(bytes), 0) FROM cache_entry").fetch_one(db).await?;
    let (pictures_counted, pictures_sets): (i64, i64) = crate::db::search_images::usage(db).await?;

    // Tables no group lists end up in `OTHER`.
    let listed = listed();
    let unlisted: Vec<String> = names.iter().filter(|n| !listed.contains(n.as_str())).cloned().collect();

    let mut parts = Vec::new();
    for group in GROUPS.iter().map(|g| (g, None)).chain((!unlisted.is_empty()).then_some((&OTHER, Some(&unlisted)))) {
        let (g, extra) = group;
        let mut bytes: i64 = g.tables.iter().filter_map(|t| sizes.get(*t)).sum();
        if let Some(extra) = extra {
            bytes += extra.iter().filter_map(|t| sizes.get(t)).sum::<i64>();
        }
        let mut rows = None;
        if let Some(table) = g.main.filter(|t| names.iter().any(|n| n == t)) {
            // The name comes from the constants above and is quoted.
            let sql = format!("SELECT COUNT(*) FROM \"{}\"", table.replace('"', "\"\""));
            rows = Some(sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql)).fetch_one(db).await?);
        }
        parts.push(describe(g, bytes, rows, &retention, cache_max_age, cache_counted));
    }

    // The pictures' bytes live in files; their index is in the database.
    let picture_tables: i64 = PICTURE_TABLES.iter().filter_map(|t| sizes.get(*t)).sum();
    let pictures = Part {
        id: "search_pictures",
        label: "Release pictures",
        what: "Pictures found in the releases of the manual search, sealed on the data volume.",
        place: "files",
        bytes: pictures_files + picture_tables,
        rows: Some(pictures_sets),
        counted_bytes: Some(pictures_counted),
        limit_bytes: Some(crate::http::search_images::CACHE_CAP),
        limit_rows: Some(crate::db::search_images::MAX_SETS),
        limit: format!(
            "{} of pictures, and pictures of at most {} releases.",
            size_text(crate::http::search_images::CACHE_CAP),
            count_text(crate::db::search_images::MAX_SETS)
        ),
        when_full: "The pictures of the oldest releases are deleted until it fits; the release just stored is kept \
            even if it alone is over. Their pictures are fetched again the next time you ask for them."
            .to_owned(),
    };
    let at = parts.iter().position(|p| p.id == "kept_nzbs").map_or(parts.len(), |i| i + 1);
    parts.insert(at, pictures);

    let keep = match (schedule.keep_count, schedule.keep_days) {
        (Some(n), Some(d)) => format!("the newest {n} copies, and none older than {d} days"),
        (Some(n), None) => format!("the newest {n} copies"),
        (None, Some(d)) => format!("copies of the last {d} days"),
        (None, None) => "every copy".to_owned(),
    };
    parts.push(Part {
        id: "covers",
        label: "Library covers",
        what: "Posters and backdrops fetched from your *arr, one file per cover version.",
        place: "files",
        bytes: covers,
        rows: None,
        counted_bytes: None,
        limit_bytes: None,
        limit_rows: None,
        limit: "No limit of its own. Old versions of a cover are deleted when its title changes.".to_owned(),
        when_full: "A cover that cannot be saved is still shown, but fetched from the *arr again every time."
            .to_owned(),
    });
    let (offline_bytes, offline_entries) = crate::db::nzb_offline::usage(db).await?;
    parts.push(Part {
        id: "offline_copies",
        label: "Offline copies",
        what: "Library entries downloaded to this server, sealed, in PREDATARR_OFFLINE_DIR.",
        place: "files",
        bytes: offline_bytes,
        rows: Some(offline_entries),
        counted_bytes: None,
        limit_bytes: None,
        limit_rows: None,
        limit: "No limit of its own: you choose what is downloaded.".to_owned(),
        when_full: "A download stops while 2 GB of the disk are still free. Nothing is deleted by itself.".to_owned(),
    });
    parts.push(Part {
        id: "scheduled_copies",
        label: "Scheduled database copies",
        what: "Full copies of the database written on the schedule in Scheduled snapshots.",
        place: "files",
        bytes: backups,
        rows: None,
        counted_bytes: None,
        limit_bytes: None,
        limit_rows: None,
        limit: format!("Keeps {keep}, the newest always. Set in Scheduled snapshots."),
        when_full: "The newest copy is as large as the database; older ones leave out the NZBs kept from \
            manual searches, usually its largest part. When the disk has no room for the next copy it fails with “the disk is full”, you are notified, and the copies \
            already there stay."
            .to_owned(),
    });
    parts.push(Part {
        id: "update_copies",
        label: "Copies before updates",
        what: "A copy of the database written before an update changes its layout, for going back.",
        place: "files",
        bytes: migration,
        rows: None,
        counted_bytes: None,
        limit_bytes: None,
        limit_rows: None,
        limit: "Keeps the newest few (PREDATARR_MIGRATION_SNAPSHOTS, 2 unless set, 0 to 20).".to_owned(),
        when_full: "With no room for the copy the update does not start, and the database stays as it was.".to_owned(),
    });

    let wal = file_bytes(&data_dir.join(format!("{}-wal", crate::db::DB_FILE)));
    let database_bytes = clamp(pages as u64 * page_size as u64).saturating_add(wal);
    let files: i64 = parts.iter().filter(|p| p.place == "files").map(|p| p.bytes).sum();
    let total_bytes = known.max(database_bytes.saturating_add(files));
    // What the data directory holds besides the database and the parts above.
    let named = file_bytes(&data_dir.join(crate::db::DB_FILE))
        + wal
        + covers
        + backups
        + migration
        + pictures_files
        + offline_files;
    let other = (known - named).max(0);
    if other > 0 {
        parts.push(Part {
            id: "other_files",
            label: "Other files",
            what: "Certificates, the run journal, temporary files and the like.",
            place: "files",
            bytes: other,
            rows: None,
            counted_bytes: None,
            limit_bytes: None,
            limit_rows: None,
            limit: "No limit of its own.".to_owned(),
            when_full: "Small and rarely written; nothing is deleted.".to_owned(),
        });
    }

    let low = crate::sysmon::LOW_FREE_BYTES as i64;
    Ok(Storage {
        disk: crate::sysmon::disk(data_dir, database_bytes),
        database_bytes,
        reusable_bytes,
        total_bytes,
        when_disk_full: format!(
            "predatarr reports “disk low” as a problem, and notifies you, once free space is under {} or under \
             the database's own size. If the volume runs out, every write fails with an error: settings do not \
             save, syncs and hunts stop recording, new copies and covers fail. Reading keeps working and nothing \
             stored is lost. Free space (or enlarge the volume) and predatarr carries on by itself.",
            size_text(low)
        ),
        parts,
    })
}

fn describe(
    g: &Group,
    bytes: i64,
    rows: Option<i64>,
    r: &Retention,
    cache_max_age: Option<i64>,
    cache_counted: i64,
) -> Part {
    use crate::db::logs::KEEP_ROWS as LOG_ROWS;
    use crate::indexers::service::MAX_CACHE_BYTES;
    use crate::retention::{ARR_REQUEST_KEEP_ROWS, CLAIM_KEEP_ROWS, REQUEST_KEEP_ROWS};
    let mut p = Part {
        id: g.id,
        label: g.label,
        what: g.what,
        place: "database",
        bytes,
        rows,
        counted_bytes: None,
        limit_bytes: None,
        limit_rows: None,
        limit: "No limit of its own.".to_owned(),
        when_full: "Nothing is deleted. It only stops growing when the whole volume is full.".to_owned(),
    };
    match g.id {
        "indexer_cache" => {
            p.counted_bytes = Some(cache_counted);
            p.limit_bytes = Some(MAX_CACHE_BYTES);
            p.limit = match cache_max_age {
                Some(secs) => format!(
                    "{} of answers, and none older than {} min (Indexers → Cache).",
                    size_text(MAX_CACHE_BYTES),
                    secs / 60
                ),
                None => format!("{} of answers; each kind also expires on its own.", size_text(MAX_CACHE_BYTES)),
            };
            p.when_full = "The answers used least recently are deleted until it is back to 90 % of the limit. \
                What was dropped is asked from the indexers again, so those searches cost an indexer call and \
                are slower."
                .to_owned();
        }
        "kept_nzbs" => {
            p.limit = "No limit of its own. One NZB is at most 32 MB.".to_owned();
            p.when_full = "Nothing is deleted. With the volume full a new NZB is not kept and Play or Download \
                fetches it from the indexer again."
                .to_owned();
        }
        "nzb_library" => {
            p.limit_rows = Some(crate::db::nzb_library::MAX_ENTRIES);
            p.limit = format!(
                "{} saved NZBs and {} folders; one NZB is at most 32 MB.",
                count_text(crate::db::nzb_library::MAX_ENTRIES),
                count_text(crate::db::nzb_library::MAX_FOLDERS)
            );
            p.when_full = "Saving another NZB is refused (“The NZB library is full”) until you delete entries. \
                Everything saved keeps working."
                .to_owned();
        }
        "request_log" => {
            p.limit_rows = Some(REQUEST_KEEP_ROWS);
            p.limit = format!(
                "Requests to indexers: {}, at most {} of them. *arr requests: {}, at most {}. Daily and hourly counts: {}. Set in Data retention.",
                kept(r.request_log_days),
                count_text(REQUEST_KEEP_ROWS),
                kept(r.arr_request_days),
                count_text(ARR_REQUEST_KEEP_ROWS),
                kept(r.indexer_stats_days)
            );
            p.when_full = "The oldest requests are deleted, whatever their age, so the log never holds more than \
                the row limit. Only the log gets shorter; searching is not affected."
                .to_owned();
        }
        "statistics" => {
            p.limit = format!(
                "History and indexer statistics: {} and {}. Release filter counts: {}. Quality claims: {} days, at most {}.",
                kept(r.history_days),
                kept(r.indexer_stats_days),
                kept(r.filter_stats_days),
                365,
                count_text(CLAIM_KEEP_ROWS)
            );
            p.when_full = "The oldest days are deleted; the History page then shows a shorter past. Set in Data \
                retention."
                .to_owned();
        }
        "hunts" => {
            p.limit = format!(
                "Closed outcomes and finished grabs {}, finished hunts {}, finished download actions {}. Open ones are always kept. Set in Data retention.",
                kept(r.outcome_days),
                kept(r.hunt_days),
                kept(r.queue_action_days)
            );
            p.when_full = "Finished records older than that are deleted; open findings and running hunts are \
                never deleted."
                .to_owned();
        }
        "library" => {
            p.when_full = "Nothing is deleted by size. A title leaves it when it leaves your *arr, and the next \
                sync fills it again. With the volume full, syncing fails with an error and keeps the old state."
                .to_owned();
        }
        "logs" => {
            p.limit_rows = Some(LOG_ROWS);
            p.limit = format!(
                "Entries are {}, at most {} of them. Set in Data retention.",
                kept(r.log_days),
                count_text(LOG_ROWS)
            );
            p.when_full = "The oldest entries are deleted; recent warnings and errors stay.".to_owned();
        }
        "audit" => {
            p.limit = format!("Entries are {}. Set in Data retention.", kept(r.audit_days));
            p.when_full =
                "Nothing is deleted by size, only by age (never, unless you set days). It grows with every change \
                 made in predatarr."
                    .to_owned();
        }
        _ => {}
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_like_the_rest_of_the_app() {
        assert_eq!(size_text(512), "512 B");
        assert_eq!(size_text(1 << 30), "1 GB");
        assert_eq!(size_text(2 << 30), "2 GB");
        assert_eq!(size_text(1536), "1.5 KB");
    }

    #[test]
    fn counts_read_like_the_rest_of_the_app() {
        assert_eq!(count_text(0), "0");
        assert_eq!(count_text(999), "999");
        assert_eq!(count_text(3_000), "3,000");
        assert_eq!(count_text(100_000), "100,000");
        assert_eq!(count_text(1_234_567), "1,234,567");
    }

    #[test]
    fn every_text_is_a_sentence_with_its_numbers_grouped() {
        let days = Retention::default();
        for g in GROUPS {
            let p = describe(g, 1, Some(1), &days, None, 0);
            for text in [&p.limit, &p.when_full] {
                assert!(text.starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit()), "{}: {text}", p.id);
                assert!(text.ends_with('.'), "{}: {text}", p.id);
                let longest = text.split(|c: char| !c.is_ascii_digit()).map(str::len).max().unwrap_or(0);
                assert!(longest < 5, "{}: {text}", p.id);
            }
        }
    }

    #[test]
    fn no_table_is_listed_twice() {
        let mut seen = std::collections::HashSet::new();
        for g in GROUPS {
            for t in g.tables {
                assert!(seen.insert(*t), "{t} is in two groups");
            }
        }
    }

    #[test]
    fn one_walk_counts_the_whole_tree_and_each_named_child() {
        let root = std::env::temp_dir().join(format!("predatarr-storage-walk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |p: &str, n: usize| {
            let p = root.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, vec![0u8; n]).unwrap();
        };
        write("db.sqlite", 100);
        write("search-images/a/b", 10);
        write("search-images/c", 20);
        write("library-images/x", 5);
        write("other/search-images/y", 7);
        // A child's tree is walked as deep below the child as a walk of the child alone would go.
        write("library-images/1/2/3/4/5/6/deep", 3);
        write("library-images/1/2/3/4/5/6/7/8/too-deep", 1000);
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("db.sqlite"), root.join("search-images/link")).unwrap();
        let (all, [pictures, covers, missing]) =
            dir_bytes_by_child(&root, &["search-images", "library-images", "migration-snapshots"]);
        assert_eq!((pictures, covers, missing), (30, 8, 0));
        assert_eq!(all, 100 + 30 + 8 + 7);
        // Each child alone and the whole tree read the same as the one walk.
        assert_eq!(dir_bytes(&root.join("search-images")), pictures);
        assert_eq!(dir_bytes(&root.join("library-images")), covers);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn every_table_of_the_schema_is_in_a_group() {
        let db = crate::db::open_memory().await.unwrap();
        let names: Vec<String> =
            sqlx::query_scalar("SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
                .fetch_all(&db)
                .await
                .unwrap();
        let listed = listed();
        let missing: Vec<&String> = names.iter().filter(|n| !listed.contains(n.as_str())).collect();
        assert!(missing.is_empty(), "add these tables to a group in src/storage.rs: {missing:?}");
        // And no group names a table that is gone.
        let stale: Vec<&&str> = listed.iter().filter(|t| !names.iter().any(|n| n == **t)).collect();
        assert!(stale.is_empty(), "these tables no longer exist: {stale:?}");
    }
}
