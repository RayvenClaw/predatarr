//! `/media-servers`: the Jellyfin, Emby and Plex servers told to look at a title again after an
//! import replaced its file (docs/specs/media-servers.md). An address and token are accepted on
//! write and never returned.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use super::valid_id;
use crate::db::auth::audit;
use crate::db::mediaserver::{self as db, NewServer, ServerRow, config_aad};
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::mediaserver::{Server, ServerConfig, ServerKind, explain};

const MAX_SERVERS: i64 = 10;

fn refused(r: db::Refused) -> ApiError {
    match r {
        db::Refused::Full => ApiError::invalid("At most 10 media servers can be set up."),
        db::Refused::NameTaken => {
            ApiError::new(StatusCode::CONFLICT, "name_taken", "Another media server has that name.")
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct MediaServerOut {
    pub id: i64,
    pub name: String,
    pub kind: ServerKind,
    /// The host it is reached at, without port, path or key.
    pub summary: String,
    pub enabled: bool,
    pub allow_http: bool,
    /// Titles it was told to refresh, and titles it did not know.
    pub refreshed: i64,
    pub not_found: i64,
    pub last_ok_at: Option<i64>,
    /// The last round's failure code, until one goes through.
    pub last_error: Option<String>,
    pub last_error_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl From<ServerRow> for MediaServerOut {
    fn from(r: ServerRow) -> Self {
        Self {
            kind: ServerKind::parse(&r.kind).unwrap_or(ServerKind::Jellyfin),
            id: r.id,
            name: r.name,
            summary: r.summary,
            enabled: r.enabled,
            allow_http: r.allow_http,
            refreshed: r.refreshed,
            not_found: r.not_found,
            last_ok_at: r.last_ok_at,
            last_error: r.last_error,
            last_error_at: r.last_error_at,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MediaServerIn {
    pub name: String,
    pub kind: ServerKind,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Allow an `http://` address (a server on your own network). Off: https only.
    #[serde(default)]
    pub allow_http: bool,
    /// Write-only. Required for a new server; omit to keep the stored one.
    pub config: Option<ServerConfig>,
}

fn yes() -> bool {
    true
}

#[derive(Serialize, ToSchema)]
pub struct MediaServerTest {
    pub ok: bool,
    pub code: Option<String>,
    /// What happened, in words that are safe to show.
    pub message: String,
}

async fn load(st: &AppState, id: i64) -> Result<ServerRow, ApiError> {
    db::get(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)
}

fn checked_name(name: &str) -> Result<&str, ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(ApiError::invalid("Give the server a name of 1–64 characters."));
    }
    Ok(name)
}

/// Every media server.
#[utoipa::path(get, path = "/api/v1/media-servers", tag = "media servers", responses((status = 200, body = Vec<MediaServerOut>)))]
pub async fn list_servers(State(st): State<AppState>, _: Principal) -> Result<Json<Vec<MediaServerOut>>, ApiError> {
    Ok(Json(db::list(&st.db).await?.into_iter().map(Into::into).collect()))
}

/// Adds a media server.
#[utoipa::path(
    post, path = "/api/v1/media-servers", tag = "media servers", request_body = MediaServerIn,
    responses((status = 201, body = MediaServerOut), (status = 400, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn create_server(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(body): ApiJson<MediaServerIn>,
) -> Result<(StatusCode, Json<MediaServerOut>), ApiError> {
    let name = checked_name(&body.name)?;
    let mut config = body.config.ok_or_else(|| ApiError::invalid("Enter the server's address and key."))?;
    config.validate(body.allow_http).map_err(ApiError::invalid)?;
    let summary = config.summary();
    let new = NewServer {
        name,
        kind: body.kind.as_str(),
        summary: &summary,
        enabled: body.enabled,
        allow_http: body.allow_http,
    };
    let now = crate::now();
    let id = db::insert(&st.db, &new, MAX_SERVERS, |id| st.key.encrypt(&config.to_json(), &config_aad(id)), now)
        .await?
        .map_err(refused)?;
    audit(
        &st.db,
        now,
        &principal.actor(),
        "media_server_created",
        Some(&format!("media_server:{id}")),
        json!({ "name": name, "kind": body.kind.as_str() }),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(load(&st, id).await?.into())))
}

/// Changes a media server. Without `config` the stored one stays, and must still pass under the
/// new `allow_http`.
#[utoipa::path(
    put, path = "/api/v1/media-servers/{id}", tag = "media servers", params(("id" = i64, Path)), request_body = MediaServerIn,
    responses((status = 200, body = MediaServerOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn update_server(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<MediaServerIn>,
) -> Result<Json<MediaServerOut>, ApiError> {
    let row = load(&st, id).await?;
    let name = checked_name(&body.name)?;
    if body.kind.as_str() != row.kind {
        return Err(ApiError::invalid("A media server keeps its kind. Add a new one instead."));
    }
    let (mut config, fresh) = match body.config {
        Some(c) => (c, true),
        None => {
            let plain = st.key.decrypt(&row.config_enc, &config_aad(row.id)).map_err(|_| {
                ApiError::invalid("The stored settings cannot be read with this secret key. Enter them again.")
            })?;
            (ServerConfig::from_json(&plain).ok_or(ApiError::INTERNAL)?, false)
        }
    };
    config.validate(body.allow_http).map_err(ApiError::invalid)?;
    let summary = config.summary();
    let new =
        NewServer { name, kind: &row.kind, summary: &summary, enabled: body.enabled, allow_http: body.allow_http };
    let sealed = fresh.then(|| st.key.encrypt(&config.to_json(), &config_aad(row.id)));
    let now = crate::now();
    let config_part = sealed.as_deref().map(|enc| (enc, summary.as_str()));
    if !db::update(&st.db, row.id, &new, config_part, now).await?.map_err(refused)? {
        return Err(ApiError::NOT_FOUND);
    }
    audit(
        &st.db,
        now,
        &principal.actor(),
        "media_server_updated",
        Some(&format!("media_server:{}", row.id)),
        json!({ "name": name, "settings_changed": fresh }),
    )
    .await?;
    Ok(Json(load(&st, row.id).await?.into()))
}

#[utoipa::path(
    delete, path = "/api/v1/media-servers/{id}", tag = "media servers", params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_server(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let row = load(&st, id).await?;
    if !db::delete(&st.db, row.id).await? {
        return Err(ApiError::NOT_FOUND);
    }
    audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "media_server_deleted",
        Some(&format!("media_server:{}", row.id)),
        json!({ "name": row.name }),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Asks the server something that needs the key, also when it is switched off.
#[utoipa::path(
    post, path = "/api/v1/media-servers/{id}/test", tag = "media servers", params(("id" = i64, Path)),
    responses((status = 200, body = MediaServerTest), (status = 404, body = ErrorBody)),
)]
pub async fn test_server(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<MediaServerTest>, ApiError> {
    let row = load(&st, id).await?;
    let sender = sender(&st);
    let result = match sender.open(&row) {
        None => Err("unreadable"),
        Some((kind, config)) => Server { kind, config: &config, http: &st.http }.check().await,
    };
    let now = crate::now();
    let code = result.err();
    db::record(&st.db, row.id, 0, 0, code, now).await?;
    Ok(Json(match code {
        None => MediaServerTest { ok: true, code: None, message: "The server answers and takes the key.".into() },
        Some(code) => MediaServerTest { ok: false, code: Some(code.into()), message: explain(code).into() },
    }))
}

pub fn sender(st: &AppState) -> crate::mediaserver::Sender {
    crate::mediaserver::Sender { db: st.db.clone(), key: st.key.clone(), http: st.http.clone() }
}
