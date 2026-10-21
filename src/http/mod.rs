//! The HTTP server: router, middleware stack, OpenAPI (SPEC §7.5, §8).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::middleware::{Next, from_fn, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use sqlx::SqlitePool;
use tokio::sync::watch;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::set_header::SetResponseHeaderLayer;
use tracing::Instrument;
use utoipa::openapi::security::{ApiKey, ApiKeyValue, SecurityScheme};
use utoipa::openapi::{OpenApi as OpenApiDoc, SecurityRequirement};
use utoipa::{Modify, OpenApi};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::arr::HttpClient;
use crate::config::Config;
use crate::hunt::{Deps, Supervisor};
use crate::secrets::SecretKey;

pub mod auth;
pub(crate) mod error;
pub mod routes;
mod web;

use error::ErrorInfo;
pub use error::{ApiError, ApiJson, ErrorBody, ErrorDetail};

pub const MAX_BODY_BYTES: usize = 64 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const STREAM_RECHECK: Duration = Duration::from_secs(60);
const CSP: &str =
    "default-src 'self'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'self'; form-action 'self'";

#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub cfg: Arc<Config>,
    pub key: Arc<SecretKey>,
    pub throttle: Arc<auth::LoginThrottle>,
    /// Verified against for unknown usernames, so timing doesn't reveal them.
    pub dummy_hash: Arc<str>,
    pub started: Instant,
    /// Outbound client for *arr requests.
    pub http: HttpClient,
    /// Per-instance sync workers.
    pub hunt: Arc<Supervisor>,
    /// Upcoming-anime discovery (docs/specs/anime-discovery.md).
    pub discover: Arc<crate::discover::Discovery>,
    /// The indexer proxy and its cache (docs/specs/indexer-proxy.md).
    pub indexers: Arc<crate::indexers::Indexers>,
    /// Local language titles (docs/specs/language-titles.md).
    pub titles: Arc<crate::titles::Titles>,
    /// Live plain-http connections on the shared port (see `listener`).
    pub plain_conns: Arc<crate::listener::PlainConns>,
    /// How often an open event stream re-checks the credentials it was opened with.
    pub stream_recheck: Duration,
    /// Turns true once, on shutdown: long-lived responses (the event streams) end on it.
    shutting_down: watch::Sender<bool>,
    setup_done: Arc<AtomicBool>,
}

impl AppState {
    /// Builds the state; hashes the dummy password, so call it off the async path.
    pub fn new(db: SqlitePool, cfg: Config, key: SecretKey, http: HttpClient) -> Self {
        let key = Arc::new(key);
        let deps = Deps { db: db.clone(), key: key.clone(), http: http.clone() };
        let hunt = Supervisor::new(deps.clone());
        let discover = crate::discover::Discovery::new(deps, cfg.data_dir.clone());
        let indexers = crate::indexers::Indexers::new(db.clone(), key.clone(), http.clone());
        let titles = crate::titles::Titles::new(db.clone(), http.clone(), cfg.contact.clone());
        Self {
            db,
            cfg: Arc::new(cfg),
            key,
            http,
            hunt,
            discover,
            indexers,
            titles,
            plain_conns: Arc::default(),
            throttle: Arc::default(),
            dummy_hash: crate::users::dummy_hash().into(),
            started: Instant::now(),
            stream_recheck: STREAM_RECHECK,
            shutting_down: watch::channel(false).0,
            setup_done: Arc::default(),
        }
    }

    /// Ends every event stream, so a graceful shutdown doesn't wait for open GUI tabs.
    pub fn shutdown(&self) {
        self.shutting_down.send_replace(true);
    }

    /// Changes to true when `shutdown` is called.
    pub fn on_shutdown(&self) -> watch::Receiver<bool> {
        self.shutting_down.subscribe()
    }

    /// True once at least one user exists. Users can't be deleted, so it latches.
    pub async fn setup_done(&self) -> Result<bool, sqlx::Error> {
        if self.setup_done.load(Ordering::Relaxed) {
            return Ok(true);
        }
        let done = crate::db::auth::count_users(&self.db).await? > 0;
        if done {
            self.setup_done.store(true, Ordering::Relaxed);
        }
        Ok(done)
    }
}

#[derive(OpenApi)]
#[openapi(
    info(title = "predatarr", description = "Language-aware hunting for Radarr and Sonarr."),
    modifiers(&SecurityAddon),
    components(schemas(ErrorBody, ErrorDetail)),
)]
struct ApiDoc;

