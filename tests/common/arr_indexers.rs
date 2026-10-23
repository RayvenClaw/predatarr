//! A stateful mock of the *arr's indexer API (`/api/v3/indexer`), with the field lists of
//! Radarr 6.4.4 and Sonarr 4.0.20 as the probe recorded them
//! (docs/specs/indexer-proxy-probe/probe-output.txt).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

#[derive(Default)]
pub struct State {
    pub entries: Vec<Value>,
    pub next_id: i64,
    /// Answer saves with this validation message (the real *arr echoes the URL with the key).
    pub reject: Option<String>,
    /// `(method, path, body)` of every write.
    pub writes: Vec<(String, String, Value)>,
    pub sonarr: bool,
    pub tags: Vec<Value>,
    /// How many times the entries were listed (counted as the request arrives).
    pub lists: usize,
    /// Answer the list this late, so something can happen while a sync waits for it.
    pub list_delay: Option<Duration>,
}

#[derive(Clone)]
pub struct MockArr(pub Arc<Mutex<State>>);

impl MockArr {
    pub fn entries(&self) -> Vec<Value> {
        self.0.lock().unwrap().entries.clone()
    }
    pub fn writes(&self) -> Vec<(String, String, Value)> {
        self.0.lock().unwrap().writes.clone()
    }
    pub fn lists(&self) -> usize {
        self.0.lock().unwrap().lists
    }
    pub fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.lock().unwrap());
    }
    /// An entry that exists in the *arr without predatarr having made it.
    pub fn add_foreign(&self, name: &str, base_url: &str) -> i64 {
        let mut s = self.0.lock().unwrap();
        s.next_id += 1;
        let id = s.next_id;
        let mut e = schema("Torznab", s.sonarr);
        e["id"] = json!(id);
        e["name"] = json!(name);
        set_field(&mut e, "baseUrl", json!(base_url));
        set_field(&mut e, "apiKey", json!("********"));
        s.entries.push(e);
        id
    }
}

pub fn field<'a>(e: &'a Value, name: &str) -> &'a Value {
    e["fields"].as_array().unwrap().iter().find(|f| f["name"] == name).map(|f| &f["value"]).unwrap_or(&Value::Null)
}

fn set_field(e: &mut Value, name: &str, v: Value) {
    for f in e["fields"].as_array_mut().unwrap() {
        if f["name"] == name {
            f["value"] = v.clone();
        }
    }
}

pub fn schema(implementation: &str, sonarr: bool) -> Value {
    let torrent = implementation == "Torznab";
    let mut fields = vec![
        json!({"name": "baseUrl", "value": null, "type": "textbox"}),
        json!({"name": "apiPath", "value": "/api", "type": "textbox"}),
        json!({"name": "apiKey", "value": null, "type": "textbox", "privacy": "apiKey"}),
        json!({"name": "categories", "value": if sonarr { json!([5030, 5040]) } else { json!([2000, 2010, 2020, 2030, 2040, 2045, 2050, 2060]) }, "type": "select"}),
    ];
    if sonarr {
        fields.push(json!({"name": "animeCategories", "value": [], "type": "select"}));
        fields.push(json!({"name": "animeStandardFormatSearch", "value": false, "type": "checkbox"}));
    }
    fields.push(json!({"name": "additionalParameters", "value": null, "type": "textbox"}));
    fields.push(json!({"name": "multiLanguages", "value": [], "type": "select"}));
    if torrent {
        fields.push(json!({"name": "minimumSeeders", "value": 1, "type": "number"}));
        fields.push(json!({"name": "seedCriteria.seedRatio", "value": null, "type": "number"}));
    }
    json!({
        "enableRss": false, "enableAutomaticSearch": false, "enableInteractiveSearch": false,
        "supportsRss": true, "supportsSearch": true, "protocol": if torrent { "torrent" } else { "usenet" },
        "priority": 25, "downloadClientId": 0, "name": "", "implementationName": implementation,
        "implementation": implementation, "configContract": format!("{implementation}Settings"),
        "infoLink": "https://wiki.servarr.com/", "tags": [], "presets": [], "fields": fields
    })
}

