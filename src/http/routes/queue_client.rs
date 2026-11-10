//! `/instances/{id}/queue-client`: link a saved download client to an instance and read its queue,
//! read-only (docs/specs/queue-automation.md §5.10).

use axum::Json;
use axum::extract::{Path, State};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;

use super::instances::load;
use crate::db::download_client as cdb;
use crate::db::library as lib;
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::sendto::queue;

#[derive(Serialize, ToSchema)]
pub struct QueueClientOut {
    /// The linked saved download client; `null` when none is.
    pub client_id: Option<i64>,
    pub client_name: Option<String>,
    /// A saved client at the address of one of the *arr's own download clients (same host and
    /// port), to link with one click; `null` when none matches or the *arr could not be read.
    pub suggested_client_id: Option<i64>,
    /// When the queue was read (Unix seconds).
    pub read_at: Option<i64>,
    /// Why the last read failed: `unreachable`, `timeout`, `auth_failed`, `protocol`…
    pub error: Option<String>,
    pub paused: Option<bool>,
    /// `paused` or `disk_full` when the client holds downloads back as a whole.
    pub held: Option<String>,
    pub speed_bps: Option<i64>,
    pub free_bytes: Option<i64>,
    pub left_bytes: Option<i64>,
    /// Downloads in its queue.
    pub items: Option<i64>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct QueueClientIn {
    /// A saved download client's id; `null` unlinks.
    pub client_id: Option<i64>,
}

/// The host and port of an address, lowercased.
fn host_port(url: &url::Url) -> Option<(String, u16)> {
    Some((url.host_str()?.to_ascii_lowercase(), url.port_or_known_default()?))
}

/// The host and port an *arr download client entry points at.
fn arr_host_port(entry: &Value) -> Option<(String, u16)> {
    let fields = entry.get("fields")?.as_array()?;
    let field = |name: &str| fields.iter().find(|f| f.get("name").and_then(Value::as_str) == Some(name))?.get("value");
    let host = field("host")?.as_str()?.trim().to_ascii_lowercase();
    let port = u16::try_from(field("port")?.as_i64()?).ok()?;
    (!host.is_empty()).then_some((host, port))
}

/// A saved client whose address is one of the *arr's own download clients.
async fn suggest(st: &AppState, inst: &lib::InstanceRow) -> Option<i64> {
    let client = crate::hunt::sync::client_for(st.hunt.deps(), inst).ok()?;
    let entries: Vec<Value> = client.get("/api/v3/downloadclient", &[]).await.ok()?;
    let theirs: Vec<(String, u16)> = entries.iter().filter_map(arr_host_port).collect();
    let saved = cdb::list(&st.db).await.ok()?;
    saved.into_iter().filter(|c| c.enabled).find_map(|c| {
        let url = url::Url::parse(&c.base_url).ok()?;
        theirs.contains(&host_port(&url)?).then_some(c.id)
    })
}

async fn out(st: &AppState, inst: &lib::InstanceRow, read: bool) -> Result<QueueClientOut, ApiError> {
    let now = crate::now();
    let linked = lib::queue_client(&st.db, inst.id).await?;
    let row = match linked {
        Some(id) => cdb::get(&st.db, id).await?,
        None => None,
    };
    let reading = if read { queue::refresh(st.hunt.deps(), inst.id, now).await? } else { None };
    let reading =
        reading.or_else(|| queue::last(inst.id)).filter(|r| row.as_ref().is_some_and(|c| c.id == r.client_id));
    let ok = reading.as_ref().and_then(|r| r.result.as_ref().ok());
    Ok(QueueClientOut {
        client_id: row.as_ref().map(|c| c.id),
        client_name: row.as_ref().map(|c| c.name.clone()),
        suggested_client_id: if row.is_none() { suggest(st, inst).await } else { None },
        read_at: reading.as_ref().map(|r| r.at),
        error: reading.as_ref().and_then(|r| r.result.as_ref().err()).map(|c| (*c).to_owned()),
        paused: ok.map(|q| q.paused),
        held: ok.and_then(queue::held).map(str::to_owned),
        speed_bps: ok.map(|q| q.speed_bps),
        free_bytes: ok.and_then(|q| q.free_bytes),
        left_bytes: ok.map(|q| q.left_bytes),
        items: ok.map(|q| q.slots.len() as i64),
    })
}

/// The linked client and its queue, read now.
#[utoipa::path(
    get, path = "/api/v1/instances/{id}/queue-client", tag = "queue", params(("id" = i64, Path)),
    responses((status = 200, body = QueueClientOut), (status = 404, body = ErrorBody)),
)]
pub async fn get_queue_client(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<QueueClientOut>, ApiError> {
    let inst = load(&st, id).await?;
    Ok(Json(out(&st, &inst, true).await?))
}

/// Link a saved download client to the instance (or unlink it), then read its queue.
#[utoipa::path(
    put, path = "/api/v1/instances/{id}/queue-client", tag = "queue", params(("id" = i64, Path)),
    request_body = QueueClientIn,
    responses((status = 200, body = QueueClientOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn put_queue_client(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<QueueClientIn>,
) -> Result<Json<QueueClientOut>, ApiError> {
    let inst = load(&st, id).await?;
    if req.client_id.is_some_and(|c| c <= 0) || !lib::set_queue_client(&st.db, inst.id, req.client_id).await? {
        return Err(ApiError::invalid("No saved download client has that id."));
    }
    crate::db::auth::audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "instance_queue_client_set",
        Some(&format!("instance:{}", inst.id)),
        json!({ "client_id": req.client_id }),
    )
    .await?;
    Ok(Json(out(&st, &inst, true).await?))
}

/// The same, without reading anything: for the AI API, which must not call out.
pub async fn ai_queue_client(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<QueueClientOut>, ApiError> {
    let inst = load(&st, id).await?;
    let mut o = out(&st, &inst, false).await?;
    o.suggested_client_id = None;
    Ok(Json(o))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrs_client_entry_is_matched_by_host_and_port() {
        let entry = json!({ "fields": [ { "name": "host", "value": "SABnzbd" }, { "name": "port", "value": 8080 } ] });
        assert_eq!(arr_host_port(&entry), Some(("sabnzbd".into(), 8080)));
        assert_eq!(host_port(&url::Url::parse("http://sabnzbd:8080/sab").unwrap()), Some(("sabnzbd".into(), 8080)));
        assert_eq!(host_port(&url::Url::parse("https://nzbget.lan").unwrap()), Some(("nzbget.lan".into(), 443)));
        assert_eq!(arr_host_port(&json!({ "fields": [] })), None);
    }
}
