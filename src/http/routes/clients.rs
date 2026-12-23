//! `/client-keys`: keys for tools other than Radarr and Sonarr (docs/specs/indexer-proxy.md §5.11).
//! The key is returned once, on create and rotate, and stored encrypted.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use super::valid_id;
use crate::db::clients as db;
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};

const NAME_MAX: usize = 64;
const MAX_INDEXERS: usize = 200;
const MAX_CATEGORIES: usize = 64;

/// What a client may do. The key itself is never listed.
#[derive(Serialize, ToSchema)]
pub struct ClientOut {
    pub id: i64,
    pub name: String,
    /// Off, too, once every indexer it was given has been deleted: it then lists none, and switching
    /// it back on with none chosen gives it every enabled indexer.
    pub enabled: bool,
    /// Indexers it may use; empty = every enabled indexer. Deleted indexers drop out.
    pub indexer_ids: Vec<i64>,
    /// Categories it may search; empty = all.
    pub categories: Vec<u32>,
    /// Torrent releases with fewer seeders are left out.
    pub min_seeders: i64,
    pub requests_per_minute: i64,
    pub grabs_per_day: Option<i64>,
    /// Release files it took today (UTC).
    pub grabs_today: i64,
    /// Searches per UTC day; `null`: no limit of its own. Either way its searches leave the share
    /// of an indexer's own daily limit that predatarr keeps for Radarr and Sonarr.
    pub queries_per_day: Option<i64>,
    /// Searches it made today (UTC).
    pub queries_today: i64,
    pub created_at: i64,
    pub rotated_at: Option<i64>,
    pub last_used_at: Option<i64>,
    /// Path of its URL for indexer `<id>`: `/torznab/client/<this id>/<id>`.
    pub path: String,
}

/// A new key, shown once.
#[derive(Serialize, ToSchema)]
pub struct ClientCreated {
    pub client: ClientOut,
    /// Enter it as the API key in the tool. It cannot be read again.
    pub key: String,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ClientIn {
    /// 1–64 characters, no control characters, unique.
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Up to 200 indexer ids; every one must exist. Empty = every enabled indexer.
    #[serde(default)]
    pub indexer_ids: Vec<i64>,
    /// Up to 64 category ids.
    #[serde(default)]
    pub categories: Vec<u32>,
    /// 0–1000.
    #[serde(default)]
    pub min_seeders: i64,
    /// 1–600, default 60.
    #[serde(default = "sixty")]
    pub requests_per_minute: i64,
    /// 1–1000000 release downloads per UTC day; omit for none.
    pub grabs_per_day: Option<i64>,
    /// 1–1000000 searches per UTC day; omit for none.
    #[serde(default)]
    pub queries_per_day: Option<i64>,
}

fn yes() -> bool {
    true
}

fn sixty() -> i64 {
    60
}

struct Checked {
    name: String,
    indexers: String,
    categories: String,
}

async fn check(st: &AppState, r: &ClientIn) -> Result<Checked, ApiError> {
    let name = r.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return Err(ApiError::invalid("The name must be 1–64 characters without control characters."));
    }
    if r.indexer_ids.len() > MAX_INDEXERS || r.indexer_ids.iter().any(|i| *i < 1) {
        return Err(ApiError::invalid("Choose at most 200 indexers."));
    }
    let mut ids = r.indexer_ids.clone();
    ids.sort_unstable();
    ids.dedup();
    // An unknown id is refused, not dropped: dropping the last one would leave the empty list, all.
    let known = crate::db::indexers::ids(&st.db).await?;
    if ids.iter().any(|i| !known.contains(i)) {
        return Err(ApiError::invalid("One of the indexers does not exist."));
    }
    if r.categories.len() > MAX_CATEGORIES || r.categories.iter().any(|c| !(1..=999_999).contains(c)) {
        return Err(ApiError::invalid("Give at most 64 category ids between 1 and 999999."));
    }
    let mut cats = r.categories.clone();
    cats.sort_unstable();
    cats.dedup();
    if !(0..=1000).contains(&r.min_seeders) {
        return Err(ApiError::invalid("Minimum seeders is 0–1000."));
    }
    if !(1..=600).contains(&r.requests_per_minute) {
        return Err(ApiError::invalid("Requests per minute is 1–600."));
    }
    if r.grabs_per_day.is_some_and(|g| !(1..=1_000_000).contains(&g)) {
        return Err(ApiError::invalid("Downloads per day is 1–1000000, or empty for no limit."));
    }
    if r.queries_per_day.is_some_and(|q| !(1..=1_000_000).contains(&q)) {
        return Err(ApiError::invalid("Searches per day is 1–1000000, or empty for no limit."));
    }
    Ok(Checked {
        name,
        indexers: serde_json::to_string(&ids).map_err(ApiError::internal)?,
        categories: serde_json::to_string(&cats).map_err(ApiError::internal)?,
    })
}

