//! "Try another copy" (docs/specs/streaming.md §42): a release that cannot be streamed is swapped
//! for another release of the same film or episode from the search it came from. Candidates are
//! checked with the grab completeness check (indexer-proxy spec §5.8) before one is started.
//!
//! Nothing here names a release: logs carry counts only, the request log goes through the usual
//! manual-grab path (which drops names), and the answer goes only to the user who asked.

use std::collections::HashSet;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::search::valid_search_id;
use super::stream::{Source, begin, fetch_nzb, info_of, session_key, session_of, usenet_source};
use crate::http::auth::Principal;
use crate::http::search_store::Row;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::indexers::complete;
use crate::stream::session::StreamInfo;

/// Rows of a search that may be named as tried.
const MAX_TRIED: usize = 64;
/// Candidates fetched and checked at most for one press of the button.
const MAX_CANDIDATES: usize = 3;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AnotherIn {
    /// The search the stream was started from (`POST /search`).
    pub search: String,
    /// The row of that search that is playing or failed.
    pub row: u32,
    /// Rows already tried for this film or episode; their copies are skipped too.
    #[serde(default)]
    pub tried: Vec<u32>,
}

#[derive(Serialize, ToSchema)]
pub struct AnotherOut {
    /// The new stream; the old one is stopped.
    pub stream: StreamInfo,
    /// The row of the search it plays.
    pub row: u32,
}

/// What a candidate needs once the search's rows are let go.
struct Candidate {
    row: u32,
    indexer: i64,
    token: String,
}

/// The release token at the end of a row's download path.
pub(super) fn token_of(r: &Row) -> Option<&str> {
    r.download.as_deref()?.rsplit('/').next().filter(|t| !t.is_empty())
}

/// The rows of `rows` that are another release of what row `at` is, best first: Usenet, with a
/// link, the same film or episode by name (`suggest::item_key`), not tried, not a copy of one tried.
/// The same resolution comes first, then the newest. `None` when row `at` names no film or episode.
pub(crate) fn candidates(rows: &[Row], usenet: impl Fn(usize) -> bool, at: u32, tried: &[u32]) -> Option<Vec<u32>> {
    let failed = rows.get(at as usize)?;
    let want = crate::suggest::item_key(&failed.title)?;
    let skipped: HashSet<u32> = tried.iter().copied().chain([at]).collect();
    let same_as_tried: HashSet<u64> = skipped.iter().filter_map(|&i| rows.get(i as usize)).map(|r| r.same).collect();
    Some(matching(rows, usenet, &want, &skipped, &same_as_tried, failed.parsed.resolution))
}

/// The rows that are a release of the film or episode `want` (`suggest::item_key`), Usenet with a
/// link, not in `skipped` and not a copy of one in `skipped_same`: the resolution `prefer` first,
/// then the newest.
pub(super) fn matching(
    rows: &[Row],
    usenet: impl Fn(usize) -> bool,
    want: &str,
    skipped: &HashSet<u32>,
    same_as_tried: &HashSet<u64>,
    prefer: Option<u32>,
) -> Vec<u32> {
    let mut found: Vec<u32> = rows
        .iter()
        .enumerate()
        .filter(|(i, r)| {
            let i = *i as u32;
            !skipped.contains(&i)
                && !same_as_tried.contains(&r.same)
                && usenet(r.indexer)
                && token_of(r).is_some()
                && crate::suggest::item_key(&r.title).as_deref() == Some(want)
        })
        .map(|(i, _)| i as u32)
        .collect();
    found.sort_by_key(|&i| {
        let r = &rows[i as usize];
        (prefer.is_some() && r.parsed.resolution != prefer, std::cmp::Reverse(r.published.unwrap_or(0)), i)
    });
    found
}

fn none_left() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "no_other_copy",
        "No other copy of this film or episode in the search could be streamed.",
    )
}

/// Whether the providers have the release's articles, as far as a sample tells. A release that
/// cannot be checked counts as whole: the stream then finds out.
pub(super) async fn whole(st: &AppState, source: &Source, nzb: &crate::usenet::nzb::Nzb) -> bool {
    let key = super::torznab::file_key(source.0.id, &source.1);
    let now = crate::now();
    if let Some(v) = st.indexers.verdicts.get(&key, now) {
        return v != complete::Verdict::Incomplete;
    }
    let Some(providers) = super::usenet::provider_configs(st).await else { return true };
    let Ok(fetcher) = st.streams.fetcher(&providers).await else { return true };
    let o = complete::check(&fetcher, &complete::plan(nzb), complete::BUDGET).await;
    st.indexers.verdicts.put(key, o.verdict, now);
    tracing::debug!(
        indexer = source.0.id,
        verdict = o.verdict.as_str(),
        asked = o.asked,
        missing = o.missing,
        "another copy checked"
    );
    o.verdict != complete::Verdict::Incomplete
}

