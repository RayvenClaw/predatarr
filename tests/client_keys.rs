//! Keys for tools other than Radarr and Sonarr (indexer-proxy spec §5.11).

use crate::common;

use axum::http::{Method, StatusCode};
use common::indexer::*;
use common::*;
use serde_json::{Value, json};

const SEARCH: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100";

async fn create(s: &Setup, body: Value) -> (i64, String) {
    let r = s.app.send(post("/api/v1/client-keys", body).cookie(&s.cookie)).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
    (r.body["client"]["id"].as_i64().unwrap(), r.body["key"].as_str().unwrap().to_owned())
}

async fn put(s: &Setup, id: i64, body: Value) -> Resp {
    s.app.send(req(Method::PUT, &format!("/api/v1/client-keys/{id}")).body(body.to_string()).cookie(&s.cookie)).await
}

fn url(c: i64, ix: i64, query: &str, key: &str) -> String {
    format!("/torznab/client/{c}/{ix}/api?{query}&apikey={key}")
}

fn dl_paths(raw: &str) -> Vec<String> {
    raw.split("<link>")
        .skip(1)
        .filter_map(|p| p.split("</link>").next())
        .filter_map(|u| u.find("/torznab/").map(|i| u[i..].to_owned()))
        .collect()
}

#[tokio::test]
async fn a_client_key_opens_only_its_own_indexers_and_nothing_else() {
    let s = setup().await;
    let (c, key) = create(&s, json!({ "name": "cross-seed", "indexer_ids": [s.indexer] })).await;

    let caps = s.app.send(get(&url(c, s.indexer, "t=caps", &key))).await;
    assert_eq!(caps.status, StatusCode::OK, "{}", caps.raw);
    assert!(caps.raw.contains("<caps"));
    let found = s.app.send(get(&url(c, s.indexer, SEARCH, &key))).await;
    assert_eq!(found.status, StatusCode::OK, "{}", found.raw);
    let links = dl_paths(&found.raw);
    assert_eq!(links.len(), 2, "{}", found.raw);
    assert!(links.iter().all(|l| l.starts_with(&format!("/torznab/client/{c}/{}/dl/", s.indexer))));
    assert!(!found.raw.contains(UPSTREAM_KEY) && !found.raw.contains(&key));
    assert_eq!(s.app.send(get(&links[0])).await.status, StatusCode::OK, "the file comes through predatarr");

    // Everything else is the one 401: a wrong key, the instance's key, a session, an indexer it may not
    // use, another client's number, and the client key on the *arr's own path.
    let (other, other_key) = create(&s, json!({ "name": "autobrr", "indexer_ids": [] })).await;
    let denied = [
        get(&url(c, s.indexer, SEARCH, "wrong")),
        get(&url(c, s.indexer, SEARCH, &s.proxy_key)),
        get(&url(c, s.indexer, SEARCH, "")).cookie(&s.cookie),
        get(&url(c, s.indexer + 1, SEARCH, &key)),
        get(&url(other, s.indexer, SEARCH, &key)),
        get(&url(c + 99, s.indexer, SEARCH, &key)),
        get(&format!("/torznab/{}/{}/api?{SEARCH}&apikey={key}", s.instance, s.indexer)),
    ];
    for r in denied {
        let r = s.app.send(r).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{}", r.raw);
    }
    // Another client's key does open an indexer it was given (none chosen = all).
    assert_eq!(s.app.send(get(&url(other, s.indexer, SEARCH, &other_key))).await.status, StatusCode::OK);
    // A link of one client is no link of another, nor of the *arr.
    let forged = links[0].replace(&format!("/client/{c}/"), &format!("/client/{other}/"));
    assert_eq!(s.app.send(get(&forged)).await.status, StatusCode::NOT_FOUND);
    // The key opens no GUI or API either.
    let api = s.app.send(get("/api/v1/indexers").header("x-api-key", &key)).await;
    assert_eq!(api.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_client_has_its_own_filters_and_limits() {
    let s = setup().await;
    let (c, key) = create(&s, json!({ "name": "t", "indexer_ids": [s.indexer], "min_seeders": 50 })).await;
    let r = s.app.send(get(&url(c, s.indexer, SEARCH, &key))).await;
    assert!(!r.raw.contains("<item>"), "12 seeders is below 50: {}", r.raw);

    let upstream_before = searches(&s.upstream).await;
    let ok = put(&s, c, json!({ "name": "t", "indexer_ids": [s.indexer], "categories": [5000] })).await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.raw);
    let r = s.app.send(get(&url(c, s.indexer, SEARCH, &key))).await;
    assert!(!r.raw.contains("<item>"));
    assert_eq!(searches(&s.upstream).await, upstream_before, "a search outside its categories asked nobody");

    // Per minute: the third call of two is refused with a wait.
    let (slow, slow_key) =
        create(&s, json!({ "name": "slow", "indexer_ids": [s.indexer], "requests_per_minute": 2 })).await;
    let mut codes = Vec::new();
    for _ in 0..3 {
        let r = s.app.send(get(&url(slow, s.indexer, "t=caps", &slow_key))).await;
        codes.push((r.status, r.headers.contains_key("retry-after")));
    }
    assert_eq!(codes, vec![(StatusCode::OK, false), (StatusCode::OK, false), (StatusCode::TOO_MANY_REQUESTS, true)]);

    // Downloads per day: the second release past one is refused; the first again is its copy.
    put(&s, c, json!({ "name": "t", "indexer_ids": [s.indexer], "requests_per_minute": 600, "grabs_per_day": 1 }))
        .await;
    let links = dl_paths(&s.app.send(get(&url(c, s.indexer, SEARCH, &key))).await.raw);
    assert_eq!(s.app.send(get(&links[0])).await.status, StatusCode::OK);
    assert_eq!(s.app.send(get(&links[0])).await.status, StatusCode::OK, "a retry is served from the copy");
    assert_eq!(s.app.send(get(&links[1])).await.status, StatusCode::NOT_FOUND, "the day's one download is spent");
    let listed = s.app.send(get("/api/v1/client-keys").cookie(&s.cookie)).await;
    let mine = listed.body.as_array().unwrap().iter().find(|x| x["id"] == c).unwrap();
    assert_eq!(mine["grabs_today"], 1, "{}", listed.raw);
}

#[tokio::test]
async fn calls_are_logged_as_the_client_and_keys_are_managed_safely() {
    let s = setup().await;
    let (c, key) = create(&s, json!({ "name": "autobrr", "indexer_ids": [s.indexer] })).await;
    s.app.send(get(&url(c, s.indexer, SEARCH, &key))).await;
    let log = s.app.send(get("/api/v1/indexers/requests?source=client").cookie(&s.cookie)).await;
    assert_eq!(log.status, StatusCode::OK, "{}", log.raw);
    let row = &log.body["requests"][0];
    assert_eq!(
        (row["source"].as_str(), row["client"].as_str(), row["kind"].as_str()),
        (Some("client"), Some("autobrr"), Some("rss")),
        "{}",
        log.raw
    );
    assert!(!log.raw.contains(&key) && !log.raw.contains("apikey"), "no key in the log");
    assert!(row["instance_id"].is_null());

    // Disable, rotate, delete: each takes effect at once; the list never shows a key.
    let list = s.app.send(get("/api/v1/client-keys").cookie(&s.cookie)).await;
    assert!(!list.raw.contains(&key));
    assert_eq!(put(&s, c, json!({ "name": "autobrr", "enabled": false })).await.status, StatusCode::OK);
    assert_eq!(s.app.send(get(&url(c, s.indexer, SEARCH, &key))).await.status, StatusCode::UNAUTHORIZED);
    put(&s, c, json!({ "name": "autobrr", "enabled": true })).await;
    let rot = s.app.send(post(&format!("/api/v1/client-keys/{c}/rotate"), json!({})).cookie(&s.cookie)).await;
    assert_eq!(rot.status, StatusCode::OK, "{}", rot.raw);
    let fresh = rot.body["key"].as_str().unwrap().to_owned();
    assert_ne!(fresh, key);
    assert_eq!(s.app.send(get(&url(c, s.indexer, SEARCH, &key))).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(s.app.send(get(&url(c, s.indexer, SEARCH, &fresh))).await.status, StatusCode::OK);
    let gone = s.app.send(req(Method::DELETE, &format!("/api/v1/client-keys/{c}")).cookie(&s.cookie)).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT);
    assert_eq!(s.app.send(get(&url(c, s.indexer, SEARCH, &fresh))).await.status, StatusCode::UNAUTHORIZED);
    // Its log rows stay, without a name.
    let log = s.app.send(get("/api/v1/indexers/requests?source=client").cookie(&s.cookie)).await;
    assert!(log.body["requests"][0]["client"].is_null());

    // Validation and login.
    for bad in [
        json!({ "name": "" }),
        json!({ "name": "x", "indexer_ids": [9999] }),
        json!({ "name": "x", "min_seeders": 1001 }),
        json!({ "name": "x", "requests_per_minute": 0 }),
        json!({ "name": "x", "grabs_per_day": 0 }),
        json!({ "name": "x", "categories": [0] }),
        json!({ "name": "x", "bogus": 1 }),
    ] {
        let r = s.app.send(post("/api/v1/client-keys", bad.clone()).cookie(&s.cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
    create(&s, json!({ "name": "dup" })).await;
    let dup = s.app.send(post("/api/v1/client-keys", json!({ "name": "dup" })).cookie(&s.cookie)).await;
    assert_eq!(dup.status, StatusCode::CONFLICT);
    assert_eq!(s.app.send(post("/api/v1/client-keys", json!({ "name": "y" }))).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn deleting_an_indexer_takes_it_off_every_key_and_never_widens_one() {
    let s = setup().await;
    let add = |name: &'static str| {
        let body = json!({ "name": name, "protocol": "torrent", "base_url": s.upstream.uri(), "allow_http": true, "api_key": UPSTREAM_KEY });
        s.app.send(post("/api/v1/indexers", body).cookie(&s.cookie))
    };
    let second = add("second").await;
    assert_eq!(second.status, StatusCode::CREATED, "{}", second.raw);
    let second = second.body["id"].as_i64().unwrap();
    let (both, both_key) = create(&s, json!({ "name": "both", "indexer_ids": [s.indexer, second] })).await;
    let (only, only_key) = create(&s, json!({ "name": "only", "indexer_ids": [second] })).await;

    let gone = s.app.send(req(Method::DELETE, &format!("/api/v1/indexers/{second}")).cookie(&s.cookie)).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.raw);
    let listed = s.app.send(get("/api/v1/client-keys").cookie(&s.cookie)).await;
    let find = |id: i64| listed.body.as_array().unwrap().iter().find(|x| x["id"] == id).unwrap().clone();
    assert_eq!((find(both)["indexer_ids"].clone(), find(both)["enabled"].clone()), (json!([s.indexer]), json!(true)));
    // Left with none, the key is switched off: an empty list would have meant every indexer.
    assert_eq!((find(only)["indexer_ids"].clone(), find(only)["enabled"].clone()), (json!([]), json!(false)));
    assert_eq!(s.app.send(get(&url(only, s.indexer, SEARCH, &only_key))).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(s.app.send(get(&url(both, s.indexer, SEARCH, &both_key))).await.status, StatusCode::OK);
    // What the list shows saves back.
    let saved = put(&s, both, json!({ "name": "both", "indexer_ids": find(both)["indexer_ids"] })).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.raw);

    // A new indexer may get the old id; neither key reaches it.
    let third = add("third").await;
    assert_eq!(third.status, StatusCode::CREATED, "{}", third.raw);
    let third = third.body["id"].as_i64().unwrap();
    assert_eq!(s.app.send(get(&url(both, third, SEARCH, &both_key))).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(s.app.send(get(&url(only, third, SEARCH, &only_key))).await.status, StatusCode::UNAUTHORIZED);

    // Ids of deleted indexers already in the database are left out of the list, and a key that named
    // only those reads as off.
    sqlx::query("UPDATE client_key SET indexer_ids = ? WHERE id = ?")
        .bind(format!("[{}, 9999]", s.indexer))
        .bind(both)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    sqlx::query("UPDATE client_key SET indexer_ids = '[9999]', enabled = 1 WHERE id = ?")
        .bind(only)
        .execute(&s.app.state.db)
        .await
        .unwrap();
    let listed = s.app.send(get("/api/v1/client-keys").cookie(&s.cookie)).await;
    let find = |id: i64| listed.body.as_array().unwrap().iter().find(|x| x["id"] == id).unwrap().clone();
    assert_eq!(find(both)["indexer_ids"], json!([s.indexer]), "{}", listed.raw);
    assert_eq!((find(only)["indexer_ids"].clone(), find(only)["enabled"].clone()), (json!([]), json!(false)));
    // The next delete prunes them from the database too (the same statements as migration 0103).
    s.app.send(req(Method::DELETE, &format!("/api/v1/indexers/{third}")).cookie(&s.cookie)).await;
    let rows: Vec<(i64, String, bool)> = sqlx::query_as("SELECT id, indexer_ids, enabled FROM client_key ORDER BY id")
        .fetch_all(&s.app.state.db)
        .await
        .unwrap();
    assert_eq!(rows, vec![(both, format!("[{}]", s.indexer), true), (only, "[]".to_owned(), false)]);
}

#[tokio::test]
async fn a_key_whose_stored_lists_cannot_be_read_reaches_nothing() {
    let s = setup().await;
    let (c, key) = create(&s, json!({ "name": "cross-seed", "indexer_ids": [s.indexer] })).await;
    let (d, dkey) = create(&s, json!({ "name": "autobrr", "indexer_ids": [] })).await;
    assert_eq!(s.app.send(get(&url(c, s.indexer, SEARCH, &key))).await.status, StatusCode::OK);
    // An empty list means every indexer; a list that can't be read must not fall back to it.
    for (col, id) in [("indexer_ids", c), ("categories", d)] {
        sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE client_key SET {col} = 'not json' WHERE id = ?")))
            .bind(id)
            .execute(&s.app.state.db)
            .await
            .unwrap();
    }
    for (id, k) in [(c, &key), (d, &dkey)] {
        for ix in [s.indexer, s.indexer + 1] {
            let r = s.app.send(get(&url(id, ix, SEARCH, k))).await;
            assert_eq!(r.status, StatusCode::UNAUTHORIZED, "client {id} on indexer {ix}: {}", r.raw);
        }
    }
    let list = s.app.send(get("/api/v1/client-keys").cookie(&s.cookie)).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.raw);
    for k in list.body.as_array().unwrap() {
        assert_eq!(k["enabled"], json!(false), "{k}");
    }
}

#[tokio::test]
async fn two_client_keys_made_at_once_under_one_name_get_name_taken() {
    let s = setup().await;
    for round in 0..10 {
        let body = json!({ "name": format!("tool {round}"), "indexer_ids": [] });
        let (a, b) = tokio::join!(
            s.app.send(post("/api/v1/client-keys", body.clone()).cookie(&s.cookie)),
            s.app.send(post("/api/v1/client-keys", body).cookie(&s.cookie))
        );
        let mut got = [a.status, b.status];
        got.sort();
        assert_eq!(got, [StatusCode::CREATED, StatusCode::CONFLICT], "round {round}: {} {}", a.raw, b.raw);
    }
}

#[tokio::test]
async fn a_client_has_a_daily_search_limit_and_leaves_the_arrs_reserve_alone() {
    let s = setup().await;
    let bad =
        s.app.send(post("/api/v1/client-keys", json!({ "name": "x", "queries_per_day": 0 })).cookie(&s.cookie)).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.raw);
    let (c, key) = create(&s, json!({ "name": "cross-seed", "indexer_ids": [s.indexer], "queries_per_day": 2 })).await;

    // Two searches a day; the third waits for the next UTC day. Caps cost nothing.
    let mut codes = Vec::new();
    for limit in [10, 11, 12] {
        let r =
            s.app.send(get(&url(c, s.indexer, &SEARCH.replace("limit=100", &format!("limit={limit}")), &key))).await;
        codes.push((r.status, r.headers.contains_key("retry-after")));
    }
    assert_eq!(codes, vec![(StatusCode::OK, false), (StatusCode::OK, false), (StatusCode::TOO_MANY_REQUESTS, true)]);
    assert_eq!(s.app.send(get(&url(c, s.indexer, "t=caps", &key))).await.status, StatusCode::OK);
    let listed = s.app.send(get("/api/v1/client-keys").cookie(&s.cookie)).await;
    let mine = listed.body.as_array().unwrap().iter().find(|x| x["id"] == c).unwrap();
    assert_eq!(
        (mine["queries_today"].clone(), mine["queries_per_day"].clone()),
        (json!(2), json!(2)),
        "{}",
        listed.raw
    );

    // The indexer's own limit is down to its last fifth: a client asks it nothing more, the *arr does.
    let db = &s.app.state.db;
    let day = predatarr::now().div_euclid(86_400);
    sqlx::query("UPDATE indexer SET queries_per_day = 10 WHERE id = ?").bind(s.indexer).execute(db).await.unwrap();
    sqlx::query(
        "INSERT INTO indexer_usage (indexer_id, day, queries) VALUES (?, ?, 9)
         ON CONFLICT (indexer_id, day) DO UPDATE SET queries = 9",
    )
    .bind(s.indexer)
    .bind(day)
    .execute(db)
    .await
    .unwrap();
    s.app.state.indexers.invalidate_auth();
    let (free, free_key) = create(&s, json!({ "name": "autobrr", "indexer_ids": [s.indexer] })).await;
    let before = searches(&s.upstream).await;
    let r = s.app.send(get(&url(free, s.indexer, &SEARCH.replace("limit=100", "limit=20"), &free_key))).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert!(!r.raw.contains("<item>"), "{}", r.raw);
    assert_eq!(searches(&s.upstream).await, before, "the reserve is the *arr's");
    let arr = s.api(&SEARCH.replace("limit=100", "limit=21")).await;
    assert!(arr.raw.contains("<item>"), "{}", arr.raw);
    assert_eq!(searches(&s.upstream).await, before + 1);
}

#[tokio::test]
async fn there_are_only_so_many_client_keys() {
    use predatarr::db::clients::{ClientSettings, MAX_CLIENTS, insert};
    let app = common::app_with_user(&[]).await;
    let mut made = 0;
    for n in 0..=MAX_CLIENTS {
        let name = format!("c{n}");
        let s = ClientSettings {
            name: &name,
            enabled: true,
            indexer_ids: "[]",
            categories: "[]",
            min_seeders: 0,
            requests_per_minute: 60,
            grabs_per_day: None,
            queries_per_day: None,
        };
        made += i64::from(insert(&app.state.db, &s, |_| vec![1], 1).await.unwrap().is_some());
    }
    assert_eq!(made, MAX_CLIENTS);
    let cookie = app.login().await;
    let full =
        app.send(common::post("/api/v1/client-keys", serde_json::json!({ "name": "one more" })).cookie(&cookie)).await;
    assert_eq!(full.status, axum::http::StatusCode::BAD_REQUEST, "{}", full.raw);
}
