//! `/instances/{id}/group-blocks` and `/group-blocks/{id}`: the release groups left out for a title
//! after an upgrade loop, and lifting one (docs/specs/indexer-proxy.md §5.10).

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Serialize;
use serde_json::json;
use utoipa::ToSchema;

use super::instances::load;
use super::valid_id;
use crate::db::group_block as db;
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState, ErrorBody};

/// A group left out for one movie or series.
#[derive(Serialize, ToSchema)]
pub struct GroupBlockOut {
    pub id: i64,
    /// `movie` or `series`.
    pub kind: String,
    /// The *arr's id of the movie or series.
    pub arr_id: i64,
    /// Its title, when the library has it.
    pub title: Option<String>,
    pub release_group: String,
    /// Imports of the looping item that brought the block.
    pub imports: i64,
    pub created_at: i64,
    /// Unix seconds: when the group is let through again.
    pub expires_at: i64,
}

async fn out(st: &AppState, r: db::BlockRow) -> Result<GroupBlockOut, ApiError> {
    let title: Option<String> =
        sqlx::query_scalar("SELECT title FROM media_title WHERE instance_id = ? AND kind = ? AND arr_id = ?")
            .bind(r.instance_id)
            .bind(&r.kind)
            .bind(r.arr_id)
            .fetch_optional(&st.db)
            .await?;
    Ok(GroupBlockOut {
        id: r.id,
        kind: r.kind,
        arr_id: r.arr_id,
        title,
        release_group: r.release_group,
        imports: r.imports,
        created_at: r.created_at,
        expires_at: r.expires_at,
    })
}

/// The groups left out for the instance's titles, newest first.
#[utoipa::path(
    get, path = "/api/v1/instances/{id}/group-blocks", tag = "instances", params(("id" = i64, Path)),
    responses((status = 200, body = Vec<GroupBlockOut>), (status = 404, body = ErrorBody)),
)]
pub async fn list_group_blocks(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<Vec<GroupBlockOut>>, ApiError> {
    let inst = load(&st, id).await?;
    let mut out_rows = Vec::new();
    for r in db::of_instance(&st.db, inst.id, crate::now()).await? {
        out_rows.push(out(&st, r).await?);
    }
    Ok(Json(out_rows))
}

/// Let a group through again for its title.
#[utoipa::path(
    delete, path = "/api/v1/group-blocks/{id}", tag = "instances", params(("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)),
)]
pub async fn delete_group_block(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let row = db::get(&st.db, valid_id(id)?).await?.ok_or(ApiError::NOT_FOUND)?;
    if !db::delete(&st.db, row.id).await? {
        return Err(ApiError::NOT_FOUND);
    }
    st.titles.forget_blocks();
    crate::db::auth::audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "group_block_lifted",
        Some(&format!("instance:{}", row.instance_id)),
        json!({ "kind": row.kind, "arr_id": row.arr_id, "group": row.release_group }),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