struct Schema(MockArr);
impl Respond for Schema {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let sonarr = self.0.0.lock().unwrap().sonarr;
        ResponseTemplate::new(200).set_body_json(json!([schema("Newznab", sonarr), schema("Torznab", sonarr)]))
    }
}

struct Tags(MockArr);
impl Respond for Tags {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(Value::Array(self.0.0.lock().unwrap().tags.clone()))
    }
}

struct CreateTag(MockArr);
impl Respond for CreateTag {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let mut s = self.0.0.lock().unwrap();
        let body: Value = serde_json::from_slice(&req.body).unwrap();
        let id = s.tags.len() as i64 + 100;
        let tag = json!({ "id": id, "label": body["label"] });
        s.tags.push(tag.clone());
        ResponseTemplate::new(201).set_body_json(tag)
    }
}

struct List(MockArr);
impl Respond for List {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let mut s = self.0.0.lock().unwrap();
        s.lists += 1;
        let list = ResponseTemplate::new(200).set_body_json(Value::Array(s.entries.clone()));
        match s.list_delay {
            Some(d) => list.set_delay(d),
            None => list,
        }
    }
}

fn rejection(msg: &str) -> ResponseTemplate {
    ResponseTemplate::new(400).set_body_json(json!([{ "propertyName": "", "errorMessage": msg, "severity": "error" }]))
}

fn log(s: &mut State, req: &Request, body: &Value) {
    s.writes.push((req.method.to_string(), req.url.path().to_owned(), body.clone()));
}

struct Create(MockArr);
impl Respond for Create {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let mut s = self.0.0.lock().unwrap();
        let mut body: Value = serde_json::from_slice(&req.body).unwrap();
        log(&mut s, req, &body);
        if let Some(m) = &s.reject {
            return rejection(m);
        }
        s.next_id += 1;
        body["id"] = json!(s.next_id);
        s.entries.push(body.clone());
        ResponseTemplate::new(201).set_body_json(body)
    }
}

struct Update(MockArr);
impl Respond for Update {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let mut s = self.0.0.lock().unwrap();
        let body: Value = serde_json::from_slice(&req.body).unwrap();
        log(&mut s, req, &body);
        if let Some(m) = &s.reject {
            return rejection(m);
        }
        let id: i64 = req.url.path().rsplit('/').next().unwrap().parse().unwrap();
        match s.entries.iter_mut().find(|e| e["id"] == id) {
            Some(e) => {
                *e = body.clone();
                ResponseTemplate::new(202).set_body_json(body)
            }
            None => ResponseTemplate::new(404),
        }
    }
}

struct Delete(MockArr);
impl Respond for Delete {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let mut s = self.0.0.lock().unwrap();
        log(&mut s, req, &Value::Null);
        let id: i64 = req.url.path().rsplit('/').next().unwrap().parse().unwrap();
        let before = s.entries.len();
        s.entries.retain(|e| e["id"] != id);
        if s.entries.len() < before {
            ResponseTemplate::new(200).set_body_json(json!({}))
        } else {
            ResponseTemplate::new(404)
        }
    }
}

pub async fn start(sonarr: bool) -> (MockServer, MockArr) {
    let server = MockServer::start().await;
    let arr = MockArr(Arc::new(Mutex::new(State { sonarr, ..State::default() })));
    Mock::given(method("GET"))
        .and(path("/api/v3/indexer/schema"))
        .respond_with(Schema(arr.clone()))
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/api/v3/tag")).respond_with(Tags(arr.clone())).mount(&server).await;
    Mock::given(method("POST")).and(path("/api/v3/tag")).respond_with(CreateTag(arr.clone())).mount(&server).await;
    Mock::given(method("GET")).and(path("/api/v3/indexer")).respond_with(List(arr.clone())).mount(&server).await;
    Mock::given(method("POST")).and(path("/api/v3/indexer")).respond_with(Create(arr.clone())).mount(&server).await;
    let id = r"^/api/v3/indexer/\d+$";
    Mock::given(method("PUT")).and(path_regex(id)).respond_with(Update(arr.clone())).mount(&server).await;
    Mock::given(method("DELETE")).and(path_regex(id)).respond_with(Delete(arr.clone())).mount(&server).await;
    (server, arr)
}
