//! Log downloads, the stored warnings, and the log level changed at run time (spec §7.14).

use axum::Json;
use axum::extract::{Query, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::{HeaderName, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::{IntoParams, ToSchema};

use super::ai::scrub_entry;
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::logs::{LogBuffer, LogEntry, parse_level};

/// The most a download holds: the whole ring.
const DOWNLOAD_MAX: usize = crate::logs::CAPACITY;

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct DownloadQuery {
    /// Minimum level: error, warn, info (default), debug, trace. Stored logs hold warnings and errors only.
    pub level: Option<String>,
    /// Substring search, at most 200 characters.
    pub q: Option<String>,
    /// `ndjson` (default): one JSON object per line; or `text`.
    pub format: Option<String>,
    /// `memory` (default): the ring since the last start; or `stored`: warnings and errors kept in the database.
    pub source: Option<String>,
}

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct StoredQuery {
    /// `error` or `warn` (default): the minimum level.
    pub level: Option<String>,
    pub q: Option<String>,
    /// Only rows with a smaller `seq`.
    pub before: Option<u64>,
    /// 1–1000, default 200.
    pub limit: Option<usize>,
    /// Only these modules: comma-separated target prefixes, at most 8.
    pub target: Option<String>,
    /// Leave these modules out, as `target` (e.g. a noisy dependency).
    pub skip_target: Option<String>,
    /// Only rows from this time on (Unix seconds).
    pub since: Option<i64>,
    /// Only rows before this time (Unix seconds).
    pub until: Option<i64>,
}

fn search(q: &Option<String>) -> Result<Option<&str>, ApiError> {
    let s = q.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if s.is_some_and(|s| s.chars().count() > 200) {
        return Err(ApiError::invalid("q must be at most 200 characters."));
    }
    Ok(s)
}

/// One line of the text format: time, level, target, message, then the fields as JSON.
fn text_line(e: &LogEntry) -> String {
    let secs = e.ts.div_euclid(1000);
    let ms = e.ts.rem_euclid(1000);
    let stamp = crate::date::format_rfc3339(secs).unwrap_or_else(|| "?".into());
    let stamp = stamp.trim_end_matches('Z');
    let mut line = format!("{stamp}.{ms:03}Z {:<5} {} {}", e.level.to_ascii_uppercase(), e.target, e.message);
    if !e.fields.is_empty() {
        line.push(' ');
        line.push_str(&serde_json::Value::Object(e.fields.clone()).to_string());
    }
    // One entry, one line, whatever a message held.
    line.replace(['\n', '\r'], " ")
}

/// Render entries (already scrubbed) in the chosen format.
pub(crate) fn render(entries: &[LogEntry], text: bool) -> String {
    let mut out = String::new();
    for e in entries {
        if text {
            out.push_str(&text_line(e));
        } else {
            out.push_str(&serde_json::to_string(e).unwrap_or_default());
        }
        out.push('\n');
    }
    out
}

/// The log as a file: the same entries the Logs page shows (or the stored warnings), with
/// credentials replaced by `[redacted]` and the search matched against the scrubbed text.
#[utoipa::path(
    get, path = "/api/v1/logs/download", tag = "logs", params(DownloadQuery),
    responses((status = 200, content_type = "application/x-ndjson"), (status = 400, body = ErrorBody)),
)]
pub async fn download(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<DownloadQuery>,
) -> Result<([(HeaderName, String); 3], String), ApiError> {
    let level = parse_level(q.level.as_deref().unwrap_or("info")).ok_or(ApiError::invalid("Unknown log level."))?;
    let text = match q.format.as_deref().unwrap_or("ndjson") {
        "ndjson" => false,
        "text" => true,
        _ => return Err(ApiError::invalid("format must be ndjson or text.")),
    };
    let search = search(&q.q)?;
    let entries: Vec<LogEntry> = match q.source.as_deref().unwrap_or("memory") {
        "memory" => LogBuffer::global()
            .query_window_as(
                level,
                search,
                None,
                None,
                DOWNLOAD_MAX,
                &Default::default(),
                crate::logs::TimeWindow::ALL,
                super::ai::scrub,
            )
            .iter()
            .map(scrub_entry)
            .collect(),
        "stored" => {
            let rows = crate::db::logs::query(
                &st.db,
                level == tracing::Level::ERROR,
                None,
                None,
                &Default::default(),
                crate::logs::TimeWindow::ALL,
                DOWNLOAD_MAX as i64,
            )
            .await?;
            // Matched here, against the scrubbed text (the rows were scrubbed when written).
            let needle = search.map(str::to_lowercase);
            rows.into_iter()
                .filter(|e| {
                    needle
                        .as_deref()
                        .is_none_or(|n| e.message.to_lowercase().contains(n) || e.target.to_lowercase().contains(n))
                })
                .map(|e| scrub_entry(&e))
                .collect()
        }
        _ => return Err(ApiError::invalid("source must be memory or stored.")),
    };
    let stamp = crate::date::format_rfc3339(crate::now()).unwrap_or_default().replace([':', '-'], "");
    let ext = if text { "log" } else { "ndjson" };
    let headers = [
        (CONTENT_TYPE, if text { "text/plain; charset=utf-8" } else { "application/x-ndjson" }.to_owned()),
        (CONTENT_DISPOSITION, format!("attachment; filename=\"predatarr-logs-{}.{ext}\"", stamp.trim_end_matches('Z'))),
        (HeaderName::from_static("cache-control"), "no-store".to_owned()),
    ];
    Ok((headers, render(&entries, text)))
}

