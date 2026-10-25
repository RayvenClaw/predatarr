//! Discovery end to end: the real predatarr image, a real (pinned) Sonarr,
//! and the live sources (AniList, ARM, the id lists, Sonarr's metadata
//! proxy). Opt-in, because it needs egress and live data
//! (anime-discovery spec §10.2 "E2E online"):
//!
//!   docker compose -f compose.test.yaml run --rm e2e-discover
//!   docker compose -f compose.test.yaml down -v
//!
//! It proves what the fake Sonarr can't: that real Sonarr 4 accepts the
//! add-series body and the season-monitoring PUT exactly as predatarr sends them.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Frieren: Beyond Journey's End (TVDB), the probe's sequel example.
const FRIEREN_TVDB: i64 = 424536;
const ROOT: &str = "/media/tv";
/// The Frieren season predatarr is asked to monitor.
const SEASON: i64 = 1;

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
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

struct Sonarr {
    base: String,
    key: String,
    http: reqwest::Client,
}

impl Sonarr {
    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Value {
        let mut req = self.http.request(method.clone(), format!("{}{path}", self.base)).header("X-Api-Key", &self.key);
        if let Some(b) = body {
            req = req.json(&b);
        }
        let resp = req.send().await.unwrap_or_else(|e| panic!("{method} {path}: {e}"));
        let status = resp.status();
        let text = resp.text().await.unwrap();
        assert!(status.is_success(), "{method} {path} -> {status}: {text}");
        serde_json::from_str(&text).unwrap_or(Value::Null)
    }

    async fn get(&self, path: &str) -> Value {
        self.call(reqwest::Method::GET, path, None).await
    }

    async fn post(&self, path: &str, body: Value) -> Value {
        self.call(reqwest::Method::POST, path, Some(body)).await
    }

    async fn series_by_tvdb(&self, tvdb: i64) -> Option<Value> {
        self.get("/api/v3/series").await.as_array()?.iter().find(|s| s["tvdbId"] == tvdb).cloned()
    }
}

struct Predatarr {
    base: String,
    cookie: String,
    http: reqwest::Client,
}

impl Predatarr {
    async fn login(base: String, http: reqwest::Client) -> Self {
        let resp = http
            .post(format!("{base}/api/v1/auth/login"))
            .header("Origin", &base)
            .json(&json!({ "username": "admin", "password": secret("admin_password") }))
            .send()
            .await
            .unwrap();
        assert!(resp.status().is_success(), "login failed: {}", resp.status());
        let cookie = resp.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_owned();
        Self { base, cookie, http }
    }

    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut req = self.http.request(method, format!("{}/api/v1{path}", self.base)).header("Cookie", &self.cookie);
        if let Some(b) = body {
            req = req.header("Origin", &self.base).json(&b);
        }
        let resp = req.send().await.unwrap();
        let status = resp.status().as_u16();
        (status, resp.json().await.unwrap_or(Value::Null))
    }

    async fn get(&self, path: &str) -> Value {
        let (status, body) = self.call(reqwest::Method::GET, path, None).await;
        assert_eq!(status, 200, "GET {path}: {body}");
        body
    }

    async fn send(&self, method: reqwest::Method, path: &str, body: Value) -> Value {
        let (status, resp) = self.call(method.clone(), path, Some(body)).await;
        assert!((200..300).contains(&status), "{method} {path} -> {status}: {resp}");
        resp
    }

    async fn state(&self, id: i64) -> String {
        self.get(&format!("/discovery/candidates/{id}")).await["decision"]["state"].as_str().unwrap_or("").to_owned()
    }

    async fn wait_state(&self, id: i64, want: &str) {
        wait_for(&format!("candidate {id} to become {want}"), 180, || async {
            let s = self.state(id).await;
            assert_ne!(
                s,
                "failed",
                "candidate {id} failed: {}",
                self.get(&format!("/discovery/candidates/{id}")).await
            );
            (s == want).then_some(())
        })
        .await;
    }
}