struct SecurityAddon;

impl Modify for SecurityAddon {
    fn modify(&self, doc: &mut OpenApiDoc) {
        let components = doc.components.get_or_insert_with(Default::default);
        components
            .add_security_scheme("api_key", SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::new("X-Api-Key"))));
        components.add_security_scheme(
            "session",
            SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::new(auth::SESSION_COOKIE))),
        );
        // Every operation requires one of the two unless it says `security(())`.
        doc.security = Some(vec![
            SecurityRequirement::new("api_key", Vec::<String>::new()),
            SecurityRequirement::new("session", Vec::<String>::new()),
        ]);
    }
}

/// Public routes, protected routes, and the merged OpenAPI document.
fn api_parts() -> (Router<AppState>, Router<AppState>, OpenApiDoc) {
    let (public, public_doc) = OpenApiRouter::new()
        .routes(routes!(routes::auth::login))
        .routes(routes!(routes::system::health))
        .split_for_parts();
    let (protected, protected_doc) = OpenApiRouter::new()
        .routes(routes!(routes::auth::logout))
        .routes(routes!(routes::auth::me))
        .routes(routes!(routes::auth::change_password))
        .routes(routes!(routes::system::status))
        .routes(routes!(routes::keys::list_api_keys, routes::keys::create_api_key))
        .routes(routes!(routes::keys::delete_api_key))
        .routes(routes!(routes::keys::list_sessions))
        .routes(routes!(routes::keys::delete_session))
        .routes(routes!(routes::instances::list_instances, routes::instances::create_instance))
        .routes(routes!(
            routes::instances::get_instance,
            routes::instances::update_instance,
            routes::instances::delete_instance
        ))
        .routes(routes!(routes::instances::test_draft))
        .routes(routes!(routes::instances::test_instance))
        .routes(routes!(routes::instances::sync_instance))
        .routes(routes!(routes::instances::hunt_instance))
        .routes(routes!(routes::instances::pause_instance))
        .routes(routes!(routes::instances::resume_instance))
        .routes(routes!(routes::instances::instance_tags))
        .routes(routes!(routes::instances::instance_preflight))
        .routes(routes!(routes::bazarr::get_bazarr, routes::bazarr::put_bazarr, routes::bazarr::delete_bazarr))
        .routes(routes!(routes::bazarr::test_bazarr))
        .routes(routes!(routes::instances::get_assignments, routes::instances::put_assignments))
        .routes(routes!(routes::indexers::list_indexers, routes::indexers::create_indexer))
        .routes(routes!(
            routes::indexers::get_indexer,
            routes::indexers::update_indexer,
            routes::indexers::delete_indexer
        ))
        .routes(routes!(routes::indexers::test_indexer))
        .routes(routes!(routes::prowlarr::inventory))
        .routes(routes!(routes::indexers::indexer_usage))
        .routes(routes!(routes::indexers::indexer_stats))
        .routes(routes!(routes::indexers::list_links))
        .routes(routes!(routes::indexers::put_link, routes::indexers::delete_link))
        .routes(routes!(
            routes::indexers::get_sync_settings,
            routes::indexers::put_sync_settings,
            routes::indexers::run_sync
        ))
        .routes(routes!(routes::indexers::sync_preview))
        .routes(routes!(routes::indexers::proxy_key_status))
        .routes(routes!(routes::indexers::rotate_proxy_key))
        .routes(routes!(routes::indexers::cache_stats))
        .routes(routes!(routes::indexers::purge_cache))
        .routes(routes!(routes::titles::list_titles))
        .routes(routes!(routes::titles::title_sources))
        .routes(routes!(routes::titles::title_stats))
        .routes(routes!(routes::titles::title_renames))
        .routes(routes!(routes::titles::match_release))
        .routes(routes!(routes::titles::refresh_titles))
        .routes(routes!(routes::titles::get_title))
        .routes(routes!(routes::titles::add_alias))
        .routes(routes!(routes::titles::remove_alias))
        .routes(routes!(routes::targets::list_targets, routes::targets::create_target))
        .routes(routes!(routes::targets::get_target, routes::targets::update_target, routes::targets::delete_target))
        .routes(routes!(routes::targets::preview_target))
        .routes(routes!(routes::targets::languages))
        .routes(routes!(routes::items::list_items))
        .routes(routes!(routes::items::item_facets))
        .routes(routes!(routes::items::get_item))
        .routes(routes!(routes::items::item_poster))
        .routes(routes!(routes::items::release_check))
        .routes(routes!(routes::items::item_actions))
        .routes(routes!(routes::items::stats))
        .routes(routes!(routes::history::history))
        .routes(routes!(routes::outcomes::outcomes))
        .routes(routes!(routes::keys::list_audit))
        .routes(routes!(routes::backup::export_config, routes::backup::restore_config))
        .routes(routes!(routes::backup::download_database))
        .routes(routes!(routes::queue::list_actions))
        .routes(routes!(routes::queue::approve_action))
        .routes(routes!(routes::queue::dismiss_action))
        .routes(routes!(routes::queue::list_entries))
        .routes(routes!(routes::queue::scan_queue))
        .routes(routes!(routes::hunts::list_hunts))
        .routes(routes!(routes::hunts::list_logs))
        .routes(routes!(routes::hunts::events))
        .routes(routes!(routes::discover::get_settings, routes::discover::patch_settings))
        .routes(routes!(routes::discover::status))
        .routes(routes!(routes::discover::run_now))
        .routes(routes!(routes::discover::list_rules, routes::discover::create_rule))
        .routes(routes!(routes::discover::get_rule, routes::discover::update_rule, routes::discover::delete_rule))
        .routes(routes!(routes::discover::preview_rule))
        .routes(routes!(routes::discover::sonarr_options))
        .routes(routes!(routes::discover::list_candidates))
        .routes(routes!(routes::discover::get_candidate))
        .routes(routes!(routes::discover::candidate_cover))
        .routes(routes!(routes::discover::tvdb_suggestions))
        .routes(routes!(routes::discover::actions))
        .split_for_parts();
    let mut doc = ApiDoc::openapi();
    doc.merge(public_doc);
    doc.merge(protected_doc);
    (public, protected, doc)
}

