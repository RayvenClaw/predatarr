//! `GET /collections`: film series with parts that are not in the library (docs/specs/film-series.md).
//!
//! Radarr knows the parts: `GET /api/v3/collection` lists every collection one of its films belongs
//! to, with all its films from TMDB. Its answer is kept in memory for a while; what is in the library
//! is read from predatarr's own tables at every request, so an added part leaves the list as soon as
//! the instance's sync has stored it. Adding one is `POST /lookup/add`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{Query, State};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::{IntoParams, ToSchema};

use super::lookup::{self, LookupInstance, LookupProblem, LookupTitle};
use super::valid_id;
use crate::arr::{ArrError, MainKind};
use crate::db::library::{self as lib, InstanceRow};
use crate::db::media;
use crate::discover::rules::MinimumAvailability;
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState, ErrorBody};
use crate::hunt::sync::Meta;

/// The parts of a series hardly change; a new film's series shows after this at the latest.
const KEEP: Duration = Duration::from_mins(10);
/// The list of a large library is some megabytes.
const ASK_TIMEOUT: Duration = Duration::from_mins(1);
const PAGE: usize = 30;
const PAGE_MAX: usize = 100;
const Q_MAX: usize = 200;
/// More than any library has, or any series on TMDB has parts.
const COLLECTIONS_MAX: usize = 20_000;
const PARTS_MAX: usize = 200;

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct CollectionsQuery {
    /// What is missing in this Radarr; default: in all of them.
    pub instance: Option<i64>,
    /// Only series whose name, or the name of one of their films, contains this text (at most 200
    /// characters).
    pub q: Option<String>,
    /// Count films that are not out yet as missing too. Default off.
    pub upcoming: Option<bool>,
    /// `missing` (default: the fewest missing parts first) or `title`.
    pub sort: Option<String>,
    /// Series to skip, from `next_offset`.
    pub offset: Option<usize>,
    /// Series per page: 1–100, default 30.
    pub limit: Option<usize>,
}

/// One film of a series.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollectionPart {
    /// The film, with every asked Radarr and whether it has it. `POST /lookup/add` adds it by `tmdb_id`.
    pub film: LookupTitle,
    /// In cinemas or released.
    pub out: bool,
    /// In the library of an asked Radarr, with or without a file.
    pub owned: bool,
    /// A Radarr that has it has a file of it.
    pub has_file: bool,
}

/// How the parts a Radarr has were added: what a missing part is best added with.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollectionPreset {
    pub instance_id: i64,
    pub root_folder: Option<String>,
    pub quality_profile_id: Option<i64>,
    pub minimum_availability: Option<MinimumAvailability>,
    /// Tags every part it has carries: they decide the target.
    pub tags: Vec<String>,
    /// Radarr adds the missing parts of this series by itself.
    pub monitored: bool,
}

#[derive(Serialize, ToSchema)]
pub struct FilmCollection {
    pub tmdb_id: i64,
    pub title: String,
    pub owned: usize,
    pub missing: usize,
    /// Every part, oldest first. Those a Radarr excludes are left out, and unless `upcoming` those not
    /// out yet.
    pub parts: Vec<CollectionPart>,
    pub presets: Vec<CollectionPreset>,
}

#[derive(Serialize, ToSchema)]
pub struct CollectionsOut {
    /// Series with a part in the library and one missing.
    pub total: usize,
    /// Missing parts of all of them.
    pub missing: usize,
    pub collections: Vec<FilmCollection>,
    pub next_offset: Option<usize>,
    /// Radarrs that could not answer; what they last said is used if it is still known.
    pub problems: Vec<LookupProblem>,
    /// How many enabled Radarrs were asked.
    pub asked: usize,
}

// ---- what Radarr says --------------------------------------------------------

#[derive(Debug, Clone)]
struct Part {
    film: LookupTitle,
    out: bool,
    excluded: bool,
}

#[derive(Debug, Clone)]
pub struct Collection {
    tmdb_id: i64,
    title: String,
    root_folder: Option<String>,
    quality_profile_id: Option<i64>,
    minimum_availability: Option<MinimumAvailability>,
    monitored: bool,
    parts: Vec<Part>,
}

