//! Mocks for discovery tests: AniList, ARM and the id lists on one server,
//! plus a stateful fake Sonarr that records every write.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use predatarr::discover::net::Endpoints;
use predatarr::http::AppState;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

/// An AniList `Media` record shaped like the live API's (2026-10-18 probe).
pub fn media(id: i64, title: &str) -> Value {
    json!({
        "id": id, "idMal": null,
        "title": { "romaji": title, "english": null, "native": null },
        "synonyms": [], "format": "TV", "status": "NOT_YET_RELEASED",
        "countryOfOrigin": "JP", "isAdult": false, "source": "MANGA",
        "genres": ["Action"], "tags": [],
        "studios": { "nodes": [{ "name": "Studio" }] },
        "startDate": { "year": 2027, "month": 1, "day": null },
        "season": "WINTER", "seasonYear": 2027, "episodes": 12, "popularity": 50000,
        "coverImage": { "large": format!("https://s4.anilist.co/file/anilistcdn/media/anime/cover/large/bx{id}.jpg") },
        "siteUrl": format!("https://anilist.co/anime/{id}"),
        "relations": { "edges": [] }
    })
}

pub fn with_prequel(mut m: Value, prequel: i64) -> Value {
    m["relations"]["edges"] =
        json!([{ "relationType": "PREQUEL", "node": { "id": prequel, "type": "ANIME", "format": "TV" } }]);
    m
}

#[derive(Default)]
pub struct Sources {
    /// Pages of AniList media for the upcoming query.
    pub pages: Vec<Vec<Value>>,
    /// Prequels returned by the relations query.
    pub relations: HashMap<i64, Vec<i64>>,
    /// Responses served before the normal ones (429s, errors).
    pub anilist_first: VecDeque<ResponseTemplate>,
    pub anilist_calls: usize,
    /// `("anilist", id)` → ARM entry.
    pub arm: HashMap<(String, i64), Value>,
    pub arm_down: bool,
    pub kometa: Value,
    pub fribb: Value,
    /// TVmaze's schedule and Wikidata's result rows.
    pub tvmaze: Vec<Value>,
    pub wikidata: Vec<Value>,
    pub tvmaze_down: bool,
    pub tvmaze_calls: usize,
    pub wikidata_calls: usize,
    /// Responses served before the normal ones (429s).
    pub wikidata_first: VecDeque<ResponseTemplate>,
}

pub type SharedSources = Arc<Mutex<Sources>>;

struct AniListResponder(SharedSources);

impl Respond for AniListResponder {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let mut s = self.0.lock().unwrap();
        s.anilist_calls += 1;
        if let Some(r) = s.anilist_first.pop_front() {
            return r;
        }
        let body: Value = serde_json::from_slice(&req.body).unwrap();
        let query = body["query"].as_str().unwrap();
        if query.contains("query Relations") {
            let ids: Vec<i64> =
                body["variables"]["ids"].as_array().unwrap().iter().map(|v| v.as_i64().unwrap()).collect();
            let media: Vec<Value> = ids
                .iter()
                .map(|id| {
                    let edges: Vec<Value> = s
                        .relations
                        .get(id)
                        .into_iter()
                        .flatten()
                        .map(|p| json!({ "relationType": "PREQUEL", "node": { "id": p, "type": "ANIME", "format": "TV" } }))
                        .collect();
                    json!({ "id": id, "relations": { "edges": edges } })
                })
                .collect();
            return ResponseTemplate::new(200).set_body_json(json!({ "data": { "Page": { "media": media } } }));
        }
        let page = body["variables"]["page"].as_u64().unwrap() as usize;
        let media = s.pages.get(page - 1).cloned().unwrap_or_default();
        let has_next = page < s.pages.len();
        ResponseTemplate::new(200)
            .set_body_json(json!({ "data": { "Page": { "pageInfo": { "hasNextPage": has_next }, "media": media } } }))
    }
}

struct ArmResponder(SharedSources);

