//! End-to-end against real Radarr and Sonarr (SPEC §11 "E2E").
//!
//! Ignored by default; `docker compose -f compose.test.yaml run --rm e2e`
//! runs it with the services and generated media from that file.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set; run through compose.test.yaml"))
}

fn secret(name: &str) -> String {
    std::fs::read_to_string(format!("{}/{name}", env("E2E_SECRETS"))).unwrap().trim().to_owned()
}

/// Poll `check` until it returns Some, or fail after `secs`.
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

#[derive(Clone)]
struct Arr {
    base: String,
    key: String,
    http: reqwest::Client,
}

impl Arr {
    async fn call(&self, method: reqwest::Method, path: &str, body: Option<&Value>) -> Value {
        let mut req = self.http.request(method.clone(), format!("{}{path}", self.base)).header("X-Api-Key", &self.key);
        if let Some(b) = body {
            req = req.json(b);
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
        self.call(reqwest::Method::POST, path, Some(&body)).await
    }

    async fn put(&self, path: &str, body: Value) -> Value {
        self.call(reqwest::Method::PUT, path, Some(&body)).await
    }

    /// Root folder, subtitle import, and the id of the "Any" quality profile.
    async fn prepare(&self, root: &str) -> i64 {
        let roots = self.get("/api/v3/rootfolder").await;
        if !roots.as_array().unwrap().iter().any(|r| r["path"] == root) {
            self.post("/api/v3/rootfolder", json!({ "path": root })).await;
        }
        let mut mm = self.get("/api/v3/config/mediamanagement").await;
        mm["importExtraFiles"] = json!(true);
        mm["extraFileExtensions"] = json!("srt");
        let id = mm["id"].as_i64().unwrap();
        self.put(&format!("/api/v3/config/mediamanagement/{id}"), mm).await;
        let profiles = self.get("/api/v3/qualityprofile").await;
        profiles.as_array().unwrap().iter().find(|p| p["name"] == "Any").unwrap_or(&profiles[0])["id"].as_i64().unwrap()
    }

    /// `(name, status)` of the *arr's recent commands.
    async fn command_names_with_status(&self) -> Vec<(String, String)> {
        self.get("/api/v3/command")
            .await
            .as_array()
            .unwrap()
            .iter()
            .map(|c| (c["name"].as_str().unwrap_or("").to_owned(), c["status"].as_str().unwrap_or("").to_owned()))
            .collect()
    }
}

const MOVIES: &[(i64, &str)] = &[
    (603, "The Matrix (1999)"),
    (27205, "Inception (2010)"),
    (129, "Spirited Away (2001)"),
    (194, "Amelie (2001)"),
    (387, "Das Boot (1981)"),
    (496243, "Parasite (2019)"),
    (238, "The Godfather (1972)"),
];

async fn setup_radarr(r: &Arr) {
    let profile = r.prepare("/media/movies").await;
    let existing: Vec<i64> =
        r.get("/api/v3/movie").await.as_array().unwrap().iter().map(|m| m["tmdbId"].as_i64().unwrap()).collect();
    for &(tmdb, folder) in MOVIES {
        if existing.contains(&tmdb) {
            continue;
        }
        let mut movie = r.get(&format!("/api/v3/movie/lookup/tmdb?tmdbId={tmdb}")).await;
        movie["qualityProfileId"] = json!(profile);
        movie["path"] = json!(format!("/media/movies/{folder}"));
        movie["monitored"] = json!(true);
        movie["minimumAvailability"] = json!("released");
        movie["addOptions"] = json!({ "searchForMovie": false, "monitor": "movieOnly" });
        r.post("/api/v3/movie", movie).await;
    }
    // Six of the seven have files; wait until all six are imported with mediaInfo,
    // and Parasite's external subtitle is known.
    wait_for("Radarr to import the library", 300, || async {
        let movies = r.get("/api/v3/movie").await;
        let ready = movies
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["movieFile"]["mediaInfo"]["audioLanguages"].is_string())
            .count();
        let parasite = movies.as_array().unwrap().iter().find(|m| m["tmdbId"] == 496243)?["id"].as_i64()?;
        let extras = r.get(&format!("/api/v3/extrafile?movieId={parasite}")).await;
        (ready == 6 && extras.as_array().is_some_and(|e| !e.is_empty())).then_some(())
    })
    .await;
}