#[tokio::test]
#[ignore = "needs the compose.test.yaml services and internet egress"]
async fn discovery_adds_and_monitors_in_a_real_sonarr() {
    // reqwest is built without a default crypto provider (rustls-no-provider).
    predatarr::tls::install_provider();
    let http = reqwest::Client::builder().timeout(Duration::from_secs(120)).build().unwrap();
    let sonarr = Sonarr { base: env("E2E_SONARR"), key: secret("arr_key"), http: http.clone() };

    // Sonarr: a root folder, and Frieren already in the library with every season unmonitored.
    let roots = sonarr.get("/api/v3/rootfolder").await;
    if !roots.as_array().unwrap().iter().any(|r| r["path"] == ROOT) {
        sonarr.post("/api/v3/rootfolder", json!({ "path": ROOT })).await;
    }
    let profile = sonarr.get("/api/v3/qualityprofile").await[0]["id"].as_i64().unwrap();
    if sonarr.series_by_tvdb(FRIEREN_TVDB).await.is_none() {
        let mut s = sonarr.get(&format!("/api/v3/series/lookup?term=tvdb:{FRIEREN_TVDB}")).await[0].clone();
        s["qualityProfileId"] = json!(profile);
        s["rootFolderPath"] = json!(ROOT);
        s["monitored"] = json!(true);
        s["monitorNewItems"] = json!("none");
        s["addOptions"] = json!({ "monitor": "none", "searchForMissingEpisodes": false });
        sonarr.post("/api/v3/series", s).await;
    }
    // Adding with `monitor: none` unmonitors the whole series, and predatarr
    // rightly never touches an unmonitored series. Make it the case this step
    // needs: series monitored, season 1 not, held over two checks 5 s apart
    // (Sonarr's post-add refresh may rewrite the flags).
    let deadline = Instant::now() + Duration::from_secs(180);
    let mut held = 0;
    let frieren = loop {
        assert!(Instant::now() < deadline, "timed out preparing Frieren's monitoring");
        let mut series = sonarr.series_by_tvdb(FRIEREN_TVDB).await.expect("Frieren is in Sonarr");
        let id = series["id"].as_i64().unwrap();
        let idx = series["seasons"].as_array().unwrap().iter().position(|x| x["seasonNumber"] == SEASON);
        let ready = idx.is_some_and(|i| series["seasons"][i]["monitored"] == false) && series["monitored"] == true;
        if ready {
            held += 1;
            if held == 2 {
                break series;
            }
        } else if let Some(i) = idx {
            held = 0;
            series["monitored"] = json!(true);
            series["seasons"][i]["monitored"] = json!(false);
            sonarr.call(reqwest::Method::PUT, &format!("/api/v3/series/{id}"), Some(series.clone())).await;
        } else {
            held = 0;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    };
    let frieren_id = frieren["id"].as_i64().unwrap();

    let p = Predatarr::login(env("E2E_PREDATARR"), http.clone()).await;
    let instance = p
        .send(
            reqwest::Method::POST,
            "/instances",
            json!({ "kind": "sonarr", "name": "Sonarr", "base_url": env("E2E_SONARR"), "api_key": secret("arr_key"), "allow_http": true }),
        )
        .await["id"]
        .as_i64()
        .unwrap();
    // Two AniList pages are plenty and keep the run inside the rate limit.
    p.send(reqwest::Method::PATCH, "/discovery/settings", json!({ "max_pages": 2 })).await;
    p.send(
        reqwest::Method::POST,
        "/discovery/rules",
        json!({ "position": 0, "definition": {
            "name": "E2E", "action": "propose",
            "match": { "formats": ["TV", "ONA"], "countries": ["JP"], "min_popularity": 0, "sequels": "filter" },
            "sonarr": { "instance_id": instance, "root_folder": ROOT, "quality_profile_id": profile, "tags": ["predatarr-e2e"] }
        } }),
    )
    .await;

    // A rule change already triggers a re-evaluation; "run now" fetches.
    wait_for("the run-now request to be accepted", 60, || async {
        (p.call(reqwest::Method::POST, "/discovery/run", Some(json!({}))).await.0 == 202).then_some(())
    })
    .await;
    let report = wait_for("a finished discovery run with candidates", 300, || async {
        let st = p.get("/discovery/status").await;
        let run = &st["last_run"];
        (!st["running"].as_bool().unwrap_or(true) && run["report"]["fetched"].as_u64().unwrap_or(0) > 0)
            .then(|| run.clone())
    })
    .await;
    println!("live run: {report}");
    assert_ne!(report["outcome"], "failed", "{report}");

    // 1. Approve a proposed new series with a confirmed mapping; Sonarr gets it as anime.
    let proposed = p.get("/discovery/candidates?state=proposed&limit=500").await;
    let items = proposed["items"].as_array().unwrap();
    let pick = items
        .iter()
        .find(|c| c["decision"]["plan"]["kind"] == "add_series" && c["mapping"]["confidence"] == "confirmed")
        .unwrap_or_else(|| panic!("no proposed show with a confirmed TVDB mapping in today's data: {proposed}"))
        .clone();
    let id = pick["anilist_id"].as_i64().unwrap();
    let tvdb = pick["mapping"]["tvdb_id"].as_i64().unwrap();
    println!("approving AniList {id} ({}) → TVDB {tvdb}", pick["title"]);
    p.send(reqwest::Method::POST, "/discovery/actions", json!({ "action": "approve", "ids": [id] })).await;
    p.wait_state(id, "added").await;
    let added = sonarr.series_by_tvdb(tvdb).await.expect("the series is in Sonarr");
    assert_eq!(added["seriesType"], "anime");
    assert_eq!(added["monitored"], true);
    assert_eq!(added["monitorNewItems"], "all");
    assert_eq!(added["qualityProfileId"], profile);
    assert_eq!(added["rootFolderPath"].as_str().map(|r| r.trim_end_matches('/')), Some(ROOT));
    let tag =
        sonarr.get("/api/v3/tag").await.as_array().unwrap().iter().find(|t| t["label"] == "predatarr-e2e").cloned();
    let tag = tag.expect("the rule's tag was created")["id"].clone();
    assert!(added["tags"].as_array().unwrap().contains(&tag), "{added}");
    let detail = p.get(&format!("/discovery/candidates/{id}")).await;
    assert_eq!(detail["decision"]["sonarr_series_id"], added["id"]);

    // 2. Map another proposed show onto an unmonitored Frieren season; approving
    //    monitors exactly that season through a real PUT.
    let season = SEASON;
    let other =
        items.iter().map(|c| c["anilist_id"].as_i64().unwrap()).find(|&c| c != id).expect("a second proposed show");
    p.send(
        reqwest::Method::POST,
        "/discovery/actions",
        json!({ "action": "map", "ids": [other], "tvdb_id": FRIEREN_TVDB, "tvdb_season": season }),
    )
    .await;
    wait_for("the mapped show to be re-planned", 120, || async {
        let d = p.get(&format!("/discovery/candidates/{other}")).await;
        (d["decision"]["plan"]["kind"] == "monitor_season").then_some(())
    })
    .await;
    let before = sonarr.get(&format!("/api/v3/series/{frieren_id}")).await;
    p.send(reqwest::Method::POST, "/discovery/actions", json!({ "action": "approve", "ids": [other] })).await;
    p.wait_state(other, "season_monitored").await;
    let after = sonarr.get(&format!("/api/v3/series/{frieren_id}")).await;
    for (b, a) in before["seasons"].as_array().unwrap().iter().zip(after["seasons"].as_array().unwrap()) {
        let n = b["seasonNumber"].as_i64().unwrap();
        let want = if n == season { json!(true) } else { b["monitored"].clone() };
        assert_eq!(a["monitored"], want, "season {n}");
    }
    for field in ["monitored", "monitorNewItems", "seriesType", "qualityProfileId", "path", "tags"] {
        assert_eq!(after[field], before[field], "{field} must not change");
    }

    // Both writes are in predatarr's audit log.
    let audit = p.get("/audit").await;
    let actions: Vec<&str> = audit.as_array().unwrap().iter().filter_map(|a| a["action"].as_str()).collect();
    assert!(
        actions.contains(&"discovery_series_added") && actions.contains(&"discovery_season_monitored"),
        "{actions:?}"
    );
}
