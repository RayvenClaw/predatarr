//! `/targets/export` and `/targets/import`: a target as a small file to pass on, and a file taken in
//! (docs/specs/target-presets.md).
//!
//! A preset holds target definitions and nothing else: no id, no instance, no assignment, no key. A
//! [`TargetDef`] has no such field to begin with (`deny_unknown_fields` on both sides), so the file
//! cannot leak an install and an import cannot smuggle one in.

use axum::Json;
use axum::extract::{Query, State};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use crate::db::library as db;
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::rules::TargetDef;

/// What `format` says in every preset file.
pub const FORMAT: &str = "predatarr-target-preset";
/// The only version there is. A newer file is refused rather than half read.
pub const VERSION: u32 = 1;
/// Targets in one file. A target is a few kilobytes at most, so this stays inside the request cap.
pub const MAX_IN_FILE: usize = 20;

/// The file: `{"format":"predatarr-target-preset","version":1,"targets":[…]}`.
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PresetFile {
    pub format: String,
    pub version: u32,
    pub targets: Vec<TargetDef>,
}

#[derive(Deserialize, utoipa::IntoParams)]
pub struct ExportQuery {
    /// Comma-separated target ids. Absent: every target.
    ids: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct ImportedTarget {
    /// The name in the file.
    pub name: String,
    /// The target created, or `None` when the file was refused.
    pub id: Option<i64>,
    /// The name it was saved under when the file's was taken (`"name (2)"`).
    pub saved_as: Option<String>,
    /// Why the entry is not valid; safe to show.
    pub error: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct ImportOut {
    /// Whether the targets were created. All or none: one invalid entry refuses the file.
    pub imported: bool,
    pub targets: Vec<ImportedTarget>,
}

fn ids_of(raw: &str) -> Result<Vec<i64>, ApiError> {
    let mut ids = Vec::new();
    for part in raw.split(',') {
        let id: i64 =
            part.trim().parse().map_err(|_| ApiError::invalid("ids must be a comma-separated list of ids."))?;
        if id <= 0 || ids.contains(&id) {
            return Err(ApiError::invalid("ids must be a comma-separated list of ids."));
        }
        ids.push(id);
    }
    if ids.len() > MAX_IN_FILE {
        return Err(ApiError::invalid("A preset file holds at most 20 targets."));
    }
    Ok(ids)
}

/// Targets as a preset file, to save and pass on.
#[utoipa::path(
    get, path = "/api/v1/targets/export", tag = "targets", params(ExportQuery),
    responses((status = 200, body = PresetFile), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn export_targets(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<ExportQuery>,
) -> Result<Json<PresetFile>, ApiError> {
    let rows = db::list_targets(&st.db).await?;
    let rows = match q.ids {
        None => rows,
        Some(raw) => {
            let mut picked = Vec::new();
            for id in ids_of(&raw)? {
                picked.push(rows.iter().find(|r| r.id == id).cloned().ok_or(ApiError::NOT_FOUND)?);
            }
            picked
        }
    };
    if rows.len() > MAX_IN_FILE {
        return Err(ApiError::invalid("A preset file holds at most 20 targets: choose which to export."));
    }
    let mut targets = Vec::with_capacity(rows.len());
    for row in rows {
        targets.push(serde_json::from_str(&row.definition_json).map_err(ApiError::internal)?);
    }
    Ok(Json(PresetFile { format: FORMAT.to_owned(), version: VERSION, targets }))
}

/// Takes a preset file in: every target is checked as a saved one is, then all are created, under
/// a free name where the file's is taken. Nothing is assigned to an instance.
#[utoipa::path(
    post, path = "/api/v1/targets/import", tag = "targets", request_body = PresetFile,
    responses((status = 200, body = ImportOut), (status = 400, body = ErrorBody)),
)]
pub async fn import_targets(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(file): ApiJson<PresetFile>,
) -> Result<Json<ImportOut>, ApiError> {
    if file.format != FORMAT {
        return Err(ApiError::invalid("This is not a predatarr target preset."));
    }
    if file.version != VERSION {
        return Err(ApiError::invalid("This preset was made by a newer predatarr. Update to read it."));
    }
    if file.targets.is_empty() || file.targets.len() > MAX_IN_FILE {
        return Err(ApiError::invalid("A preset file holds 1–20 targets."));
    }
    let mut report: Vec<ImportedTarget> = Vec::with_capacity(file.targets.len());
    let mut valid = Vec::with_capacity(file.targets.len());
    for mut def in file.targets {
        let error = def.validate().err().map(str::to_owned);
        report.push(ImportedTarget { name: def.name.clone(), id: None, saved_as: None, error });
        valid.push(def);
    }
    if report.iter().any(|r| r.error.is_some()) {
        return Ok(Json(ImportOut { imported: false, targets: report }));
    }
    let mut rows = Vec::with_capacity(valid.len());
    for def in &valid {
        rows.push((def.name.clone(), serde_json::to_string(def).map_err(ApiError::internal)?));
    }
    let Some(done) = db::insert_targets(&st.db, &rows, crate::now()).await? else {
        return Err(ApiError::invalid("predatarr holds at most 200 targets: delete one first."));
    };
    for (entry, made) in report.iter_mut().zip(&done) {
        entry.id = Some(made.id);
        entry.saved_as = (made.name != entry.name).then(|| made.name.clone());
        let target = format!("target:{}", made.id);
        crate::db::auth::audit(
            &st.db,
            crate::now(),
            &principal.actor(),
            "target_imported",
            Some(&target),
            json!({ "name": made.name }),
        )
        .await?;
    }
    Ok(Json(ImportOut { imported: true, targets: report }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_a_list_of_distinct_positive_numbers() {
        assert_eq!(ids_of("1, 2,3").unwrap(), [1, 2, 3]);
        for bad in ["", "a", "0", "-1", "1,1", "1,,2", "1;2"] {
            assert!(ids_of(bad).is_err(), "{bad}");
        }
        assert!(ids_of(&(1..=21).map(|n| n.to_string()).collect::<Vec<_>>().join(",")).is_err());
    }
}
