//! `/hunts` (Activity), `/logs` and the `/events` stream (SPEC §7.5).

use std::collections::HashMap;
use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use axum::response::IntoResponse;
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use futures_util::stream;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::sync::watch;
use tokio::time::{Instant, Interval, MissedTickBehavior};
use utoipa::{IntoParams, ToSchema};

use crate::db::hunts::{self as hdb, HuntRow};
use crate::db::library as db;
use crate::discover::service::DiscoveryEvent;
use crate::http::auth::{Principal, still_valid};
use crate::http::{ApiError, AppState, ErrorBody};
use crate::hunt::Event;
use crate::logs::{LogBuffer, LogEntry, parse_level};

const HUNT_STATES: &[&str] =
    &["dispatching", "dispatched", "completed", "failed", "aborted", "dispatch_failed", "dispatch_unknown"];
const ITEMS_SHOWN: usize = 25;
/// The event stream's keep-alive; the client treats 45 s of silence as a dead stream.
const PING_EVERY: Duration = Duration::from_secs(15);

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct HuntQuery {
    pub instance: Option<i64>,
    /// Only hunts that covered this item.
    pub item: Option<i64>,
    /// Comma-separated hunt states.
    pub state: Option<String>,
    /// Return hunts older than this id.
    pub before: Option<i64>,
    /// 1–200, default 50.
    pub limit: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct HuntItem {
    pub id: i64,
    pub title: String,
    pub season: Option<i64>,
    pub episode: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct HuntOut {
    pub id: i64,
    pub instance_id: i64,
    pub instance_name: String,
    /// MoviesSearch, EpisodeSearch, SeasonSearch, RescanMovie or RescanSeries.
    pub command: String,
    /// `auto` or `manual`.
    pub trigger: String,
    pub state: String,
    pub search_units: i64,
    pub item_count: usize,
    /// The first 25 items.
    pub items: Vec<HuntItem>,
    pub season: Option<i64>,
    pub created_at: i64,
    pub dispatched_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub outcome: HuntOutcome,
}

/// What a hunt achieved, filled in when it finishes.
#[derive(Debug, Default, Serialize, Deserialize, ToSchema)]
pub struct HuntOutcome {
    /// Items the command covered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<usize>,
    /// Of those, still in violation or missing when it finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub still_violating: Option<usize>,
    /// Error code when the *arr refused the command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub(crate) async fn hunt_out(st: &AppState, rows: Vec<HuntRow>) -> Result<Vec<HuntOut>, ApiError> {
    let names: HashMap<i64, String> = db::list_instances(&st.db).await?.into_iter().map(|i| (i.id, i.name)).collect();
    let rows: Vec<(Vec<i64>, HuntRow)> = rows.into_iter().map(|h| (h.item_ids(), h)).collect();
    // One titles query for the whole page: at most 200 hunts × 25 items, far below
    // SQLite's limit on bound values.
    let mut shown: Vec<i64> = rows.iter().flat_map(|(ids, _)| ids.iter().take(ITEMS_SHOWN).copied()).collect();
    shown.sort_unstable();
    shown.dedup();
    let titles: HashMap<i64, (String, Option<i64>, Option<i64>)> =
        hdb::titles(&st.db, &shown).await?.into_iter().map(|(id, t, s, e)| (id, (t, s, e))).collect();
    let mut out = Vec::with_capacity(rows.len());
    for (ids, h) in rows {
        // In the hunt's order; items deleted since are left out.
        let items: Vec<HuntItem> = ids
            .iter()
            .take(ITEMS_SHOWN)
            .filter_map(|id| {
                let (title, season, episode) = titles.get(id)?;
                Some(HuntItem { id: *id, title: title.clone(), season: *season, episode: *episode })
            })
            .collect();
        out.push(HuntOut {
            id: h.id,
            instance_id: h.instance_id,
            instance_name: names.get(&h.instance_id).cloned().unwrap_or_default(),
            item_count: ids.len(),
            items,
            season: h.season,
            outcome: serde_json::from_str(&h.outcome_json).unwrap_or_default(),
            command: h.command,
            trigger: h.trigger,
            state: h.state,
            search_units: h.search_units,
            created_at: h.created_at,
            dispatched_at: h.dispatched_at,
            finished_at: h.finished_at,
        });
    }
    Ok(out)
}

/// Search and rescan commands predatarr sent, newest first.
#[utoipa::path(
    get, path = "/api/v1/hunts", tag = "hunts", params(HuntQuery),
    responses((status = 200, body = [HuntOut]), (status = 400, body = ErrorBody)),
)]
pub async fn list_hunts(
    State(st): State<AppState>,
    _: Principal,
    Query(q): Query<HuntQuery>,
) -> Result<Json<Vec<HuntOut>>, ApiError> {
    let limit = q.limit.unwrap_or(50);
    if !(1..=200).contains(&limit) {
        return Err(ApiError::invalid("limit must be 1–200."));
    }
    let states: Vec<&str> = match q.state.as_deref().filter(|s| !s.is_empty()) {
        None => vec![],
        Some(s) => s
            .split(',')
            .take(8)
            .map(|x| {
                HUNT_STATES.iter().copied().find(|h| *h == x.trim()).ok_or(ApiError::invalid("Unknown hunt state."))
            })
            .collect::<Result<_, _>>()?,
    };
    let rows = hdb::list_hunts(&st.db, q.instance, q.item, &states, q.before, limit).await?;
    Ok(Json(hunt_out(&st, rows).await?))
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct LogQuery {
    /// Minimum level: error, warn, info (default), debug, trace.
    pub level: Option<String>,
    /// Substring search, at most 200 characters.
    pub q: Option<String>,
    /// Only entries with a larger `seq`.
    pub after: Option<u64>,
    /// 1–1000, default 200.
    pub limit: Option<usize>,
}

/// The newest log entries (an in-memory ring of 10 000).
#[utoipa::path(
    get, path = "/api/v1/logs", tag = "logs", params(LogQuery),
    responses((status = 200, body = [LogEntry]), (status = 400, body = ErrorBody)),
)]
pub async fn list_logs(_: Principal, Query(q): Query<LogQuery>) -> Result<Json<Vec<LogEntry>>, ApiError> {
    let level = parse_level(q.level.as_deref().unwrap_or("info")).ok_or(ApiError::invalid("Unknown log level."))?;
    let limit = q.limit.unwrap_or(200);
    if !(1..=1000).contains(&limit) {
        return Err(ApiError::invalid("limit must be 1–1000."));
    }
    let search = q.q.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if search.is_some_and(|s| s.chars().count() > 200) {
        return Err(ApiError::invalid("q must be at most 200 characters."));
    }
    Ok(Json(LogBuffer::global().query(level, search, q.after, limit)))
}

