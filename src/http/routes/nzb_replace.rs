//! "Find a replacement" for a saved NZB whose articles are gone (docs/specs/nzb-library.md,
//! Replacing an entry): a manual search for the entry's film or episode, the releases of it the
//! search found, and the swap of the sealed NZB for a checked one, keeping the entry's id, name,
//! folder, poster, place and watched mark.
//!
//! Nothing here names a release in a log or the audit: the search is a manual search (its request
//! log drops names), the logs carry the entry id and counts, the candidates go to the owner's GUI.

use std::collections::HashSet;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use super::nzb_add::{Source, fetch_nzb, usenet_source};
use super::nzb_library::{NzbEntry, entry_of};
use super::search::{SearchIn, SearchKind, SearchStarted, valid_search_id};
use super::valid_id;
use crate::db::auth::audit;
use crate::db::nzb_library as db;
use crate::http::auth::Principal;
use crate::http::search_store::Row;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::indexers::complete;
use crate::stream::source;
use crate::usenet::nzb;

/// Candidates listed at most.
const MAX_LISTED: usize = 20;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplacementsIn {
    /// The search started by `POST /nzb-library/{id}/replacement-search`.
    pub search: String,
}

/// A release of the entry's film or episode that the search found.
#[derive(Serialize, ToSchema)]
pub struct ReplacementCandidate {
    /// The row of the search.
    pub row: u32,
    pub title: String,
    pub indexer: String,
    pub size: u64,
    /// Unix seconds, when the indexer said.
    pub published: Option<i64>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplaceIn {
    pub search: String,
    /// The row of the search to take.
    pub row: u32,
}

fn gone_search() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "search_gone", "The search is gone. Search again.")
}

fn unclear() -> ApiError {
    ApiError::invalid("This entry's name does not say which film or episode it is. Rename it first.")
}

/// The entry's film or episode, from its name.
async fn wanted(st: &AppState, id: i64) -> Result<(String, crate::suggest::Read), ApiError> {
    let entry = db::get(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    let key = crate::suggest::item_key(&entry.name).ok_or_else(unclear)?;
    let read = crate::suggest::read(&entry.name).ok_or_else(unclear)?;
    Ok((key, read))
}

/// The text a replacement is searched by: the title, then the episode or the year.
pub(crate) fn query_of(read: &crate::suggest::Read) -> String {
    let mut q = read.title.clone();
    match (&read.episode, read.year) {
        (Some(e), _) => {
            q.push(' ');
            q.push_str(e);
        }
        (None, Some(y)) => q.push_str(&format!(" {y}")),
        (None, None) => {}
    }
    q.chars().take(256).collect()
}

/// Starts a manual search of every enabled indexer for the entry's film or episode.
#[utoipa::path(
    post, path = "/api/v1/nzb-library/{id}/replacement-search", tag = "nzb-library",
    params(("id" = i64, Path)),
    responses(
        (status = 202, body = SearchStarted),
        (status = 400, body = ErrorBody, description = "The entry's name says no film or episode"),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
)]
pub async fn replacement_search(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
) -> Result<(StatusCode, Json<SearchStarted>), ApiError> {
    let id = valid_id(id)?;
    let (_, read) = wanted(&st, id).await?;
    let req = SearchIn {
        q: query_of(&read),
        kind: SearchKind::Search,
        imdb_id: None,
        tvdb_id: None,
        tmdb_id: None,
        categories: Vec::new(),
        indexers: Vec::new(),
        season: None,
        ep: None,
        cache_only: false,
    };
    super::search::manual_search(State(st), p, ApiJson(req)).await
}

/// The releases of the entry's film or episode the search found, Usenet with a link, best first
/// (as for "Try another copy": newest first, the entry's own release left out when its name matches).
#[utoipa::path(
    post, path = "/api/v1/nzb-library/{id}/replacements", tag = "nzb-library",
    params(("id" = i64, Path)),
    request_body = ReplacementsIn,
    responses(
        (status = 200, body = [ReplacementCandidate]),
        (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ),
)]
pub async fn replacements(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<ReplacementsIn>,
) -> Result<Json<Vec<ReplacementCandidate>>, ApiError> {
    let id = valid_id(id)?;
    if !valid_search_id(&body.search) {
        return Err(ApiError::INVALID_REQUEST);
    }
    let (want, _) = wanted(&st, id).await?;
    let search = st.searches.get(&body.search).ok_or_else(gone_search)?;
    let rows = search.rows();
    let usenet = |ix: usize| search.metas.get(ix).is_some_and(|m| m.protocol == "usenet");
    let found = matching(&rows, usenet, &want, &HashSet::new(), &HashSet::new(), None);
    Ok(Json(
        found
            .into_iter()
            .filter_map(|i| {
                let r = rows.get(i as usize)?;
                Some(ReplacementCandidate {
                    row: i,
                    title: r.title.clone(),
                    indexer: search.metas.get(r.indexer)?.name.clone(),
                    size: r.size,
                    published: r.published,
                })
            })
            .take(MAX_LISTED)
            .collect(),
    ))
}

