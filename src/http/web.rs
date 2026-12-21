//! Serves the built GUI from disk with an SPA fallback (SPEC §13: `/web`, see `files.rs`).

use std::path::Path;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::header::{ACCEPT_ENCODING, CACHE_CONTROL, CONTENT_TYPE, VARY};
use axum::http::{HeaderMap, HeaderValue, Method, Response, StatusCode, Uri};
use axum::response::IntoResponse;
use axum::routing::get;

use super::files::{Files, Outcome};

/// `index.html` must contain `<base href="/">`. It is rewritten to the base path, which config
/// validation limits to `[a-z0-9_/-]`. Nothing else is injected; the page gets the global CSP.
///
/// Files are sent as the `.br`/`.gz` copies the image build writes next to them
/// (`web/scripts/precompress.mjs`) when the client accepts that encoding.
pub fn router(dir: &Path, base_path: &str) -> std::io::Result<Router> {
    let raw = std::fs::read_to_string(dir.join("index.html"))?;
    let href = if base_path == "/" { "/".to_owned() } else { format!("{base_path}/") };
    let page: Arc<str> = raw.replacen(r#"<base href="/""#, &format!(r#"<base href="{href}""#), 1).into();

    let spa = {
        let page = page.clone();
        move || {
            let page = page.clone();
            async move { page_response(&page) }
        }
    };
    let site = Router::new().fallback(site_files).with_state(Site { files: Files::new(dir), page });
    // No page fallback here: a chunk a stale tab asks for after an upgrade is a 404, not the page.
    let assets = Router::new().fallback(asset_files).with_state(Files::new(&dir.join("assets")));
    Ok(Router::new()
        .route("/", get(spa.clone()))
        .route("/index.html", get(spa))
        .nest_service("/assets", assets)
        .fallback_service(site))
}

#[derive(Clone)]
struct Site {
    files: Files,
    page: Arc<str>,
}

fn page_response(page: &str) -> Response<Body> {
    ([(CONTENT_TYPE, "text/html; charset=utf-8"), (CACHE_CONTROL, "no-cache")], page.to_owned()).into_response()
}

async fn asset_files(State(files): State<Files>, method: Method, uri: Uri, headers: HeaderMap) -> Response<Body> {
    hashed(match files.serve(&method, uri.path(), &headers).await {
        Outcome::Found(resp) | Outcome::BadMethod(resp) => resp,
        Outcome::Missing => not_found(),
    })
}

async fn site_files(State(site): State<Site>, method: Method, uri: Uri, headers: HeaderMap) -> Response<Body> {
    revalidated(match site.files.serve(&method, uri.path(), &headers).await {
        Outcome::Found(resp) | Outcome::BadMethod(resp) => resp,
        Outcome::Missing => page_response(&site.page),
    })
}

fn not_found() -> Response<Body> {
    let mut resp = Response::new(Body::empty());
    *resp.status_mut() = StatusCode::NOT_FOUND;
    resp
}

/// Bundle files are named after their content, so a copy of one never goes stale. Only real
/// files are cached that way, never an error.
fn hashed(mut resp: Response<Body>) -> Response<Body> {
    let cache = match resp.status() {
        StatusCode::OK | StatusCode::PARTIAL_CONTENT | StatusCode::NOT_MODIFIED => {
            "public, max-age=31536000, immutable"
        }
        _ => "no-cache",
    };
    resp.headers_mut().insert(CACHE_CONTROL, HeaderValue::from_static(cache));
    resp.headers_mut().insert(VARY, HeaderValue::from(ACCEPT_ENCODING));
    resp
}

/// Everything else (`favicon.svg`, the page at deep links) keeps its name across releases.
fn revalidated(mut resp: Response<Body>) -> Response<Body> {
    resp.headers_mut().entry(CACHE_CONTROL).or_insert(HeaderValue::from_static("no-cache"));
    resp.headers_mut().insert(VARY, HeaderValue::from(ACCEPT_ENCODING));
    resp
}