fn sse_event(e: &Event) -> SseEvent {
    let (name, data) = match e {
        Event::InstanceStatus { instance_id } => ("instance.status", serde_json::json!({ "instance_id": instance_id })),
        Event::SyncProgress { instance_id, phase, done, total } => (
            "sync.progress",
            serde_json::json!({ "instance_id": instance_id, "phase": phase, "done": done, "total": total }),
        ),
        Event::ItemsUpdated { instance_id } => ("item.updated", serde_json::json!({ "instance_id": instance_id })),
        Event::HuntUpdated { instance_id, hunt_id } => {
            ("hunt.updated", serde_json::json!({ "instance_id": instance_id, "hunt_id": hunt_id }))
        }
        Event::QueueUpdated { instance_id } => ("queue.updated", serde_json::json!({ "instance_id": instance_id })),
    };
    SseEvent::default().event(name).data(data.to_string())
}

/// What one `/events` stream listens to.
struct Feed {
    hunt: broadcast::Receiver<Event>,
    log: broadcast::Receiver<LogEntry>,
    disc: broadcast::Receiver<DiscoveryEvent>,
    shutdown: watch::Receiver<bool>,
    /// The stream authenticated once; it ends when its session or API key no longer holds.
    recheck: Interval,
    st: AppState,
    headers: HeaderMap,
    principal: Principal,
}

