//! `/instances/{id}/group-blocks` and `/group-blocks/{id}`: the release groups left out for a title
//! after an upgrade loop, and lifting one (docs/specs/indexer-proxy.md §5.10).

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::{IntoParams, ToSchema};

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

/// One page of the groups left out, and how many there are in all.
#[derive(Serialize, ToSchema)]
pub struct GroupBlockList {
    pub total: i64,
    pub items: Vec<GroupBlockOut>,
}

#[derive(Deserialize, IntoParams)]
pub struct ListQuery {
    /// Rows a page, 1 – 200; 5 when left out.
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// The groups left out for the instance's titles, newest first, a page at a time.
#[utoipa::path(
    get, path = "/api/v1/instances/{id}/group-blocks", tag = "instances", params(("id" = i64, Path), ListQuery),
    responses(
        (status = 200, body = GroupBlockList),
        (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ),
)]
pub async fn list_group_blocks(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
    Query(q): Query<ListQuery>,
) -> Result<Json<GroupBlockList>, ApiError> {
    let limit = q.limit.unwrap_or(5);
    let offset = q.offset.unwrap_or(0);
    if !(1..=200).contains(&limit) || !(0..=1_000_000).contains(&offset) {
        return Err(ApiError::invalid("The limit must be 1 – 200 and the offset 0 or more."));
    }
    let inst = load(&st, id).await?;
    let (rows, total) = db::page_of_instance(&st.db, inst.id, crate::now(), limit, offset).await?;
    let items = rows
        .into_iter()
        .map(|r| GroupBlockOut {
            id: r.block.id,
            kind: r.block.kind,
            arr_id: r.block.arr_id,
            title: r.title,
            release_group: r.block.release_group,
            imports: r.block.imports,
            created_at: r.block.created_at,
            expires_at: r.block.expires_at,
        })
        .collect();
    Ok(Json(GroupBlockList { total, items }))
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
