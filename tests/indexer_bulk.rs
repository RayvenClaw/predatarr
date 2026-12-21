//! Indexer bulk actions and the timed retry of a refused key (indexer-proxy spec §8.2, §10).

use crate::common;

use axum::http::StatusCode;
use common::indexer::*;
use common::*;
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const RSS: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100";

async fn add(s: &Setup, name: &str) -> i64 {
    let r = s
        .app
        .send(
            post(
                "/api/v1/indexers",
                json!({ "name": name, "protocol": "torrent", "base_url": s.upstream.uri(), "allow_http": true, "api_key": UPSTREAM_KEY }),
            )
            .cookie(&s.cookie),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
    r.body["id"].as_i64().unwrap()
}

async fn bulk(s: &Setup, body: serde_json::Value) -> Resp {
    s.app.send(post("/api/v1/indexers/bulk", body).cookie(&s.cookie)).await
}

async fn indexer(s: &Setup, id: i64) -> serde_json::Value {
    s.app.send(get(&format!("/api/v1/indexers/{id}")).cookie(&s.cookie)).await.body
}

#[tokio::test]
async fn several_indexers_are_switched_edited_linked_and_deleted_at_once() {
    let s = setup().await;
    let a = add(&s, "a").await;
    let b = add(&s, "b").await;

    let off = bulk(&s, json!({ "ids": [a, b], "action": "disable" })).await;
    assert_eq!(off.status, StatusCode::OK, "{}", off.raw);
    assert_eq!(off.body["changed"], json!([a, b]));
    assert_eq!(indexer(&s, a).await["enabled"], false);
    assert_eq!(bulk(&s, json!({ "ids": [a], "action": "enable" })).await.status, StatusCode::OK);
    assert_eq!(
        (indexer(&s, a).await["enabled"].clone(), indexer(&s, b).await["enabled"].clone()),
        (json!(true), json!(false))
    );

    let edit =
        bulk(&s, json!({ "ids": [a, b], "action": "edit", "edit": { "priority": 7, "grabs_per_day": 50 } })).await;
    assert_eq!(edit.status, StatusCode::OK, "{}", edit.raw);
    let row = indexer(&s, b).await;
    assert_eq!((row["priority"].as_i64(), row["grabs_per_day"].as_i64()), (Some(7), Some(50)));
    assert_eq!(row["timeout_s"], indexer(&s, s.indexer).await["timeout_s"], "untouched fields stay");
    bulk(&s, json!({ "ids": [b], "action": "edit", "edit": { "grabs_per_day": null } })).await;
    assert!(indexer(&s, b).await["grabs_per_day"].is_null(), "null clears a limit");

    let linked = bulk(&s, json!({ "ids": [a, b, s.indexer], "action": "link_all" })).await;
    assert_eq!(linked.status, StatusCode::OK, "{}", linked.raw);
    assert_eq!(linked.body["links_added"], 2, "the setup's indexer was linked already");
    let links = s.app.send(get(&format!("/api/v1/instances/{}/indexers", s.instance)).cookie(&s.cookie)).await;
    assert_eq!(links.body.as_array().unwrap().len(), 3);

    let gone = bulk(&s, json!({ "ids": [a, b], "action": "delete" })).await;
    assert_eq!(gone.status, StatusCode::OK);
    let list = s.app.send(get("/api/v1/indexers").cookie(&s.cookie)).await;
    assert_eq!(list.body.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn bulk_requests_are_checked() {
    let s = setup().await;
    let bad = [
        json!({ "ids": [], "action": "enable" }),
        json!({ "ids": [0], "action": "enable" }),
        json!({ "ids": (1..=201).collect::<Vec<i64>>(), "action": "enable" }),
        json!({ "ids": [s.indexer], "action": "edit" }),
        json!({ "ids": [s.indexer], "action": "edit", "edit": {} }),
        json!({ "ids": [s.indexer], "action": "edit", "edit": { "priority": 99 } }),
        json!({ "ids": [s.indexer], "action": "enable", "edit": { "priority": 2 } }),
        json!({ "ids": [s.indexer], "action": "explode" }),
    ];
    for body in bad {
        assert_eq!(bulk(&s, body.clone()).await.status, StatusCode::BAD_REQUEST, "{body}");
    }
    assert_eq!(bulk(&s, json!({ "ids": [s.indexer, 999], "action": "delete" })).await.status, StatusCode::NOT_FOUND);
    assert_eq!(indexer(&s, s.indexer).await["name"], "mock", "nothing was deleted");
    let anon = s.app.send(post("/api/v1/indexers/bulk", json!({ "ids": [s.indexer], "action": "delete" }))).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_new_indexer_can_be_linked_to_every_instance() {
    let s = setup().await;
    let r = s
        .app
        .send(
            post(
                "/api/v1/indexers",
                json!({ "name": "linked", "protocol": "torrent", "base_url": s.upstream.uri(), "allow_http": true,
                        "api_key": UPSTREAM_KEY, "link_all": true }),
            )
            .cookie(&s.cookie),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
    let id = r.body["id"].as_i64().unwrap();
    let links = s.app.send(get(&format!("/api/v1/instances/{}/indexers", s.instance)).cookie(&s.cookie)).await;
    assert!(links.body.as_array().unwrap().iter().any(|l| l["indexer_id"] == id), "{}", links.raw);
}

#[tokio::test]
async fn a_refused_key_is_tried_again_later_not_never() {
    let s = setup().await;
    // The indexer's firewall refuses everything for a while.
    let refused = MockServer::start().await;
    Mock::given(method("GET")).and(path("/api")).respond_with(ResponseTemplate::new(403)).mount(&refused).await;
    sqlx::query("UPDATE indexer SET base_url = ? WHERE id = ?")
        .bind(refused.uri())
        .bind(s.indexer)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    s.app.state.indexers.invalidate_auth();
    let r = s.api(RSS).await;
    assert_eq!(r.status, StatusCode::OK);
    let row = indexer(&s, s.indexer).await;
    assert_eq!(row["state"], "disabled", "{row}");
    let now = predatarr::now();
    let until = row["backoff_until"].as_i64().unwrap();
    assert!((now + 3500..=now + 3700).contains(&until), "first retry after an hour: {}", until - now);

    // Before its time nothing is asked.
    let asked = refused.received_requests().await.unwrap().len();
    s.api("t=movie&cat=2000&extended=1&offset=0&limit=100").await;
    assert_eq!(refused.received_requests().await.unwrap().len(), asked);

    // The time comes; the firewall still refuses: the next try is 6 hours out.
    sqlx::query("UPDATE indexer SET backoff_until = ? WHERE id = ?")
        .bind(now - 1)
        .bind(s.indexer)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    s.app.state.indexers.forget_backoff(s.indexer);
    s.app.state.indexers.invalidate_auth();
    s.api("t=movie&cat=2040&extended=1&offset=0&limit=100").await;
    assert!(refused.received_requests().await.unwrap().len() > asked, "retried");
    let until = indexer(&s, s.indexer).await["backoff_until"].as_i64().unwrap();
    assert!(until - now > 6 * 3600 - 120, "second step: {}", until - now);

    // The firewall lets it through again: the indexer is back.
    sqlx::query("UPDATE indexer SET base_url = ?, backoff_until = ? WHERE id = ?")
        .bind(s.upstream.uri())
        .bind(now - 1)
        .bind(s.indexer)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    s.app.state.indexers.forget_backoff(s.indexer);
    s.app.state.indexers.invalidate_auth();
    let r = s.api("t=movie&cat=2000,2040&extended=1&offset=0&limit=50").await;
    assert!(r.raw.contains("<item>"), "{}", r.raw);
    let row = indexer(&s, s.indexer).await;
    assert_eq!(row["state"], "ok", "{row}");
    let n: i64 = sqlx::query_scalar("SELECT auth_retries FROM indexer WHERE id = ?")
        .bind(s.indexer)
        .fetch_one(&s.app.state.db)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn a_bulk_delete_that_fails_part_way_still_logs_what_it_deleted() {
    let s = setup().await;
    let a = add(&s, "a").await;
    let b = add(&s, "b").await;
    let c = add(&s, "c").await;
    // The third delete fails (as a busy or full disk would).
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE TRIGGER fail_third BEFORE DELETE ON indexer WHEN old.id = {c} BEGIN SELECT RAISE(ABORT, 'x'); END"
    )))
    .execute(&s.app.state.db)
    .await
    .unwrap();
    let r = bulk(&s, json!({ "ids": [a, b, c], "action": "delete" })).await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR, "{}", r.raw);
    let logged: Vec<String> =
        sqlx::query_scalar("SELECT target FROM audit WHERE action = 'indexer_bulk' ORDER BY target")
            .fetch_all(&s.app.state.db)
            .await
            .unwrap();
    assert_eq!(logged, [format!("indexer:{a}"), format!("indexer:{b}")], "each delete that happened is logged");
}
