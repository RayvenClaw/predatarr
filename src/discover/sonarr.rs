//! Sonarr reads and writes for discovery (anime-discovery spec §6.1, §6.2).
//!
//! The only writes are `POST /series`, `PUT /series/{id}` and `POST /tag`.
//! None is retried. A PUT sends back the series exactly as fetched with one
//! field changed, checked before sending.

use std::collections::{HashMap, HashSet};

use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use super::plan::{LibSeries, Library, Plan};
use super::rules::{Dest, SonarrDest};
use crate::arr::{ArrClient, ArrError};

const MAX_STR: usize = 4096;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SeriesLite {
    id: i64,
    #[serde(default)]
    tvdb_id: i64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    monitored: bool,
    #[serde(default)]
    monitor_new_items: Option<String>,
    #[serde(default)]
    series_type: Option<String>,
    #[serde(default)]
    seasons: Vec<SeasonLite>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SeasonLite {
    season_number: i64,
    #[serde(default)]
    monitored: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Exclusion {
    #[serde(default)]
    tvdb_id: i64,
}

#[derive(Deserialize)]
struct ExclusionPage {
    #[serde(default)]
    records: Vec<Exclusion>,
}

/// Series by TVDB id plus the import-list exclusions.
pub async fn library(client: &ArrClient) -> Result<Library, ArrError> {
    let series: Vec<SeriesLite> = client.get_list("/api/v3/series", &[]).await?;
    let mut lib = Library::default();
    for s in series {
        if s.id <= 0 || s.tvdb_id <= 0 || s.title.len() > MAX_STR || s.seasons.len() > 1000 {
            continue;
        }
        lib.series.insert(
            s.tvdb_id,
            LibSeries {
                id: s.id,
                tvdb_id: s.tvdb_id,
                title: s.title,
                monitored: s.monitored,
                monitor_new_items: s.monitor_new_items.unwrap_or_else(|| "all".into()),
                series_type: s.series_type.unwrap_or_default(),
                seasons: s.seasons.into_iter().map(|x| (x.season_number, x.monitored)).collect(),
            },
        );
    }
    // Sonarr 4 still serves the unpaged list; newer builds may only page it.
    let exclusions: Vec<Exclusion> = match client.get_list("/api/v3/importlistexclusion", &[]).await {
        Ok(v) => v,
        Err(ArrError::Status(404 | 405)) => {
            let query = [("page", "1".to_owned()), ("pageSize", "100000".to_owned())];
            client.get_list::<ExclusionPage>("/api/v3/importlistexclusion/paged", &query).await?.records
        }
        Err(e) => return Err(e),
    };
    lib.excluded = exclusions.into_iter().map(|e| e.tvdb_id).filter(|&t| t > 0).collect();
    Ok(lib)
}

/// What a rule may point at: root folders, quality profiles, tags.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub root_folders: Vec<String>,
    pub quality_profiles: Vec<(i64, String)>,
    pub tags: Vec<(i64, String)>,
}

#[derive(Deserialize)]
struct RootFolder {
    path: String,
}

#[derive(Deserialize)]
struct Named {
    id: i64,
    #[serde(default, alias = "label")]
    name: String,
}

pub async fn options(client: &ArrClient) -> Result<Options, ArrError> {
    // Side by side: the root folder list alone can take seconds (the *arr looks into each folder).
    let (roots, profiles, tags): (Vec<RootFolder>, Vec<Named>, Vec<Named>) = tokio::try_join!(
        client.get("/api/v3/rootfolder", &[]),
        client.get("/api/v3/qualityprofile", &[]),
        client.get("/api/v3/tag", &[]),
    )?;
    let ok = |s: &str| !s.is_empty() && s.len() <= 1024;
    Ok(Options {
        root_folders: roots.into_iter().map(|r| r.path).filter(|p| ok(p)).collect(),
        quality_profiles: profiles.into_iter().filter(|p| p.id > 0 && ok(&p.name)).map(|p| (p.id, p.name)).collect(),
        tags: tags.into_iter().filter(|t| t.id > 0 && ok(&t.name)).map(|t| (t.id, t.name)).collect(),
    })
}

/// Check a rule's destination against the live instance (Sonarr or Radarr:
/// both serve root folders and quality profiles the same way).
pub fn check_dest(dest: &Dest<'_>, opts: &Options) -> Result<(), &'static str> {
    if !opts.root_folders.iter().any(|r| r == dest.root_folder) {
        return Err("root_folder_missing");
    }
    if !opts.quality_profiles.iter().any(|(id, _)| *id == dest.quality_profile_id) {
        return Err("quality_profile_missing");
    }
    Ok(())
}

/// Why a write didn't happen. `code` goes into the decision's reason.
#[derive(Debug, thiserror::Error)]
pub enum ActError {
    #[error(transparent)]
    Arr(#[from] ArrError),
    /// Sonarr refused the write (4xx); the body's first message is logged.
    #[error("Sonarr rejected the change: {0}")]
    Rejected(String),
    /// Radarr refused the write (4xx).
    #[error("Radarr rejected the change: {0}")]
    RadarrRejected(String),
    #[error("{0}")]
    Precondition(&'static str),
}

impl ActError {
    pub fn code(&self) -> &str {
        match self {
            Self::Arr(e) => e.code(),
            Self::Rejected(_) => "sonarr_rejected",
            Self::RadarrRejected(_) => "radarr_rejected",
            Self::Precondition(c) => c,
        }
    }
}

/// The lookup resource for `tvdb_id`, or the id of the existing series.
pub enum Lookup {
    New(Value),
    Exists(i64),
}

pub async fn lookup(client: &ArrClient, tvdb_id: i64) -> Result<Lookup, ActError> {
    let found: Vec<Value> = client.get("/api/v3/series/lookup", &[("term", format!("tvdb:{tvdb_id}"))]).await?;
    let Some(series) = found.into_iter().find(|s| s["tvdbId"].as_i64() == Some(tvdb_id)) else {
        return Err(ActError::Precondition("tvdb_not_found"));
    };
    if !series["title"].as_str().is_some_and(|t| !t.is_empty() && t.len() <= MAX_STR) {
        return Err(ActError::Precondition("tvdb_not_found"));
    }
    match series["id"].as_i64() {
        Some(id) if id > 0 => Ok(Lookup::Exists(id)),
        _ => Ok(Lookup::New(series)),
    }
}

/// Tag ids for `labels`, creating missing tags (POST /tag, never retried).
/// `rejected` wraps the *arr's refusal (`ActError::Rejected` for Sonarr).
pub(super) async fn tag_ids(
    client: &ArrClient,
    labels: &[String],
    existing: &[(i64, String)],
    rejected: fn(String) -> ActError,
) -> Result<Vec<i64>, ActError> {
    let mut ids = Vec::new();
    for label in labels {
        if let Some((id, _)) = existing.iter().find(|(_, l)| l.eq_ignore_ascii_case(label)) {
            ids.push(*id);
            continue;
        }
        let (status, body) = client.write(Method::POST, "/api/v3/tag", &json!({ "label": label })).await?;
        let id = (200..300)
            .contains(&status)
            .then(|| serde_json::from_slice::<Value>(&body).ok()?["id"].as_i64())
            .flatten()
            .filter(|&id| id > 0)
            .ok_or_else(|| rejected(first_message(&body)))?;
        ids.push(id);
    }
    Ok(ids)
}

/// The add-series body: the lookup resource plus the rule's destination.
pub async fn add_body(
    client: &ArrClient,
    mut series: Value,
    dest: &SonarrDest,
    series_type: &str,
    opts: &Options,
) -> Result<Value, ActError> {
    let shared = Dest {
        kind: crate::arr::MainKind::Sonarr,
        instance_id: dest.instance_id,
        root_folder: &dest.root_folder,
        quality_profile_id: dest.quality_profile_id,
        tags: &dest.tags,
    };
    check_dest(&shared, opts).map_err(ActError::Precondition)?;
    let tags = tag_ids(client, &dest.tags, &opts.tags, ActError::Rejected).await?;
    let obj = series.as_object_mut().ok_or(ActError::Precondition("tvdb_not_found"))?;
    obj.remove("id");
    obj.remove("path");
    obj.insert("qualityProfileId".into(), json!(dest.quality_profile_id));
    obj.insert("rootFolderPath".into(), json!(dest.root_folder));
    obj.insert("seriesType".into(), json!(series_type));
    obj.insert("seasonFolder".into(), json!(dest.season_folder));
    obj.insert("monitored".into(), json!(true));
    obj.insert("monitorNewItems".into(), json!("all"));
    obj.insert("tags".into(), json!(tags));
    obj.insert(
        "addOptions".into(),
        json!({
            "monitor": dest.monitor.as_sonarr(),
            "searchForMissingEpisodes": dest.search_on_add,
            "searchForCutoffUnmetEpisodes": false,
        }),
    );
    Ok(series)
}

pub enum AddOutcome {
    Added(i64),
    /// No answer (timeout, 5xx): the series may or may not exist now.
    Unknown(ArrError),
}

/// `POST /series`. A 400 saying the series exists counts as added.
pub async fn add(client: &ArrClient, body: &Value, tvdb_id: i64) -> Result<AddOutcome, ActError> {
    match client.write(Method::POST, "/api/v3/series", body).await {
        Ok((status, bytes)) if (200..300).contains(&status) => {
            let id = serde_json::from_slice::<Value>(&bytes).ok().and_then(|v| v["id"].as_i64()).filter(|&i| i > 0);
            match id {
                Some(id) => Ok(AddOutcome::Added(id)),
                // Created, but the answer is unreadable: find it by lookup.
                None => match lookup(client, tvdb_id).await? {
                    Lookup::Exists(id) => Ok(AddOutcome::Added(id)),
                    Lookup::New(_) => Err(ActError::Rejected("no series id in the answer".into())),
                },
            }
        }
        Ok((_, bytes)) => {
            let msg = first_message(&bytes);
            if msg.to_ascii_lowercase().contains("already been added")
                && let Lookup::Exists(id) = lookup(client, tvdb_id).await?
            {
                return Ok(AddOutcome::Added(id));
            }
            Err(ActError::Rejected(msg))
        }
        Err(e @ (ArrError::Timeout | ArrError::Unreachable(_) | ArrError::Status(500..))) => Ok(AddOutcome::Unknown(e)),
        Err(e) => Err(e.into()),
    }
}

/// `GET /series/{id}`, change one field, `PUT` it back.
pub async fn modify(client: &ArrClient, plan: &Plan) -> Result<(), ActError> {
    let (series_id, tvdb_id) = match plan {
        Plan::MonitorSeason { series_id, tvdb_id, .. } | Plan::EnsureNewItems { series_id, tvdb_id } => {
            (*series_id, *tvdb_id)
        }
        Plan::AddSeries { .. } | Plan::AddMovie { .. } => return Err(ActError::Precondition("wrong_plan")),
    };
    let path = format!("/api/v3/series/{series_id}");
    let original: Value = client.get(&path, &[]).await?;
    if original["id"].as_i64() != Some(series_id) || original["tvdbId"].as_i64() != Some(tvdb_id) {
        return Err(ActError::Precondition("series_changed"));
    }
    let mut next = original.clone();
    let expected = match plan {
        Plan::MonitorSeason { season, .. } => {
            let seasons = next["seasons"].as_array_mut().ok_or(ActError::Precondition("season_missing"))?;
            let idx = seasons
                .iter()
                .position(|s| s["seasonNumber"].as_i64() == Some(*season))
                .ok_or(ActError::Precondition("season_missing"))?;
            seasons[idx]["monitored"] = json!(true);
            format!("seasons/{idx}/monitored")
        }
        _ => {
            next["monitorNewItems"] = json!("all");
            "monitorNewItems".to_owned()
        }
    };
    let diff = changed_paths(&original, &next);
    if diff != [expected] {
        // Nothing to change (already set) or something else would change.
        return if diff.is_empty() { Ok(()) } else { Err(ActError::Precondition("unexpected_diff")) };
    }
    let (status, body) = client.write(Method::PUT, &path, &next).await?;
    if (200..300).contains(&status) { Ok(()) } else { Err(ActError::Rejected(first_message(&body))) }
}

/// JSON-pointer-like paths where `a` and `b` differ.
pub fn changed_paths(a: &Value, b: &Value) -> Vec<String> {
    fn walk(a: &Value, b: &Value, path: &str, out: &mut Vec<String>) {
        match (a, b) {
            (Value::Object(x), Value::Object(y)) => {
                let keys: HashSet<&String> = x.keys().chain(y.keys()).collect();
                let mut keys: Vec<_> = keys.into_iter().collect();
                keys.sort();
                for k in keys {
                    let p = if path.is_empty() { k.clone() } else { format!("{path}/{k}") };
                    walk(x.get(k).unwrap_or(&Value::Null), y.get(k).unwrap_or(&Value::Null), &p, out);
                }
            }
            (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
                for (i, (u, v)) in x.iter().zip(y).enumerate() {
                    walk(u, v, &format!("{path}/{i}"), out);
                }
            }
            _ if a != b => out.push(path.to_owned()),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(a, b, "", &mut out);
    out
}

/// The first validation message of a Sonarr or Radarr 4xx body, bounded, for logs.
pub fn first_message(body: &[u8]) -> String {
    let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let msg = v
        .as_array()
        .and_then(|a| a.first())
        .and_then(|e| e["errorMessage"].as_str())
        .or_else(|| v["message"].as_str())
        .unwrap_or("");
    msg.chars().filter(|c| !c.is_control()).take(200).collect()
}

/// Up to 10 `title_guess` suggestions from Sonarr's lookup by title.
pub async fn suggestions(client: &ArrClient, term: &str, lib: Option<&Library>) -> Result<Vec<Suggestion>, ArrError> {
    let found: Vec<Value> = client.get("/api/v3/series/lookup", &[("term", term.to_owned())]).await?;
    Ok(found
        .iter()
        .filter_map(|s| {
            let tvdb_id = s["tvdbId"].as_i64().filter(|&t| t > 0)?;
            let title = s["title"].as_str().filter(|t| !t.is_empty() && t.len() <= MAX_STR)?.to_owned();
            Some(Suggestion {
                tvdb_id,
                title,
                year: s["year"].as_i64().filter(|y| (1900..=2100).contains(y)),
                in_library: lib.is_some_and(|l| l.has(tvdb_id)),
                seasons: s["seasons"]
                    .as_array()
                    .map_or(0, |a| a.iter().filter(|x| x["seasonNumber"].as_i64() > Some(0)).count()),
            })
        })
        .take(10)
        .collect())
}

#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct Suggestion {
    pub tvdb_id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub in_library: bool,
    /// Regular seasons TVDB lists for the series.
    pub seasons: usize,
}

/// Names for a library snapshot keyed by Sonarr series id (UI labels).
pub fn titles(lib: &Library) -> HashMap<i64, String> {
    lib.series.values().map(|s| (s.id, s.title.clone())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_paths() {
        let a = json!({ "id": 1, "seasons": [{ "seasonNumber": 1, "monitored": true }, { "seasonNumber": 2, "monitored": false }], "x": null });
        let mut b = a.clone();
        b["seasons"][1]["monitored"] = json!(true);
        assert_eq!(changed_paths(&a, &b), ["seasons/1/monitored"]);
        b["title"] = json!("new");
        assert_eq!(changed_paths(&a, &b), ["seasons/1/monitored", "title"]);
        assert!(changed_paths(&a, &a).is_empty());
    }

    #[test]
    fn messages() {
        assert_eq!(
            first_message(br#"[{"propertyName":"TvdbId","errorMessage":"This series has already been added"}]"#),
            "This series has already been added"
        );
        assert_eq!(first_message(br#"{"message":"nope\u0007"}"#), "nope");
        assert_eq!(first_message(b"<html>"), "");
    }
}
