//! Radarr reads and writes for anime movies (anime-discovery spec §6.5).
//!
//! The only writes are `POST /movie` and `POST /tag`. Neither is retried.
//! Root folders, quality profiles and tags are read and checked exactly as
//! for Sonarr (`sonarr::options`, `sonarr::check_dest`): both serve them alike.

use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use super::plan::{LibMovie, MovieLibrary};
use super::rules::{Dest, RadarrDest};
use super::sonarr::{ActError, Options, check_dest, first_message, tag_ids};
use crate::arr::{ArrClient, ArrError, ArrKind};

const MAX_STR: usize = 4096;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MovieLite {
    id: i64,
    #[serde(default)]
    tmdb_id: i64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    monitored: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Exclusion {
    #[serde(default)]
    tmdb_id: i64,
}

#[derive(Deserialize)]
struct ExclusionPage {
    #[serde(default)]
    records: Vec<Exclusion>,
}

/// Movies by TMDB id plus the exclusion list.
pub async fn library(client: &ArrClient) -> Result<MovieLibrary, ArrError> {
    let movies: Vec<MovieLite> = client.get_list("/api/v3/movie", &[]).await?;
    let mut lib = MovieLibrary::default();
    for m in movies {
        if m.id <= 0 || m.tmdb_id <= 0 || m.title.len() > MAX_STR {
            continue;
        }
        lib.movies.insert(m.tmdb_id, LibMovie { id: m.id, tmdb_id: m.tmdb_id, title: m.title, monitored: m.monitored });
    }
    // Radarr 6.4 serves both; a build without the unpaged list may only page it.
    let exclusions: Vec<Exclusion> = match client.get_list("/api/v3/exclusions", &[]).await {
        Ok(v) => v,
        Err(ArrError::Status(404 | 405)) => {
            let query = [("page", "1".to_owned()), ("pageSize", "100000".to_owned())];
            client.get_list::<ExclusionPage>("/api/v3/exclusions/paged", &query).await?.records
        }
        Err(e) => return Err(e),
    };
    lib.excluded = exclusions.into_iter().map(|e| e.tmdb_id).filter(|&t| t > 0).collect();
    Ok(lib)
}

/// The lookup resource for `tmdb_id`, or the id of the existing movie.
pub enum Lookup {
    New(Value),
    Exists(i64),
}

/// `GET /movie/lookup?term=tmdb:<id>`: Radarr answers `id: null` for a film it
/// doesn't have and its id for one it has (probed against Radarr 6.4.4).
pub async fn lookup(client: &ArrClient, tmdb_id: i64) -> Result<Lookup, ActError> {
    let found: Vec<Value> = client.get("/api/v3/movie/lookup", &[("term", format!("tmdb:{tmdb_id}"))]).await?;
    let Some(movie) = found.into_iter().find(|m| m["tmdbId"].as_i64() == Some(tmdb_id)) else {
        return Err(ActError::Precondition("tmdb_not_found"));
    };
    if !movie["title"].as_str().is_some_and(|t| !t.is_empty() && t.len() <= MAX_STR) {
        return Err(ActError::Precondition("tmdb_not_found"));
    }
    match movie["id"].as_i64() {
        Some(id) if id > 0 => Ok(Lookup::Exists(id)),
        _ => Ok(Lookup::New(movie)),
    }
}

fn dest(d: &RadarrDest) -> Dest<'_> {
    Dest {
        kind: ArrKind::Radarr,
        instance_id: d.instance_id,
        root_folder: &d.root_folder,
        quality_profile_id: d.quality_profile_id,
        tags: &d.tags,
    }
}

/// The add-movie body: the lookup resource plus the rule's destination.
pub async fn add_body(client: &ArrClient, mut movie: Value, d: &RadarrDest, opts: &Options) -> Result<Value, ActError> {
    check_dest(&dest(d), opts).map_err(ActError::Precondition)?;
    let tags = tag_ids(client, &d.tags, &opts.tags, ActError::RadarrRejected).await?;
    let obj = movie.as_object_mut().ok_or(ActError::Precondition("tmdb_not_found"))?;
    obj.remove("id");
    obj.remove("path");
    obj.insert("qualityProfileId".into(), json!(d.quality_profile_id));
    obj.insert("rootFolderPath".into(), json!(d.root_folder));
    obj.insert("monitored".into(), json!(true));
    obj.insert("minimumAvailability".into(), json!(d.minimum_availability.as_radarr()));
    obj.insert("tags".into(), json!(tags));
    obj.insert("addOptions".into(), json!({ "monitor": "movieOnly", "searchForMovie": d.search_on_add }));
    Ok(movie)
}

pub enum AddOutcome {
    Added(i64),
    /// No answer (timeout, 5xx): the movie may or may not exist now.
    Unknown(ArrError),
}

/// `POST /movie`. A 400 saying the movie exists counts as added.
pub async fn add(client: &ArrClient, body: &Value, tmdb_id: i64) -> Result<AddOutcome, ActError> {
    match client.write(Method::POST, "/api/v3/movie", body).await {
        Ok((status, bytes)) if (200..300).contains(&status) => {
            let id = serde_json::from_slice::<Value>(&bytes).ok().and_then(|v| v["id"].as_i64()).filter(|&i| i > 0);
            match id {
                Some(id) => Ok(AddOutcome::Added(id)),
                None => match lookup(client, tmdb_id).await? {
                    Lookup::Exists(id) => Ok(AddOutcome::Added(id)),
                    Lookup::New(_) => Err(ActError::RadarrRejected("no movie id in the answer".into())),
                },
            }
        }
        Ok((_, bytes)) => {
            let msg = first_message(&bytes);
            // Radarr 6.4.4: `[{"propertyName":"TmdbId","errorMessage":"This movie has already been added",…}]`.
            if msg.to_ascii_lowercase().contains("already been added")
                && let Lookup::Exists(id) = lookup(client, tmdb_id).await?
            {
                return Ok(AddOutcome::Added(id));
            }
            Err(ActError::RadarrRejected(msg))
        }
        Err(e @ (ArrError::Timeout | ArrError::Unreachable(_) | ArrError::Status(500..))) => Ok(AddOutcome::Unknown(e)),
        Err(e) => Err(e.into()),
    }
}

#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct MovieSuggestion {
    pub tmdb_id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub in_library: bool,
}

/// Up to 10 `title_guess` films from Radarr's lookup by title.
pub async fn suggestions(
    client: &ArrClient,
    term: &str,
    lib: Option<&MovieLibrary>,
) -> Result<Vec<MovieSuggestion>, ArrError> {
    let found: Vec<Value> = client.get("/api/v3/movie/lookup", &[("term", term.to_owned())]).await?;
    Ok(found
        .iter()
        .filter_map(|m| {
            let tmdb_id = m["tmdbId"].as_i64().filter(|&t| t > 0)?;
            let title = m["title"].as_str().filter(|t| !t.is_empty() && t.len() <= MAX_STR)?.to_owned();
            Some(MovieSuggestion {
                tmdb_id,
                title,
                year: m["year"].as_i64().filter(|y| (1900..=2100).contains(y)),
                in_library: lib.is_some_and(|l| l.has(tmdb_id)),
            })
        })
        .take(10)
        .collect())
}