/// Add a series unmonitored; returns its id.
async fn add_series(s: &Arr, tvdb: i64, folder: &str, profile: i64) -> i64 {
    let series_list = s.get("/api/v3/series").await;
    if let Some(x) = series_list.as_array().unwrap().iter().find(|x| x["tvdbId"] == tvdb) {
        return x["id"].as_i64().unwrap();
    }
    let mut series = s.get(&format!("/api/v3/series/lookup?term=tvdb:{tvdb}")).await[0].clone();
    series["qualityProfileId"] = json!(profile);
    series["path"] = json!(format!("/media/tv/{folder}"));
    series["monitored"] = json!(true);
    series["seasonFolder"] = json!(true);
    series["addOptions"] =
        json!({ "monitor": "none", "searchForMissingEpisodes": false, "searchForCutoffUnmetEpisodes": false });
    // No extra RescanSeries: Sonarr scans on add, and a second concurrent scan
    // makes it import every file twice.
    s.post("/api/v3/series", series).await["id"].as_i64().unwrap()
}

/// Monitor the series and exactly `episodes` of it. Sonarr applies the add
/// options (`monitor: none`) after its post-add refresh, so this runs once the
/// import has settled and re-checks that the flags held.
async fn monitor(s: &Arr, id: i64, episodes: &[(i64, i64)]) {
    wait_for("Sonarr to keep the monitoring", 120, || async {
        let mut series = s.get(&format!("/api/v3/series/{id}")).await;
        if series["monitored"] != true {
            series["monitored"] = json!(true);
            s.put(&format!("/api/v3/series/{id}"), series.clone()).await;
        }
        let eps = s.get(&format!("/api/v3/episode?seriesId={id}")).await;
        let wanted: Vec<&Value> = eps
            .as_array()?
            .iter()
            .filter(|e| episodes.contains(&(e["seasonNumber"].as_i64().unwrap(), e["episodeNumber"].as_i64().unwrap())))
            .collect();
        assert_eq!(wanted.len(), episodes.len(), "episodes to monitor not found for series {id}");
        if wanted.iter().all(|e| e["monitored"] == true) && series["monitored"] == true {
            return Some(());
        }
        let ids: Vec<i64> = wanted.iter().map(|e| e["id"].as_i64().unwrap()).collect();
        s.put("/api/v3/episode/monitor", json!({ "episodeIds": ids, "monitored": true })).await;
        None
    })
    .await;
}

async fn setup_sonarr(s: &Arr) {
    let profile = s.prepare("/media/tv").await;
    let bb = add_series(s, 81189, "Breaking Bad", profile).await;
    let dark = add_series(s, 334824, "Dark", profile).await;
    wait_for("Sonarr to import the episodes", 300, || async {
        let mut paths = std::collections::BTreeSet::new();
        for id in [bb, dark] {
            let f = s.get(&format!("/api/v3/episodefile?seriesId={id}")).await;
            for file in f.as_array().unwrap().iter().filter(|f| f["mediaInfo"]["audioLanguages"].is_string()) {
                paths.insert(file["path"].as_str().unwrap_or_default().to_owned());
            }
        }
        (paths.len() == 3).then_some(())
    })
    .await;
    // Let the post-add refresh finish before monitoring.
    wait_for("Sonarr's refresh commands to finish", 120, || async {
        let busy = s
            .command_names_with_status()
            .await
            .iter()
            .any(|(n, st)| n.starts_with("RefreshSeries") && st != "completed");
        (!busy).then_some(())
    })
    .await;
    monitor(s, bb, &[(1, 1), (1, 2), (1, 3)]).await;
    monitor(s, dark, &[(1, 1)]).await;
}

