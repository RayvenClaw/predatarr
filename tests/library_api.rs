//! The library browser: what a sync stores, the grid's filters, the detail page and the image
//! cache (docs/specs/library-browser.md).

use crate::common;

use axum::http::StatusCode;
use common::arr;
use common::{get, post};
use predatarr::db::library as lib;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

/// The smallest JPEG prefix `image_type` accepts, plus a marker.
const JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, b'p', b'o', b's', b't', b'e', b'r'];

async fn synced(app: &common::TestApp, kind: &str, uri: &str) -> i64 {
    let id = arr::add_instance(&app.state, kind, uri).await;
    let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();
    id
}

fn titles(body: &serde_json::Value) -> Vec<&str> {
    body["items"].as_array().unwrap().iter().map(|i| i["title"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn the_library_lists_filters_and_details_every_title() {
    let app = common::app_with_user(&[]).await;
    let cookie = app.login().await;
    let radarr = arr::radarr().await;
    let sonarr = arr::sonarr(false).await;
    let rid = synced(&app, "radarr", &radarr.uri()).await;
    let sid = synced(&app, "sonarr", &sonarr.uri()).await;
    let list = |q: &str| app.send(get(&format!("/api/v1/library{q}")).cookie(&cookie));

    let all = list("").await;
    assert_eq!(all.status, StatusCode::OK, "{}", all.raw);
    assert_eq!(all.body["total"], 15, "13 movies and 2 series");
    // By sort title over both instances: Sonarr's "The Show" sorts as "show".
    let t = titles(&all.body);
    assert_eq!(&t[..3], ["Anime", "Dual", "Eng Only"]);
    assert!(t.iter().position(|x| *x == "Other Show") < t.iter().position(|x| *x == "The Show"));
    assert!(t.iter().position(|x| *x == "The Show") < t.iter().position(|x| *x == "Tagged Exclude"));

    let series = list("?media=series").await;
    assert_eq!(titles(&series.body), ["Other Show", "The Show"]);
    let show = &series.body["items"][1];
    assert_eq!(show["instance_id"], sid);
    assert_eq!(show["images"]["poster"], "0", "a cover without lastWrite is version 0");

    // A search finds alternate titles too.
    assert_eq!(titles(&list("?q=die%20show").await.body), ["The Show"]);
    assert_eq!(titles(&list("?q=eng%20o").await.body), ["Eng Only"]);
    assert_eq!(list("?q=%25").await.body["total"], 0, "% is no wildcard");
    // Best match: what starts with the search comes first, by sort title or by title.
    assert_eq!(titles(&list("?q=show").await.body), ["Other Show", "The Show"]);
    assert_eq!(titles(&list("?q=show&sort=match").await.body), ["The Show", "Other Show"]);
    assert_eq!(titles(&list("?q=the%20s&sort=match").await.body), ["The Show"]);
    assert_eq!(titles(&list("?q=other&sort=match&limit=1").await.body), ["Other Show"]);
    assert_eq!(list("?sort=match").await.body["items"], all.body["items"], "no search: title order");
    assert_eq!(list("?sort=-match").await.status, StatusCode::BAD_REQUEST, "match has no reverse");

    let missing = list(&format!("?instance={rid}&files=missing")).await;
    assert!(titles(&missing.body).contains(&"Missing"), "{}", missing.raw);
    assert!(!titles(&missing.body).contains(&"Eng Only"));
    let paged = list("?media=movie&sort=-added&limit=2&offset=1").await;
    assert_eq!((paged.body["total"].as_i64(), paged.body["items"].as_array().unwrap().len()), (Some(13), 2));

    for bad in [
        "?media=episode",
        "?sort=bogus",
        "?limit=0",
        "?limit=501",
        "?status=nope",
        "?files=x",
        "?offset=-1",
        "?unknown=1",
    ] {
        assert_eq!(list(bad).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }

    let facets = app.send(get("/api/v1/library/facets").cookie(&cookie)).await;
    assert_eq!(facets.status, StatusCode::OK, "{}", facets.raw);
    assert_eq!((facets.body["movies"].as_i64(), facets.body["series"].as_i64()), (Some(13), Some(2)));
    assert_eq!(facets.body["instances"].as_array().unwrap().len(), 2);
    assert!(facets.body["profiles"].as_array().unwrap().iter().all(|p| p["name"].is_string()));

    // The series' page: its episodes from the hunt's items, joined to its files.
    let show_id = show["id"].as_i64().unwrap();
    let d = app.send(get(&format!("/api/v1/library/{show_id}")).cookie(&cookie)).await;
    assert_eq!(d.status, StatusCode::OK, "{}", d.raw);
    assert_eq!(d.body["instance_kind"], "sonarr");
    let files = d.body["files"].as_array().unwrap();
    assert!(!files.is_empty());
    let pilot = d.body["episodes"].as_array().unwrap().iter().find(|e| e["episode"] == 1 && e["season"] == 1).unwrap();
    assert_eq!(pilot["file_id"], 501);
    assert!(files.iter().any(|f| f["id"] == 501 && f["quality"] == "Bluray-1080p"));
    assert!(d.body["fresh_at"].as_i64().is_some());
    assert_eq!(d.body["tvdb_id"], 81189);

    // A movie's page links its findings item.
    let eng = list("?q=eng%20only").await.body["items"][0]["id"].as_i64().unwrap();
    let d = app.send(get(&format!("/api/v1/library/{eng}")).cookie(&cookie)).await;
    assert_eq!(d.body["files"][0]["relative_path"], "Eng Only (2020).mkv");
    assert_eq!(d.body["item_status"], "violation");
    assert_eq!(d.body["targets"].as_array().map(Vec::len), Some(1), "{}", d.raw);
    assert!(d.body["episodes"].as_array().unwrap().is_empty());

    for bad in ["/api/v1/library/0", "/api/v1/library/999999"] {
        assert_eq!(app.send(get(bad).cookie(&cookie)).await.status, StatusCode::NOT_FOUND, "{bad}");
    }
    // Everything sits behind a session.
    assert_eq!(app.send(get("/api/v1/library")).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.send(get(&format!("/api/v1/library/{eng}/images/poster"))).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_sync_that_reads_the_same_writes_nothing_and_drops_what_is_gone() {
    let app = common::app_with_user(&[]).await;
    let radarr = arr::radarr().await;
    let id = synced(&app, "radarr", &radarr.uri()).await;
    let stamps = || async {
        let rows: Vec<(i64, i64)> = sqlx::query_as("SELECT arr_id, synced_at FROM library_title ORDER BY arr_id")
            .fetch_all(&app.state.db)
            .await
            .unwrap();
        rows
    };
    sqlx::query("UPDATE library_title SET synced_at = 1").execute(&app.state.db).await.unwrap();
    sqlx::query("UPDATE library_file SET synced_at = 1").execute(&app.state.db).await.unwrap();
    let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();
    assert!(stamps().await.iter().all(|(_, at)| *at == 1), "unchanged rows are not rewritten");
    let files: i64 = sqlx::query_scalar("SELECT count(*) FROM library_file WHERE synced_at = 1")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert!(files > 0);

    // A movie the *arr no longer lists is gone, with its file.
    let mut movies = arr::fixture("radarr", "movie");
    movies.as_array_mut().unwrap().retain(|m| m["id"] != 1);
    Mock::given(method("GET"))
        .and(path("/api/v3/movie"))
        .respond_with(ResponseTemplate::new(200).set_body_json(movies))
        .with_priority(1)
        .mount(&radarr)
        .await;
    let inst = lib::get_instance(&app.state.db, id).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();
    assert!(stamps().await.iter().all(|(arr_id, _)| *arr_id != 1));
    let gone: i64 = sqlx::query_scalar("SELECT count(*) FROM library_file WHERE arr_id = 101")
        .fetch_one(&app.state.db)
        .await
        .unwrap();
    assert_eq!(gone, 0);
}

#[tokio::test]
async fn covers_are_fetched_once_per_version_and_kept_on_disk() {
    let dir = predatarr::testutil::tempdir().unwrap();
    let data = dir.path().to_str().unwrap().to_owned();
    let app = common::app_with_user(&[("PREDATARR_DATA_DIR", &data)]).await;
    let cookie = app.login().await;
    let radarr = arr::radarr().await;
    Mock::given(method("GET"))
        .and(path("/api/v3/mediacover/1/poster-500.jpg"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(JPEG))
        .mount(&radarr)
        .await;
    // The UI route, as an *arr with forms login answers an API key there (seen on Radarr 6.4 and
    // Sonarr 4.0): a redirect to its login page.
    Mock::given(method("GET"))
        .and(wiremock::matchers::path_regex("^/MediaCover/"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "/login"))
        .mount(&radarr)
        .await;
    let rid = synced(&app, "radarr", &radarr.uri()).await;
    let eng = app.send(get("/api/v1/library?q=eng%20only").cookie(&cookie)).await.body["items"][0].clone();
    let bad = app.send(get("/api/v1/library?q=a%01b").cookie(&cookie)).await;
    assert_eq!(bad.body["error"]["message"], "q must be at most 200 characters without control characters.");
    let id = eng["id"].as_i64().unwrap();
    let version = eng["images"]["poster"].as_str().unwrap().to_owned();
    assert_eq!(version, "638000000000000000");

    let url = format!("/api/v1/library/{id}/images/poster?v={version}");
    let first = app.send(get(&url).cookie(&cookie)).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.raw);
    assert_eq!(first.bytes, JPEG);
    assert_eq!(first.headers["content-type"], "image/jpeg");
    assert!(first.headers["cache-control"].to_str().unwrap().contains("immutable"));
    let again = app.send(get(&format!("/api/v1/library/{id}/images/poster")).cookie(&cookie)).await;
    assert_eq!(again.bytes, JPEG);
    assert_eq!(again.headers["cache-control"], "private, no-cache", "an unversioned URL is revalidated");

    let hits = |p: &'static str| {
        let radarr = &radarr;
        async move { radarr.received_requests().await.unwrap().iter().filter(|r| r.url.path() == p).count() }
    };
    assert_eq!(hits("/api/v3/mediacover/1/poster-500.jpg").await, 1, "the second answer came from the disk");
    let stored = dir.path().join(format!("library-images/{rid}/m1-poster-{version}"));
    assert_eq!(std::fs::read(&stored).unwrap(), JPEG);

    // The warm pass deletes files no title holds and fetches nothing it already has.
    let stale = dir.path().join(format!("library-images/{rid}/m1-poster-1"));
    std::fs::write(&stale, JPEG).unwrap();
    app.state.images.warm(rid).await.unwrap();
    assert!(!stale.exists());
    assert!(stored.exists());
    assert_eq!(hits("/api/v3/mediacover/1/poster-500.jpg").await, 1);

    let fanart = app.send(get(&format!("/api/v1/library/{id}/images/fanart")).cookie(&cookie)).await;
    assert_eq!(fanart.status, StatusCode::NOT_FOUND, "Eng Only has no fanart");
    for bad in ["clearart", "..%2Fposter", "poster.jpg"] {
        let r = app.send(get(&format!("/api/v1/library/{id}/images/{bad}")).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{bad}");
    }

    // Refreshing a title asks the worker for it.
    let r = app.send(post(&format!("/api/v1/library/{id}/refresh"), serde_json::json!({})).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.raw);
}

/// As Radarr 7 answers under a URL base: the base stands before the cover's path, and a hash of the
/// image says when it changed.
#[tokio::test]
async fn covers_show_for_an_arr_under_a_url_base_and_follow_a_new_image() {
    use std::sync::{Arc, Mutex};
    let dir = predatarr::testutil::tempdir().unwrap();
    let app = common::app_with_user(&[("PREDATARR_DATA_DIR", dir.path().to_str().unwrap())]).await;
    let cookie = app.login().await;
    let radarr = arr::radarr().await;
    let hash = Arc::new(Mutex::new("340a5ffa546ac99b1ece"));
    let now = Arc::clone(&hash);
    Mock::given(path("/api/v3/movie"))
        .respond_with(move |_: &wiremock::Request| {
            let mut movies = arr::fixture("radarr", "movie");
            let url = format!("/radarr/MediaCover/1/poster.jpg?h={}", now.lock().unwrap());
            let first = movies.as_array_mut().unwrap().iter_mut().find(|m| m["id"] == 1).unwrap();
            first["images"] = serde_json::json!([{ "coverType": "poster", "url": url }]);
            ResponseTemplate::new(200).set_body_json(movies)
        })
        .with_priority(1)
        .mount(&radarr)
        .await;
    Mock::given(path("/api/v3/mediacover/1/poster-500.jpg"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(JPEG))
        .mount(&radarr)
        .await;
    let fetched = || async {
        radarr.received_requests().await.unwrap().iter().filter(|r| r.url.path().contains("/mediacover/")).count()
    };
    let shown =
        || async { app.send(get("/api/v1/library?q=eng%20only").cookie(&cookie)).await.body["items"][0].clone() };

    let rid = synced(&app, "radarr", &radarr.uri()).await;
    let eng = shown().await;
    assert_eq!(eng["images"]["poster"], "340a5ffa546ac99b1ece", "{eng}");
    let url = format!("/api/v1/library/{}/images/poster", eng["id"]);
    assert_eq!(app.send(get(&url).cookie(&cookie)).await.bytes, JPEG);
    let finding = app.send(get("/api/v1/items?q=eng%20only").cookie(&cookie)).await;
    assert_eq!(finding.body["items"][0]["has_poster"], true, "{}", finding.raw);
    app.send(get(&url).cookie(&cookie)).await;
    assert_eq!(fetched().await, 1);

    *hash.lock().unwrap() = "9c1185a5c5e9fc54612808977ee8f548";
    let inst = lib::get_instance(&app.state.db, rid).await.unwrap().unwrap();
    app.state.hunt.sync_now(&inst).await.unwrap();
    assert_eq!(shown().await["images"]["poster"], "9c1185a5c5e9fc54612808977ee8f548");
    assert_eq!(app.send(get(&url).cookie(&cookie)).await.bytes, JPEG);
    assert_eq!(fetched().await, 2, "the new image was asked for");
}

/// Format counts (library-browser §7): the sync writes the columns, labels group the *arr's
/// spellings, and the answer is per instance and in total.
#[tokio::test]
async fn files_are_counted_per_video_codec_hdr_resolution_audio_and_container() {
    let app = common::app_with_user(&[]).await;
    let cookie = app.login().await;
    let radarr = arr::radarr().await;
    let rid = synced(&app, "radarr", &radarr.uri()).await;
    let get_formats = |q: &str| app.send(get(&format!("/api/v1/library/formats{q}")).cookie(&cookie));

    // What the sync wrote: the fixture's files carry no codecs, only a path.
    let r = get_formats("").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let files = r.body["total"]["files"].as_i64().unwrap();
    assert!(files >= 10, "{}", r.body);
    assert_eq!(r.body["total"]["container"][0], serde_json::json!({ "value": "MKV", "count": files }));
    assert_eq!(r.body["total"]["video_codec"][0]["value"], "Unknown");

    // Spellings of one format fall into one group; SDR is what has no dynamic range; no media info
    // is Unknown, not SDR.
    for (arr_id, codec, hdr, res, audio) in [
        (101, "x265", Some(""), Some(1080), "EAC3"),
        (102, "hevc", Some("DV HDR10"), Some(2160), "TrueHD Atmos"),
        (103, "h264", None, Some(720), "AAC"),
    ] {
        sqlx::query(
            "UPDATE library_file SET video_codec = ?, dynamic_range = ?, resolution = ?, audio_codec = ?
             WHERE instance_id = ? AND arr_id = ?",
        )
        .bind(codec)
        .bind(hdr)
        .bind(res)
        .bind(audio.to_lowercase())
        .bind(rid)
        .bind(arr_id)
        .execute(&app.state.db)
        .await
        .unwrap();
    }
    let r = get_formats(&format!("?instance={rid}")).await;
    let one = &r.body["instances"][0];
    assert_eq!(r.body["instances"].as_array().unwrap().len(), 1);
    assert_eq!(
        (one["instance_id"].clone(), one["files"].clone()),
        (serde_json::json!(rid), r.body["total"]["files"].clone())
    );
    let value = |dim: &str, label: &str| {
        one[dim].as_array().unwrap().iter().find(|c| c["value"] == label).map(|c| c["count"].as_i64().unwrap())
    };
    assert_eq!(value("video_codec", "HEVC"), Some(2), "x265 and hevc are one codec");
    assert_eq!(value("video_codec", "H.264"), Some(1));
    assert_eq!((value("hdr", "SDR"), value("hdr", "Dolby Vision")), (Some(1), Some(1)));
    assert_eq!(value("audio_codec", "E-AC-3"), Some(1));
    assert_eq!(value("audio_codec", "TrueHD"), Some(1));
    let res: Vec<&str> = one["resolution"].as_array().unwrap().iter().map(|c| c["value"].as_str().unwrap()).collect();
    assert_eq!(&res[..3], ["2160p", "1080p", "720p"], "highest first: {res:?}");
    // An unknown instance is 404.
    assert_eq!(get_formats("?instance=9999").await.status, StatusCode::NOT_FOUND);
    assert_eq!(app.send(get("/api/v1/library/formats")).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_blocked_alternate_title_no_longer_finds_the_title() {
    let app = common::app_with_user(&[]).await;
    let cookie = app.login().await;
    let sonarr = arr::sonarr(false).await;
    synced(&app, "sonarr", &sonarr.uri()).await;
    let list = |q: &str| app.send(get(&format!("/api/v1/library{q}")).cookie(&cookie));
    assert_eq!(titles(&list("?q=die%20show").await.body), ["The Show"]);
    let (media, alias): (i64, i64) = sqlx::query_as(
        "SELECT a.media_id, a.id FROM title_alias a WHERE lower(a.title) = 'die show' AND a.source != 'manual'",
    )
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    let r = app
        .send(
            common::req(axum::http::Method::DELETE, &format!("/api/v1/titles/{media}/aliases/{alias}")).cookie(&cookie),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(list("?q=die%20show").await.body["total"], 0);
}

#[tokio::test]
async fn a_quality_profile_filter_needs_its_instance() {
    let app = common::app_with_user(&[]).await;
    let cookie = app.login().await;
    let radarr = arr::radarr().await;
    let rid = synced(&app, "radarr", &radarr.uri()).await;
    // Profile ids are per *arr instance: alone, profile 1 would mix every instance's profile 1.
    let alone = app.send(get("/api/v1/library?profile=1").cookie(&cookie)).await;
    assert_eq!(alone.status, StatusCode::BAD_REQUEST, "{}", alone.raw);
    let with = app.send(get(&format!("/api/v1/library?instance={rid}&profile=1")).cookie(&cookie)).await;
    assert_eq!(with.status, StatusCode::OK, "{}", with.raw);
}

#[tokio::test]
async fn a_series_without_episodes_takes_an_original_language() {
    let app = common::app_with_user(&[]).await;
    let cookie = app.login().await;
    let sonarr = arr::sonarr(false).await;
    synced(&app, "sonarr", &sonarr.uri()).await;
    let show = app.send(get("/api/v1/library?q=the%20show").cookie(&cookie)).await.body["items"][0].clone();
    // Sonarr has listed no episodes for it yet.
    sqlx::query("DELETE FROM item WHERE kind = 'episode'").execute(&app.state.db).await.unwrap();
    let r = app
        .send(
            common::req(axum::http::Method::PUT, &format!("/api/v1/library/{}/original-language", show["id"]))
                .body(serde_json::json!({ "language": "ja" }).to_string())
                .cookie(&cookie),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    let kept: String =
        sqlx::query_scalar("SELECT original_lang FROM title_original").fetch_one(&app.state.db).await.unwrap();
    assert_eq!(kept, "jpn", "kept for the episodes a later sync brings");
}
