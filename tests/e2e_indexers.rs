//! End-to-end for the indexer proxy against real Radarr and Sonarr and a mock Torznab indexer
//! (docs/specs/indexer-proxy.md): predatarr adds itself to the *arr as an indexer, the *arr's own
//! save test and searches go through the proxy, repeated searches hit the cache, and sync removes
//! only what it created. Every linked indexer shares one entry per protocol, so one *arr search
//! reaches all of them. An indexer that goes down stays out of the *arr's own failure list.
//! Torrent grabs reach the *arr through predatarr in every form an indexer hands them out.
//!
//! Ignored by default; `docker compose -f compose.test.yaml run --rm e2e-indexers`.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// The one entry each *arr gets for its torrent indexers.
const ENTRY: &str = "Torrent indexers (predatarr)";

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
    async fn call(&self, method: reqwest::Method, path: &str, body: Option<&Value>) -> (u16, Value) {
        let mut req = self.http.request(method.clone(), format!("{}{path}", self.base));
        for (k, v) in &self.headers {
            req = req.header(*k, v);
        }
        if let Some(b) = body {
            req = req.header("Origin", &self.base).json(b);
        } else if method != reqwest::Method::GET && self.headers.iter().any(|(k, _)| *k == "Cookie") {
            // predatarr wants a same-origin JSON content type on every write, bodies or not.
            req = req.header("Origin", &self.base).header("Content-Type", "application/json");
        }
        let resp = req.send().await.unwrap_or_else(|e| panic!("{method} {path}: {e}"));
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
    }

    async fn ok(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Value {
        let (status, v) = self.call(method.clone(), path, body.as_ref()).await;
        assert!((200..300).contains(&status), "{method} {path} -> {status}: {v}");
        v
    }
}