impl Respond for ArmResponder {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let s = self.0.lock().unwrap();
        if s.arm_down {
            return ResponseTemplate::new(503);
        }
        let body: Vec<Value> = serde_json::from_slice(&req.body).unwrap();
        let out: Vec<Value> = body
            .iter()
            .map(|q| {
                let (k, v) = q.as_object().unwrap().iter().next().unwrap();
                s.arm.get(&(k.clone(), v.as_i64().unwrap())).cloned().unwrap_or(Value::Null)
            })
            .collect();
        ResponseTemplate::new(200).set_body_json(out)
    }
}

struct Fixed(SharedSources, fn(&Sources) -> Value);

impl Respond for Fixed {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let s = self.0.lock().unwrap();
        ResponseTemplate::new(200).set_body_json((self.1)(&s))
    }
}

struct TvmazeResponder(SharedSources);

impl Respond for TvmazeResponder {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let mut s = self.0.lock().unwrap();
        s.tvmaze_calls += 1;
        if s.tvmaze_down {
            return ResponseTemplate::new(404);
        }
        ResponseTemplate::new(200).set_body_json(json!(s.tvmaze))
    }
}

struct WikidataResponder(SharedSources);

impl Respond for WikidataResponder {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let mut s = self.0.lock().unwrap();
        s.wikidata_calls += 1;
        if let Some(r) = s.wikidata_first.pop_front() {
            return r;
        }
        ResponseTemplate::new(200).set_body_json(json!({ "results": { "bindings": s.wikidata } }))
    }
}