/// Swaps the entry's NZB for the one of a search row, once the providers are checked to have it.
/// The entry keeps its id, name, folder, poster, saved subtitles, place and watched mark; its
/// availability is checked afresh, what its last start left is dropped, and a copy on this server is
/// downloaded again from the new NZB.
#[utoipa::path(
    post, path = "/api/v1/nzb-library/{id}/replace", tag = "nzb-library",
    params(("id" = i64, Path)),
    request_body = ReplaceIn,
    responses(
        (status = 200, body = NzbEntry),
        (status = 400, body = ErrorBody, description = "The row is not a release of this entry's film or episode"),
        (status = 404, body = ErrorBody, description = "The entry, the search or the row is gone"),
        (status = 409, body = ErrorBody, description = "Incomplete on the providers, or saved as another entry"),
        (status = 502, body = ErrorBody, description = "The indexer did not deliver a usable NZB"),
    ),
)]
pub async fn replace_nzb(
    State(st): State<AppState>,
    p: Principal,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<ReplaceIn>,
) -> Result<Json<NzbEntry>, ApiError> {
    let id = valid_id(id)?;
    if !valid_search_id(&body.search) {
        return Err(ApiError::INVALID_REQUEST);
    }
    let (want, _) = wanted(&st, id).await?;
    let (indexer, token) = {
        let search = st.searches.get(&body.search).ok_or_else(gone_search)?;
        let rows = search.rows();
        let r = rows.get(body.row as usize).ok_or(ApiError::NOT_FOUND)?;
        if crate::suggest::item_key(&r.title).as_deref() != Some(want.as_str()) {
            return Err(ApiError::invalid("That release is not of this entry's film or episode."));
        }
        let meta = search.metas.get(r.indexer).ok_or(ApiError::NOT_FOUND)?;
        (meta.id, token_of(r).ok_or(ApiError::NOT_FOUND)?.to_owned())
    };
    let source_of = usenet_source(&st, indexer, &token).await?.ok_or(ApiError::NOT_FOUND)?;
    let (ix, url, title) = source_of.clone();
    let got = fetch_nzb(&st, ix, url, title).await.map_err(|_| {
        ApiError::new(StatusCode::BAD_GATEWAY, "nzb_unreachable", "The indexer did not deliver a usable NZB.")
    })?;
    if !whole(&st, &source_of, &got.nzb).await {
        tracing::info!(entry = id, "a replacement for a saved NZB is incomplete too");
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "incomplete",
            "Your providers miss part of this release too. Pick another one.",
        ));
    }
    let src = got.source;
    let (key, sealing) = (Arc::clone(&st.key), Arc::clone(&src));
    let body_enc = tokio::task::spawn_blocking(move || source::seal_body(&key, &sealing.digest, &sealing.bytes))
        .await?
        .ok_or(ApiError::INTERNAL)?;
    let password_enc = src.title_password.as_ref().map(|pw| source::seal_password(&st.key, &src.digest, pw));
    let new = db::NewBody {
        indexer: src.indexer.as_deref(),
        digest: &src.digest,
        files: i64::try_from(src.files).unwrap_or(i64::MAX),
        posted_bytes: i64::try_from(src.posted_bytes).unwrap_or(i64::MAX),
        nzb_bytes: i64::try_from(src.bytes.len()).unwrap_or(i64::MAX),
        password_enc: password_enc.as_deref(),
        body_enc: &body_enc,
        posted_at: nzb::oldest_post_date(&src.bytes, crate::now()),
    };
    match db::replace_body(&st.db, id, &new, crate::now()).await? {
        db::Replaced::Done { old_copy: None } => {}
        db::Replaced::Done { old_copy: Some(old) } => {
            super::nzb_offline::delete_files(&st, &old).await?;
            st.offline_wake.notify_one();
        }
        db::Replaced::NotFound => return Err(ApiError::NOT_FOUND),
        db::Replaced::SavedElsewhere => {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "already_saved",
                "That NZB is already saved as another entry of the library.",
            ));
        }
    }
    audit(&st.db, crate::now(), &p.actor(), "nzb_library.replace", Some(&id.to_string()), json!({})).await?;
    tracing::info!(entry = id, "a saved NZB was replaced");
    Ok(Json(entry_of(&st, id).await?))
}

/// The release token at the end of a row's download path.
fn token_of(r: &Row) -> Option<&str> {
    r.download.as_deref()?.rsplit('/').next().filter(|t| !t.is_empty())
}

/// The rows that are a release of the film or episode `want` (`suggest::item_key`), Usenet with a
/// link, not in `skipped` and not a copy of one in `skipped_same`: the resolution `prefer` first,
/// then the newest.
fn matching(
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

/// Whether the providers have the release's articles, as far as a sample tells. A release that
/// cannot be checked counts as whole: the stream then finds out.
async fn whole(st: &AppState, source: &Source, nzb: &crate::usenet::nzb::Nzb) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replacement_is_searched_by_title_and_episode_or_year() {
        let q = |name: &str| crate::suggest::read(name).map(|r| query_of(&r));
        assert_eq!(q("The.Show.2019.S01E02.German.1080p.WEB").as_deref(), Some("The Show S01E02"));
        assert_eq!(q("Some.Movie.2020.1080p.BluRay").as_deref(), Some("Some Movie 2020"));
    }
}