fn field(entry: &Value, name: &str) -> Value {
    entry["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == name)
        .map(|f| f["value"].clone())
        .unwrap_or(Value::Null)
}

/// reqwest 0.13 brings no TLS crypto provider of its own; predatarr installs the one it uses.
fn client() -> reqwest::Client {
    predatarr::tls::install_provider();
    reqwest::Client::builder().timeout(Duration::from_secs(120)).build().unwrap()
}

/// What the mock indexer was asked by predatarr for the text-only indexer: `(path, query)`.
async fn text_searches(http: &reqwest::Client) -> Vec<(String, Value)> {
    let log: Value = http.get(format!("{}/_log", env("E2E_INDEXER"))).send().await.unwrap().json().await.unwrap();
    log.as_array()
        .unwrap()
        .iter()
        .filter(|e| e["query"]["t"] != "caps" && e["query"]["apikey"] == "UPSTREAMKEY-e2e2")
        .map(|e| (e["path"].as_str().unwrap().to_owned(), e["query"].clone()))
        .collect()
}

/// A predatarr session for the admin the stack was set up with.
async fn predatarr_session(http: &reqwest::Client) -> Api {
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
    Api { base, http: http.clone(), headers: vec![("Cookie", cookie)] }
}

/// What the mock indexer was asked by predatarr: `(path, query)` of every search.
async fn indexer_searches(http: &reqwest::Client) -> Vec<(String, Value)> {
    let log: Value = http.get(format!("{}/_log", env("E2E_INDEXER"))).send().await.unwrap().json().await.unwrap();
    log.as_array()
        .unwrap()
        .iter()
        // Only predatarr's own calls: Prowlarr, now also in Radarr, reaches the same mock with its key.
        .filter(|e| e["query"]["t"] != "caps" && e["query"]["apikey"] == "UPSTREAMKEY-e2e")
        .filter(|e| e["path"].as_str().unwrap().ends_with("/api"))
        .map(|e| (e["path"].as_str().unwrap().to_owned(), e["query"].clone()))
        .collect()
}

#[tokio::test]
#[ignore = "needs the compose.test.yaml stack"]
async fn predatarr_replaces_prowlarr_for_a_real_radarr_and_sonarr() {
    let http = client();
    let arr_key = secret("arr_key");
    let radarr = Api { base: env("E2E_RADARR"), http: http.clone(), headers: vec![("X-Api-Key", arr_key.clone())] };
    let sonarr = Api { base: env("E2E_SONARR"), http: http.clone(), headers: vec![("X-Api-Key", arr_key.clone())] };

    let p = predatarr_session(&http).await;
    let base = p.base.clone();
    const DELETE: reqwest::Method = reqwest::Method::DELETE;
    const GET: reqwest::Method = reqwest::Method::GET;
    const POST: reqwest::Method = reqwest::Method::POST;
    const PUT: reqwest::Method = reqwest::Method::PUT;

    // A library entry for the interactive search, and an unrelated entry predatarr must leave alone.
    let roots = radarr.ok(GET, "/api/v3/rootfolder", None).await;
    if !roots.as_array().unwrap().iter().any(|r| r["path"] == "/media/movies") {
        radarr.ok(POST, "/api/v3/rootfolder", Some(json!({ "path": "/media/movies" }))).await;
    }
    let profile = radarr.ok(GET, "/api/v3/qualityprofile", None).await[0]["id"].as_i64().unwrap();
    let have: Vec<Value> = radarr.ok(GET, "/api/v3/movie", None).await.as_array().unwrap().clone();
    let movie_id = match have.iter().find(|m| m["tmdbId"] == 603) {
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
    let mut manual = radarr
        .ok(GET, "/api/v3/indexer/schema", None)
        .await
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["implementation"] == "Torznab")
        .unwrap()
        .clone();
    manual["name"] = json!("manual-entry");
    for f in manual["fields"].as_array_mut().unwrap() {
        match f["name"].as_str() {
            Some("baseUrl") => f["value"] = json!("http://indexer:8080/ok"),
            Some("apiKey") => f["value"] = json!("whatever"),
            _ => {}
        }
    }
    // All three enable flags off: the *arr saves it without calling the indexer.
    let manual_id = radarr.ok(POST, "/api/v3/indexer", Some(manual)).await["id"].as_i64().unwrap();

    // A real Prowlarr with an indexer, syncing into Radarr the way people have it today.
    let prowlarr = Api { base: env("E2E_PROWLARR"), http: http.clone(), headers: vec![("X-Api-Key", arr_key.clone())] };
    let schema = prowlarr.ok(GET, "/api/v1/indexer/schema", None).await;
    let template = |implementation: &str| {
        schema.as_array().unwrap().iter().find(|s| s["implementation"] == implementation).unwrap().clone()
    };
    let mut generic = template("Torznab");
    generic["name"] = json!("prowlarr-torznab");
    generic["enable"] = json!(true);
    generic["appProfileId"] = json!(1);
    for f in generic["fields"].as_array_mut().unwrap() {
        match f["name"].as_str() {
            Some("baseUrl") => f["value"] = json!("http://indexer:8080/ok"),
            Some("apiKey") => f["value"] = json!("PROWLARR-HOLDS-THIS-KEY"),
            _ => {}
        }
    }
    prowlarr.ok(POST, "/api/v1/indexer", Some(generic)).await;
    let mut scraped = template("Cardigann");
    scraped["name"] = json!("prowlarr-scraped");
    scraped["enable"] = json!(false);
    scraped["appProfileId"] = json!(1);
    let (status, body) = prowlarr.call(POST, "/api/v1/indexer", Some(&scraped)).await;
    let scraped_saved = (200..300).contains(&status);
    if !scraped_saved {
        println!("note: Prowlarr refused the Cardigann test indexer ({status}): {body}");
    }
    let mut app = prowlarr
        .ok(GET, "/api/v1/applications/schema", None)
        .await
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["implementation"] == "Radarr")
        .unwrap()
        .clone();
    app["name"] = json!("radarr");
    app["syncLevel"] = json!("fullSync");
    for f in app["fields"].as_array_mut().unwrap() {
        match f["name"].as_str() {
            Some("prowlarrUrl") => f["value"] = json!("http://prowlarr:9696"),
            Some("baseUrl") => f["value"] = json!("http://radarr:7878"),
            Some("apiKey") => f["value"] = json!(arr_key),
            _ => {}
        }
    }
    prowlarr.ok(POST, "/api/v1/applications", Some(app)).await;
    wait_for("Prowlarr to put its entry into Radarr", 90, || async {
        let e = radarr.ok(GET, "/api/v3/indexer", None).await;
        e.as_array().unwrap().iter().any(|e| e["name"] == "prowlarr-torznab (Prowlarr)").then_some(())
    })
    .await;

    // predatarr: instances, an indexer on the mock, links, the address the *arr reaches it at.
    let mut instances = Vec::new();
    for (kind, url) in [("radarr", env("E2E_RADARR")), ("sonarr", env("E2E_SONARR"))] {
        let existing = p.ok(GET, "/api/v1/instances", None).await;
        let id = match existing.as_array().unwrap().iter().find(|i| i["kind"] == kind) {
            Some(i) => i["id"].as_i64().unwrap(),
            None => p
                .ok(
                    POST,
                    "/api/v1/instances",
                    Some(
                        json!({ "kind": kind, "name": kind, "base_url": url, "api_key": arr_key, "allow_http": true }),
                    ),
                )
                .await["id"]
                .as_i64()
                .unwrap(),
        };
        instances.push(id);
    }
    let ix = p
        .ok(POST, "/api/v1/indexers", Some(json!({ "name": "e2e", "protocol": "torrent", "base_url": "http://indexer:8080/ok", "allow_http": true, "api_key": "UPSTREAMKEY-e2e" })))
        .await;
    let ix_id = ix["id"].as_i64().unwrap();
    let test = p
        .ok(
            POST,
            "/api/v1/indexers/test",
            Some(json!({ "base_url": "http://indexer:8080/ok", "allow_http": true, "indexer_id": ix_id })),
        )
        .await;
    assert_eq!(test["ok"], json!(true), "{test}");
    // The inventory reads the real Prowlarr: the generic Torznab entry can move, a Cardigann one cannot,
    // and Prowlarr's keys stay masked.
    let inv = p
        .ok(
            POST,
            "/api/v1/prowlarr/inventory",
            Some(json!({ "url": "http://prowlarr:9696", "api_key": arr_key, "allow_http": true })),
        )
        .await;
    let items = inv["items"].as_array().unwrap();
    let generic = items.iter().find(|i| i["name"] == "prowlarr-torznab").expect("the Torznab indexer is listed");
    assert_eq!(
        (generic["portable"].clone(), generic["base_url"].clone()),
        (json!(true), json!("http://indexer:8080/ok"))
    );
    if scraped_saved {
        let blocked = items.iter().find(|i| i["name"] == "prowlarr-scraped").expect("the Cardigann indexer is listed");
        assert_eq!((blocked["portable"].clone(), blocked["reason"].clone()), (json!(false), json!("cardigann")));
    }
    assert!(!inv.to_string().contains("PROWLARR-HOLDS-THIS-KEY"), "Prowlarr's masked key is not passed on");

    // A second indexer for Radarr that searches by text only: Radarr still has one entry, and predatarr
    // asks this one by the library's title of the movie.
    let text_ix = p
        .ok(POST, "/api/v1/indexers", Some(json!({ "name": "e2e-text", "protocol": "torrent", "base_url": "http://indexer:8080/textonly", "allow_http": true, "api_key": "UPSTREAMKEY-e2e2" })))
        .await["id"]
        .as_i64()
        .unwrap();
    p.ok(PUT, &format!("/api/v1/instances/{}/indexers/{text_ix}", instances[0]), Some(json!({}))).await;
    let started = predatarr::now();
    p.ok(POST, &format!("/api/v1/instances/{}/sync", instances[0]), Some(json!({}))).await;
    wait_for("predatarr to read Radarr's library", 120, || async {
        let inst = p.ok(GET, &format!("/api/v1/instances/{}", instances[0]), None).await;
        let done = inst["run"]["syncing"] == false
            && inst["last_sync"]["ok"] == true
            && inst["last_sync"]["at"].as_i64() >= Some(started);
        done.then_some(())
    })
    .await;

    for id in &instances {
        p.ok(PUT, &format!("/api/v1/instances/{id}/indexers/{ix_id}"), Some(json!({}))).await;
        let s = p
            .ok(
                PUT,
                &format!("/api/v1/instances/{id}/indexer-sync"),
                Some(json!({ "level": "full", "proxy_url": "http://predatarr:9797" })),
            )
            .await;
        assert_eq!(s["level"], json!("full"));
    }

    // Sync: the real *arr validates each new entry by calling predatarr (caps, then a search).
    for (name, id) in [("radarr", instances[0]), ("sonarr", instances[1])] {
        let preview = p.ok(GET, &format!("/api/v1/instances/{id}/indexer-sync/preview"), None).await;
        if name == "radarr" {
            let names: Vec<&str> =
                preview["unmanaged"].as_array().unwrap().iter().map(|n| n.as_str().unwrap()).collect();
            assert!(
                names.contains(&"prowlarr-torznab (Prowlarr)"),
                "Prowlarr's entry is listed as not predatarr's: {names:?}"
            );
        }
        assert!(preview["actions"].as_array().unwrap().iter().any(|a| a["action"] == "create"), "{name}: {preview}");
        let r = p.ok(POST, &format!("/api/v1/instances/{id}/indexer-sync"), Some(json!({}))).await;
        assert_eq!((r["failed"].clone(), r["created"].clone()), (json!(0), json!(1)), "{name}: {r}");
    }
    let entries = radarr.ok(GET, "/api/v3/indexer", None).await;
    let ours =
        entries.as_array().unwrap().iter().find(|e| e["name"] == ENTRY).expect("the entry exists in Radarr").clone();
    assert_eq!(field(&ours, "baseUrl"), json!(format!("http://predatarr:9797/torznab/{}/torrent", instances[0])));
    let managed: Vec<&Value> =
        entries.as_array().unwrap().iter().filter(|e| e["name"].as_str().unwrap().ends_with("(predatarr)")).collect();
    assert_eq!(managed.len(), 1, "one entry for both indexers: {managed:?}");
    assert_eq!(field(&ours, "apiKey"), json!("********"));
    assert_eq!(ours["enableInteractiveSearch"], json!(true));
    assert!(entries.as_array().unwrap().iter().any(|e| e["id"] == manual_id), "the manual entry is untouched");
    assert!(
        entries.as_array().unwrap().iter().any(|e| e["name"] == "prowlarr-torznab (Prowlarr)"),
        "Prowlarr's entry is untouched"
    );
    let s_entries = sonarr.ok(GET, "/api/v3/indexer", None).await;
    let s_ours = s_entries.as_array().unwrap().iter().find(|e| e["name"] == ENTRY).expect("the entry exists in Sonarr");
    assert_eq!(s_ours["implementation"], json!("Torznab"));

    // A second sync has nothing to do.
    let again = p.ok(POST, &format!("/api/v1/instances/{}/indexer-sync", instances[0]), Some(json!({}))).await;
    assert_eq!(
        (again["created"].clone(), again["updated"].clone(), again["deleted"].clone()),
        (json!(0), json!(0), json!(0)),
        "{again}"
    );

    // Radarr's own interactive search goes through predatarr, and carries no upstream key. It is one
    // request to the one entry; predatarr asks both indexers, the text-only one by the movie's title.
    let before = indexer_searches(&http).await.len();
    let text_before = text_searches(&http).await.len();
    let found = radarr.ok(GET, &format!("/api/v3/release?movieId={movie_id}"), None).await;
    let releases = found.as_array().unwrap();
    assert!(releases.iter().any(|r| r["indexer"] == ENTRY), "{found}");
    let text = found.to_string();
    assert!(!text.contains("UPSTREAMSECRET") && !text.contains("UPSTREAMKEY"), "an upstream key reached Radarr");
    let asked = text_searches(&http).await;
    assert_eq!(asked.len(), text_before + 1, "the text-only indexer was asked once");
    let q = &asked.last().unwrap().1;
    assert_eq!((q["q"].as_str(), q.get("tmdbid")), (Some("The Matrix 1999"), None), "{q}");
    let suffix = format!("#{text_ix}");
    assert!(
        releases.iter().any(|r| r["indexer"] == ENTRY && r["guid"].as_str().unwrap().ends_with(&suffix)),
        "the text-only indexer's releases came back through the same entry: {found}"
    );
    let download = releases
        .iter()
        .find(|r| r["indexer"] == ENTRY && !r["guid"].as_str().unwrap().contains('#'))
        .unwrap()["downloadUrl"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(download.starts_with(&format!("http://predatarr:9797/torznab/{}/{ix_id}/dl/", instances[0])), "{download}");
    let after_first = indexer_searches(&http).await.len();
    assert_eq!(after_first, before + 1, "one search reached the indexer");

    // The same search again is answered from the cache.
    radarr.ok(GET, &format!("/api/v3/release?movieId={movie_id}"), None).await;
    assert_eq!(indexer_searches(&http).await.len(), after_first, "the second search never left predatarr");
    let searches = indexer_searches(&http).await;
    let last = &searches.last().unwrap().1;
    assert_eq!(last["tmdbid"], json!("603"), "{last}");
    assert_eq!(last["apikey"], json!("UPSTREAMKEY-e2e"), "the indexer sees its own key, not the proxy key");
    assert!(searches.iter().all(|(_, q)| q["apikey"] == "UPSTREAMKEY-e2e" || q.get("apikey").is_none()));

    // The release file comes through predatarr too.
    let file = http.get(download.replace("http://predatarr:9797", &base)).send().await.unwrap();
    assert_eq!(file.status(), 200);
    assert_eq!(file.bytes().await.unwrap().as_ref(), b"d8:announce3:fooe");

    // The cache is visible in the API.
    let cache = p.ok(GET, "/api/v1/cache", None).await;
    assert!(cache["entries"].as_i64().unwrap() >= 2 && cache["hits"].as_i64().unwrap() >= 1, "{cache}");

    // Unlinking one indexer changes the entry; unlinking the last removes it, and only it.
    p.ok(DELETE, &format!("/api/v1/instances/{}/indexers/{text_ix}", instances[0]), None).await;
    let r = p.ok(POST, &format!("/api/v1/instances/{}/indexer-sync", instances[0]), Some(json!({}))).await;
    assert_eq!((r["updated"].clone(), r["deleted"].clone()), (json!(1), json!(0)), "{r}");
    p.ok(DELETE, &format!("/api/v1/instances/{}/indexers/{ix_id}", instances[0]), None).await;
    let r = p.ok(POST, &format!("/api/v1/instances/{}/indexer-sync", instances[0]), Some(json!({}))).await;
    assert_eq!(r["deleted"], json!(1), "{r}");
    p.ok(DELETE, &format!("/api/v1/indexers/{text_ix}"), None).await;
    wait_for("Radarr to drop the entry", 20, || async {
        let e = radarr.ok(GET, "/api/v3/indexer", None).await;
        let names: Vec<String> = e.as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap().to_owned()).collect();
        (!names.contains(&ENTRY.to_owned()) && names.contains(&"manual-entry".to_owned())).then_some(())
    })
    .await;
    // Sonarr keeps its own until its link goes.
    assert!(sonarr.ok(GET, "/api/v3/indexer", None).await.as_array().unwrap().iter().any(|e| e["name"] == ENTRY));
    let after = radarr.ok(GET, "/api/v3/indexer", None).await;
    assert!(
        after.as_array().unwrap().iter().any(|e| e["name"] == "prowlarr-torznab (Prowlarr)"),
        "unlinking never touches Prowlarr's entry"
    );
    radarr.ok(DELETE, &format!("/api/v3/indexer/{manual_id}"), None).await;
}

