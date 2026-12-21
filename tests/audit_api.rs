//! `GET /api/v1/audit`: paging and the action, actor and time filters.

use crate::common;

use axum::http::StatusCode;
use common::*;
use predatarr::db::auth::audit;
use serde_json::json;

#[tokio::test]
async fn the_audit_log_filters_by_action_actor_and_time() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let db = &app.state.db;
    sqlx::query("DELETE FROM audit").execute(db).await.unwrap();
    let mut ids = Vec::new();
    for (at, actor, action) in [
        (100, "user:admin", "login"),
        (200, "user:admin", "nzb_library.save"),
        (300, "predatarr", "formats_profile_changed"),
        (400, "user:admin", "nzb_library.move"),
        // `_` must not act as a wildcard: `queue_action_` is no prefix of this.
        (500, "user:admin", "queueXactionXapproved"),
        (600, "user:admin", "queue_action_approved"),
    ] {
        audit(db, at, actor, action, None, json!({})).await.unwrap();
        ids.push(sqlx::query_scalar::<_, i64>("SELECT MAX(id) FROM audit").fetch_one(db).await.unwrap());
    }
    let got = |r: &Resp| r.body.as_array().unwrap().iter().map(|x| x["id"].as_i64().unwrap()).collect::<Vec<_>>();
    let id = |i: usize| ids[i];
    for (query, want) in [
        ("", vec![id(5), id(4), id(3), id(2), id(1), id(0)]),
        ("action=nzb_library.", vec![id(3), id(1)]),
        ("action=login", vec![id(0)]),
        ("action=queue_action_", vec![id(5)]),
        ("actor=predatarr", vec![id(2)]),
        ("actor=user:admin&action=nzb_library.", vec![id(3), id(1)]),
        ("since=300", vec![id(5), id(4), id(3), id(2)]),
        ("since=300&limit=1", vec![id(5)]),
        (&format!("before={}&since=200", id(3)), vec![id(2), id(1)]),
        ("action=nope", vec![]),
    ] {
        let r = app.send(get(&format!("/api/v1/audit?{query}")).cookie(&cookie)).await;
        assert_eq!((r.status, got(&r)), (StatusCode::OK, want), "{query}: {}", r.raw);
    }
    for bad in ["action=", "action=Login", "action=a%25", "actor=", "since=-1", "before=0", "limit=0", "q=x"] {
        let r = app.send(get(&format!("/api/v1/audit?{bad}")).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
}
