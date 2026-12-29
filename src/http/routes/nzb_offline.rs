//! Offline copies of library entries (docs/specs/nzb-library.md): asked for and removed here,
//! downloaded one entry at a time by a background worker. No log line names a release or a file.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use futures_util::stream::{self, StreamExt};
use serde_json::json;

use super::nzb_library::{NzbEntry, entry_of, open};
use super::valid_id;
use crate::db::auth::audit;
use crate::db::nzb_library as library;
use crate::db::nzb_offline::{self as db, Progress};
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState, ErrorBody};
use crate::offline::Store;
use crate::usenet::dialer::TlsDialer;
use crate::usenet::fetch::{FetchError, Fetcher};
use crate::usenet::nzb;

/// Articles fetched at once.
const AT_ONCE: usize = 8;
/// Waits before an article no provider could be asked for is given up on, and the download with it.
const RETRIES: [Duration; 3] = [Duration::from_secs(5), Duration::from_secs(30), Duration::from_secs(120)];
/// How often a running download stores where it stands, and looks whether it was removed.
const REPORT_EVERY: Duration = Duration::from_secs(1);

/// Downloads an entry to this server, or retries one that failed or lacks articles.
#[utoipa::path(
    put, path = "/api/v1/nzb-library/{id}/offline", tag = "nzb-library",
    params(("id" = i64, Path)),
    responses((status = 200, body = NzbEntry), (status = 404, body = ErrorBody)),
)]
pub async fn keep_offline(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
) -> Result<Json<NzbEntry>, ApiError> {
    let id = valid_id(id)?;
    library::digest(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    if db::queue(&st.db, id, crate::now()).await? {
        audit(&st.db, crate::now(), &p.actor(), "nzb_library.offline", Some(&id.to_string()), json!({})).await?;
        st.offline_wake.notify_one();
    }
    Ok(Json(entry_of(&st, id).await?))
}

/// Removes an entry's copy from this server, stopping its download. The entry stays.
#[utoipa::path(
    delete, path = "/api/v1/nzb-library/{id}/offline", tag = "nzb-library",
    params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn remove_offline(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let id = valid_id(id)?;
    let digest = library::digest(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    if !db::remove(&st.db, id).await? {
        return Err(ApiError::NOT_FOUND);
    }
    delete_files(&st, &digest).await?;
    audit(&st.db, crate::now(), &p.actor(), "nzb_library.offline_remove", Some(&id.to_string()), json!({})).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Deletes the files of the entry whose NZB has `digest`, and ends the streams that read them.
pub(super) async fn delete_files(st: &AppState, digest: &[u8]) -> Result<(), ApiError> {
    st.streams.sessions().stop_release(&super::nzb_library::stream_key(digest));
    let (store, entry) = (Arc::clone(&st.offline), st.offline.entry_name(digest));
    tokio::task::spawn_blocking(move || store.remove(&entry)).await?;
    Ok(())
}

/// Matches the disk with the database after a start: copies of entries that are gone are deleted,
/// and a finished copy whose files are gone says so. With an empty library nothing is deleted, so
/// a new database does not empty a directory it knows nothing about.
async fn reconcile(st: &AppState) -> Result<(), sqlx::Error> {
    let store = Arc::clone(&st.offline);
    let Ok(found) = tokio::task::spawn_blocking(move || store.scan()).await else { return Ok(()) };
    let entries = db::digests(&st.db).await?;
    let mut known = HashSet::new();
    for (id, digest, state) in &entries {
        let name = st.offline.entry_name(digest);
        if state.as_deref() == Some("done") && !found.contains(&name) {
            db::lost(&st.db, *id).await?;
        }
        known.insert(name);
    }
    if !entries.is_empty() {
        for orphan in found.difference(&known) {
            st.offline.remove(orphan);
        }
    }
    Ok(())
}

/// Reconciles once, then downloads what is queued, one entry at a time.
pub fn spawn_worker(st: AppState) {
    tokio::spawn(async move {
        if let Err(e) = reconcile(&st).await {
            tracing::warn!(error = %e, "checking the offline copies failed");
        }
        loop {
            match db::next(&st.db).await {
                Ok(Some(id)) => {
                    if let Err(e) = download(&st, id).await {
                        tracing::warn!(entry = id, error = %e, "downloading an offline copy failed");
                        tokio::time::sleep(RETRIES[1]).await;
                    }
                }
                Ok(None) => st.offline_wake.notified().await,
                Err(e) => {
                    tracing::warn!(error = %e, "reading the offline queue failed");
                    tokio::time::sleep(RETRIES[1]).await;
                }
            }
        }
    });
}

enum Got {
    Stored(u64),
    Missing,
    Unavailable,
    WriteFailed(std::io::Error),
}

/// One article from a provider into the entry's directory.
async fn one(fetcher: Arc<Fetcher<TlsDialer>>, store: Arc<Store>, entry: Arc<str>, id: String) -> Got {
    let mut retries = RETRIES.iter();
    let article = loop {
        match fetcher.download(&id).await {
            Ok(a) => break a,
            Err(FetchError::Missing) => return Got::Missing,
            Err(FetchError::Unavailable) => match retries.next() {
                Some(wait) => tokio::time::sleep(*wait).await,
                None => return Got::Unavailable,
            },
        }
    };
    match tokio::task::spawn_blocking(move || store.write(&entry, &id, &article)).await {
        Ok(Ok(bytes)) => Got::Stored(bytes),
        Ok(Err(e)) => Got::WriteFailed(e),
        Err(e) => Got::WriteFailed(std::io::Error::other(e)),
    }
}

/// Downloads what entry `id` still lacks. What goes wrong with the entry is stored on its row; an
/// error is the database's.
async fn download(st: &AppState, id: i64) -> Result<(), sqlx::Error> {
    let mut progress = Progress::default();
    let Some(row) = library::sealed(&st.db, id).await? else { return Ok(()) };
    let digest = row.digest.clone();
    let entry: Arc<str> = st.offline.entry_name(&digest).into();
    // `false`, and nothing left on disk, once the copy was removed or the entry got another NZB.
    let report = async |state: &str, progress: Progress, error: Option<&str>| {
        let wanted = db::update(&st.db, id, &digest, state, progress, error).await?;
        if !wanted {
            st.offline.remove(&entry);
        }
        Ok::<bool, sqlx::Error>(wanted)
    };
    let fail = async |progress: Progress, code: &str| {
        if report("failed", progress, Some(code)).await? {
            tracing::warn!(entry = id, error = code, "an offline copy could not be finished");
        }
        Ok(())
    };
    let Some((bytes, _)) = open(st, id, row).await else { return fail(progress, "unreadable").await };
    let Ok(Ok(parsed)) = tokio::task::spawn_blocking(move || nzb::parse(&bytes)).await else {
        return fail(progress, "unreadable").await;
    };
    if let Err(e) = st.offline.create(&entry) {
        tracing::warn!(error = %e, "the offline directory cannot be written");
        return fail(progress, "write_failed").await;
    }
    let ids = parsed.article_ids();
    progress.total = count(ids.len());
    let mut pending = Vec::new();
    for article in ids {
        match st.offline.stored(&entry, &article) {
            Some(size) => progress.stored(size),
            None => pending.push(article),
        }
    }
    if !report("downloading", progress, None).await? {
        return Ok(());
    }
    // What is left, by the NZB's own sizes.
    let posted = parsed.files.iter().fold(0u64, |a, f| a.saturating_add(f.encoded_bytes()));
    let left = posted / u64::try_from(progress.total.max(1)).unwrap_or(1) * pending.len() as u64;
    if !st.offline.has_room(left) {
        return fail(progress, "disk_full").await;
    }
    let Ok(fetcher) = super::usenet::download_fetcher(st).await else { return fail(progress, "no_provider").await };
    let mut results = stream::iter(pending)
        .map(|article| one(Arc::clone(&fetcher), Arc::clone(&st.offline), Arc::clone(&entry), article))
        .buffer_unordered(AT_ONCE);
    let mut reported = Instant::now();
    while let Some(got) = results.next().await {
        match got {
            Got::Stored(size) => progress.stored(size),
            Got::Missing => {
                progress.done += 1;
                progress.missing += 1;
            }
            Got::Unavailable => return fail(progress, "providers_unavailable").await,
            Got::WriteFailed(e) => {
                // Removed while this article was on its way: nothing went wrong.
                if report("downloading", progress, None).await? {
                    tracing::warn!(error = %e, "writing an offline copy failed");
                    return fail(progress, "write_failed").await;
                }
                return Ok(());
            }
        }
        if reported.elapsed() >= REPORT_EVERY {
            reported = Instant::now();
            if !report("downloading", progress, None).await? {
                return Ok(());
            }
            if !st.offline.has_room(0) {
                return fail(progress, "disk_full").await;
            }
            // Other providers or another proxy since: it goes on over connections made for them.
            if !st.streams.in_use(&fetcher).await {
                return Ok(());
            }
        }
    }
    report("done", progress, None).await?;
    Ok(())
}

fn count(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}