#[tokio::test]
#[ignore = "needs the compose.test.yaml stack"]
async fn an_indexer_that_goes_down_never_shows_as_failed_in_radarr() {
    const GET: reqwest::Method = reqwest::Method::GET;
    const POST: reqwest::Method = reqwest::Method::POST;
    const PUT: reqwest::Method = reqwest::Method::PUT;
    const DELETE: reqwest::Method = reqwest::Method::DELETE;
    let http = client();
    let arr_key = secret("arr_key");
    let radarr = Api { base: env("E2E_RADARR"), http: http.clone(), headers: vec![("X-Api-Key", arr_key.clone())] };
    let p = predatarr_session(&http).await;
    let mode = |m: &str| {
        let url = format!("{}/_mode?p=flipdown&m={m}", env("E2E_INDEXER"));
        let http = http.clone();
        async move { assert!(http.get(url).send().await.unwrap().status().is_success()) }
    };
    mode("ok").await;
    let instances = p.ok(GET, "/api/v1/instances", None).await;
    let instance = match instances.as_array().unwrap().iter().find(|i| i["kind"] == "radarr") {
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
    // What an earlier, failed run of this test left behind.
    let leftover = p.ok(GET, "/api/v1/indexers", None).await;
    let leftover = leftover.as_array().unwrap().iter().find(|i| i["name"] == "e2e-down").map(|i| i["id"].clone());
    if let Some(id) = leftover {
        p.call(DELETE, &format!("/api/v1/instances/{instance}/indexers/{id}"), None).await;
        p.call(POST, &format!("/api/v1/instances/{instance}/indexer-sync"), Some(&json!({}))).await;
        p.ok(DELETE, &format!("/api/v1/indexers/{id}"), None).await;
    }
    for e in radarr.ok(GET, "/api/v3/indexer", None).await.as_array().unwrap() {
        if e["name"] == "direct-down" {
            radarr.ok(DELETE, &format!("/api/v3/indexer/{}", e["id"]), None).await;
        }
    }

    // Radarr, a movie to search for, and a predatarr indexer on the mock's switchable path.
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
    let ix = p
        .ok(POST, "/api/v1/indexers", Some(json!({ "name": "e2e-down", "protocol": "torrent", "base_url": "http://indexer:8080/flipdown", "allow_http": true, "api_key": "UPSTREAMKEY-e2e" })))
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
    let r = p.ok(POST, &format!("/api/v1/instances/{instance}/indexer-sync"), Some(json!({}))).await;
    assert_eq!(r["failed"], json!(0), "{r}");
    let entry = radarr
        .ok(GET, "/api/v3/indexer", None)
        .await
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == ENTRY)
        .expect("the entry exists in Radarr")["id"]
        .as_i64()
        .unwrap();

    // The control: the same indexer added to Radarr directly, the way it would see it without predatarr.
    let mut direct = radarr
        .ok(GET, "/api/v3/indexer/schema", None)
        .await
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["implementation"] == "Torznab")
        .unwrap()
        .clone();
    direct["name"] = json!("direct-down");
    direct["enableRss"] = json!(false);
    direct["enableAutomaticSearch"] = json!(false);
    direct["enableInteractiveSearch"] = json!(true);
    for f in direct["fields"].as_array_mut().unwrap() {
        match f["name"].as_str() {
            Some("baseUrl") => f["value"] = json!("http://indexer:8080/flipdown"),
            Some("apiKey") => f["value"] = json!("whatever"),
            Some("categories") => f["value"] = json!([2000, 2040]),
            _ => {}
        }
    }
    let direct_id = radarr.ok(POST, "/api/v3/indexer?forceSave=true", Some(direct)).await["id"].as_i64().unwrap();

    // The indexer goes down. Radarr's interactive searches still go through predatarr.
    mode("rl503").await;
    for _ in 0..2 {
        let (status, found) = radarr.call(GET, &format!("/api/v3/release?movieId={movie_id}"), None).await;
        assert_eq!(status, 200, "{found}");
        assert!(
            !found.as_array().unwrap().iter().any(|r| r["indexerId"] == entry),
            "an indexer that is down brings nothing: {found}"
        );
    }
    let ours = p.ok(GET, &format!("/api/v1/indexers/{ix}"), None).await;
    assert_eq!(ours["state"], json!("degraded"), "predatarr knows: {ours}");
    assert!(ours["backoff_until"].is_i64(), "{ours}");

    // Radarr records a failure for every error an indexer answers (spec §12.4) and lists it in its
    // health: the direct entry shows up there, predatarr's never does.
    let health = wait_for("Radarr to list the direct entry as failing", 60, || async {
        let h = radarr.ok(GET, "/api/v3/health", None).await;
        h.to_string().contains("direct-down").then_some(h)
    })
    .await;
    assert!(!health.to_string().contains(ENTRY), "Radarr saw predatarr's entry fail: {health}");
    radarr.ok(DELETE, &format!("/api/v3/indexer/{direct_id}"), None).await;

    // Clean up: back up, unlinked, the entry gone from Radarr, the indexer deleted.
    mode("ok").await;
    p.ok(DELETE, &format!("/api/v1/instances/{instance}/indexers/{ix}"), None).await;
    let r = p.ok(POST, &format!("/api/v1/instances/{instance}/indexer-sync"), Some(json!({}))).await;
    assert_eq!(r["deleted"], json!(1), "{r}");
    p.ok(DELETE, &format!("/api/v1/indexers/{ix}"), None).await;
}

