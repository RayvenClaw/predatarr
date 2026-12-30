//! `/library`: every movie and series of every instance, with cached covers, files and episodes
//! (docs/specs/library-browser.md).

use std::collections::{BTreeMap, HashMap};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, ETAG};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::instances::arr_error;
use super::valid_id;
use crate::arr::ArrKind;
use crate::db::library as lib;
use crate::db::media::{self as db, Files, Filter, Sort, TitleRow};
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState, ErrorBody};
use crate::hunt::Hint;
use crate::hunt::sync::Meta;
use crate::media::images::ImageError;
use crate::media::{COVERS, FileDetail, RatingInfo, SeasonInfo};

const DEFAULT_LIMIT: i64 = 120;
const MAX_LIMIT: i64 = 500;
const MAX_OFFSET: i64 = 1_000_000;
const Q_MAX: usize = 200;
const STATUSES: &[&str] = &["tba", "announced", "inCinemas", "released", "deleted", "continuing", "ended", "upcoming"];

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct LibraryQuery {
    pub instance: Option<i64>,
    /// `movie` or `series`.
    pub media: Option<String>,
    /// Title search (alternate and local titles too), at most 200 characters.
    pub q: Option<String>,
    pub monitored: Option<bool>,
    /// Comma-separated: tba, announced, inCinemas, released, deleted, continuing, ended, upcoming.
    pub status: Option<String>,
    /// One genre, as the facets list it.
    pub genre: Option<String>,
    /// `complete`, `missing` (monitored, a wanted file is not on disk) or `none` (no file at all).
    pub files: Option<String>,
    /// A quality profile id (with `instance`).
    pub profile: Option<i64>,
    /// `title` (default), `added`, `year`, `released`, `size`, `rating`; `-` before one reverses it.
    /// `match` puts titles that start with `q` first and has no reverse.
    pub sort: Option<String>,
    pub offset: Option<i64>,
    /// 1–500, default 120.
    pub limit: Option<i64>,
}

impl LibraryQuery {
    fn filter(&self) -> Result<Filter, ApiError> {
        let kind = match self.media.as_deref() {
            None | Some("") => None,
            Some("movie") => Some("movie"),
            Some("series") => Some("series"),
            Some(_) => return Err(ApiError::invalid("media must be movie or series.")),
        };
        let q = self.q.as_deref().map(str::trim).filter(|q| !q.is_empty());
        if q.is_some_and(|q| q.chars().count() > Q_MAX || q.chars().any(char::is_control)) {
            return Err(ApiError::invalid("q must be at most 200 characters without control characters."));
        }
        let genre = self.genre.as_deref().map(str::trim).filter(|g| !g.is_empty());
        if genre.is_some_and(|g| g.chars().count() > 64 || g.contains(',')) {
            return Err(ApiError::invalid("genre must be at most 64 characters, without commas."));
        }
        let statuses = match self.status.as_deref().filter(|s| !s.is_empty()) {
            None => vec![],
            Some(raw) => raw
                .split(',')
                .take(16)
                .map(|s| STATUSES.iter().copied().find(|a| *a == s.trim()).ok_or(ApiError::invalid("Unknown status.")))
                .collect::<Result<_, _>>()?,
        };
        let files = match self.files.as_deref() {
            None | Some("") => None,
            Some("complete") => Some(Files::Complete),
            Some("missing") => Some(Files::Missing),
            Some("none") => Some(Files::None),
            Some(_) => return Err(ApiError::invalid("files must be complete, missing or none.")),
        };
        if self.instance.is_some_and(|i| i <= 0) || self.profile.is_some_and(|p| p <= 0) {
            return Err(ApiError::invalid("Ids must be positive."));
        }
        // Profile ids are numbered per *arr instance: without one, profile 1 mixes them all.
        if self.profile.is_some() && self.instance.is_none() {
            return Err(ApiError::invalid("profile needs instance."));
        }
        Ok(Filter {
            instance: self.instance,
            kind,
            q: q.map(str::to_owned),
            monitored: self.monitored,
            statuses,
            genre: genre.map(str::to_owned),
            files,
            profile: self.profile,
        })
    }