/// Whether a film is out: by Radarr's status, or by its year when there is none.
fn is_out(status: Option<&str>, year: Option<i64>, this_year: i64) -> bool {
    match status {
        Some("inCinemas" | "released") => true,
        Some("tba" | "announced" | "deleted") => false,
        _ => year.is_some_and(|y| y <= this_year),
    }
}

fn part(v: &Value, this_year: i64) -> Option<Part> {
    let (mut film, _) = lookup::shape(MainKind::Radarr, v)?;
    // The page shows none, and it is most of the answer.
    film.overview = None;
    let out = is_out(film.status.as_deref(), film.year, this_year);
    Some(Part { film, out, excluded: v["isExcluded"].as_bool() == Some(true) })
}

fn collection(v: &Value, this_year: i64) -> Option<Collection> {
    Some(Collection {
        tmdb_id: lookup::positive(&v["tmdbId"])?,
        title: lookup::text(&v["title"], 256)?,
        root_folder: lookup::text(&v["rootFolderPath"], 1024),
        quality_profile_id: lookup::positive(&v["qualityProfileId"]),
        minimum_availability: serde_json::from_value(v["minimumAvailability"].clone()).ok(),
        monitored: v["monitored"].as_bool() == Some(true),
        parts: v["movies"].as_array()?.iter().filter_map(|m| part(m, this_year)).take(PARTS_MAX).collect(),
    })
}

/// One Radarr's last answer, and the address it came from.
struct Kept {
    base_url: String,
    at: Instant,
    collections: Arc<Vec<Collection>>,
}

/// The last answer of every Radarr.
#[derive(Default)]
pub struct Cache(Mutex<HashMap<i64, Kept>>);

impl Cache {
    fn get(&self, inst: &InstanceRow) -> Option<(Arc<Vec<Collection>>, bool)> {
        let kept = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let k = kept.get(&inst.id).filter(|k| k.base_url == inst.base_url)?;
        Some((k.collections.clone(), k.at.elapsed() < KEEP))
    }

    fn put(&self, inst: &InstanceRow, collections: Arc<Vec<Collection>>) {
        let kept = Kept { base_url: inst.base_url.clone(), at: Instant::now(), collections };
        self.0.lock().unwrap_or_else(|e| e.into_inner()).insert(inst.id, kept);
    }
}

async fn fetch(st: &AppState, inst: &InstanceRow) -> Result<Arc<Vec<Collection>>, &'static str> {
    let client = crate::hunt::sync::client_for(st.hunt.deps(), inst).map_err(|_| "instance_unreachable")?;
    let asked = tokio::time::timeout(ASK_TIMEOUT, client.get_list::<Vec<Value>>("/api/v3/collection", &[])).await;
    let found = asked.unwrap_or(Err(ArrError::Timeout)).map_err(|e| {
        tracing::info!(instance = inst.id, error = %e, "reading the film collections failed");
        e.code()
    })?;
    let this_year = i64::from(crate::date::Date::today().year());
    let list = found.iter().filter_map(|v| collection(v, this_year)).take(COLLECTIONS_MAX).collect();
    let list = Arc::new(list);
    st.collections.put(inst, Arc::clone(&list));
    Ok(list)
}

// ---- the answer --------------------------------------------------------------

/// A film an instance has.
struct Owned {
    arr_id: i64,
    library_id: i64,
    has_file: bool,
    tags: Vec<i64>,
}

/// The labels every one of `films` carries, as `POST /lookup/add` takes them.
fn common_tags(films: &[&Owned], meta: &Meta) -> Vec<String> {
    let Some((first, rest)) = films.split_first() else { return Vec::new() };
    let labels: Vec<String> = first
        .tags
        .iter()
        .filter(|t| rest.iter().all(|f| f.tags.contains(t)))
        .filter_map(|t| meta.tags.iter().find(|m| m.id == *t))
        .map(|t| t.label.to_ascii_lowercase())
        .collect();
    let mut out: Vec<String> = Vec::new();
    for l in labels {
        if !out.contains(&l) && lookup::valid_tags(std::slice::from_ref(&l)).is_ok() && out.len() < lookup::TAGS_MAX {
            out.push(l);
        }
    }
    out
}

