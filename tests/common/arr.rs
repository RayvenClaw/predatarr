//! A mock Radarr/Sonarr serving the fixtures in tests/fixtures.

use std::path::PathBuf;

use predatarr::db::library::{self as lib, AssignmentRow, NewInstance};
use predatarr::http::AppState;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

pub const ARR_KEY: &str = "fixture-api-key-0123456789abcdef";

pub fn fixture(kind: &str, name: &str) -> serde_json::Value {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(kind).join(format!("{name}.json"));
    serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap()
}

async fn get(server: &MockServer, p: &str, body: serde_json::Value) {
    Mock::given(method("GET"))
        .and(path(p))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

async fn get_q(server: &MockServer, p: &str, key: &str, value: &str, body: serde_json::Value) {
    Mock::given(method("GET"))
        .and(path(p))
        .and(query_param(key, value))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .with_priority(1)
        .mount(server)
        .await;
}

pub async fn meta(server: &MockServer, kind: &str) {
    // Hunting endpoints: an empty queue and history, commands accepted.
    get(server, "/api/v3/queue/status", serde_json::json!({ "totalCount": 0 })).await;
    get(server, "/api/v3/history/since", serde_json::json!([])).await;
    get(server, "/api/v3/command", serde_json::json!([])).await;
    Mock::given(method("POST"))
        .and(path("/api/v3/command"))
        .respond_with(
            ResponseTemplate::new(201).set_body_json(serde_json::json!({ "id": 1, "name": "x", "status": "queued" })),
        )
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v3/command/1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({ "id": 1, "name": "x", "status": "completed" })),
        )
        .mount(server)
        .await;
    get(server, "/api/v3/system/status", fixture(kind, "system_status")).await;
    get(server, "/api/v3/language", fixture(kind, "language")).await;
    get(server, "/api/v3/qualityprofile", fixture(kind, "qualityprofile")).await;
    get(server, "/api/v3/customformat", fixture(kind, "customformat")).await;
    get(server, "/api/v3/tag", fixture(kind, "tag")).await;
    get(server, "/api/v3/config/mediamanagement", fixture(kind, "mediamanagement")).await;
}

pub async fn radarr() -> MockServer {
    let server = MockServer::start().await;
    mount_radarr(&server).await;
    server
}