/// A predatarr API session.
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

    async fn add_instance(&self, kind: &str, url: &str, target: i64) -> i64 {
        let inst = self
            .send(
                reqwest::Method::POST,
                "/instances",
                // Neither *arr has an indexer, and the M2 check below wants predatarr to hunt anyway:
                // without this the *arr's IndexerSearchCheck holds every automatic search back
                // (docs/specs/arr-health.md §4). Neither has a download client either, which holds them
                // back as well unless that gate is off too.
                json!({ "kind": kind, "name": kind, "base_url": url, "api_key": secret("arr_key"), "allow_http": true,
                        "settings": { "health_gate": false, "download_client_gate": false } }),
            )
            .await;
        let id = inst["id"].as_i64().unwrap();
        self.send(
            reqwest::Method::PUT,
            &format!("/instances/{id}/assignments"),
            json!({ "default_target_id": target, "overrides": [] }),
        )
        .await;
        id
    }

    async fn sync(&self, id: i64) {
        let started = predatarr::now();
        self.send(reqwest::Method::POST, &format!("/instances/{id}/sync"), json!({})).await;
        wait_for("predatarr to sync", 120, || async {
            let inst = self.get(&format!("/instances/{id}")).await;
            let done = inst["run"]["syncing"] == false
                && inst["last_sync"]["ok"] == true
                && inst["last_sync"]["at"].as_i64() >= Some(started);
            done.then_some(())
        })
        .await;
    }
}