    fn sort(&self) -> Result<(Sort, bool), ApiError> {
        let raw = self.sort.as_deref().unwrap_or("title");
        let (desc, key) = match raw.strip_prefix('-') {
            Some(k) => (true, k),
            None => (false, raw),
        };
        let sort = match key {
            "title" => Sort::Title,
            "added" => Sort::Added,
            "year" => Sort::Year,
            "released" => Sort::Released,
            "size" => Sort::Size,
            "rating" => Sort::Rating,
            "match" if !desc => Sort::Match,
            _ => return Err(ApiError::invalid("Unknown sort.")),
        };
        Ok((sort, desc))
    }
}

/// One title of the grid.
#[derive(Serialize, ToSchema)]
pub struct LibraryEntry {
    pub id: i64,
    pub instance_id: i64,
    pub instance_name: String,
    /// `movie` or `series`.
    pub media: String,
    pub arr_id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub monitored: bool,
    pub status: Option<String>,
    pub genres: Vec<String>,
    pub quality_profile_id: Option<i64>,
    pub size_on_disk: i64,
    /// Files on disk.
    pub file_count: i64,
    /// Files the *arr wants: 1 for a monitored movie, a series' monitored episodes that aired.
    pub wanted_count: i64,
    pub rating: Option<f64>,
    pub released_at: Option<i64>,
    pub added_at: Option<i64>,
    /// Version of each cached cover (`poster`, `fanart`, `banner`, `clearlogo`) the title has; pass
    /// it as `v` to the image URL so the browser keeps it until it changes.
    pub images: BTreeMap<String, String>,
}

fn entry(row: &TitleRow) -> LibraryEntry {
    LibraryEntry {
        id: row.id,
        instance_id: row.instance_id,
        instance_name: row.instance_name.clone(),
        media: row.kind.clone(),
        arr_id: row.arr_id,
        title: row.title.clone(),
        year: row.year,
        monitored: row.monitored,
        status: row.status.clone(),
        genres: row.genres.split(',').filter(|g| !g.is_empty()).map(str::to_owned).collect(),
        quality_profile_id: row.quality_profile_id,
        size_on_disk: row.size_on_disk,
        file_count: row.file_count,
        wanted_count: row.wanted_count,
        rating: row.rating,
        released_at: row.released_at,
        added_at: row.added_at,
        images: row.images().into_iter().map(|c| (c.cover_type, c.version)).collect(),
    }
}

#[derive(Serialize, ToSchema)]
pub struct LibraryPage {
    pub items: Vec<LibraryEntry>,
    /// Titles that match the filter in all.
    pub total: i64,
    pub offset: i64,
}

#[utoipa::path(
    get, path = "/api/v1/library", tag = "library", params(LibraryQuery),
    responses((status = 200, body = LibraryPage), (status = 400, body = ErrorBody)),
)]
pub async fn list_library(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<LibraryQuery>,
) -> Result<Json<LibraryPage>, ApiError> {
    let filter = q.filter()?;
    let (sort, desc) = q.sort()?;
    let limit = q.limit.unwrap_or(DEFAULT_LIMIT);
    let offset = q.offset.unwrap_or(0);
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(ApiError::invalid("limit must be 1–500."));
    }
    if !(0..=MAX_OFFSET).contains(&offset) {
        return Err(ApiError::invalid("offset must be 0–1000000."));
    }
    let (rows, total) = db::list(&st.db, &filter, sort, desc, offset, limit).await?;
    Ok(Json(LibraryPage { items: rows.iter().map(entry).collect(), total, offset }))
}

#[derive(Serialize, ToSchema)]
pub struct FacetCount {
    pub value: String,
    pub count: i64,
}

#[derive(Serialize, ToSchema)]
pub struct InstanceFacet {
    pub id: i64,
    pub name: String,
    /// `radarr` or `sonarr`.
    pub kind: String,
    pub count: i64,
}

#[derive(Serialize, ToSchema)]
pub struct ProfileFacet {
    pub instance_id: i64,
    pub id: i64,
    pub name: String,
    pub count: i64,
}