impl Feed {
    /// The next event to send, or `None` when the stream ends.
    async fn next(&mut self) -> Option<SseEvent> {
        loop {
            tokio::select! {
                // A graceful shutdown waits for every response to finish, this one included.
                // (The block drops the watch guard, which must not live across an await.)
                _ = async { self.shutdown.wait_for(|down| *down).await.is_ok() } => return None,
                _ = self.recheck.tick() => match still_valid(&self.st, &self.headers, &self.principal).await {
                    Ok(true) => continue,
                    // Revoked, expired or signed out (or the check failed): a reconnect re-authenticates.
                    Ok(false) | Err(_) => return None,
                },
                e = self.hunt.recv() => match e {
                    Ok(e) => return Some(sse_event(&e)),
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return None,
                },
                l = self.log.recv() => match l {
                    Ok(entry) if entry.level != "debug" && entry.level != "trace" => {
                        let data = serde_json::to_string(&entry).unwrap_or_default();
                        return Some(SseEvent::default().event("log").data(data));
                    }
                    Ok(_) | Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return None,
                },
                d = self.disc.recv() => match d {
                    Ok(d) => {
                        let data = serde_json::to_string(&d).unwrap_or_default();
                        return Some(SseEvent::default().event("discovery.updated").data(data));
                    }
                    // A missed update only means one extra refetch later.
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return None,
                },
            }
        }
    }
}

/// Live updates: `item.updated`, `hunt.updated`, `queue.updated`, `sync.progress`,
/// `instance.status`, `discovery.updated`, and `log` (info and above).
#[utoipa::path(
    get, path = "/api/v1/events", tag = "events",
    responses((status = 200, content_type = "text/event-stream", description = "Server-sent events")),
)]
pub async fn events(State(st): State<AppState>, principal: Principal, headers: HeaderMap) -> impl IntoResponse {
    let mut recheck = tokio::time::interval_at(Instant::now() + st.stream_recheck, st.stream_recheck);
    recheck.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let feed = Feed {
        hunt: st.hunt.events.subscribe(),
        log: LogBuffer::global().subscribe(),
        disc: st.discover.events.subscribe(),
        shutdown: st.on_shutdown(),
        recheck,
        st,
        headers,
        principal,
    };
    let stream =
        stream::unfold(feed, |mut feed| async move { feed.next().await.map(|e| (Ok::<_, Infallible>(e), feed)) });
    // nginx (and the proxies built on it) buffers proxied bodies unless the upstream opts out.
    let unbuffered = [(HeaderName::from_static("x-accel-buffering"), HeaderValue::from_static("no"))];
    (unbuffered, Sse::new(stream).keep_alive(keep_alive(PING_EVERY)))
}

/// A named `ping` (data `{}`) after `every` without an event. A comment, the default, never
/// reaches script, so the client could not tell a quiet stream from a dead one.
fn keep_alive(every: Duration) -> KeepAlive {
    KeepAlive::new().interval(every).event(SseEvent::default().event("ping").data("{}"))
}

#[cfg(test)]
mod tests {
    use http_body_util::BodyExt;

    use super::*;

    #[tokio::test]
    async fn a_quiet_stream_pings() {
        let quiet = stream::pending::<Result<SseEvent, Infallible>>();
        let mut body = Sse::new(quiet).keep_alive(keep_alive(Duration::from_millis(20))).into_response().into_body();
        for _ in 0..2 {
            let frame = body.frame().await.unwrap().unwrap().into_data().unwrap();
            assert_eq!(frame, "event: ping\ndata: {}\n\n");
        }
    }
}
