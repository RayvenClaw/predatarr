//! `/api/v1/instances/{id}/health`: the *arr's own health checks (docs/specs/arr-health.md §6).
//! Read-only: nothing is written to the *arr.

use axum::Json;
use axum::extract::{Path, State};
use serde::Serialize;
use utoipa::ToSchema;

use super::instances::load;
use crate::arrcfg::{self, health};
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState, ErrorBody};

/// A list younger than this is answered as stored.
const FRESH_SECS: i64 = 60;

#[derive(Serialize, ToSchema)]
pub struct HealthCheck {
    pub source: String,
    /// `notice`, `warning` or `error`.
    #[serde(rename = "type")]
    pub kind: String,
    pub message: String,
    pub wiki_url: Option<String>,
    /// What it breaks for predatarr: `search`, `download`, `import` or `other`.
    pub affects: String,
}

#[derive(Serialize, ToSchema)]
pub struct HealthOut {
    pub fetched_at: Option<i64>,
    pub last_error: Option<String>,
    pub items: Vec<HealthCheck>,
    /// Automatic searches are held back while `IndexerSearchCheck` is listed, or while no download
    /// client works (and the gates are on).
    pub gate: bool,
    /// Why: `indexers` or `download_client`.
    pub gate_reason: Option<String>,
}

#[utoipa::path(
    get, path = "/api/v1/instances/{id}/health", tag = "instances", params(("id" = i64, Path)),
    responses((status = 200, body = HealthOut), (status = 404, body = ErrorBody)),
)]
pub async fn instance_health(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<HealthOut>, ApiError> {
    let inst = load(&st, id).await?;
    let deps = st.hunt.deps();
    let (_, row) = arrcfg::stored_health(deps, inst.id).await.map_err(|_| ApiError::INTERNAL)?;
    let now = crate::now();
    let stale = row.as_ref().and_then(|r| r.fetched_at).is_none_or(|t| now - t >= FRESH_SECS);
    // One live read per instance and period, whoever asks: several open tabs each read the *arr,
    // and while it was down every poll waited on another read that failed.
    if stale
        && inst.enabled
        && inst.paused_reason.is_none()
        && st.recent.due(crate::http::auth::Noted::HealthRefresh(inst.id), FRESH_SECS, now)
    {
        // A failed read keeps the last list; the error is in the answer.
        if let Ok(client) = crate::hunt::sync::client_for(deps, &inst) {
            let _ = arrcfg::refresh_health(deps, inst.id, &client).await;
        }
    }
    let (items, row) = arrcfg::stored_health(deps, inst.id).await.map_err(|_| ApiError::INTERNAL)?;
    let settings = crate::settings::InstanceSettings::from_db(&inst.settings_json);
    Ok(Json(HealthOut {
        fetched_at: row.as_ref().and_then(|r| r.fetched_at),
        last_error: row.and_then(|r| r.last_error),
        gate: health::gate(&items, &settings).is_some(),
        gate_reason: health::gate(&items, &settings).map(|g| g.as_str().to_owned()),
        items: items
            .into_iter()
            .map(|i| HealthCheck {
                affects: health::affects(&i.source).to_owned(),
                source: i.source,
                kind: i.kind,
                message: i.message,
                wiki_url: i.wiki_url,
            })
            .collect(),
    }))
}
