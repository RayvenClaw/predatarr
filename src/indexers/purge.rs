//! Hunt-aware purge (docs/specs/indexer-proxy.md §7.5): before predatarr asks the *arr to search
//! for an item, forget the cached searches for that item, so the hunt asks the indexers.
//!
//! An interactive search, the automatic search commands and the *arr's RSS poll reach the proxy
//! as the same kind of request (probe, §12.5), so only predatarr knows a hunt is starting.

use serde_json::Value;
use sqlx::SqlitePool;

use crate::arr::ArrClient;
use crate::db::indexers as db;
use crate::indexers::params::BY_NAME;

const MAX_LOOKUPS: usize = 25;

/// `imdb:123`-style terms from an *arr movie or series resource.
fn terms_of(resource: &Value) -> Vec<String> {
    let mut t = Vec::new();
    if let Some(i) = resource.get("imdbId").and_then(Value::as_str) {
        let digits = i.trim_start_matches("tt");
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            t.push(format!("imdb:{digits}"));
        }
    }
    for (field, name) in [("tmdbId", "tmdb"), ("tvdbId", "tvdb"), ("tvMazeId", "tvmaze")] {
        if let Some(n) = resource.get(field).and_then(Value::as_i64).filter(|n| *n > 0) {
            t.push(format!("{name}:{n}"));
        }
    }
    t
}

/// Purge the cached searches for these movies and series on the indexers linked to `instance_id`.
/// Best effort: a failure is logged and never holds a search back. Returns the entries removed.
pub async fn purge_for_search(
    pool: &SqlitePool,
    client: &ArrClient,
    instance_id: i64,
    movie_ids: &[i64],
    series_ids: &[i64],
) -> u64 {
    match try_purge(pool, client, instance_id, movie_ids, series_ids).await {
        Ok(n) => n,
        Err(e) => {
            tracing::warn!(instance = instance_id, error = %e, "purging the indexer cache before a search failed");
            0
        }
    }
}

async fn try_purge(
    pool: &SqlitePool,
    client: &ArrClient,
    instance_id: i64,
    movie_ids: &[i64],
    series_ids: &[i64],
) -> Result<u64, String> {
    let enabled = db::get_sync(pool, instance_id).await.map_err(|e| e.to_string())?.is_none_or(|s| s.purge_before_hunt);
    if !enabled {
        return Ok(0);
    }
    let indexers: Vec<i64> = db::links_for_instance(pool, instance_id)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|l| l.enabled)
        .map(|l| l.indexer_id)
        .collect();
    if indexers.is_empty() {
        return Ok(0);
    }
    // The other apps search by name, in words of their own making: every cached search by a name goes.
    if client.kind.main().is_none() {
        return db::cache_purge_terms(pool, &indexers, &[BY_NAME.to_owned()]).await.map_err(|e| e.to_string());
    }
    let mut terms = Vec::new();
    for id in movie_ids.iter().take(MAX_LOOKUPS) {
        let r: Value = client.get(&format!("/api/v3/movie/{id}"), &[]).await.map_err(|e| e.to_string())?;
        terms.extend(terms_of(&r));
    }
    for id in series_ids.iter().take(MAX_LOOKUPS) {
        let r: Value = client.get(&format!("/api/v3/series/{id}"), &[]).await.map_err(|e| e.to_string())?;
        terms.extend(terms_of(&r));
    }
    terms.sort();
    terms.dedup();
    if terms.is_empty() {
        return Ok(0);
    }
    db::cache_purge_terms(pool, &indexers, &terms).await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn terms_come_from_the_ids_an_arr_resource_carries() {
        assert_eq!(terms_of(&json!({ "tmdbId": 603, "imdbId": "tt0133093" })), vec!["imdb:0133093", "tmdb:603"]);
        assert_eq!(
            terms_of(&json!({ "tvdbId": 81189, "imdbId": "tt0903747", "tmdbId": 0 })),
            vec!["imdb:0903747", "tvdb:81189"]
        );
        assert!(terms_of(&json!({ "imdbId": "tt", "title": "x" })).is_empty());
        assert!(terms_of(&json!({ "imdbId": "ttx1" })).is_empty());
    }
}
