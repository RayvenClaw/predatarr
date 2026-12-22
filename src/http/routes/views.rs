//! `/views`: Findings filters a person saved under a name (SPEC §9.2.1).

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::valid_id;
use crate::db::views::{self as db, NewView, Saved, ViewRow};
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};

const NAME_MAX: usize = 40;
const QUERY_MAX: usize = 1000;

#[derive(Serialize, ToSchema)]
pub struct SavedView {
    pub id: i64,
    pub name: String,
    /// The Findings page's query string, without its `?`.
    pub query: String,
    /// Listed in the sidebar.
    pub sidebar: bool,
    /// Shown with its count on the dashboard.
    pub dashboard: bool,
}

impl From<ViewRow> for SavedView {
    fn from(v: ViewRow) -> Self {
        Self { id: v.id, name: v.name, query: v.query, sidebar: v.sidebar, dashboard: v.dashboard }
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveView {
    /// 1–40 characters, one view per name.
    pub name: String,
    /// At most 1000 characters of a query string: letters, digits and `-._~%+=&,:`.
    pub query: String,
    #[serde(default)]
    pub sidebar: bool,
    #[serde(default)]
    pub dashboard: bool,
}

impl SaveView {
    fn checked(&self) -> Result<NewView<'_>, ApiError> {
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
            return Err(ApiError::invalid("The name must be 1–40 characters without control characters."));
        }
        let ok = |b: u8| b.is_ascii_alphanumeric() || b"-._~%+=&,:*".contains(&b);
        if self.query.len() > QUERY_MAX || !self.query.bytes().all(ok) {
            return Err(ApiError::invalid("The view holds a filter that cannot be saved."));
        }
        Ok(NewView { name, query: &self.query, sidebar: self.sidebar, dashboard: self.dashboard })
    }
}

fn saved(done: Saved) -> Result<i64, ApiError> {
    match done {
        Saved::Done(id) => Ok(id),
        Saved::Missing => Err(ApiError::NOT_FOUND),
        Saved::Taken => Err(ApiError::new(StatusCode::CONFLICT, "name_taken", "A view with this name exists.")),
        Saved::Full => Err(ApiError::invalid("You have 50 saved views: delete one first.")),
    }
}

/// The caller's saved views, by name.
#[utoipa::path(get, path = "/api/v1/views", tag = "items", responses((status = 200, body = [SavedView])))]
pub async fn list_views(State(st): State<AppState>, me: Principal) -> Result<Json<Vec<SavedView>>, ApiError> {
    Ok(Json(db::list(&st.db, &me.actor()).await?.into_iter().map(SavedView::from).collect()))
}

/// Save a Findings filter under a name, for the caller alone.
#[utoipa::path(
    post, path = "/api/v1/views", tag = "items", request_body = SaveView,
    responses((status = 201, body = SavedView), (status = 400, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn create_view(
    State(st): State<AppState>,
    me: Principal,
    ApiJson(req): ApiJson<SaveView>,
) -> Result<(StatusCode, Json<SavedView>), ApiError> {
    let v = req.checked()?;
    let id = saved(db::insert(&st.db, &me.actor(), &v, crate::now()).await?)?;
    Ok((StatusCode::CREATED, Json(out(id, &v))))
}

fn out(id: i64, v: &NewView<'_>) -> SavedView {
    SavedView { id, name: v.name.into(), query: v.query.into(), sidebar: v.sidebar, dashboard: v.dashboard }
}

/// Replace one of the caller's views.
#[utoipa::path(
    put, path = "/api/v1/views/{id}", tag = "items", params(("id" = i64, Path)), request_body = SaveView,
    responses((status = 200, body = SavedView), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn update_view(
    State(st): State<AppState>,
    me: Principal,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<SaveView>,
) -> Result<Json<SavedView>, ApiError> {
    let v = req.checked()?;
    let id = saved(db::update(&st.db, &me.actor(), valid_id(id)?, &v).await?)?;
    Ok(Json(out(id, &v)))
}

#[utoipa::path(
    delete, path = "/api/v1/views/{id}", tag = "items", params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_view(
    State(st): State<AppState>,
    me: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    if db::delete(&st.db, &me.actor(), valid_id(id)?).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NOT_FOUND)
    }
}