/// Warnings and errors kept across restarts, newest last.
#[utoipa::path(
    get, path = "/api/v1/logs/stored", tag = "logs", params(StoredQuery),
    responses((status = 200, body = [LogEntry]), (status = 400, body = ErrorBody)),
)]
pub async fn stored(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<StoredQuery>,
) -> Result<Json<Vec<LogEntry>>, ApiError> {
    let level = parse_level(q.level.as_deref().unwrap_or("warn")).ok_or(ApiError::invalid("Unknown log level."))?;
    let limit = q.limit.unwrap_or(200);
    if !(1..=1000).contains(&limit) {
        return Err(ApiError::invalid("limit must be 1–1000."));
    }
    let search = search(&q.q)?;
    let before = q.before.map(|b| i64::try_from(b).unwrap_or(i64::MAX));
    let targets = super::hunts::log_targets(q.target.as_deref(), q.skip_target.as_deref())?;
    let span = super::hunts::log_span(q.since, q.until)?;
    let error_only = level == tracing::Level::ERROR;
    Ok(Json(crate::db::logs::query(&st.db, error_only, search, before, &targets, span, limit as i64).await?))
}

#[derive(Serialize, ToSchema)]
pub struct LogLevel {
    /// What is in force: the filter set here, else `default`.
    pub filter: String,
    /// `PREDATARR_LOG`: what predatarr returns to after a restart.
    pub default: String,
    /// Whether a filter set here is in force.
    pub changed: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SetLogLevel {
    /// The same text as `PREDATARR_LOG`: `debug`, or `info,predatarr::usenet=debug`. At most 256
    /// characters. `null` returns to the default.
    pub filter: Option<String>,
}

fn level(st: &AppState) -> LogLevel {
    let active = crate::logger::active_filter();
    LogLevel {
        filter: active.clone().unwrap_or_else(|| st.cfg.log_filter.clone()),
        default: st.cfg.log_filter.clone(),
        changed: active.is_some(),
    }
}

#[utoipa::path(get, path = "/api/v1/logs/level", tag = "logs", responses((status = 200, body = LogLevel)))]
pub async fn get_level(State(st): State<AppState>, _: Principal) -> Json<LogLevel> {
    Json(level(&st))
}

/// Change what is logged, now, until the next restart (then `PREDATARR_LOG` applies again: a debug
/// level left on by mistake does not outlive a restart). Audited.
#[utoipa::path(
    put, path = "/api/v1/logs/level", tag = "logs", request_body = SetLogLevel,
    responses((status = 200, body = LogLevel), (status = 400, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn put_level(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(body): ApiJson<SetLogLevel>,
) -> Result<Json<LogLevel>, ApiError> {
    let text = body.filter.unwrap_or_else(|| st.cfg.log_filter.clone());
    if text.len() > 256 || text.chars().any(char::is_control) {
        return Err(ApiError::invalid("The log level must be at most 256 characters."));
    }
    match crate::logger::reload(&text) {
        Ok(()) => {}
        Err(crate::logger::ReloadError::Unreadable) => {
            return Err(ApiError::invalid("Use a level (error, warn, info, debug, trace) or target=level entries."));
        }
        Err(crate::logger::ReloadError::NoLogger) => {
            return Err(ApiError::new(StatusCode::CONFLICT, "no_logger", "Logging cannot be changed here."));
        }
    }
    crate::db::auth::audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "log_level_changed",
        None,
        json!({ "filter": text }),
    )
    .await?;
    tracing::info!(filter = %text, "the log level was changed");
    Ok(Json(level(&st)))
}
