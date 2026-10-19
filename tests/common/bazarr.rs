//! A stateful mock Bazarr (1.6 shapes, recorded from a real instance).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

pub const KEY: &str = "0123456789abcdef0123456789abcdef";

pub struct BazarrState {
    /// Movie id → (profile id, missing subtitle codes).
    pub movies: HashMap<i64, (i64, Vec<&'static str>)>,
    /// Episode id → (series id, profile id, missing codes).
    pub episodes: HashMap<i64, (i64, i64, Vec<&'static str>)>,
    /// Profile id → language codes it keeps.
    pub profiles: HashMap<i64, Vec<&'static str>>,
    /// Every PATCH, as `path?query`.
    pub patches: Vec<String>,
    /// A PATCH downloads the subtitle: the code leaves the missing list.
    pub fix_on_patch: bool,
    /// What `/api/system/jobs` says: `Some(true)` idle, `Some(false)` busy, `None` no such endpoint.
    pub idle: Option<bool>,
    /// Status for `/api/movies` and `/api/episodes` (200 normally).
    pub list_status: u16,
    pub patch_status: u16,
}

#[derive(Clone)]
pub struct Bazarr(pub Arc<Mutex<BazarrState>>);

impl Bazarr {
    pub fn set(&self, f: impl FnOnce(&mut BazarrState)) {
        f(&mut self.0.lock().unwrap());
    }
    pub fn patches(&self) -> Vec<String> {
        self.0.lock().unwrap().patches.clone()
    }
}

fn lang(code: &str) -> Value {
    let (name, code3) = match code {
        "de" => ("German", "deu"),
        "en" => ("English", "eng"),
        _ => ("Other", "zzz"),
    };
    json!({ "name": name, "code2": code, "code3": code3, "forced": false, "hi": false })
}

fn ids(req: &Request, key: &str) -> Vec<i64> {
    req.url.query_pairs().filter(|(k, _)| k == key).filter_map(|(_, v)| v.parse().ok()).collect()
}

struct Movies(Bazarr);
impl Respond for Movies {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let s = self.0.0.lock().unwrap();
        if s.list_status != 200 {
            return ResponseTemplate::new(s.list_status);
        }
        let data: Vec<Value> = ids(req, "radarrid[]")
            .into_iter()
            .filter_map(|id| {
                let (profile, missing) = s.movies.get(&id)?;
                Some(json!({
                    "radarrId": id, "profileId": profile, "title": "Movie", "subtitles": [],
                    "missing_subtitles": missing.iter().map(|c| lang(c)).collect::<Vec<_>>(),
                }))
            })
            .collect();
        ResponseTemplate::new(200).set_body_json(json!({ "data": data, "total": data.len() }))
    }
}

struct Episodes(Bazarr);
impl Respond for Episodes {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let s = self.0.0.lock().unwrap();
        if s.list_status != 200 {
            return ResponseTemplate::new(s.list_status);
        }
        let data: Vec<Value> = ids(req, "episodeid[]")
            .into_iter()
            .filter_map(|id| {
                let (series, profile, missing) = s.episodes.get(&id)?;
                Some(json!({
                    "sonarrEpisodeId": id, "sonarrSeriesId": series, "profileId": profile, "title": "Episode",
                    "missing_subtitles": missing.iter().map(|c| lang(c)).collect::<Vec<_>>(),
                }))
            })
            .collect();
        ResponseTemplate::new(200).set_body_json(json!({ "data": data }))
    }
}

struct Profiles(Bazarr);
impl Respond for Profiles {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let s = self.0.0.lock().unwrap();
        let body: Vec<Value> = s
            .profiles
            .iter()
            .map(|(id, langs)| {
                json!({
                    "profileId": id, "name": "Profile", "cutoff": null,
                    "items": langs.iter().enumerate().map(|(i, l)| json!({
                        "id": i + 1, "language": l, "audio_exclude": "False", "hi": "False", "forced": "False",
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();
        ResponseTemplate::new(200).set_body_json(body)
    }
}

struct Jobs(Bazarr);
impl Respond for Jobs {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        match self.0.0.lock().unwrap().idle {
            None => ResponseTemplate::new(404),
            Some(idle) => {
                let data = if idle {
                    json!([{ "job_id": 1, "status": "completed" }])
                } else {
                    json!([{ "job_id": 2, "status": "running" }])
                };
                ResponseTemplate::new(200).set_body_json(json!({ "data": data }))
            }
        }
    }
}

/// Handles `PATCH /api/movies/subtitles` and `/api/episodes/subtitles`.
struct Patch(Bazarr, bool);
impl Respond for Patch {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let mut s = self.0.0.lock().unwrap();
        s.patches.push(format!("{}?{}", req.url.path(), req.url.query().unwrap_or("")));
        if s.patch_status != 204 {
            return ResponseTemplate::new(s.patch_status);
        }
        if s.fix_on_patch {
            let lang = req.url.query_pairs().find(|(k, _)| k == "language").map(|(_, v)| v.into_owned());
            if let Some(lang) = lang {
                if self.1 {
                    if let Some((_, missing)) = ids(req, "radarrid").first().and_then(|id| s.movies.get_mut(id)) {
                        missing.retain(|c| *c != lang);
                    }
                } else if let Some((_, _, missing)) =
                    ids(req, "episodeid").first().and_then(|id| s.episodes.get_mut(id))
                {
                    missing.retain(|c| *c != lang);
                }
            }
        }
        ResponseTemplate::new(204)
    }
}

/// Mount a Bazarr that wants German for every movie id in `movies` and keeps German on profile 1.
pub async fn mount(server: &MockServer) -> Bazarr {
    let bz = Bazarr(Arc::new(Mutex::new(BazarrState {
        movies: HashMap::new(),
        episodes: HashMap::new(),
        profiles: HashMap::from([(1, vec!["de"])]),
        patches: vec![],
        fix_on_patch: true,
        idle: Some(true),
        list_status: 200,
        patch_status: 204,
    })));
    Mock::given(method("GET"))
        .and(path("/api/system/status"))
        .and(header("X-API-KEY", KEY))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": { "bazarr_version": "1.6.2" } })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/movies"))
        .and(header("X-API-KEY", KEY))
        .respond_with(Movies(bz.clone()))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/episodes"))
        .and(header("X-API-KEY", KEY))
        .respond_with(Episodes(bz.clone()))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/system/languages/profiles"))
        .and(header("X-API-KEY", KEY))
        .respond_with(Profiles(bz.clone()))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/system/jobs"))
        .and(header("X-API-KEY", KEY))
        .respond_with(Jobs(bz.clone()))
        .mount(server)
        .await;
    Mock::given(method("PATCH"))
        .and(path("/api/movies/subtitles"))
        .and(header("X-API-KEY", KEY))
        .respond_with(Patch(bz.clone(), true))
        .mount(server)
        .await;
    Mock::given(method("PATCH"))
        .and(path("/api/episodes/subtitles"))
        .and(header("X-API-KEY", KEY))
        .respond_with(Patch(bz.clone(), false))
        .mount(server)
        .await;
    // Anything without the key is refused, as Bazarr does.
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(401))
        .with_priority(10)
        .mount(server)
        .await;
    bz
}