#[tokio::test]
#[ignore = "needs the compose.test.yaml stack"]
async fn real_radarr_and_sonarr_produce_the_expected_findings() {
    // reqwest is built without a default crypto provider (rustls-no-provider).
    predatarr::tls::install_provider();
    let http = reqwest::Client::builder().timeout(Duration::from_secs(60)).build().unwrap();
    let key = secret("arr_key");
    let radarr = Arr { base: env("E2E_RADARR"), key: key.clone(), http: http.clone() };
    let sonarr = Arr { base: env("E2E_SONARR"), key, http: http.clone() };
    tokio::join!(setup_radarr(&radarr), setup_sonarr(&sonarr));

    let p = Predatarr::login(env("E2E_PREDATARR"), http).await;
    let target = p
        .send(
            reqwest::Method::POST,
            "/targets",
            json!({
                "name": "German household",
                "accept": [
                    { "audio": { "any_of": ["deu"] } },
                    { "audio": { "any_of": ["$original"] }, "subtitles": { "any_of": ["deu"] } }
                ]
            }),
        )
        .await["id"]
        .as_i64()
        .unwrap();
    let r_id = p.add_instance("radarr", &radarr.base, target).await;
    let s_id = p.add_instance("sonarr", &sonarr.base, target).await;
    p.sync(r_id).await;
    p.sync(s_id).await;

    queue_endpoints_answer_as_predatarr_expects(&radarr, &sonarr).await;
    for id in [r_id, s_id] {
        p.send(reqwest::Method::PATCH, &format!("/instances/{id}"), json!({ "settings": { "queue_mode": "propose" } }))
            .await;
        p.send(reqwest::Method::POST, &format!("/instances/{id}/queue/scan"), json!({})).await;
    }
    // Both scans read the real, empty queues and finish without a warning.
    wait_for("both queue scans", 60, || async {
        let logs = p.get("/logs?level=info&q=queue%20scan%20finished&limit=50").await;
        (logs.as_array()?.len() >= 2).then_some(())
    })
    .await;
    let warn = p.get("/logs?level=warn&q=queue%20scan%20failed&limit=50").await;
    assert_eq!(warn, json!([]), "a queue scan failed against the real instances");

    let items = p.get("/items?limit=500").await;
    let mut got: BTreeMap<String, (String, Vec<String>, bool)> = BTreeMap::new();
    for it in items["items"].as_array().unwrap() {
        let key = match (it["season"].as_i64(), it["episode"].as_i64()) {
            (Some(s), Some(e)) => format!("{} S{s:02}E{e:02}", it["title"].as_str().unwrap()),
            _ => it["title"].as_str().unwrap().to_owned(),
        };
        let kinds = it["kinds"].as_array().unwrap().iter().map(|k| k.as_str().unwrap().to_owned()).collect();
        got.insert(key, (it["status"].as_str().unwrap().to_owned(), kinds, it["inferred"] == true));
    }
    let row = |s: &str, k: &[&str], inferred: bool| (s.to_owned(), k.iter().map(|x| x.to_string()).collect(), inferred);
    let expected = [
        ("The Matrix", row("violation", &["subtitle"], false)),
        ("Inception", row("ok", &[], false)),
        ("Spirited Away", row("ok", &[], false)),
        ("Amélie", row("violation", &["audio"], false)),
        ("Das Boot", row("ok", &[], true)),
        ("Parasite", row("ok", &[], false)),
        ("The Godfather", row("missing", &["missing"], false)),
        ("Breaking Bad S01E01", row("ok", &[], false)),
        ("Breaking Bad S01E02", row("violation", &["subtitle"], false)),
        ("Breaking Bad S01E03", row("missing", &["missing"], false)),
        ("Dark S01E01", row("ok", &[], false)),
    ];
    let mut failures = Vec::new();
    for (name, want) in &expected {
        match got.get(*name) {
            Some(have) if have == want => {}
            other => failures.push(format!("{name}: want {want:?}, got {other:?}")),
        }
    }
    // Every other episode is unmonitored, so excluded.
    let others: Vec<_> =
        got.iter().filter(|(k, _)| !expected.iter().any(|(n, _)| n == k)).filter(|(_, v)| v.0 != "excluded").collect();
    assert!(
        failures.is_empty() && others.is_empty(),
        "findings differ:\n{}\nunexpected: {others:?}",
        failures.join("\n")
    );

    // M2: predatarr hunts on its own. Radarr's default "Any" profile has
    // upgrades disabled, so every Radarr violation is blocked and only the
    // missing movie may be searched; subtitle findings are report-only. On
    // Sonarr that leaves the missing episode. Neither *arr has indexers, so
    // the searches finish without a grab and the items cool down.
    let hunts = wait_for("predatarr to hunt on both instances", 240, || async {
        let hunts = p.get("/hunts?state=completed,failed").await;
        let done: Vec<Value> = hunts
            .as_array()
            .unwrap()
            .iter()
            .filter(|h| h["command"].as_str().unwrap_or("").ends_with("Search"))
            .cloned()
            .collect();
        let both = [r_id, s_id].iter().all(|id| done.iter().any(|h| h["instance_id"] == *id));
        both.then_some(done)
    })
    .await;
    let mut searched: Vec<String> = hunts
        .iter()
        .flat_map(|h| h["items"].as_array().unwrap().iter())
        .map(|i| match (i["season"].as_i64(), i["episode"].as_i64()) {
            (Some(s), Some(e)) => format!("{} S{s:02}E{e:02}", i["title"].as_str().unwrap()),
            _ => i["title"].as_str().unwrap().to_owned(),
        })
        .collect();
    searched.sort();
    searched.dedup();
    assert_eq!(searched, ["Breaking Bad S01E03", "The Godfather"], "only the missing items are hunted");
    for h in &hunts {
        assert_eq!(h["trigger"], "auto");
        assert!(h["search_units"].as_i64().unwrap() >= 1);
    }

    // Each hunt reached the *arr as exactly that command, and nothing else was searched.
    let godfather_arr =
        radarr.get("/api/v3/movie").await.as_array().unwrap().iter().find(|m| m["tmdbId"] == 238).unwrap()["id"]
            .clone();
    let radarr_searches: Vec<Value> = radarr
        .get("/api/v3/command")
        .await
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["name"].as_str().unwrap_or("").contains("Search"))
        .cloned()
        .collect();
    assert!(!radarr_searches.is_empty(), "Radarr never saw the search");
    for c in &radarr_searches {
        assert_eq!(c["name"], "MoviesSearch", "{c}");
        assert_eq!(c["body"]["movieIds"], json!([godfather_arr]), "a blocked or report-only movie was searched: {c}");
    }
    for c in sonarr.get("/api/v3/command").await.as_array().unwrap() {
        let name = c["name"].as_str().unwrap_or("");
        if name.contains("Search") {
            assert_eq!(name, "EpisodeSearch", "{c}");
            assert_eq!(c["body"]["episodeIds"].as_array().map(Vec::len), Some(1), "{c}");
        }
    }

    // No grab came, so the tracked items moved on to cooldown.
    let godfather =
        items["items"].as_array().unwrap().iter().find(|i| i["title"] == "The Godfather").unwrap()["id"].clone();
    let state = wait_for("the hunted movie to cool down", 120, || async {
        let d = p.get(&format!("/items/{godfather}")).await;
        (d["hunt"]["state"] == "cooldown").then_some(d)
    })
    .await;
    assert!(state["hunt"]["cooldown_until"].as_i64().unwrap() > predatarr::now() + 86_400);
    let inst = p.get(&format!("/instances/{r_id}")).await;
    assert!(inst["hunt"]["units_last_hour"].as_i64().unwrap() >= 1);
    println!("e2e: {} hunts tracked to cooldown", hunts.len());

    // The item detail explains the inferred finding.
    let boot = items["items"].as_array().unwrap().iter().find(|i| i["title"] == "Das Boot").unwrap()["id"].clone();
    let detail = p.get(&format!("/items/{boot}")).await;
    assert_eq!(detail["trace"]["alternatives"][0]["clauses"][0]["langs"][0]["via"], "release name");
    println!("e2e: {} items checked, {} findings matched", got.len(), expected.len());

    release_checks_answer_as_predatarr_expects(&p, &items).await;
}