pub async fn mount_radarr(server: &MockServer) {
    meta(server, "radarr").await;
    get(server, "/api/v3/movie", fixture("radarr", "movie")).await;
    get_q(server, "/api/v3/extrafile", "movieId", "5", fixture("radarr", "extrafile_5")).await;
    get_q(server, "/api/v3/extrafile", "movieId", "6", fixture("radarr", "extrafile_6")).await;
    // Every other movie has no extra files.
    Mock::given(method("GET"))
        .and(path("/api/v3/extrafile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([])))
        .with_priority(5)
        .mount(server)
        .await;
}

/// `radarr` or `sonarr`, whose every answer at `broken` is a 500 (mocks of one priority answer in
/// the order they were mounted).
pub async fn broken_at(kind: &str, broken: &str) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(path(broken)).respond_with(ResponseTemplate::new(500)).with_priority(1).mount(&server).await;
    if kind == "radarr" {
        mount_radarr(&server).await
    } else {
        mount_sonarr(&server, false, None).await
    }
    server
}

/// Sonarr; with `series2_fails`, every request for series 2 returns 500.
pub async fn sonarr(series2_fails: bool) -> MockServer {
    sonarr_with(series2_fails, None).await
}

/// The folder listing of series 1 that shows the pilot's German subtitle only while the flag is set.
struct Folder(std::sync::Arc<std::sync::Mutex<bool>>);

impl wiremock::Respond for Folder {
    fn respond(&self, _: &wiremock::Request) -> ResponseTemplate {
        let with = *self.0.lock().unwrap();
        let mut listing = fixture("sonarr", "filesystem_1");
        listing["files"].as_array_mut().unwrap().retain(|f| with || f["extension"] != ".srt");
        ResponseTemplate::new(200).set_body_json(listing)
    }
}

/// Like `sonarr`; with `folder`, the pilot's subtitle shows up in the listing once the flag is set.
pub async fn sonarr_with(series2_fails: bool, folder: Option<std::sync::Arc<std::sync::Mutex<bool>>>) -> MockServer {
    let server = MockServer::start().await;
    mount_sonarr(&server, series2_fails, folder).await;
    server
}

async fn mount_sonarr(
    server: &MockServer,
    series2_fails: bool,
    folder: Option<std::sync::Arc<std::sync::Mutex<bool>>>,
) {
    meta(server, "sonarr").await;
    get(server, "/api/v3/series", fixture("sonarr", "series")).await;
    get_q(server, "/api/v3/episode", "seriesId", "1", fixture("sonarr", "episode_1")).await;
    get_q(server, "/api/v3/episodefile", "seriesId", "1", fixture("sonarr", "episodefile_1")).await;
    match folder {
        Some(flag) => {
            Mock::given(method("GET"))
                .and(path("/api/v3/filesystem"))
                .and(query_param("path", "/media/tv/The Show/Season 01/"))
                .respond_with(Folder(flag))
                .with_priority(1)
                .mount(server)
                .await;
        }
        None => {
            get_q(
                server,
                "/api/v3/filesystem",
                "path",
                "/media/tv/The Show/Season 01/",
                fixture("sonarr", "filesystem_1"),
            )
            .await;
        }
    }
    if series2_fails {
        Mock::given(query_param("seriesId", "2"))
            .respond_with(ResponseTemplate::new(500))
            .with_priority(1)
            .mount(server)
            .await;
    } else {
        get_q(server, "/api/v3/episode", "seriesId", "2", fixture("sonarr", "episode_2")).await;
        get_q(server, "/api/v3/episodefile", "seriesId", "2", fixture("sonarr", "episodefile_2")).await;
        get_q(
            server,
            "/api/v3/filesystem",
            "path",
            "/media/tv/Other Show/Season 01/",
            serde_json::json!({ "files": [] }),
        )
        .await;
    }
}

/// The SPEC §4.1 example target.
pub fn spec_target() -> serde_json::Value {
    serde_json::json!({
        "name": "German household",
        "accept": [
            { "audio": { "any_of": ["deu"] } },
            { "audio": { "any_of": ["$original"] },
              "subtitles": { "any_of": ["deu"], "source": "any", "forced": "exclude", "sdh": "include" } }
        ],
        "quality": { "use_arr_cutoff": true, "min_resolution": null },
        "undetermined_audio": "unknown"
    })
}

/// Store an instance pointing at `url`, with `spec_target` as default and tag 2 → exclude.
pub async fn add_instance(state: &AppState, kind: &str, url: &str) -> i64 {
    let def = serde_json::to_string(&spec_target()).unwrap();
    let target = match lib::insert_target(&state.db, "German household", &def, 1).await.unwrap() {
        Some(id) => id,
        None => lib::list_targets(&state.db).await.unwrap()[0].id,
    };
    let settings = serde_json::to_string(&predatarr::settings::InstanceSettings::default()).unwrap();
    let new =
        NewInstance { kind, name: kind, base_url: url, allow_http: true, enabled: true, settings_json: &settings };
    let key = state.key.clone();
    let id = lib::insert_instance(&state.db, &new, |id| key.encrypt(ARR_KEY.as_bytes(), &lib::api_key_aad(id)), 1)
        .await
        .unwrap()
        .unwrap();
    lib::set_assignments(
        &state.db,
        id,
        &[
            AssignmentRow { arr_tag_id: Some(2), series_type: None, target_id: None },
            AssignmentRow { arr_tag_id: None, series_type: None, target_id: Some(target) },
        ],
    )
    .await
    .unwrap();
    id
}

#[derive(Debug, PartialEq, Eq)]
pub struct Row {
    pub status: String,
    pub kinds: i64,
    pub inferred: bool,
    pub blocked: Option<String>,
}

/// Findings keyed by item title (movies) or `title SxxEyy` (episodes).
pub async fn findings(state: &AppState, instance_id: i64) -> std::collections::BTreeMap<String, Row> {
    type Raw = (String, Option<i64>, Option<i64>, String, i64, bool, Option<String>);
    let rows: Vec<Raw> = sqlx::query_as(
        "SELECT i.title, i.season, i.episode, f.status, f.kinds, f.inferred, f.blocked_reason
         FROM item i JOIN finding f ON f.item_id = i.id WHERE i.instance_id = ?",
    )
    .bind(instance_id)
    .fetch_all(&state.db)
    .await
    .unwrap();
    rows.into_iter()
        .map(|(title, s, e, status, kinds, inferred, blocked)| {
            let key = match (s, e) {
                (Some(s), Some(e)) => format!("{title} S{s:02}E{e:02}"),
                _ => title,
            };
            (key, Row { status, kinds, inferred, blocked })
        })
        .collect()
}