/// Film series with a part in the library and one that is not.
#[utoipa::path(
    get, path = "/api/v1/collections", tag = "titles", params(CollectionsQuery),
    responses((status = 200, body = CollectionsOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn collections(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<CollectionsQuery>,
) -> Result<Json<CollectionsOut>, ApiError> {
    let limit = q.limit.unwrap_or(PAGE);
    if !(1..=PAGE_MAX).contains(&limit) {
        return Err(ApiError::invalid("limit must be 1–100."));
    }
    let by_title = match q.sort.as_deref() {
        None | Some("missing") => false,
        Some("title") => true,
        Some(_) => return Err(ApiError::invalid("sort must be missing or title.")),
    };
    let text = q.q.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(str::to_lowercase);
    if text.as_ref().is_some_and(|t| t.chars().count() > Q_MAX) {
        return Err(ApiError::invalid("q must be at most 200 characters."));
    }
    let mut rows = lookup::arr_rows(&st, &[MainKind::Radarr]).await?;
    if let Some(id) = q.instance {
        valid_id(id)?;
        rows.retain(|i| i.id == id);
        if rows.is_empty() {
            return Err(ApiError::NOT_FOUND);
        }
    }

    let mut problems = Vec::new();
    let answers = futures_util::future::join_all(rows.iter().map(|inst| {
        let st = &st;
        async move {
            match st.collections.get(inst) {
                Some((list, true)) => (inst, Some(list), None),
                stale => match fetch(st, inst).await {
                    Ok(list) => (inst, Some(list), None),
                    Err(code) => (inst, stale.map(|(list, _)| list), Some(code)),
                },
            }
        }
    }))
    .await;
    let mut known: Vec<(&InstanceRow, Arc<Vec<Collection>>)> = Vec::new();
    for (inst, list, problem) in answers {
        if let Some(code) = problem {
            problems.push(LookupProblem { instance_id: inst.id, name: inst.name.clone(), code: code.to_owned() });
        }
        if let Some(list) = list {
            known.push((inst, list));
        }
    }

    let mut owned: HashMap<(i64, i64), Owned> = HashMap::new();
    let mut metas: HashMap<i64, Meta> = HashMap::new();
    for inst in &rows {
        for f in media::owned_films(&st.db, inst.id).await? {
            let tags = serde_json::from_str(&f.tags_json).unwrap_or_default();
            let film = Owned { arr_id: f.arr_id, library_id: f.library_id, has_file: f.has_file, tags };
            owned.insert((inst.id, f.tmdb_id), film);
        }
        metas.insert(inst.id, Meta::from_cache(lib::get_cache(&st.db, inst.id).await?.as_ref()));
    }

    // A series two Radarrs know is one, with the parts of both.
    let mut merged: BTreeMap<i64, Vec<(&InstanceRow, &Collection)>> = BTreeMap::new();
    for (inst, list) in &known {
        for c in list.iter() {
            merged.entry(c.tmdb_id).or_default().push((inst, c));
        }
    }
    let mut found: Vec<FilmCollection> = Vec::new();
    for (tmdb_id, sources) in merged {
        let title = sources[0].1.title.clone();
        let excluded: HashSet<i64> = sources
            .iter()
            .flat_map(|(_, c)| c.parts.iter().filter(|p| p.excluded).filter_map(|p| p.film.tmdb_id))
            .collect();
        let mut seen = HashSet::new();
        let mut parts: Vec<CollectionPart> = Vec::new();
        for p in sources.iter().flat_map(|(_, c)| &c.parts) {
            let Some(id) = p.film.tmdb_id.filter(|id| seen.insert(*id)) else { continue };
            let have: Vec<&Owned> = rows.iter().filter_map(|i| owned.get(&(i.id, id))).collect();
            if have.is_empty() && (excluded.contains(&id) || !(p.out || q.upcoming == Some(true))) {
                continue;
            }
            let mut film = p.film.clone();
            film.instances = rows
                .iter()
                .map(|i| {
                    let mine = owned.get(&(i.id, id));
                    LookupInstance {
                        instance_id: i.id,
                        name: i.name.clone(),
                        arr_id: mine.map(|o| o.arr_id),
                        library_id: mine.map(|o| o.library_id),
                    }
                })
                .collect();
            let has_file = have.iter().any(|o| o.has_file);
            parts.push(CollectionPart { film, out: p.out, owned: !have.is_empty(), has_file });
        }
        let have = parts.iter().filter(|p| p.owned).count();
        let missing = parts.len() - have;
        if have == 0 || missing == 0 {
            continue;
        }
        if let Some(t) = &text
            && !title.to_lowercase().contains(t)
            && !parts.iter().any(|p| p.film.title.to_lowercase().contains(t))
        {
            continue;
        }
        parts.sort_by_key(|p| (p.film.year.unwrap_or(i64::MAX), p.film.tmdb_id));
        let presets = sources
            .iter()
            .map(|(inst, c)| {
                let films: Vec<&Owned> = parts.iter().filter_map(|p| owned.get(&(inst.id, p.film.tmdb_id?))).collect();
                CollectionPreset {
                    instance_id: inst.id,
                    root_folder: c.root_folder.clone(),
                    quality_profile_id: c.quality_profile_id,
                    minimum_availability: c.minimum_availability,
                    tags: metas.get(&inst.id).map(|m| common_tags(&films, m)).unwrap_or_default(),
                    monitored: c.monitored,
                }
            })
            .collect();
        found.push(FilmCollection { tmdb_id, title, owned: have, missing, parts, presets });
    }
    found.sort_by_cached_key(|c| (if by_title { 0 } else { c.missing }, c.title.to_lowercase(), c.tmdb_id));
    let total = found.len();
    let missing = found.iter().map(|c| c.missing).sum();
    let offset = q.offset.unwrap_or(0).min(total);
    let next_offset = (total - offset > limit).then_some(offset + limit);
    let collections = found.into_iter().skip(offset).take(limit).collect();
    Ok(Json(CollectionsOut { total, missing, collections, next_offset, problems, asked: rows.len() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_film_is_out_by_status_or_by_year() {
        assert!(is_out(Some("released"), None, 2026) && is_out(Some("inCinemas"), Some(2026), 2026));
        assert!(!is_out(Some("announced"), Some(2020), 2026));
        assert!(is_out(None, Some(2026), 2026) && !is_out(None, Some(2027), 2026) && !is_out(None, None, 2026));
    }

    #[test]
    fn odd_records_are_left_out_and_odd_fields_read_as_absent() {
        let c = collection(
            &json!({ "tmdbId": 2344, "title": "The Matrix Collection", "qualityProfileId": "4", "minimumAvailability": "preDB",
                     "movies": [{ "tmdbId": 603, "title": "The Matrix", "year": 1999 }, { "title": "No id" }, 7] }),
            2026,
        )
        .unwrap();
        assert_eq!((c.parts.len(), c.quality_profile_id, c.monitored), (1, None, false));
        assert!(c.minimum_availability.is_none() && c.root_folder.is_none());
        for bad in [
            json!({ "title": "x", "movies": [] }),
            json!({ "tmdbId": 1, "movies": [] }),
            json!({ "tmdbId": 1, "title": "x" }),
            json!(null),
        ] {
            assert!(collection(&bad, 2026).is_none(), "{bad}");
        }
    }

    #[test]
    fn only_a_tag_every_part_has_is_offered() {
        let meta = Meta::from_cache(None);
        let film = |tags: &[i64]| Owned { arr_id: 1, library_id: 1, has_file: true, tags: tags.to_vec() };
        let tag = |id, label: &str| serde_json::from_value(json!({ "id": id, "label": label })).unwrap();
        let meta = Meta { tags: vec![tag(1, "german"), tag(2, "kids"), tag(3, "not valid")], ..meta };
        let (a, b) = (film(&[1, 2, 3]), film(&[3, 1]));
        assert_eq!(common_tags(&[&a, &b], &meta), ["german"]);
        assert!(common_tags(&[], &meta).is_empty());
    }
}