/// What the grid's filters offer, counted over the whole library.
#[derive(Serialize, ToSchema)]
pub struct LibraryFacets {
    pub total: i64,
    pub movies: i64,
    pub series: i64,
    pub monitored: i64,
    /// Monitored titles missing a wanted file.
    pub missing: i64,
    pub instances: Vec<InstanceFacet>,
    pub statuses: Vec<FacetCount>,
    /// Most titles first.
    pub genres: Vec<FacetCount>,
    pub profiles: Vec<ProfileFacet>,
}

fn counted(map: HashMap<String, i64>) -> Vec<FacetCount> {
    let mut v: Vec<FacetCount> = map.into_iter().map(|(value, count)| FacetCount { value, count }).collect();
    v.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.value.cmp(&b.value)));
    v
}

#[utoipa::path(
    get, path = "/api/v1/library/facets", tag = "library",
    responses((status = 200, body = LibraryFacets)),
)]
pub async fn library_facets(State(st): State<AppState>, _: Principal) -> Result<Response, ApiError> {
    Ok(Json(st.counts.library(count_facets(&st)).await?.as_ref()).into_response())
}

async fn count_facets(st: &AppState) -> Result<LibraryFacets, ApiError> {
    let rows = db::facet_rows(&st.db).await?;
    let instances = lib::list_instances(&st.db).await?;
    let mut f = LibraryFacets {
        total: rows.iter().map(|r| r.titles).sum(),
        movies: 0,
        series: 0,
        monitored: 0,
        missing: 0,
        instances: Vec::new(),
        statuses: Vec::new(),
        genres: Vec::new(),
        profiles: Vec::new(),
    };
    let mut per_instance: HashMap<i64, i64> = HashMap::new();
    let mut statuses: HashMap<String, i64> = HashMap::new();
    let mut genres: HashMap<String, i64> = HashMap::new();
    let mut profiles: HashMap<(i64, i64), i64> = HashMap::new();
    for r in rows {
        *per_instance.entry(r.instance_id).or_default() += r.titles;
        if r.kind == "movie" {
            f.movies += r.titles;
        } else {
            f.series += r.titles;
        }
        if r.monitored {
            f.monitored += r.titles;
            if r.missing {
                f.missing += r.titles;
            }
        }
        if let Some(s) = r.status {
            *statuses.entry(s).or_default() += r.titles;
        }
        for g in r.genres.split(',').filter(|g| !g.is_empty()) {
            *genres.entry(g.to_owned()).or_default() += r.titles;
        }
        if let Some(p) = r.quality_profile_id {
            *profiles.entry((r.instance_id, p)).or_default() += r.titles;
        }
    }
    for inst in &instances {
        let names: HashMap<i64, String> = Meta::from_cache(lib::get_cache(&st.db, inst.id).await?.as_ref())
            .profiles
            .into_iter()
            .map(|p| (p.id, p.name))
            .collect();
        let mut ps: Vec<ProfileFacet> = profiles
            .iter()
            .filter(|((i, _), _)| *i == inst.id)
            .map(|(&(instance_id, id), &count)| ProfileFacet {
                instance_id,
                id,
                name: names.get(&id).cloned().unwrap_or_else(|| format!("Profile {id}")),
                count,
            })
            .collect();
        ps.sort_by(|a, b| a.name.cmp(&b.name));
        f.profiles.extend(ps);
        if let Some(&count) = per_instance.get(&inst.id) {
            f.instances.push(InstanceFacet { id: inst.id, name: inst.name.clone(), kind: inst.kind.clone(), count });
        }
    }
    f.statuses = counted(statuses);
    f.genres = counted(genres);
    Ok(f)
}