/// The OpenAPI document (`GET /api/v1/openapi.json`; the frontend types come from it).
pub fn openapi() -> OpenApiDoc {
    api_parts().2
}

/// The whole application. `web_dir` holds the built GUI, if any.
pub fn router(state: AppState, web_dir: Option<&Path>) -> Router {
    let (public, protected, doc) = api_parts();
    let doc_json: Arc<str> = doc.to_json().expect("the OpenAPI document serializes").into();

    // Deny by default: everything not explicitly public sits behind `require_auth`,
    // including the catch-all, so unknown /api paths answer 401 rather than 404.
    let protected = protected
        .route(
            "/api/v1/openapi.json",
            get(move || async move { ([(CONTENT_TYPE, "application/json")], doc_json.to_string()) }),
        )
        .route("/api/{*rest}", any(|| async { ApiError::NOT_FOUND }))
        .layer(from_fn_with_state(state.clone(), auth::require_auth));

    // `/torznab` has its own credentials (a proxy key or a download token), never a session.
    let mut app = public
        .merge(routes::torznab::router())
        .merge(protected)
        .layer(from_fn_with_state(state.clone(), auth::csrf_guard))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        // API responses are never cached, unless a handler says otherwise (posters).
        .layer(SetResponseHeaderLayer::if_not_present(CACHE_CONTROL, HeaderValue::from_static("no-store")))
        .with_state(state.clone());

    if let Some(dir) = web_dir {
        match web::router(dir, &state.cfg.base_path) {
            Ok(web) => app = app.merge(web),
            Err(e) => tracing::warn!(error = %e, dir = %dir.display(), "web GUI not served"),
        }
    }

    let base = state.cfg.base_path.as_str();
    let app = if base == "/" {
        app
    } else {
        // `<base href>` is `{base}/`, so the page must answer there too, not only at `{base}`.
        let root = tower::ServiceBuilder::new()
            .map_request(|mut req: Request| {
                let query = req.uri().query().map(|q| format!("?{q}")).unwrap_or_default();
                if let Ok(uri) = format!("/{query}").parse() {
                    *req.uri_mut() = uri;
                }
                req
            })
            .service(app.clone());
        Router::new().nest(base, app).route_service(&format!("{base}/"), root)
    };

    app.layer(SetResponseHeaderLayer::overriding(
        HeaderName::from_static("content-security-policy"),
        HeaderValue::from_static(CSP),
    ))
    .layer(SetResponseHeaderLayer::overriding(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    ))
    .layer(SetResponseHeaderLayer::overriding(
        HeaderName::from_static("referrer-policy"),
        HeaderValue::from_static("no-referrer"),
    ))
    .layer(from_fn(timeout_except_streams))
    .layer(RequestBodyLimitLayer::new(MAX_BODY_BYTES))
    .layer(from_fn_with_state(state.clone(), plain_guard))
    .layer(from_fn(request_context))
}