/// One *arr grabs one release per way a torrent indexer hands out a magnet: `search` lists them.
async fn grabs_every_kind_of_torrent(p: &Api, arr: &Api, kind: &str, base_url: String, search: &str) {
    const DELETE: reqwest::Method = reqwest::Method::DELETE;
    const GET: reqwest::Method = reqwest::Method::GET;
    const POST: reqwest::Method = reqwest::Method::POST;
    const PUT: reqwest::Method = reqwest::Method::PUT;
    let instances = p.ok(GET, "/api/v1/instances", None).await;
    let instance = match instances.as_array().unwrap().iter().find(|i| i["kind"] == kind) {
        Some(i) => i["id"].as_i64().unwrap(),
        None => p
            .ok(
                POST,
                "/api/v1/instances",
                Some(json!({ "kind": kind, "name": kind, "base_url": base_url, "api_key": secret("arr_key"), "allow_http": true })),
            )
            .await["id"]
            .as_i64()
            .unwrap(),
    };
    let ix = p
        .ok(POST, "/api/v1/indexers", Some(json!({ "name": format!("e2e-magnets-{kind}"), "protocol": "torrent", "base_url": "http://indexer:8080/magnets", "allow_http": true, "api_key": "UPSTREAMKEY-e2e" })))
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
    let r = p.ok(POST, &format!("/api/v1/instances/{instance}/indexer-sync"), Some(json!({}))).await;
    assert_eq!(r["failed"], json!(0), "{r}");

    // A download client that needs nothing behind it: files and magnets go to a folder.
    let schema = arr.ok(GET, "/api/v3/downloadclient/schema", None).await;
    let mut client =
        schema.as_array().unwrap().iter().find(|s| s["implementation"] == "TorrentBlackhole").unwrap().clone();
    client["name"] = json!("e2e-blackhole");
    client["enable"] = json!(true);
    for f in client["fields"].as_array_mut().unwrap() {
        match f["name"].as_str() {
            Some("torrentFolder" | "watchFolder") => f["value"] = json!("/config"),
            Some("saveMagnetFiles") => f["value"] = json!(true),
            _ => {}
        }
    }
    let client_id = arr.ok(POST, "/api/v3/downloadclient?forceSave=true", Some(client)).await["id"].as_i64().unwrap();

    let found = arr.ok(GET, search, None).await;
    let releases: Vec<&Value> = found.as_array().unwrap().iter().collect();
    let ways = ["BOTH", "ONLY", "REDIRECT", "BROKEN"];
    for way in ways {
        let r = releases
            .iter()
            .find(|r| r["title"].as_str().unwrap().ends_with(&format!("-{way}")))
            .unwrap_or_else(|| panic!("{kind} did not get {way}: {found}"));
        assert!(r["magnetUrl"].as_str().unwrap_or("").is_empty(), "{kind} saw a magnet: {r}");
        let url = r["downloadUrl"].as_str().unwrap();
        assert!(url.starts_with(&format!("http://predatarr:9797/torznab/{instance}/{ix}/dl/")), "{url}");
        let grab = json!({ "guid": r["guid"], "indexerId": r["indexerId"] });
        arr.ok(POST, "/api/v3/release", Some(grab)).await;
    }

    // Every grab reached predatarr and is logged, and the *arr took each of them.
    let log = p.ok(GET, &format!("/api/v1/indexers/requests?kind=grab&indexer={ix}"), None).await;
    let rows = log["requests"].as_array().unwrap();
    assert_eq!(rows.len(), ways.len(), "{log}");
    assert!(rows.iter().all(|g| g["error"].is_null() && g["origin"] == "miss"), "{log}");
    let history = arr.ok(GET, "/api/v3/history?page=1&pageSize=50&sortKey=date&sortDirection=descending", None).await;
    for way in ways {
        let grabbed =
            history["records"].as_array().unwrap().iter().any(|h| {
                h["eventType"] == "grabbed" && h["sourceTitle"].as_str().unwrap().ends_with(&format!("-{way}"))
            });
        assert!(grabbed, "{kind} did not record {way} as grabbed: {history}");
    }

    arr.ok(DELETE, &format!("/api/v3/downloadclient/{client_id}"), None).await;
    p.ok(DELETE, &format!("/api/v1/instances/{instance}/indexers/{ix}"), None).await;
    let r = p.ok(POST, &format!("/api/v1/instances/{instance}/indexer-sync"), Some(json!({}))).await;
    assert_eq!(r["failed"], json!(0), "{r}");
    p.ok(DELETE, &format!("/api/v1/indexers/{ix}"), None).await;
}

