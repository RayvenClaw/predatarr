//! `GET /library/storage`: what fills the disks, by title, quality, target and instance
//! (docs/specs/storage.md).

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};

use axum::Json;
use axum::extract::{Query, State};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::valid_id;
use crate::db::library as lib;
use crate::db::media as db;
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState, ErrorBody};
use crate::media::storage::{self, Sum, Title};

const PAGE: usize = 50;
const PAGE_MAX: usize = 200;
const Q_MAX: usize = 200;

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct StorageQuery {
    /// Only this instance; default all.
    pub instance: Option<i64>,
    /// `movie` or `series`.
    pub media: Option<String>,
    /// Only files of this quality, as `qualities` names it.
    pub quality: Option<String>,
    /// Only titles this target judges; `0` for titles without one.
    pub target: Option<i64>,
    /// Only titles that contain this text (at most 200 characters).
    pub q: Option<String>,
    /// `size` (default), `rate` (most per hour of video) or `extra` (furthest above the usual size).
    pub sort: Option<String>,
    /// Titles to skip, from `next_offset`.
    pub offset: Option<usize>,
    /// Titles per page: 1–200, default 50.
    pub limit: Option<usize>,
}

/// Files added up under one name.
#[derive(Serialize, ToSchema)]
pub struct StorageGroup {
    /// The instance or target; `0` for "no target", absent for a quality.
    pub id: Option<i64>,
    pub name: String,
    pub files: i64,
    pub bytes: i64,
    /// Bytes per hour of video, over the files whose length is known.
    pub bytes_per_hour: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct StorageTitle {
    /// The title's page in the library.
    pub id: i64,
    pub instance_id: i64,
    pub instance_name: String,
    /// `movie` or `series`.
    pub media: String,
    pub title: String,
    pub year: Option<i64>,
    /// The qualities of its files, the largest share first.
    pub qualities: Vec<String>,
    pub files: i64,
    pub bytes: i64,
    pub bytes_per_hour: Option<i64>,
    /// How many times the usual size of files of the same kind, quality and length it is. Absent when
    /// the length is unknown or fewer than five such files exist.
    pub times_usual: Option<f64>,
    /// Bytes above that usual size, 0 when at or below it.
    pub extra_bytes: i64,
}

#[derive(Serialize, ToSchema)]
pub struct StorageOut {
    pub files: i64,
    pub bytes: i64,
    pub bytes_per_hour: Option<i64>,
    /// Titles that match, in all.
    pub total: usize,
    /// Each list leaves its own filter out, so it always shows every choice; largest first.
    pub instances: Vec<StorageGroup>,
    pub qualities: Vec<StorageGroup>,
    pub targets: Vec<StorageGroup>,
    pub titles: Vec<StorageTitle>,
    pub next_offset: Option<usize>,
}

fn groups<K: Ord>(sums: BTreeMap<K, Sum>, name: impl Fn(&K) -> (Option<i64>, String)) -> Vec<StorageGroup> {
    let mut v: Vec<StorageGroup> = sums
        .iter()
        .map(|(k, s)| {
            let (id, name) = name(k);
            StorageGroup { id, name, files: s.files, bytes: s.bytes, bytes_per_hour: s.rate() }
        })
        .collect();
    v.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    v
}

/// What fills the disks: the matching files by instance, quality and target, and the titles that take
/// the most.
#[utoipa::path(
    get, path = "/api/v1/library/storage", tag = "library", params(StorageQuery),
    responses((status = 200, body = StorageOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn library_storage(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<StorageQuery>,
) -> Result<Json<StorageOut>, ApiError> {
    let limit = q.limit.unwrap_or(PAGE);
    if !(1..=PAGE_MAX).contains(&limit) {
        return Err(ApiError::invalid("limit must be 1–200."));
    }
    let media = match q.media.as_deref() {
        None | Some("") => None,
        Some(m @ ("movie" | "series")) => Some(m),
        Some(_) => return Err(ApiError::invalid("media must be movie or series.")),
    };
    let sort = q.sort.as_deref().unwrap_or("size");
    if !["size", "rate", "extra"].contains(&sort) {
        return Err(ApiError::invalid("sort must be size, rate or extra."));
    }
    if q.quality.as_ref().is_some_and(|v| v.chars().count() > 128) {
        return Err(ApiError::invalid("quality must be at most 128 characters."));
    }
    if q.target.is_some_and(|t| t < 0) {
        return Err(ApiError::invalid("Ids must be positive."));
    }
    let text = q.q.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(str::to_lowercase);
    if text.as_ref().is_some_and(|t| t.chars().count() > Q_MAX) {
        return Err(ApiError::invalid("q must be at most 200 characters."));
    }
    let instances: HashMap<i64, String> =
        lib::list_instances(&st.db).await?.into_iter().map(|i| (i.id, i.name)).collect();
    if let Some(id) = q.instance
        && !instances.contains_key(&valid_id(id)?)
    {
        return Err(ApiError::NOT_FOUND);
    }
    let targets: HashMap<i64, String> = lib::list_targets(&st.db).await?.into_iter().map(|t| (t.id, t.name)).collect();
    let all = st
        .counts
        .storage(async {
            let (titles, files) = db::storage_rows(&st.db).await?;
            // A few ten thousand files: off the async workers, like the other whole-library passes.
            tokio::task::spawn_blocking(move || storage::add_up(titles, &files)).await.map_err(ApiError::internal)
        })
        .await?;

    let mut whole = Sum::default();
    let (mut by_instance, mut by_quality, mut by_target) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
    let mut found: Vec<(&Title, Sum)> = Vec::new();
    for t in all.iter() {
        if media.is_some_and(|m| m != t.row.kind)
            || text.as_ref().is_some_and(|x| !t.row.title.to_lowercase().contains(x))
        {
            continue;
        }
        let target = t.row.target_id.filter(|id| targets.contains_key(id)).unwrap_or(0);
        let in_instance = q.instance.is_none_or(|i| i == t.row.instance_id);
        let in_target = q.target.is_none_or(|x| x == target);
        let mut sum = Sum::default();
        for (quality, s) in &t.qualities {
            if in_instance && in_target {
                by_quality.entry(quality.clone()).or_insert_with(Sum::default).add(s);
            }
            if q.quality.as_ref().is_none_or(|x| x == quality) {
                sum.add(s);
            }
        }
        if sum.files == 0 {
            continue;
        }
        if in_target {
            by_instance.entry(t.row.instance_id).or_insert_with(Sum::default).add(&sum);
        }
        if in_instance {
            by_target.entry(target).or_insert_with(Sum::default).add(&sum);
        }
        if in_instance && in_target {
            whole.add(&sum);
            found.push((t, sum));
        }
    }
    let by_name = |t: &Title| (t.row.sort_title.clone(), t.row.id);
    found.sort_by_cached_key(|(t, s)| {
        let key = match sort {
            "rate" => s.rate().unwrap_or(0),
            "extra" => s.extra(),
            _ => s.bytes,
        };
        (Reverse(key), Reverse(s.bytes), by_name(t))
    });
    let total = found.len();
    let offset = q.offset.unwrap_or(0).min(total);
    let titles = found
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|(t, s)| {
            let mut qualities: Vec<(&String, i64)> = t
                .qualities
                .iter()
                .filter(|(name, _)| q.quality.as_ref().is_none_or(|x| x == *name))
                .map(|(name, s)| (name, s.bytes))
                .collect();
            qualities.sort_by_key(|(_, bytes)| Reverse(*bytes));
            StorageTitle {
                id: t.row.id,
                instance_id: t.row.instance_id,
                instance_name: instances.get(&t.row.instance_id).cloned().unwrap_or_default(),
                media: t.row.kind.clone(),
                title: t.row.title.clone(),
                year: t.row.year,
                qualities: qualities.into_iter().map(|(name, _)| name.clone()).collect(),
                files: s.files,
                bytes: s.bytes,
                bytes_per_hour: s.rate(),
                times_usual: s.times_usual(),
                extra_bytes: s.extra(),
            }
        })
        .collect();
    Ok(Json(StorageOut {
        files: whole.files,
        bytes: whole.bytes,
        bytes_per_hour: whole.rate(),
        total,
        instances: groups(by_instance, |id| (Some(*id), instances.get(id).cloned().unwrap_or_default())),
        qualities: groups(by_quality, |name| (None, name.clone())),
        targets: groups(by_target, |id| {
            (Some(*id), targets.get(id).cloned().unwrap_or_else(|| "No target".to_owned()))
        }),
        titles,
        next_offset: (total - offset > limit).then_some(offset + limit),
    }))
}