/// Whether a request arrived over plain http on the shared port.
pub fn arrived_in_clear(st: &AppState, ext: &axum::http::Extensions) -> bool {
    ext.get::<axum::extract::ConnectInfo<std::net::SocketAddr>>().is_some_and(|c| st.plain_conns.contains(&c.0))
}

/// Plain http on the shared port serves the indexer proxy and the liveness probe, nothing else:
/// no session, no API, no GUI ever travels in clear (docs/specs/indexer-proxy.md §9.4).
async fn plain_guard(State(st): State<AppState>, req: Request, next: Next) -> Response {
    if arrived_in_clear(&st, req.extensions()) {
        let base = st.cfg.base_path.trim_end_matches('/');
        let path = req.uri().path();
        let proxy = path.strip_prefix(base).is_some_and(|p| p.starts_with("/torznab/")) && !path.contains("..");
        let health = path.strip_prefix(base) == Some("/api/v1/health");
        let safe = matches!(*req.method(), axum::http::Method::GET | axum::http::Method::HEAD);
        if !(safe && (proxy || health)) {
            return ApiError::new(StatusCode::MISDIRECTED_REQUEST, "https_required", "Use https for this.")
                .into_response();
        }
    }
    next.run(req).await
}

/// A 30 s limit on producing the response head, except for the SSE stream,
/// whose response legitimately stays open.
async fn timeout_except_streams(req: Request, next: Next) -> Response {
    if req.uri().path().ends_with("/api/v1/events") {
        return next.run(req).await;
    }
    match tokio::time::timeout(REQUEST_TIMEOUT, next.run(req)).await {
        Ok(resp) => resp,
        Err(_) => StatusCode::REQUEST_TIMEOUT.into_response(),
    }
}

/// Outermost layer: assigns a request id, logs the request (method, path,
/// status; never headers or query), and wraps every error in the envelope.
async fn request_context(mut req: Request, next: Next) -> Response {
    let request_id = crate::hex::encode(crate::secrets::random_bytes::<8>());
    // A client-supplied id would let callers forge log correlation.
    req.headers_mut().remove("x-request-id");
    let span = tracing::info_span!("request", request_id = %request_id, method = %req.method(), path = %loggable_path(req.uri().path()));
    let start = Instant::now();
    let resp = next.run(req).instrument(span.clone()).await;

    let status = resp.status();
    let raw = resp.extensions().get::<error::RawResponse>().is_some();
    let mut resp = if raw {
        resp
    } else if let Some(info) = resp.extensions().get::<ErrorInfo>().copied() {
        envelope(resp, info, &request_id)
    } else if status.is_client_error() || status.is_server_error() {
        let e = ApiError::for_status(status);
        envelope(resp, ErrorInfo { code: e.code, message: e.message }, &request_id)
    } else {
        resp
    };
    if let Ok(v) = HeaderValue::from_str(&request_id) {
        resp.headers_mut().insert("x-request-id", v);
    }
    span.in_scope(|| {
        tracing::info!(status = status.as_u16(), latency_ms = start.elapsed().as_millis() as u64, "request");
    });
    resp
}

/// Download tokens are bearer credentials: they never reach the log.
fn loggable_path(path: &str) -> std::borrow::Cow<'_, str> {
    match path.find("/torznab/").and_then(|i| path[i..].find("/dl/").map(|j| i + j + 4)) {
        Some(end) => format!("{}…", &path[..end]).into(),
        None => path.into(),
    }
}

fn envelope(resp: Response, info: ErrorInfo, request_id: &str) -> Response {
    let body = serde_json::json!({
        "error": { "code": info.code, "message": info.message, "request_id": request_id }
    });
    let (mut parts, _) = resp.into_parts();
    parts.extensions.remove::<ErrorInfo>();
    parts.headers.remove(CONTENT_LENGTH);
    parts.headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    Response::from_parts(parts, Body::from(body.to_string())).into_response()
}