/// Mount every source on one mock server and point `state` at it.
pub async fn sources(state: &AppState) -> (MockServer, SharedSources) {
    let server = MockServer::start().await;
    let shared: SharedSources = Arc::new(Mutex::new(Sources {
        kometa: json!({ "0": { "anilist_id": 1 } }),
        fribb: json!([{ "anilist_id": 1 }]),
        ..Default::default()
    }));
    Mock::given(method("POST"))
        .and(path("/anilist"))
        .respond_with(AniListResponder(shared.clone()))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/arm/api/v2/ids"))
        .respond_with(ArmResponder(shared.clone()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/lists/anime_ids.json"))
        .respond_with(Fixed(shared.clone(), |s| s.kometa.clone()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/lists/anime-list-mini.json"))
        .respond_with(Fixed(shared.clone(), |s| s.fribb.clone()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/tvmaze/schedule/full"))
        .respond_with(TvmazeResponder(shared.clone()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/wikidata/sparql"))
        .respond_with(WikidataResponder(shared.clone()))
        .mount(&server)
        .await;
    state.discover.set_endpoints(Endpoints::mock(&server.uri()));
    (server, shared)
}

pub fn arm_entry(anilist: i64, tvdb: Option<i64>, season: Option<i64>) -> Value {
    json!({ "anidb": 1, "anilist": anilist, "kitsu": null, "myanimelist": null, "media": "TV",
            "thetvdb": tvdb, "thetvdb-season": season })
}

impl Sources {
    pub fn map(&mut self, anilist: i64, tvdb: Option<i64>, season: Option<i64>) {
        self.arm.insert(("anilist".into(), anilist), arm_entry(anilist, tvdb, season));
    }
}

// ---- fake Sonarr -------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostMode {
    Ok,
    /// Sonarr creates the series but answers 503 (outcome unknown to predatarr).
    CreatedButFails,
    /// Too busy: it answers 503 and creates nothing.
    Busy,
    /// The series exists already; Sonarr answers its 400 validation error.
    AlreadyAdded,
}

pub struct FakeSonarr {
    pub series: Vec<Value>,
    pub excluded: Vec<i64>,
    /// TVDB id → (title, seasons) Sonarr's metadata lookup knows.
    pub known: HashMap<i64, (String, Vec<i64>)>,
    pub tags: Vec<(i64, String)>,
    pub posts: Vec<Value>,
    /// Commands sent to `POST /command`.
    pub commands: Vec<Value>,
    pub puts: Vec<(i64, Value)>,
    pub post_mode: PostMode,
    /// How long a series lookup by TVDB id takes to answer.
    pub lookup_delay: std::time::Duration,
    /// How long the root folder list (asked when a rule is checked) takes to answer.
    pub options_delay: std::time::Duration,
    next_id: i64,
}

impl Default for FakeSonarr {
    fn default() -> Self {
        Self {
            series: vec![],
            excluded: vec![],
            known: HashMap::new(),
            tags: vec![(1, "anime".into())],
            posts: vec![],
            commands: vec![],
            puts: vec![],
            post_mode: PostMode::Ok,
            lookup_delay: std::time::Duration::ZERO,
            options_delay: std::time::Duration::ZERO,
            next_id: 100,
        }
    }
}

pub type SharedSonarr = Arc<Mutex<FakeSonarr>>;

/// A series resource as Sonarr returns it (fields predatarr must keep intact on PUT).
pub fn series(id: i64, tvdb: i64, monitored: bool, ty: &str, seasons: &[(i64, bool)]) -> Value {
    json!({
        "id": id, "tvdbId": tvdb, "title": format!("Series {tvdb}"), "sortTitle": format!("series {tvdb}"),
        "monitored": monitored, "monitorNewItems": "none", "seriesType": ty, "qualityProfileId": 1,
        "path": format!("/tv/anime/Series {tvdb}"), "rootFolderPath": "/tv/anime", "seasonFolder": true,
        "tags": [], "images": [], "statistics": { "episodeCount": 12 },
        "seasons": seasons.iter().map(|(n, m)| json!({ "seasonNumber": n, "monitored": m })).collect::<Vec<_>>()
    })
}

impl FakeSonarr {
    fn lookup_resource(&self, tvdb: i64) -> Option<Value> {
        if let Some(s) = self.series.iter().find(|s| s["tvdbId"] == tvdb) {
            return Some(s.clone());
        }
        let (title, seasons) = self.known.get(&tvdb)?;
        Some(json!({
            "tvdbId": tvdb, "title": title, "sortTitle": title.to_lowercase(), "year": 2027,
            "images": [], "seasons": seasons.iter().map(|n| json!({ "seasonNumber": n, "monitored": false })).collect::<Vec<_>>(),
            "folder": title, "monitored": true
        }))
    }

    fn create(&mut self, body: &Value) -> Value {
        self.next_id += 1;
        let mut s = body.clone();
        s["id"] = json!(self.next_id);
        s.as_object_mut().unwrap().remove("addOptions");
        self.series.push(s.clone());
        s
    }
}

struct SonarrResponder(SharedSonarr);

impl Respond for SonarrResponder {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let mut s = self.0.lock().unwrap();
        let p = req.url.path().to_owned();
        let q: HashMap<String, String> = req.url.query_pairs().into_owned().collect();
        let ok = |v: Value| ResponseTemplate::new(200).set_body_json(v);
        match (req.method.as_str(), p.as_str()) {
            ("GET", "/api/v3/series") => ok(json!(s.series)),
            ("GET", "/api/v3/importlistexclusion") => {
                ok(json!(s.excluded.iter().map(|t| json!({ "id": t, "tvdbId": t, "title": "x" })).collect::<Vec<_>>()))
            }
            ("GET", "/api/v3/rootfolder") => {
                ok(json!([{ "id": 1, "path": "/tv/anime" }, { "id": 2, "path": "/tv" }])).set_delay(s.options_delay)
            }
            ("GET", "/api/v3/qualityprofile") => {
                ok(json!([{ "id": 4, "name": "HD-1080p" }, { "id": 1, "name": "Any" }]))
            }
            ("GET", "/api/v3/tag") => {
                ok(json!(s.tags.iter().map(|(id, l)| json!({ "id": id, "label": l })).collect::<Vec<_>>()))
            }
            ("POST", "/api/v3/tag") => {
                let body: Value = serde_json::from_slice(&req.body).unwrap();
                let id = s.tags.len() as i64 + 1;
                s.tags.push((id, body["label"].as_str().unwrap().to_owned()));
                ResponseTemplate::new(201).set_body_json(json!({ "id": id, "label": body["label"] }))
            }
            ("GET", "/api/v3/series/lookup") => {
                let term = q.get("term").cloned().unwrap_or_default();
                match term.strip_prefix("tvdb:").and_then(|t| t.parse::<i64>().ok()) {
                    Some(tvdb) => {
                        ok(json!(s.lookup_resource(tvdb).into_iter().collect::<Vec<_>>())).set_delay(s.lookup_delay)
                    }
                    None => {
                        let found: Vec<Value> = s
                            .known
                            .keys()
                            .filter_map(|t| s.lookup_resource(*t))
                            .filter(|r| r["title"].as_str().unwrap().to_lowercase().contains(&term.to_lowercase()))
                            .collect();
                        ok(json!(found))
                    }
                }
            }
            ("POST", "/api/v3/command") => {
                s.commands.push(serde_json::from_slice(&req.body).unwrap());
                ResponseTemplate::new(201).set_body_json(json!({ "id": 1 }))
            }
            ("POST", "/api/v3/series") => {
                let body: Value = serde_json::from_slice(&req.body).unwrap();
                s.posts.push(body.clone());
                match s.post_mode {
                    PostMode::Ok => {
                        let created = s.create(&body);
                        ResponseTemplate::new(201).set_body_json(created)
                    }
                    PostMode::CreatedButFails => {
                        s.create(&body);
                        ResponseTemplate::new(503)
                    }
                    PostMode::Busy => ResponseTemplate::new(503),
                    PostMode::AlreadyAdded => {
                        if !s.series.iter().any(|x| x["tvdbId"] == body["tvdbId"]) {
                            s.create(&body);
                        }
                        ResponseTemplate::new(400).set_body_json(json!([{
                            "propertyName": "TvdbId", "errorMessage": "This series has already been added",
                            "severity": "error"
                        }]))
                    }
                }
            }
            (m, p) if p.starts_with("/api/v3/series/") => {
                let id: i64 = p.trim_start_matches("/api/v3/series/").parse().unwrap_or(0);
                let Some(idx) = s.series.iter().position(|x| x["id"] == id) else {
                    return ResponseTemplate::new(404);
                };
                if m == "PUT" {
                    let body: Value = serde_json::from_slice(&req.body).unwrap();
                    s.puts.push((id, body.clone()));
                    s.series[idx] = body.clone();
                    return ResponseTemplate::new(202).set_body_json(body);
                }
                ok(s.series[idx].clone())
            }
            _ => ResponseTemplate::new(404),
        }
    }
}

pub async fn sonarr() -> (MockServer, SharedSonarr) {
    let server = MockServer::start().await;
    let shared: SharedSonarr = Arc::default();
    Mock::given(path_regex("^/api/v3/")).respond_with(SonarrResponder(shared.clone())).mount(&server).await;
    (server, shared)
}

/// Store a discovery rule directly (the API path is tested separately).
pub async fn add_rule(state: &AppState, position: i64, def: Value) -> i64 {
    let name = def["name"].as_str().unwrap().to_owned();
    predatarr::db::discover::insert_rule(&state.db, position, &name, &def.to_string(), 1).await.unwrap().unwrap()
}

/// The spec §4.3 example rule pointed at `instance_id`.
pub fn spec_rule(instance_id: i64, action: &str) -> Value {
    json!({
        "name": format!("Seasonal TV ({action})"),
        "match": {
            "formats": ["TV", "ONA"], "countries": ["JP"], "min_popularity": 5000,
            "genres": { "include_any": [], "exclude_any": ["Hentai", "Ecchi"] },
            "tags": { "exclude_any": ["Isekai"], "min_rank": 60 },
            "title_exclude": ["recap", "picture drama"], "sequels": "library_only"
        },
        "action": action,
        "sonarr": { "instance_id": instance_id, "root_folder": "/tv/anime", "quality_profile_id": 4,
                    "tags": ["predatarr-discover"], "monitor": "future" }
    })
}

/// `(state, reason)` of a candidate's decision.
pub async fn decision(state: &AppState, anilist_id: i64) -> (String, Option<String>) {
    let d = predatarr::db::discover::get_decision(&state.db, anilist_id).await.unwrap().unwrap();
    (d.state, d.reason)
}

// ---- fake Radarr -------------------------------------------------------------

/// Radarr 6.4.4's discovery surface, shaped like the 2026-10-29 probe.
pub struct FakeRadarr {
    pub movies: Vec<Value>,
    pub excluded: Vec<i64>,
    /// TMDB id → title its metadata lookup knows.
    pub known: HashMap<i64, String>,
    /// TMDB id → the file name of its TMDB poster, for the films that have one.
    pub posters: HashMap<i64, String>,
    /// TMDB ids looked up, in order.
    pub lookups: Vec<i64>,
    pub tags: Vec<(i64, String)>,
    pub posts: Vec<Value>,
    /// Commands sent to `POST /command`.
    pub commands: Vec<Value>,
    pub post_mode: PostMode,
    next_id: i64,
}

impl Default for FakeRadarr {
    fn default() -> Self {
        Self {
            movies: vec![],
            excluded: vec![],
            known: HashMap::new(),
            posters: HashMap::new(),
            lookups: vec![],
            tags: vec![],
            posts: vec![],
            commands: vec![],
            post_mode: PostMode::Ok,
            next_id: 500,
        }
    }
}

pub type SharedRadarr = Arc<Mutex<FakeRadarr>>;

pub fn movie(id: i64, tmdb: i64, monitored: bool) -> Value {
    json!({ "id": id, "tmdbId": tmdb, "title": format!("Movie {tmdb}"), "monitored": monitored,
            "path": format!("/movies/anime/Movie {tmdb}"), "qualityProfileId": 1, "tags": [] })
}

impl FakeRadarr {
    fn lookup_resource(&self, tmdb: i64) -> Option<Value> {
        if let Some(m) = self.movies.iter().find(|m| m["tmdbId"] == tmdb) {
            return Some(m.clone());
        }
        let title = self.known.get(&tmdb)?;
        // A film Radarr doesn't have comes back with `id: null`.
        let images: Vec<Value> = self
            .posters
            .get(&tmdb)
            .into_iter()
            .flat_map(|name| {
                let (poster, fanart) = (
                    format!("https://image.tmdb.org/t/p/original/{name}"),
                    "https://image.tmdb.org/t/p/original/Back.jpg",
                );
                [
                    json!({ "coverType": "poster", "url": poster, "remoteUrl": poster }),
                    json!({ "coverType": "fanart", "url": fanart, "remoteUrl": fanart }),
                ]
            })
            .collect();
        Some(json!({ "id": null, "tmdbId": tmdb, "title": title, "year": 2027, "images": images,
                     "folder": title, "monitored": false, "minimumAvailability": "released" }))
    }

    fn create(&mut self, body: &Value) -> Value {
        self.next_id += 1;
        let mut m = body.clone();
        m["id"] = json!(self.next_id);
        m.as_object_mut().unwrap().remove("addOptions");
        self.movies.push(m.clone());
        m
    }
}

struct RadarrResponder(SharedRadarr);

impl Respond for RadarrResponder {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let mut s = self.0.lock().unwrap();
        let q: HashMap<String, String> = req.url.query_pairs().into_owned().collect();
        let ok = |v: Value| ResponseTemplate::new(200).set_body_json(v);
        match (req.method.as_str(), req.url.path()) {
            ("GET", "/api/v3/movie") => ok(json!(s.movies)),
            ("GET", "/api/v3/exclusions") => ok(json!(
                s.excluded
                    .iter()
                    .map(|t| json!({ "id": t, "tmdbId": t, "movieTitle": "x", "movieYear": 2020 }))
                    .collect::<Vec<_>>()
            )),
            ("GET", "/api/v3/rootfolder") => ok(json!([{ "id": 1, "path": "/movies/anime" }])),
            ("GET", "/api/v3/qualityprofile") => ok(json!([{ "id": 4, "name": "HD-1080p" }])),
            ("GET", "/api/v3/tag") => {
                ok(json!(s.tags.iter().map(|(id, l)| json!({ "id": id, "label": l })).collect::<Vec<_>>()))
            }
            ("POST", "/api/v3/tag") => {
                let body: Value = serde_json::from_slice(&req.body).unwrap();
                let id = s.tags.len() as i64 + 1;
                s.tags.push((id, body["label"].as_str().unwrap().to_owned()));
                ResponseTemplate::new(201).set_body_json(json!({ "id": id, "label": body["label"] }))
            }
            ("GET", "/api/v3/movie/lookup") => {
                let term = q.get("term").cloned().unwrap_or_default();
                match term.strip_prefix("tmdb:").and_then(|t| t.parse::<i64>().ok()) {
                    Some(tmdb) => {
                        s.lookups.push(tmdb);
                        ok(json!(s.lookup_resource(tmdb).into_iter().collect::<Vec<_>>()))
                    }
                    None => ok(json!(
                        s.known
                            .keys()
                            .filter_map(|t| s.lookup_resource(*t))
                            .filter(|r| r["title"].as_str().unwrap().to_lowercase().contains(&term.to_lowercase()))
                            .collect::<Vec<_>>()
                    )),
                }
            }
            ("POST", "/api/v3/command") => {
                s.commands.push(serde_json::from_slice(&req.body).unwrap());
                ResponseTemplate::new(201).set_body_json(json!({ "id": 1 }))
            }
            ("POST", "/api/v3/movie") => {
                let body: Value = serde_json::from_slice(&req.body).unwrap();
                s.posts.push(body.clone());
                match s.post_mode {
                    PostMode::Ok => {
                        let created = s.create(&body);
                        ResponseTemplate::new(201).set_body_json(created)
                    }
                    PostMode::CreatedButFails => {
                        s.create(&body);
                        ResponseTemplate::new(503)
                    }
                    PostMode::Busy => ResponseTemplate::new(503),
                    PostMode::AlreadyAdded => {
                        if !s.movies.iter().any(|m| m["tmdbId"] == body["tmdbId"]) {
                            s.create(&body);
                        }
                        ResponseTemplate::new(400).set_body_json(json!([{
                            "propertyName": "TmdbId", "errorMessage": "This movie has already been added",
                            "severity": "error", "errorCode": "MovieExistsValidator"
                        }]))
                    }
                }
            }
            _ => ResponseTemplate::new(404),
        }
    }
}

pub async fn radarr() -> (MockServer, SharedRadarr) {
    let server = MockServer::start().await;
    let shared: SharedRadarr = Arc::default();
    Mock::given(path_regex("^/api/v3/")).respond_with(RadarrResponder(shared.clone())).mount(&server).await;
    (server, shared)
}

/// A movie rule pointed at Radarr `instance_id`.
pub fn movie_rule(instance_id: i64, action: &str) -> Value {
    json!({
        "name": format!("Anime films ({action})"),
        "match": { "formats": ["MOVIE"], "countries": ["JP"], "min_popularity": 5000, "sequels": "library_only" },
        "action": action,
        "radarr": { "instance_id": instance_id, "root_folder": "/movies/anime", "quality_profile_id": 4 }
    })
}

/// An AniList film.
pub fn film(id: i64, title: &str) -> Value {
    let mut m = media(id, title);
    m["format"] = json!("MOVIE");
    m["episodes"] = json!(1);
    m
}

pub fn arm_movie(anilist: i64, tmdb: Option<i64>) -> Value {
    json!({ "anidb": 1, "anilist": anilist, "kitsu": null, "myanimelist": null, "media": "MOVIE",
            "themoviedb": tmdb, "themoviedb-season": null, "thetvdb": null, "thetvdb-season": null })
}

impl Sources {
    pub fn map_movie(&mut self, anilist: i64, tmdb: Option<i64>) {
        self.arm.insert(("anilist".into(), anilist), arm_movie(anilist, tmdb));
    }
}