/// Queue automation reads `/queue` and `/manualimport` and removes entries with
/// `DELETE /queue/{id}`. No download client runs here, so the queue is empty, but the
/// real instances must still answer in the shapes predatarr's models parse.
async fn queue_endpoints_answer_as_predatarr_expects(radarr: &Arr, sonarr: &Arr) {
    use predatarr::arr::models::{ManualImportFile, QueuePage};

    for (arr, unknown) in [(radarr, "includeUnknownMovieItems"), (sonarr, "includeUnknownSeriesItems")] {
        let page = arr.get(&format!("/api/v3/queue?page=1&pageSize=200&{unknown}=true")).await;
        let page: QueuePage = serde_json::from_value(page).expect("the queue page parses");
        assert_eq!((page.total_records, page.records.len()), (0, 0));
        // Removing an entry that is not there answers 404, which predatarr reads as "already gone".
        let resp = arr
            .http
            .delete(format!(
                "{}/api/v3/queue/999999?removeFromClient=false&blocklist=false&skipRedownload=true&changeCategory=false",
                arr.base
            ))
            .header("X-Api-Key", &arr.key)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status().as_u16(), 404, "{} DELETE of a missing queue entry", arr.base);
        // A download id the instance does not know lists nothing.
        let listing = arr.get("/api/v3/manualimport?downloadId=NOSUCH&filterExistingFiles=true").await;
        assert_eq!(listing, json!([]), "{}", arr.base);
    }

    // The real listing of a folder: what a stuck download looks like to predatarr.
    let listing = radarr.get("/api/v3/manualimport?folder=/media/movies&filterExistingFiles=false").await;
    let files = listing.as_array().expect("a manual-import listing is an array");
    println!("e2e: manual import lists {} file(s) under /media/movies", files.len());
    for f in files {
        let parsed: ManualImportFile = serde_json::from_value(f.clone()).expect("a listed file parses");
        assert!(parsed.valid(), "{f}");
        let ev = parsed.evidence();
        assert!(ev.quality.resolution > 0 || !ev.quality.name.is_empty(), "no quality in {f}");
        println!(
            "e2e:   {} movie={:?} quality={} langs={:?} rejections={:?}",
            ev.relative_path,
            parsed.movie.as_ref().map(|m| m.id),
            ev.quality.name,
            parsed.language_names(),
            parsed.rejections.iter().map(|r| r.reason.clone()).collect::<Vec<_>>()
        );
    }
}

/// The interactive search (`GET /release`) answers in the shape predatarr judges. This stack has
/// no indexer, so the real *arr finds nothing, which is a verdict of its own.
async fn release_checks_answer_as_predatarr_expects(p: &Predatarr, items: &Value) {
    let pick = |instance: &str| {
        items["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["instance_name"] == instance && matches!(i["status"].as_str(), Some("violation" | "missing")))
            .map(|i| i["id"].as_i64().unwrap())
            .unwrap_or_else(|| panic!("no actionable {instance} item"))
    };
    for id in [pick("radarr"), pick("sonarr")] {
        p.send(reqwest::Method::POST, &format!("/items/{id}/release-check"), json!({})).await;
        let check = wait_for("the release check", 120, || async {
            let d = p.get(&format!("/items/{id}")).await;
            (d["release_check"]["running"] == false).then(|| d["release_check"].clone())
        })
        .await;
        assert_eq!(check["error"], Value::Null, "{check}");
        assert_eq!(check["last"]["verdict"], "no_releases", "{check}");
    }
    println!("e2e: release checks answered by real Radarr and Sonarr");
}