/// Swaps the stream for another release of the same film or episode from its search, checked for
/// completeness first. The old stream stops only once a new one starts.
#[utoipa::path(
    post, path = "/api/v1/stream/{id}/another", tag = "streaming",
    params(("id" = String, Path)),
    request_body = AnotherIn,
    responses(
        (status = 200, body = AnotherOut),
        (status = 400, body = ErrorBody, description = "The release's name says no film or episode"),
        (status = 404, body = ErrorBody, description = "The stream or the search is gone, or no other copy could be used"),
        (status = 429, body = ErrorBody, description = "The stream limit is reached"),
    ),
)]
pub async fn another_copy(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<AnotherIn>,
) -> Result<Json<AnotherOut>, ApiError> {
    if !valid_search_id(&body.search) || body.tried.len() > MAX_TRIED {
        return Err(ApiError::INVALID_REQUEST);
    }
    let old = session_of(&st, &p, &id).await?;
    let search = st.searches.get(&body.search).ok_or_else(|| {
        ApiError::new(StatusCode::NOT_FOUND, "search_gone", "The search is gone. Search again to find another copy.")
    })?;
    let picked: Vec<Candidate> = {
        let rows = search.rows();
        let usenet = |ix: usize| search.metas.get(ix).is_some_and(|m| m.protocol == "usenet");
        let Some(found) = candidates(&rows, usenet, body.row, &body.tried) else {
            return Err(ApiError::invalid("This release's name does not say which film or episode it is."));
        };
        found
            .into_iter()
            .filter_map(|i| {
                let r = rows.get(i as usize)?;
                let indexer = search.metas.get(r.indexer)?.id;
                Some(Candidate { row: i, indexer, token: token_of(r)?.to_owned() })
            })
            .take(MAX_CANDIDATES)
            .collect()
    };
    let (mut fetched, mut incomplete) = (0usize, 0usize);
    for c in picked {
        let Some(source) = usenet_source(&st, c.indexer, &c.token).await? else { continue };
        let (ix, url, title) = source.clone();
        let Ok(got) = fetch_nzb(st.clone(), ix, url, title).await else { continue };
        fetched += 1;
        if !whole(&st, &source, &got.nzb).await {
            incomplete += 1;
            continue;
        }
        let sessions = st.streams.current().await.ok_or(ApiError::NOT_FOUND)?;
        // One stream per user: the failed one makes room for the new one.
        sessions.remove(&old.id, &p.actor());
        let key = session_key(source.0.id, &source.1);
        let session = begin(&st, &p, source.0.id, &key, async move { Ok(got) }).await?;
        tracing::info!(fetched, incomplete, "a stream moved to another copy");
        return Ok(Json(AnotherOut { stream: info_of(&st, &session).await?, row: c.row }));
    }
    tracing::info!(fetched, incomplete, "no other copy could be streamed");
    Err(none_left())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::indexers::xml::Release;

    fn row(indexer: usize, title: &str, published: i64, link: bool) -> Row {
        let r = Release { title: title.into(), pub_date: None, size: 1_000, ..Release::default() };
        let mut row = crate::http::search_store::to_row(indexer, r, link.then(|| format!("/x/{indexer}/tok")));
        row.published = Some(published);
        row
    }

    #[test]
    fn another_copy_is_the_same_episode_from_another_release() {
        let rows = vec![
            row(0, "The.Show.S01E02.1080p.WEB-A", 10, true),
            row(1, "The Show S01E02 1080p WEB A", 10, true), // a copy of row 0
            row(0, "The.Show.S01E02.720p.HDTV-B", 30, true),
            row(0, "The.Show.S01E02.1080p.BluRay-C", 20, true),
            row(0, "The.Show.S01E03.1080p.WEB-A", 40, true), // another episode
            row(2, "The.Show.S01E02.1080p.WEB-D", 50, true), // a torrent indexer
            row(0, "The.Show.S01E02.1080p.WEB-E", 60, false), // no link
        ];
        let usenet = |ix: usize| ix != 2;
        // The same resolution first (C), then the rest by age; A's copy on indexer 1 is skipped.
        assert_eq!(candidates(&rows, usenet, 0, &[]).unwrap(), vec![3, 2]);
        assert_eq!(candidates(&rows, usenet, 3, &[0]).unwrap(), vec![2]);
        assert_eq!(candidates(&rows, usenet, 2, &[0, 3]).unwrap(), Vec::<u32>::new());
        // A name that says no episode or film has nothing to match.
        let odd = vec![row(0, "Untitled.1080p.WEB", 1, true)];
        assert_eq!(candidates(&odd, usenet, 0, &[]), None);
        assert_eq!(candidates(&rows, usenet, 99, &[]), None);
    }
}