/// An episode of a series, as the hunt last read it.
#[derive(Serialize, ToSchema)]
pub struct LibraryEpisode {
    /// The findings' item id.
    pub item_id: i64,
    pub arr_id: i64,
    pub season: i64,
    pub episode: i64,
    pub title: Option<String>,
    pub air_date: Option<i64>,
    pub monitored: bool,
    /// The episode file's id in `files`, if it has one.
    pub file_id: Option<i64>,
    pub quality: Option<String>,
    /// The finding: excluded, ignored, missing, violation, unknown, ok.
    pub status: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct NamedRef {
    pub id: i64,
    pub name: String,
}

#[derive(Serialize, ToSchema)]
pub struct LibraryDetail {
    #[serde(flatten)]
    pub entry: LibraryEntry,
    /// `radarr` or `sonarr`.
    pub instance_kind: String,
    pub overview: Option<String>,
    pub original_title: Option<String>,
    pub original_language: Option<String>,
    /// The original language set in predatarr, which the evaluation uses instead.
    pub original_override: Option<String>,
    pub runtime: Option<i64>,
    pub certification: Option<String>,
    /// Radarr's studio or Sonarr's network.
    pub studio: Option<String>,
    pub series_type: Option<String>,
    pub path: Option<String>,
    pub imdb_id: Option<String>,
    pub tmdb_id: Option<i64>,
    pub tvdb_id: Option<i64>,
    pub collection: Option<String>,
    pub youtube_trailer_id: Option<String>,
    pub website: Option<String>,
    pub in_cinemas: Option<i64>,
    pub digital_release: Option<i64>,
    pub physical_release: Option<i64>,
    pub first_aired: Option<i64>,
    pub last_aired: Option<i64>,
    pub next_airing: Option<i64>,
    pub ratings: Vec<RatingInfo>,
    pub alternate_titles: Vec<String>,
    pub quality_profile: Option<NamedRef>,
    pub tags: Vec<NamedRef>,
    pub seasons: Vec<SeasonInfo>,
    /// Newest season first, then by episode number. Empty for a movie.
    pub episodes: Vec<LibraryEpisode>,
    pub files: Vec<FileDetail>,
    /// A movie's findings item and its status.
    pub item_id: Option<i64>,
    pub item_status: Option<String>,
    /// The targets its movie or episodes are judged by: more than one when episodes differ, none
    /// when no target is assigned.
    pub targets: Vec<NamedRef>,
    /// The title's page in the *arr.
    pub arr_url: Option<String>,
    /// When this was last read from the *arr: the last full sync, or a read of this title alone.
    pub fresh_at: Option<i64>,
}

#[utoipa::path(
    get, path = "/api/v1/library/{id}", tag = "library", params(("id" = i64, Path)),
    responses((status = 200, body = LibraryDetail), (status = 404, body = ErrorBody)),
)]
pub async fn get_library_title(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<LibraryDetail>, ApiError> {
    let full = db::get(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    let (row, d) = (full.row, full.detail);
    let inst = lib::get_instance(&st.db, row.instance_id).await?.ok_or(ApiError::NOT_FOUND)?;
    let meta = Meta::from_cache(lib::get_cache(&st.db, inst.id).await?.as_ref());
    let quality_profile = row.quality_profile_id.map(|pid| NamedRef {
        id: pid,
        name: meta
            .profiles
            .iter()
            .find(|p| p.id == pid)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| format!("Profile {pid}")),
    });
    let tags = d
        .tags
        .iter()
        .filter_map(|&t| meta.tags.iter().find(|x| x.id == t).map(|x| NamedRef { id: t, name: x.label.clone() }))
        .collect();
    let files = db::files_of(&st.db, inst.id, &row.kind, row.arr_id).await?;
    let targets = db::targets_of(&st.db, inst.id, &row.kind, row.arr_id)
        .await?
        .into_iter()
        .map(|(id, name)| NamedRef { id, name })
        .collect();
    let (episodes, item_id, item_status) = if row.kind == "series" {
        let eps = db::episodes_of(&st.db, inst.id, row.arr_id)
            .await?
            .into_iter()
            .map(|e| LibraryEpisode {
                item_id: e.item_id,
                arr_id: e.arr_id,
                season: e.season.unwrap_or(0),
                episode: e.episode.unwrap_or(0),
                title: e.episode_title,
                air_date: e.air_date,
                monitored: e.monitored,
                file_id: e.file_id.filter(|&f| f > 0),
                quality: e.quality_name,
                status: e.status,
            })
            .collect();
        (eps, None, None)
    } else {
        let item = db::movie_item(&st.db, inst.id, row.arr_id).await?;
        (Vec::new(), item.as_ref().map(|i| i.0), item.and_then(|i| i.1))
    };
    let arr_url = d.title_slug.as_ref().map(|slug| {
        let kind = ArrKind::parse(&inst.kind).unwrap_or(ArrKind::Radarr);
        let page = kind.title_page();
        // Chaptarr's pages go by its own id.
        let id = row.arr_id.to_string();
        let slug = if kind == ArrKind::Chaptarr { &id } else { slug };
        format!("{}/{page}/{slug}", inst.base_url.trim_end_matches('/'))
    });
    let fresh_at = db::last_full_sync(&st.db, inst.id).await?.max(row.refreshed_at);
    Ok(Json(LibraryDetail {
        entry: entry(&row),
        instance_kind: inst.kind,
        overview: d.overview,
        original_title: d.original_title,
        original_language: d.original_language,
        original_override: crate::db::overrides::original(
            &st.db,
            inst.id,
            if row.kind == "movie" { "movie" } else { "series" },
            row.arr_id,
        )
        .await?,
        runtime: d.runtime,
        certification: d.certification,
        studio: d.studio,
        series_type: d.series_type,
        path: d.path,
        imdb_id: d.imdb_id,
        tmdb_id: d.tmdb_id,
        tvdb_id: d.tvdb_id,
        collection: d.collection,
        youtube_trailer_id: d.youtube_trailer_id,
        website: d.website,
        in_cinemas: d.in_cinemas,
        digital_release: d.digital_release,
        physical_release: d.physical_release,
        first_aired: d.first_aired,
        last_aired: d.last_aired,
        next_airing: d.next_airing,
        ratings: d.ratings,
        alternate_titles: d.alternate_titles,
        quality_profile,
        tags,
        seasons: d.seasons,
        episodes,
        files,
        item_id,
        item_status,
        targets,
        arr_url,
        fresh_at,
    }))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ImageQuery {
    /// The version from the title's `images`; with the current one the answer is cached for good.
    pub v: Option<String>,
}

/// A cover of the title, from predatarr's cache (fetched from the *arr the first time).
#[utoipa::path(
    get, path = "/api/v1/library/{id}/images/{cover}", tag = "library",
    params(("id" = i64, Path), ("cover" = String, Path, description = "poster, fanart, banner or clearlogo"), ImageQuery),
    responses((status = 200, content_type = "image/jpeg"), (status = 404, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn library_image(
    State(st): State<AppState>,
    _: Principal,
    Path((id, cover)): Path<(i64, String)>,
    Query(q): Query<ImageQuery>,
) -> Result<Response, ApiError> {
    let id = valid_id(id)?;
    if !COVERS.contains(&cover.as_str()) || q.v.as_ref().is_some_and(|v| v.len() > 32) {
        return Err(ApiError::NOT_FOUND);
    }
    let image = st.images.get(id, &cover).await.map_err(|e| match e {
        ImageError::NotFound => ApiError::NOT_FOUND,
        ImageError::Arr(e) => {
            tracing::info!(error = %e, "library image fetch failed");
            arr_error(&e)
        }
        ImageError::NotImage => {
            ApiError::new(StatusCode::BAD_GATEWAY, "instance_invalid_response", "The *arr's answer is not an image.")
        }
        other => ApiError::internal(other),
    })?;
    // A URL naming the current version never changes; any other may.
    let cache = if q.v.as_deref() == Some(image.version.as_str()) {
        "private, max-age=31536000, immutable"
    } else {
        "private, no-cache"
    };
    let etag = format!("\"{}\"", image.version);
    Ok(([(CONTENT_TYPE, image.content_type.to_owned()), (CACHE_CONTROL, cache.to_owned()), (ETAG, etag)], image.bytes)
        .into_response())
}

/// Read the title from the *arr again now (in the background); `fresh_at` moves when it is done.
#[utoipa::path(
    post, path = "/api/v1/library/{id}/refresh", tag = "library", params(("id" = i64, Path)),
    responses((status = 202), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn refresh_library_title(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let (instance_id, kind, arr_id, _) = db::images_of(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    let inst = lib::get_instance(&st.db, instance_id).await?.ok_or(ApiError::NOT_FOUND)?;
    if !inst.enabled || inst.paused_reason.is_some() {
        return Err(ApiError::new(StatusCode::CONFLICT, "instance_paused", "Resume or enable the instance first."));
    }
    let mut hint = Hint::default();
    if kind == "movie" {
        hint.movies.insert(arr_id);
    } else {
        hint.series.insert(arr_id);
    }
    st.hunt.nudge(inst.id, hint);
    Ok(StatusCode::ACCEPTED)
}

/// Files per format: how many of an instance's files use each video codec, HDR type, resolution,
/// audio codec and container (docs/specs/library-browser.md §7).
#[derive(Serialize, ToSchema)]
pub struct FormatCounts {
    /// `null` for the total over the instances.
    pub instance_id: Option<i64>,
    pub instance_name: Option<String>,
    /// Files counted.
    pub files: i64,
    /// Most files first; `Unknown` where the *arr gave no value.
    pub video_codec: Vec<FacetCount>,
    pub hdr: Vec<FacetCount>,
    /// Highest first.
    pub resolution: Vec<FacetCount>,
    pub audio_codec: Vec<FacetCount>,
    pub container: Vec<FacetCount>,
}

#[derive(Serialize, ToSchema)]
pub struct LibraryFormats {
    pub total: FormatCounts,
    pub instances: Vec<FormatCounts>,
}

#[derive(Default)]
struct Tally {
    files: i64,
    dims: [HashMap<String, i64>; 5],
}

impl Tally {
    fn add(&mut self, g: &db::FormatGroup) {
        use crate::media::formats as f;
        self.files += g.files;
        let labels = [
            f::video_label(g.video_codec.as_deref()),
            f::hdr_label(g.dynamic_range.as_deref()),
            f::resolution_label(g.resolution),
            f::audio_label(g.audio_codec.as_deref()),
            f::container_label(g.container.as_deref()),
        ];
        for (map, label) in self.dims.iter_mut().zip(labels) {
            *map.entry(label).or_default() += g.files;
        }
    }

    fn out(self, instance: Option<(i64, String)>) -> FormatCounts {
        let [video, hdr, resolution, audio, container] = self.dims;
        // Resolution reads best from the top: 2160p first, `Unknown` last.
        let mut resolution = counted(resolution);
        let rank = |v: &str| match v {
            "2160p" => 5,
            "1080p" => 4,
            "720p" => 3,
            "576p" => 2,
            "480p" => 1,
            "Below 480p" => 0,
            _ => -1,
        };
        resolution.sort_by_key(|c| std::cmp::Reverse(rank(&c.value)));
        FormatCounts {
            instance_id: instance.as_ref().map(|i| i.0),
            instance_name: instance.map(|i| i.1),
            files: self.files,
            video_codec: counted(video),
            hdr: counted(hdr),
            resolution,
            audio_codec: counted(audio),
            container: counted(container),
        }
    }
}

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct FormatsQuery {
    /// Only this instance.
    pub instance: Option<i64>,
}

#[utoipa::path(
    get, path = "/api/v1/library/formats", tag = "library", params(FormatsQuery),
    responses((status = 200, body = LibraryFormats), (status = 404, body = ErrorBody)),
)]
pub async fn library_formats(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<FormatsQuery>,
) -> Result<Json<LibraryFormats>, ApiError> {
    let instances = lib::list_instances(&st.db).await?;
    if let Some(id) = q.instance
        && !instances.iter().any(|i| i.id == id)
    {
        return Err(ApiError::NOT_FOUND);
    }
    let groups = db::format_groups(&st.db, q.instance).await?;
    let mut total = Tally::default();
    let mut per: HashMap<i64, Tally> = HashMap::new();
    for g in &groups {
        total.add(g);
        per.entry(g.instance_id).or_default().add(g);
    }
    let mut out = Vec::new();
    for inst in instances {
        if let Some(t) = per.remove(&inst.id) {
            out.push(t.out(Some((inst.id, inst.name))));
        }
    }
    Ok(Json(LibraryFormats { total: total.out(None), instances: out }))
}
