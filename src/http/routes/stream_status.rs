//! The Streams page: what is playing, what ended, and how the Usenet providers are doing.
//!
//! Built from the same state as the AI API's `/streams*` and `/usenet/runtime`, but typed and
//! narrower: fixed codes and counters only. A failure's internal `detail` and a provider's last
//! error text stay with the AI API and the log, and no row names a release
//! (docs/specs/streaming.md §13).

use axum::Json;
use axum::extract::State;
use serde::Serialize;
use utoipa::ToSchema;

use super::ai_streams::registry_matches;
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState};
use crate::stream::diag::{Ended, SessionDiag};
use crate::usenet::fetch::ProviderSnapshot;

/// One stream, running or ended.
#[derive(Serialize, ToSchema)]
pub struct StreamRow {
    pub id: String,
    /// `fetching_nzb`, `probing`, `checking`, `opening`, `ready`, `browse` or `failed`.
    pub phase: String,
    pub created_at: i64,
    /// When it ended; absent while it runs.
    pub ended_at: Option<i64>,
    /// `stopped`, `idle`, `left`, `replaced`, `settings_changed`, `access_ended` or `retried`; absent while it runs.
    pub ended_by: Option<String>,
    /// The failure's stable code and the text the player showed.
    pub failure_code: Option<String>,
    pub failure_message: Option<String>,
    pub bytes_read: u64,
    /// How the media is posted: `file`, `split`, `rar`, `7z` or `zip`.
    pub packing: Option<String>,
    /// How much is read from an offline copy on this server instead of Usenet: `all`, `part` or
    /// `none`; absent until the NZB is known.
    pub on_disk: Option<String>,
    /// `ok`, `degraded` or `failed`, once the release was checked.
    pub health: Option<String>,
    /// Started by whoever asks: only those open in the player, every other answers not found.
    pub mine: bool,
}

fn row(s: &SessionDiag, ended: Option<(i64, &str)>, actor: &str) -> StreamRow {
    StreamRow {
        id: s.id.clone(),
        phase: s.phase.to_owned(),
        created_at: s.created_at,
        ended_at: ended.map(|(at, _)| at),
        ended_by: ended.map(|(_, by)| by.to_owned()),
        failure_code: s.failure.as_ref().map(|f| f.code.to_owned()),
        failure_message: s.failure.as_ref().map(|f| f.message.clone()),
        bytes_read: s.bytes_read,
        packing: s.release.as_ref().map(|r| r.packing.to_owned()),
        on_disk: s.on_disk.map(str::to_owned),
        health: s.health.as_ref().map(|h| h.verdict.to_owned()),
        mine: s.owner == actor,
    }
}

/// One provider's pool right now.
#[derive(Serialize, ToSchema)]
pub struct ProviderStatus {
    pub name: String,
    pub in_use: usize,
    pub idle: usize,
    pub max_connections: usize,
    /// `closed` (working), `open` (not asked for now) or `half_open` (trying again).
    pub breaker: String,
    /// While open: milliseconds until it is tried again.
    pub retry_in_ms: Option<u64>,
    /// While a "try later" answer holds back new connections: milliseconds left.
    pub hold_ms: Option<u64>,
    /// How often it answered "try later".
    pub throttled: u64,
    pub dials_ok: u64,
    pub dials_failed: u64,
    pub broken_returns: u64,
    /// When the last connection problem happened. Its text is in the log.
    pub last_error_at: Option<i64>,
    /// Asked only when the primaries lack an article.
    pub backup: bool,
    /// The data quota and what is used of it; absent when none is set.
    pub quota: Option<QuotaStatus>,
}

/// A provider's data quota (docs/specs/streaming.md §37).
#[derive(Serialize, ToSchema)]
pub struct QuotaStatus {
    pub limit_bytes: u64,
    pub used_bytes: u64,
    /// Length of a period, seconds.
    pub period_s: i64,
    /// When the current period began, Unix seconds.
    pub started: i64,
    /// `open`, `near` (stops being a primary) or `spent` (not asked until the period ends).
    pub standing: String,
}

impl From<&ProviderSnapshot> for ProviderStatus {
    fn from(p: &ProviderSnapshot) -> Self {
        Self {
            name: p.name.clone(),
            in_use: p.pool.in_use,
            idle: p.pool.idle,
            max_connections: p.pool.max_connections,
            breaker: p.pool.breaker.to_owned(),
            retry_in_ms: p.pool.breaker_retry_in_ms,
            hold_ms: p.pool.dial_hold_retry_in_ms,
            throttled: p.pool.throttled,
            dials_ok: p.pool.dials_ok,
            dials_failed: p.pool.dials_failed,
            broken_returns: p.pool.broken_returns,
            last_error_at: p.pool.last_error.as_ref().map(|e| e.at),
            backup: p.backup,
            quota: p.quota.as_ref().map(|q| QuotaStatus {
                limit_bytes: q.limit_bytes,
                used_bytes: q.used_bytes,
                period_s: q.period_s,
                started: q.started,
                standing: q.standing.to_owned(),
            }),
        }
    }
}

/// What the fetcher did since the connections were last set up.
#[derive(Serialize, ToSchema)]
pub struct FetchStatus {
    pub fetched: u64,
    pub cache_hits: u64,
    pub missing: u64,
    pub unavailable: u64,
    pub retries: u64,
    /// Times a read waited for a paused provider instead of failing.
    pub waits: u64,
    /// Articles being fetched right now.
    pub in_flight: usize,
    pub cache_bytes: usize,
    pub cache_capacity_bytes: usize,
}

#[derive(Serialize, ToSchema)]
pub struct UsenetStatus {
    /// Connections are set up on the first stream.
    pub built: bool,
    pub built_at: Option<i64>,
    /// The connections use the provider settings saved now; if not, the next start renews them.
    pub matches_settings: bool,
    pub streams_per_user: usize,
    pub streams_total: usize,
    pub providers: Vec<ProviderStatus>,
    pub fetch: Option<FetchStatus>,
    pub running: Vec<StreamRow>,
    /// Newest first, since the server last started: this is kept in memory only.
    pub ended: Vec<StreamRow>,
}

/// Running and ended streams and the provider pools, without names or error texts.
#[utoipa::path(
    get, path = "/api/v1/usenet/status", tag = "usenet",
    responses((status = 200, body = UsenetStatus)),
)]
pub async fn usenet_status(State(st): State<AppState>, p: Principal) -> Result<Json<UsenetStatus>, ApiError> {
    let actor = p.actor();
    let hub = st.streams.diagnostics().await;
    let matches_settings = registry_matches(&st, &hub).await?;
    Ok(Json(UsenetStatus {
        built: hub.built,
        built_at: hub.built_at,
        matches_settings,
        streams_per_user: hub.limits.per_user,
        streams_total: hub.limits.total,
        providers: hub.fetch.iter().flat_map(|f| &f.providers).map(ProviderStatus::from).collect(),
        fetch: hub.fetch.as_ref().map(|f| FetchStatus {
            fetched: f.fetched,
            cache_hits: f.cache_hits,
            missing: f.missing,
            unavailable: f.unavailable,
            retries: f.retries,
            waits: f.waits,
            in_flight: f.in_flight,
            cache_bytes: f.cache_bytes,
            cache_capacity_bytes: f.cache_capacity_bytes,
        }),
        running: hub.sessions.iter().map(|s| row(s, None, &actor)).collect(),
        ended: st.streams.ended(|e: &Ended| row(&e.session, Some((e.ended_at, e.ended_by)), &actor)),
    }))
}