/// `known`: every indexer's id. Ids of deleted indexers are left out, so the list can be saved back;
/// deleting an indexer prunes them anyway (`db::prune_indexers`). A key that named only such ids
/// reads as switched off, never as one for every indexer.
async fn out(st: &AppState, known: &[i64], r: db::ClientRow) -> Result<ClientOut, ApiError> {
    let today = crate::db::indexers::day_of(crate::now());
    // A list that can't be read reaches nothing, so the key reads as switched off.
    let usable = r.usable();
    let named = r.allowed_indexers().unwrap_or_default();
    let indexer_ids: Vec<i64> = named.iter().copied().filter(|i| known.contains(i)).collect();
    let enabled = usable && (named.is_empty() || !indexer_ids.is_empty());
    Ok(ClientOut {
        grabs_today: db::grabs_on(&st.db, r.id, today).await?,
        queries_today: db::queries_on(&st.db, r.id, today).await?,
        queries_per_day: r.queries_per_day,
        indexer_ids,
        categories: r.allowed_categories().unwrap_or_default(),
        path: format!("/torznab/client/{}", r.id),
        id: r.id,
        name: r.name,
        enabled,
        min_seeders: r.min_seeders,
        requests_per_minute: r.requests_per_minute,
        grabs_per_day: r.grabs_per_day,
        created_at: r.created_at,
        rotated_at: r.rotated_at,
        last_used_at: r.last_used_at,
    })
}

async fn audit(
    st: &AppState,
    p: &Principal,
    action: &str,
    id: i64,
    detail: serde_json::Value,
) -> Result<(), sqlx::Error> {
    crate::db::auth::audit(&st.db, crate::now(), &p.actor(), action, Some(&format!("client:{id}")), detail).await
}

#[utoipa::path(get, path = "/api/v1/client-keys", tag = "indexers", responses((status = 200, body = Vec<ClientOut>)))]
pub async fn list_clients(State(st): State<AppState>, _: Principal) -> Result<Json<Vec<ClientOut>>, ApiError> {
    let known = crate::db::indexers::ids(&st.db).await?;
    let mut v = Vec::new();
    for r in db::list(&st.db).await? {
        v.push(out(&st, &known, r).await?);
    }
    Ok(Json(v))
}

#[utoipa::path(
    post, path = "/api/v1/client-keys", tag = "indexers", request_body = ClientIn,
    responses((status = 201, body = ClientCreated), (status = 400, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn create_client(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<ClientIn>,
) -> Result<(StatusCode, Json<ClientCreated>), ApiError> {
    let c = check(&st, &req).await?;
    if db::name_taken(&st.db, &c.name, None).await? {
        return Err(name_taken());
    }
    let key = crate::secrets::random_token();
    let settings = db::ClientSettings {
        name: &c.name,
        enabled: req.enabled,
        indexer_ids: &c.indexers,
        categories: &c.categories,
        min_seeders: req.min_seeders,
        requests_per_minute: req.requests_per_minute,
        grabs_per_day: req.grabs_per_day,
        queries_per_day: req.queries_per_day,
    };
    let id = super::name_clash(
        db::insert(&st.db, &settings, |id| st.key.encrypt(key.as_bytes(), &db::key_aad(id)), crate::now()).await,
        name_taken,
    )?
    .ok_or(ApiError::invalid("predatarr holds at most 200 client keys: delete one first."))?;
    audit(&st, &principal, "client_key_created", id, json!({ "name": c.name })).await?;
    let row = db::get(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    let known = crate::db::indexers::ids(&st.db).await?;
    Ok((StatusCode::CREATED, Json(ClientCreated { client: out(&st, &known, row).await?, key })))
}

#[utoipa::path(
    put, path = "/api/v1/client-keys/{id}", tag = "indexers", params(("id" = i64, Path)), request_body = ClientIn,
    responses((status = 200, body = ClientOut), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)),
)]
pub async fn update_client(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<ClientIn>,
) -> Result<Json<ClientOut>, ApiError> {
    let id = valid_id(id)?;
    db::get(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    let c = check(&st, &req).await?;
    if db::name_taken(&st.db, &c.name, Some(id)).await? {
        return Err(name_taken());
    }
    let settings = db::ClientSettings {
        name: &c.name,
        enabled: req.enabled,
        indexer_ids: &c.indexers,
        categories: &c.categories,
        min_seeders: req.min_seeders,
        requests_per_minute: req.requests_per_minute,
        grabs_per_day: req.grabs_per_day,
        queries_per_day: req.queries_per_day,
    };
    super::name_clash(db::update(&st.db, id, &settings).await, name_taken)?;
    audit(&st, &principal, "client_key_updated", id, json!({ "enabled": req.enabled })).await?;
    let row = db::get(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    let known = crate::db::indexers::ids(&st.db).await?;
    Ok(Json(out(&st, &known, row).await?))
}

#[utoipa::path(
    post, path = "/api/v1/client-keys/{id}/rotate", tag = "indexers", params(("id" = i64, Path)),
    responses((status = 200, body = ClientCreated), (status = 404, body = ErrorBody)),
)]
pub async fn rotate_client(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<Json<ClientCreated>, ApiError> {
    let id = valid_id(id)?;
    db::get(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    let key = crate::secrets::random_token();
    db::set_key(&st.db, id, &st.key.encrypt(key.as_bytes(), &db::key_aad(id)), crate::now()).await?;
    audit(&st, &principal, "client_key_rotated", id, json!({})).await?;
    let row = db::get(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    let known = crate::db::indexers::ids(&st.db).await?;
    Ok(Json(ClientCreated { client: out(&st, &known, row).await?, key }))
}

#[utoipa::path(
    delete, path = "/api/v1/client-keys/{id}", tag = "indexers", params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_client(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let id = valid_id(id)?;
    let row = db::get(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    db::delete(&st.db, id).await?;
    audit(&st, &principal, "client_key_deleted", id, json!({ "name": row.name })).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn name_taken() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "name_taken", "A client with that name exists.")
}
