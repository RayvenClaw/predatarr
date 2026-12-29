#![allow(dead_code)]

pub mod arr;
pub mod arr_indexers;
pub mod bazarr;
pub mod discover;
pub mod indexer;

use std::collections::HashMap;
use std::net::SocketAddr;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use predatarr::arr::HttpClient;
use predatarr::config::Config;
use predatarr::http::AppState;
use predatarr::secrets::SecretKey;
use predatarr::{db, http, users};
use serde_json::Value;
use tower::ServiceExt;

pub const HOST: &str = "predatarr.test";
pub const ORIGIN: &str = "http://predatarr.test";
pub const PEER: &str = "10.0.0.9:50000";
pub const PASSWORD: &str = "correct horse battery";

pub struct TestApp {
    pub router: Router,
    pub state: AppState,
}

pub async fn app(env: &[(&str, &str)]) -> TestApp {
    let mut map: HashMap<String, String> = [("PREDATARR_SECRET_KEY_FILE".to_owned(), "/unused".to_owned())].into();
    map.extend(env.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    let cfg = Config::from_lookup(|k| map.get(k).cloned()).unwrap();
    let pool = db::open_memory().await.unwrap();
    let state = AppState::new(pool, cfg, SecretKey::from_bytes([0; 32]), HttpClient::new(None).unwrap());
    TestApp { router: http::router(state.clone(), None), state }
}

/// Like `app`, on a database file in `dir`: SQLite's `VACUUM INTO` does nothing for `:memory:`.
pub async fn app_on_disk(env: &[(&str, &str)], dir: &std::path::Path) -> TestApp {
    let mut map: HashMap<String, String> = [("PREDATARR_SECRET_KEY_FILE".to_owned(), "/unused".to_owned())].into();
    map.extend(env.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    let cfg = Config::from_lookup(|k| map.get(k).cloned()).unwrap();
    let pool = db::open(dir).await.unwrap();
    let state = AppState::new(pool, cfg, SecretKey::from_bytes([0; 32]), HttpClient::new(None).unwrap());
    TestApp { router: http::router(state.clone(), None), state }
}

/// Lets `app` download library entries to this server, into `PREDATARR_OFFLINE_DIR`.
pub fn run_downloads(app: &TestApp) {
    app.state.offline.set_min_free(0); // CI's /tmp is smaller than what the server keeps free
    http::routes::nzb_offline::spawn_worker(app.state.clone());
}

/// Downloads a library entry to this server, unless all of it is there, and returns its `offline`.
pub async fn keep_on_server(app: &TestApp, cookie: &str, entry: i64) -> Value {
    let copy = async || {
        let listed = app.send(get("/api/v1/nzb-library").cookie(cookie)).await;
        listed.body.as_array().unwrap().iter().find(|e| e["id"] == entry).unwrap()["offline"].clone()
    };
    let there = copy().await;
    if there["state"] == "done" && there["missing"] == 0 {
        return there;
    }
    let keep = req(Method::PUT, &format!("/api/v1/nzb-library/{entry}/offline")).cookie(cookie);
    let kept = app.send(keep).await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.raw);
    for _ in 0..2400 {
        let now = copy().await;
        if matches!(now["state"].as_str(), Some("done" | "failed")) {
            return now;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("the copy on this server did not finish");
}

pub async fn app_with_user(env: &[(&str, &str)]) -> TestApp {
    let app = app(env).await;
    app.add_user("admin", PASSWORD).await;
    app
}

/// Whether an answer says `what` anywhere: in a text, or as a whole number. Searching the raw body for
/// digits also finds them inside a Unix time or a byte count, and fails once in a while.
pub fn says(answer: &Value, what: &str) -> bool {
    match answer {
        Value::String(s) => s.contains(what),
        Value::Number(n) => n.to_string() == what,
        Value::Array(a) => a.iter().any(|v| says(v, what)),
        Value::Object(o) => o.values().any(|v| says(v, what)),
        Value::Null | Value::Bool(_) => false,
    }
}

pub struct Resp {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Value,
    pub raw: String,
    pub bytes: Vec<u8>,
}

impl Resp {
    pub fn code(&self) -> &str {
        self.body["error"]["code"].as_str().unwrap_or("")
    }

    pub fn cookie(&self) -> String {
        let set = self.headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
        set.split(';').next().unwrap().to_owned()
    }
}

/// A request builder with the defaults a same-origin browser would send.
pub struct Req {
    method: Method,
    path: String,
    headers: Vec<(String, String)>,
    body: Option<String>,
    peer: SocketAddr,
}

pub fn req(method: Method, path: &str) -> Req {
    let mut headers = vec![("host".to_owned(), HOST.to_owned())];
    if method != Method::GET {
        headers.push(("origin".to_owned(), ORIGIN.to_owned()));
        headers.push(("content-type".to_owned(), "application/json".to_owned()));
    }
    Req { method, path: path.to_owned(), headers, body: None, peer: PEER.parse().unwrap() }
}

pub fn get(path: &str) -> Req {
    req(Method::GET, path)
}

pub fn patch(path: &str, body: Value) -> Req {
    req(Method::PATCH, path).body(body.to_string())
}

pub fn put(path: &str, body: Value) -> Req {
    req(Method::PUT, path).body(body.to_string())
}

pub fn delete(path: &str) -> Req {
    req(Method::DELETE, path)
}

pub fn post(path: &str, body: Value) -> Req {
    req(Method::POST, path).body(body.to_string())
}

impl Req {
    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }

    pub fn without(mut self, name: &str) -> Self {
        self.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        self
    }

    pub fn cookie(self, cookie: &str) -> Self {
        self.header("cookie", cookie)
    }

    pub fn body(mut self, body: String) -> Self {
        self.body = Some(body);
        self
    }

    pub fn peer(mut self, peer: &str) -> Self {
        self.peer = peer.parse().unwrap();
        self
    }
}

impl TestApp {
    pub async fn add_user(&self, name: &str, password: &str) {
        let hash = users::hash_password(password);
        db::auth::insert_user(&self.state.db, name, &hash, predatarr::now()).await.unwrap().unwrap();
    }

    pub async fn send(&self, r: Req) -> Resp {
        let mut builder = Request::builder().method(r.method).uri(r.path);
        for (n, v) in &r.headers {
            builder = builder.header(n, v);
        }
        let mut request = builder.body(r.body.map(Body::from).unwrap_or_else(Body::empty)).unwrap();
        request.extensions_mut().insert(ConnectInfo(r.peer));
        let resp = self.router.clone().oneshot(request).await.unwrap();
        let status = resp.status();
        let headers = resp.headers().clone();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let raw = String::from_utf8_lossy(&bytes).into_owned();
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Resp { status, headers, body, raw, bytes: bytes.to_vec() }
    }

    /// Log in as `admin` and return the `name=value` cookie pair.
    pub async fn login(&self) -> String {
        self.login_as("admin", PASSWORD).await
    }

    pub async fn login_as(&self, username: &str, password: &str) -> String {
        let r = self
            .send(post("/api/v1/auth/login", serde_json::json!({ "username": username, "password": password })))
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        r.cookie()
    }

    pub async fn audit_actions(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT action FROM audit ORDER BY id").fetch_all(&self.state.db).await.unwrap()
    }
}

/// Starts a manual search, waits until it has finished and returns the first page of its releases
/// (500 of them): `body["releases"]`, `body["facets"]` and so on.
pub async fn run_search(app: &TestApp, cookie: &str, body: Value) -> Resp {
    let start = app.send(post("/api/v1/search", body).cookie(cookie)).await;
    assert_eq!(start.status, StatusCode::ACCEPTED, "{}", start.raw);
    let id = start.body["id"].as_str().expect("a search id").to_owned();
    wait_search(app, cookie, &id).await;
    app.send(post(&format!("/api/v1/search/{id}/releases"), serde_json::json!({ "limit": 500 })).cookie(cookie)).await
}

/// Polls a search's status until it is no longer running; returns the status.
pub async fn wait_search(app: &TestApp, cookie: &str, id: &str) -> Value {
    for _ in 0..1200 {
        let st = app.send(get(&format!("/api/v1/search/{id}")).cookie(cookie)).await;
        assert_eq!(st.status, StatusCode::OK, "{}", st.raw);
        if st.body["state"] != "running" {
            return st.body;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("the search is still running");
}

impl TestApp {
    /// Save a proxy from `scheme://[user:pass@]host:port`; returns its id.
    pub async fn add_proxy(&self, cookie: &str, name: &str, url: &str) -> i64 {
        let parsed = url::Url::parse(url).unwrap();
        let mut body = serde_json::json!({
            "name": name, "scheme": parsed.scheme(), "host": parsed.host_str().unwrap(),
            "port": parsed.port_or_known_default().unwrap(),
        });
        if !parsed.username().is_empty() {
            body["username"] = parsed.username().into();
        }
        if let Some(password) = parsed.password() {
            body["password"] = password.into();
        }
        let r = self.send(post("/api/v1/proxies", body).cookie(cookie)).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.raw);
        r.body["id"].as_i64().unwrap()
    }
}
