//! End-to-end for language titles against a real Radarr: an indexer that names the German release
//! by its German title and ignores ids (docs/specs/language-titles.md §11). Without the feature the
//! *arr finds nothing; with it predatarr also searches by the user's German title, renames the
//! release, and Radarr maps it to the movie. It also settles that Radarr accepts a first page with
//! more releases than `limit` (probe P5).
//!
//! Ignored by default; `docker compose -f compose.test.yaml run --rm e2e-titles`.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set; run through compose.test.yaml"))
}

fn secret(name: &str) -> String {
    std::fs::read_to_string(format!("{}/{name}", env("E2E_SECRETS"))).unwrap().trim().to_owned()
}

async fn wait_for<T, F, Fut>(what: &str, secs: u64, mut check: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(v) = check().await {
            return v;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

struct Api {
    base: String,
    http: reqwest::Client,
    headers: Vec<(&'static str, String)>,
}

impl Api {
    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut req = self.http.request(method.clone(), format!("{}{path}", self.base));
        for (k, v) in &self.headers {
            req = req.header(*k, v);
        }
        if let Some(b) = &body {
            req = req.header("Origin", &self.base).json(b);
        } else if method != reqwest::Method::GET && self.headers.iter().any(|(k, _)| *k == "Cookie") {
            req = req.header("Origin", &self.base).header("Content-Type", "application/json");
        }
        let resp = req.send().await.unwrap_or_else(|e| panic!("{method} {path}: {e}"));
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
    }

    async fn ok(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Value {
        let (status, v) = self.call(method.clone(), path, body).await;
        assert!((200..300).contains(&status), "{method} {path} -> {status}: {v}");
        v
    }
}

async fn indexer_log(http: &reqwest::Client) -> Vec<Value> {
    let log: Value = http.get(format!("{}/_log", env("E2E_INDEXER"))).send().await.unwrap().json().await.unwrap();
    log.as_array()
        .unwrap()
        .iter()
        .filter(|e| {
            e["path"] == "/german/api" && e["query"]["t"] != "caps" && e["query"]["apikey"] == "UPSTREAMKEY-e2e"
        })
        .cloned()
        .collect()
}

#[tokio::test]
#[ignore = "needs the compose.test.yaml stack"]
async fn radarr_finds_and_accepts_a_release_named_by_its_german_title() {
    const GET: reqwest::Method = reqwest::Method::GET;
    const POST: reqwest::Method = reqwest::Method::POST;
    const PUT: reqwest::Method = reqwest::Method::PUT;
    const PATCH: reqwest::Method = reqwest::Method::PATCH;

    // reqwest is built without a default crypto provider (rustls-no-provider).
    predatarr::tls::install_provider();
    let http = reqwest::Client::builder().timeout(Duration::from_secs(120)).build().unwrap();
    let arr_key = secret("arr_key");
    let radarr = Api { base: env("E2E_RADARR"), http: http.clone(), headers: vec![("X-Api-Key", arr_key.clone())] };

    let base = env("E2E_PREDATARR");
    let login = http
        .post(format!("{base}/api/v1/auth/login"))
        .header("Origin", &base)
        .json(&json!({ "username": "admin", "password": secret("admin_password") }))
        .send()
        .await
        .unwrap();
    assert!(login.status().is_success());
    let cookie = login.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_owned();
    let p = Api { base: base.clone(), http: http.clone(), headers: vec![("Cookie", cookie)] };

    // The Matrix is in Radarr's library.
    let roots = radarr.ok(GET, "/api/v3/rootfolder", None).await;
    if !roots.as_array().unwrap().iter().any(|r| r["path"] == "/media/movies") {
        radarr.ok(POST, "/api/v3/rootfolder", Some(json!({ "path": "/media/movies" }))).await;
    }
    let profile = radarr.ok(GET, "/api/v3/qualityprofile", None).await[0]["id"].as_i64().unwrap();
    let have = radarr.ok(GET, "/api/v3/movie", None).await;
    let movie_id = match have.as_array().unwrap().iter().find(|m| m["tmdbId"] == 603) {
        Some(m) => m["id"].as_i64().unwrap(),
        None => {
            let mut m = radarr.ok(GET, "/api/v3/movie/lookup/tmdb?tmdbId=603", None).await;
            m["qualityProfileId"] = json!(profile);
            m["path"] = json!("/media/movies/The Matrix (1999)");
            m["monitored"] = json!(true);
            m["addOptions"] = json!({ "searchForMovie": false });
            radarr.ok(POST, "/api/v3/movie", Some(m)).await["id"].as_i64().unwrap()
        }
    };

    // predatarr: the instance (titles still off), the German indexer, the link and the sync.
    let existing = p.ok(GET, "/api/v1/instances", None).await;
    let instance = match existing.as_array().unwrap().iter().find(|i| i["kind"] == "radarr") {
        Some(i) => i["id"].as_i64().unwrap(),
        None => p
            .ok(
                POST,
                "/api/v1/instances",
                Some(json!({ "kind": "radarr", "name": "radarr", "base_url": env("E2E_RADARR"), "api_key": arr_key, "allow_http": true })),
            )
            .await["id"]
            .as_i64()
            .unwrap(),
    };
    let ix = p
        .ok(
            POST,
            "/api/v1/indexers",
            Some(json!({ "name": "german", "protocol": "torrent", "base_url": "http://indexer:8080/german", "allow_http": true, "api_key": "UPSTREAMKEY-e2e" })),
        )
        .await["id"]
        .as_i64()
        .unwrap();
    p.ok(PUT, &format!("/api/v1/instances/{instance}/indexers/{ix}"), Some(json!({}))).await;
    p.ok(
        PUT,
        &format!("/api/v1/instances/{instance}/indexer-sync"),
        Some(json!({ "level": "full", "proxy_url": "http://predatarr:9797" })),
    )
    .await;
    let synced = p.ok(POST, &format!("/api/v1/instances/{instance}/indexer-sync"), Some(json!({}))).await;
    assert_eq!(synced["failed"], json!(0), "{synced}");

    let interactive = || async {
        let found = radarr.ok(GET, &format!("/api/v3/release?movieId={movie_id}"), None).await;
        found
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["indexer"] == "Torrent indexers (predatarr)")
            .cloned()
            .collect::<Vec<_>>()
    };

    // Control: titles off. The indexer ignores ids, so the *arr's search yields only unrelated releases.
    let before = interactive().await;
    assert!(
        !before.iter().any(|r| r["title"].as_str().unwrap().contains("Matrix")),
        "without language titles nothing mentions the movie: {before:?}"
    );

    // Switch language titles on (renaming for real), let the library sync, add the German title.
    p.ok(
        PATCH,
        &format!("/api/v1/instances/{instance}"),
        Some(json!({ "settings": { "titles_enabled": true, "titles_languages": ["de", "en", "ja"], "titles_rewrite": "on", "titles_imdb": false } })),
    )
    .await;
    p.ok(POST, &format!("/api/v1/instances/{instance}/sync"), Some(json!({}))).await;
    let item = wait_for("the library titles", 90, || async {
        let list = p.ok(GET, &format!("/api/v1/titles?instance_id={instance}&q=Matrix"), None).await;
        list["items"].as_array().unwrap().first().map(|i| i["id"].as_i64().unwrap())
    })
    .await;
    p.ok(POST, &format!("/api/v1/titles/{item}/aliases"), Some(json!({ "title": "Die Matrix" }))).await;
    let m = wait_for("the title index", 30, || async {
        // 409 until the index has been rebuilt for the instance that was just switched on.
        let (status, r) = p
            .call(
                POST,
                "/api/v1/titles/match",
                Some(json!({ "instance_id": instance, "release_title": "Die.Matrix.1999.German.DL.1080p.BluRay.x264-GRP" })),
            )
            .await;
        (status == 200 && r["result"] == "rename").then_some(r)
    })
    .await;
    assert_eq!(m["renamed"], json!("The.Matrix.1999.German.DL.1080p.BluRay.x264-GRP"));

    // Radarr's interactive search now finds the German release, under the title Radarr parses.
    let searches_before = indexer_log(&http).await.len();
    let after = interactive().await;
    let german = after
        .iter()
        .find(|r| r["title"] == "The.Matrix.1999.German.DL.1080p.BluRay.x264-GRP")
        .unwrap_or_else(|| panic!("the German release is not among {} releases: {after:?}", after.len()));
    println!("release as Radarr sees it: {german}");
    assert_eq!(german["mappedMovieId"], json!(movie_id), "Radarr mapped the renamed release to the movie");
    assert!(
        german["rejections"].as_array().unwrap().iter().all(|r| !r.as_str().unwrap_or("").contains("Unknown")),
        "{german}"
    );
    assert!(after.len() > 100, "a page larger than `limit` was accepted: {} releases", after.len());
    assert!(!german.to_string().contains("UPSTREAMSECRET"), "the upstream key did not reach Radarr");
    let calls = indexer_log(&http).await;
    let texts: Vec<&str> = calls[searches_before..].iter().filter_map(|c| c["query"]["q"].as_str()).collect();
    assert!(texts.contains(&"Die Matrix"), "the German title was searched: {texts:?}");

    // The same search again costs the indexer nothing. (Radarr's own RSS polls are not searches for the movie.)
    let item_searches = |log: Vec<Value>| -> Vec<String> {
        log.iter()
            .filter(|c| {
                c["query"].get("q").is_some()
                    || c["query"].get("tmdbid").is_some()
                    || c["query"].get("imdbid").is_some()
            })
            .map(|c| c["query"].to_string())
            .collect()
    };
    let n = item_searches(indexer_log(&http).await);
    let _ = interactive().await;
    let m = item_searches(indexer_log(&http).await);
    assert_eq!(m, n, "a repeated search is served from the cache");

    // The rename is on the record.
    let renames = p.ok(GET, &format!("/api/v1/titles/renames?instance_id={instance}"), None).await;
    assert!(
        renames
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["applied"] == json!(true) && r["original"].as_str().unwrap().starts_with("Die.Matrix")),
        "{renames}"
    );
}