#[tokio::test]
#[ignore = "needs the compose.test.yaml stack"]
async fn real_arrs_grab_every_kind_of_torrent_through_predatarr() {
    const GET: reqwest::Method = reqwest::Method::GET;
    const POST: reqwest::Method = reqwest::Method::POST;
    let http = client();
    let arr_key = secret("arr_key");
    let radarr = Api { base: env("E2E_RADARR"), http: http.clone(), headers: vec![("X-Api-Key", arr_key.clone())] };
    let sonarr = Api { base: env("E2E_SONARR"), http: http.clone(), headers: vec![("X-Api-Key", arr_key.clone())] };
    let p = predatarr_session(&http).await;

    for arr in [&radarr, &sonarr] {
        let roots = arr.ok(GET, "/api/v3/rootfolder", None).await;
        if !roots.as_array().unwrap().iter().any(|r| r["path"] == "/media/movies") {
            arr.ok(POST, "/api/v3/rootfolder", Some(json!({ "path": "/media/movies" }))).await;
        }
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
    grabs_every_kind_of_torrent(
        &p,
        &radarr,
        "radarr",
        env("E2E_RADARR"),
        &format!("/api/v3/release?movieId={movie_id}"),
    )
    .await;

    let profile = sonarr.ok(GET, "/api/v3/qualityprofile", None).await[0]["id"].as_i64().unwrap();
    let have = sonarr.ok(GET, "/api/v3/series", None).await;
    let series_id = match have.as_array().unwrap().iter().find(|s| s["tvdbId"] == 81189) {
        Some(s) => s["id"].as_i64().unwrap(),
        None => {
            let mut s = sonarr.ok(GET, "/api/v3/series/lookup?term=tvdb:81189", None).await[0].clone();
            s["qualityProfileId"] = json!(profile);
            s["path"] = json!("/media/movies/Breaking Bad");
            s["rootFolderPath"] = json!("/media/movies");
            s["monitored"] = json!(true);
            s["addOptions"] = json!({ "searchForMissingEpisodes": false });
            sonarr.ok(POST, "/api/v3/series", Some(s)).await["id"].as_i64().unwrap()
        }
    };
    let episode = wait_for("Sonarr to list the episodes", 120, || async {
        let all = sonarr.ok(GET, &format!("/api/v3/episode?seriesId={series_id}"), None).await;
        all.as_array()
            .unwrap()
            .iter()
            .find(|e| e["seasonNumber"] == 1 && e["episodeNumber"] == 1)
            .map(|e| e["id"].clone())
    })
    .await;
    grabs_every_kind_of_torrent(
        &p,
        &sonarr,
        "sonarr",
        env("E2E_SONARR"),
        &format!("/api/v3/release?episodeId={episode}"),
    )
    .await;
}
