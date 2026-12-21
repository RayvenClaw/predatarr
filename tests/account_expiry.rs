//! The end date of a paid account (docs/specs/notifications.md §8): typed for an indexer or a
//! Usenet provider, returned with it, listed as a problem once it is near, and kept in the
//! configuration file. The reminders themselves are `accounts::tests`.

use crate::common;

use axum::http::{Method, StatusCode};
use common::indexer::{CAPS, UPSTREAM_KEY, xml};
use common::*;
use predatarr::accounts;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer};

fn day(offset: i64) -> String {
    accounts::format(accounts::today() + offset).unwrap()
}

fn indexer_body(server: &MockServer, extra: Value) -> Value {
    let mut body = json!({ "name": "geek", "protocol": "usenet", "base_url": server.uri(), "allow_http": true,
                           "api_key": UPSTREAM_KEY });
    for (k, v) in extra.as_object().unwrap() {
        body[k] = v.clone();
    }
    body
}

fn problems_of(body: &Value) -> Vec<(String, String, String)> {
    body.as_array()
        .unwrap()
        .iter()
        .filter(|p| p["kind"] == "account_expiring")
        .map(|p| {
            let s = |k: &str| p[k].as_str().unwrap().to_owned();
            (s("subject"), s("detail"), s("page"))
        })
        .collect()
}

#[tokio::test]
async fn an_indexer_and_a_provider_keep_their_end_date_and_show_it_as_a_problem() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/api")).respond_with(xml(CAPS.to_owned())).mount(&server).await;

    // An indexer: set on create, kept by a save that leaves it out, changed, removed.
    let soon = day(10);
    let made = app
        .send(post("/api/v1/indexers", indexer_body(&server, json!({ "account_ends_on": soon }))).cookie(&cookie))
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.raw);
    assert_eq!(made.body["account_ends_on"], soon.as_str());
    let id = made.body["id"].as_i64().unwrap();
    let put = |extra: Value| {
        req(Method::PUT, &format!("/api/v1/indexers/{id}")).body(indexer_body(&server, extra).to_string())
    };
    let kept = app.send(put(json!({})).cookie(&cookie)).await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.raw);
    assert_eq!(kept.body["account_ends_on"], soon.as_str(), "left out, the date stays");

    // A provider: none at first, then a date that has passed.
    let p = app
        .send(
            post(
                "/api/v1/usenet/providers",
                json!({ "name": "news", "host": "news.example", "username": "u", "password": "p" }),
            )
            .cookie(&cookie),
        )
        .await;
    assert_eq!(p.status, StatusCode::CREATED, "{}", p.raw);
    assert_eq!(p.body["account_ends_on"], Value::Null);
    let pid = p.body["id"].as_i64().unwrap();
    let past = day(-2);
    let patched = app
        .send(patch(&format!("/api/v1/usenet/providers/{pid}"), json!({ "account_ends_on": past })).cookie(&cookie))
        .await;
    assert_eq!(patched.status, StatusCode::OK, "{}", patched.raw);
    assert_eq!(patched.body["account_ends_on"], past.as_str());
    let listed = app.send(get("/api/v1/usenet/providers").cookie(&cookie)).await;
    assert_eq!(listed.body[0]["account_ends_on"], past.as_str());

    let problems = app.send(get("/api/v1/system/problems").cookie(&cookie)).await;
    assert_eq!(problems.status, StatusCode::OK, "{}", problems.raw);
    assert_eq!(
        problems_of(&problems.body),
        [
            ("geek".to_owned(), "expiring".to_owned(), "/indexers".to_owned()),
            ("news".to_owned(), "expired".to_owned(), "/settings/connections".to_owned()),
        ],
        "{}",
        problems.raw
    );

    // The configuration file carries both dates.
    let file = app.send(get("/api/v1/backup/config").cookie(&cookie)).await;
    assert_eq!(file.status, StatusCode::OK, "{}", file.raw);
    assert!(file.raw.contains(&format!("\"account_ends_on\":\"{soon}\"")), "{}", file.raw);
    assert!(file.raw.contains(&format!("\"account_ends_on\":\"{past}\"")), "{}", file.raw);

    // Far away or removed, nothing is listed.
    let far = app.send(put(json!({ "account_ends_on": day(200) })).cookie(&cookie)).await;
    assert_eq!(far.status, StatusCode::OK, "{}", far.raw);
    let gone = app
        .send(patch(&format!("/api/v1/usenet/providers/{pid}"), json!({ "account_ends_on": null })).cookie(&cookie))
        .await;
    assert_eq!(gone.body["account_ends_on"], Value::Null, "{}", gone.raw);
    let problems = app.send(get("/api/v1/system/problems").cookie(&cookie)).await;
    assert!(problems_of(&problems.body).is_empty(), "{}", problems.raw);
    let cleared = app.send(put(json!({ "account_ends_on": null })).cookie(&cookie)).await;
    assert_eq!(cleared.body["account_ends_on"], Value::Null, "{}", cleared.raw);
}

#[tokio::test]
async fn a_date_that_is_no_day_is_refused() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let server = MockServer::start().await;
    for bad in
        [json!("2027-02-30"), json!("tomorrow"), json!("1999-12-31"), json!("2200-01-01"), json!(20000), json!("")]
    {
        let r = app
            .send(post("/api/v1/indexers", indexer_body(&server, json!({ "account_ends_on": bad }))).cookie(&cookie))
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
        let r = app
            .send(
                post(
                    "/api/v1/usenet/providers",
                    json!({ "name": "news", "host": "news.example", "username": "u", "password": "p",
                            "account_ends_on": bad }),
                )
                .cookie(&cookie),
            )
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
    let none = app.send(get("/api/v1/indexers").cookie(&cookie)).await;
    assert_eq!(none.body.as_array().map(Vec::len), Some(0), "{}", none.raw);
}
