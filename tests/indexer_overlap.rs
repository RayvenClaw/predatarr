//! What each indexer alone brought (indexer-proxy spec §8.3.1): a download through `/dl` is
//! recorded with the other indexers that offered the same release, and `GET /indexers/overlap`
//! counts them per indexer with the hunts' fixes.

use crate::common;

use axum::http::{Method, StatusCode};
use common::indexer::{CAPS, UPSTREAM_KEY, xml};
use common::*;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const RSS: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100";
const SHARED: &str = "Some.Movie.2020.1080p.WEB.x264-GRP";
const ALONE: &str = "Rare.Movie.2021.1080p.WEB.x264-GRP";
const NZB: &str = r#"<?xml version="1.0"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"><file poster="p" date="1" subject="&quot;a.mkv&quot; yEnc (1/1)"><groups><group>a.b</group></groups><segments><segment bytes="10" number="1">x@y</segment></segments></file></nzb>"#;

/// A Newznab indexer whose feed holds the releases named `titles`.
async fn indexer(titles: &[&str]) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "caps"))
        .respond_with(xml(CAPS.to_owned()))
        .mount(&server)
        .await;
    let host = server.uri();
    let items: String = titles
        .iter()
        .enumerate()
        .map(|(n, title)| {
            format!(
                r#"<item><title>{title}</title><guid>g{n}</guid>
<link>{host}/nzb/{n}.nzb?apikey={UPSTREAM_KEY}</link><pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate><size>1500000000</size><category>2040</category></item>"#
            )
        })
        .collect();
    let feed = format!(r#"<?xml version="1.0"?><rss version="2.0"><channel><title>m</title>{items}</channel></rss>"#);
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(xml(feed))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/nzb/\d\.nzb$"))
        .respond_with(
            ResponseTemplate::new(200).insert_header("content-type", "application/x-nzb").set_body_string(NZB),
        )
        .mount(&server)
        .await;
    server
}

async fn add(app: &TestApp, cookie: &str, instance: i64, name: &str, server: &MockServer) -> i64 {
    let created = app
        .send(
            post(
                "/api/v1/indexers",
                json!({ "name": name, "protocol": "usenet", "base_url": server.uri(), "allow_http": true,
                        "api_key": UPSTREAM_KEY }),
            )
            .cookie(cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.raw);
    let id = created.body["id"].as_i64().unwrap();
    let linked = app
        .send(req(Method::PUT, &format!("/api/v1/instances/{instance}/indexers/{id}")).body("{}".into()).cookie(cookie))
        .await;
    assert_eq!(linked.status, StatusCode::OK, "{}", linked.raw);
    id
}

/// The download link of the release named `title` in a feed.
fn dl_path(raw: &str, title: &str) -> String {
    let item = &raw[raw.find(title).unwrap_or_else(|| panic!("no {title} in {raw}"))..];
    let start = item.find("<link>").unwrap() + 6;
    let url = &item[start..start + item[start..].find("</link>").unwrap()];
    url[url.find("/torznab/").unwrap()..].replace("&amp;", "&")
}

fn row(body: &Value, id: i64) -> Value {
    body["indexers"].as_array().unwrap().iter().find(|i| i["id"] == id).unwrap().clone()
}

#[tokio::test]
async fn downloads_are_counted_by_who_else_offered_them() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let arr = arr::radarr().await;
    let instance = arr::add_instance(&app.state, "radarr", &arr.uri()).await;
    let (a, b, c) =
        (indexer(&[SHARED, ALONE]).await, indexer(&["Some Movie 2020 1080p WEB x264 GRP"]).await, indexer(&[]).await);
    let first = add(&app, &cookie, instance, "first", &a).await;
    let second = add(&app, &cookie, instance, "second", &b).await;
    let idle = add(&app, &cookie, instance, "idle", &c).await;
    let k = app.send(post(&format!("/api/v1/instances/{instance}/proxy-key/rotate"), json!({})).cookie(&cookie)).await;
    let key = k.body["proxy_key"].as_str().unwrap();

    // Nothing downloaded yet: every indexer is listed, with nothing.
    let empty = app.send(get("/api/v1/indexers/overlap").cookie(&cookie)).await;
    assert_eq!(empty.status, StatusCode::OK, "{}", empty.raw);
    assert_eq!(empty.body["since"], Value::Null);
    assert_eq!(empty.body["indexers"].as_array().unwrap().len(), 3);
    assert_eq!(row(&empty.body, first)["grabs"], 0);

    // Each indexer answers as its own entry; the *arr downloads both releases from the first.
    let feed = app.send(get(&format!("/torznab/{instance}/{first}/api?{RSS}&apikey={key}"))).await;
    assert_eq!(feed.status, StatusCode::OK, "{}", feed.raw);
    let other = app.send(get(&format!("/torznab/{instance}/{second}/api?{RSS}&apikey={key}"))).await;
    assert_eq!(other.status, StatusCode::OK, "{}", other.raw);
    for title in [SHARED, ALONE] {
        let got = app.send(get(&dl_path(&feed.raw, title))).await;
        assert_eq!(got.status, StatusCode::OK, "{title}: {}", got.raw);
    }
    // A hunt grabbed the rare release and it fixed its item.
    let now = predatarr::now();
    sqlx::query(
        "INSERT INTO item (id, instance_id, kind, arr_id, title, sort_title, monitored, available, synced_at)
         VALUES (900, ?, 'movie', 900, 'Rare Movie', 'rare movie', 1, 1, 1)",
    )
    .bind(instance)
    .execute(&app.state.db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO grab (instance_id, item_id, indexer, grabbed_at, result, finished_at, release)
         VALUES (?, 900, 'Usenet indexers (predatarr)', ?, 'fixed', ?, ?)",
    )
    .bind(instance)
    .bind(now)
    .bind(now)
    .bind(ALONE)
    .execute(&app.state.db)
    .await
    .unwrap();

    let r = app.send(get(&format!("/api/v1/indexers/overlap?days=7&instance={instance}")).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert!(r.body["since"].as_i64().is_some_and(|s| s <= now + 5 && s > now - 60), "{}", r.raw);
    let mine = row(&r.body, first);
    assert_eq!(
        (&mine["grabs"], &mine["only_here"], &mine["elsewhere"], &mine["unknown"]),
        (&json!(2), &json!(1), &json!(1), &json!(0)),
        "{mine}"
    );
    assert_eq!((&mine["fixed"], &mine["fixed_only_here"]), (&json!(1), &json!(1)), "{mine}");
    assert_eq!(mine["with"], json!([{ "indexer_id": second, "name": "second", "grabs": 1 }]), "{mine}");
    assert_eq!(row(&r.body, second)["grabs"], 0);
    assert_eq!(row(&r.body, idle)["grabs"], 0);
}

#[tokio::test]
async fn the_report_validates_what_it_is_asked() {
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    for bad in ["days=0", "days=366", "days=x", "nope=1"] {
        let r = app.send(get(&format!("/api/v1/indexers/overlap?{bad}")).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
    for missing in ["instance=999", "instance=0", "instance=-3"] {
        let r = app.send(get(&format!("/api/v1/indexers/overlap?{missing}")).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{missing}: {}", r.raw);
    }
    assert_eq!(app.send(get("/api/v1/indexers/overlap")).await.status, StatusCode::UNAUTHORIZED);
}
