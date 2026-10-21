//! Serves the built GUI from disk with an SPA fallback (SPEC §13: `/web` + `ServeDir`).

use std::path::Path;
use std::sync::Arc;

use axum::Router;
use axum::handler::HandlerWithoutStateExt;
use axum::http::header::{ACCEPT_ENCODING, CACHE_CONTROL, CONTENT_TYPE, VARY};
use axum::http::{HeaderValue, Response, StatusCode};
use axum::routing::get;
use tower::ServiceBuilder;
use tower_http::services::ServeDir;

/// `index.html` must contain `<base href="/">`. It is rewritten to the base path, which config
/// validation limits to `[a-z0-9_/-]`. Nothing else is injected; the page gets the global CSP.
///
/// Files are sent as the `.br`/`.gz` copies the image build writes next to them
/// (`web/scripts/precompress.mjs`) when the client accepts that encoding.
pub fn router(dir: &Path, base_path: &str) -> std::io::Result<Router> {
    let raw = std::fs::read_to_string(dir.join("index.html"))?;
    let href = if base_path == "/" { "/".to_owned() } else { format!("{base_path}/") };
    let page: Arc<str> = raw.replacen(r#"<base href="/""#, &format!(r#"<base href="{href}""#), 1).into();

    let spa = move || {
        let page = page.clone();
        async move { ([(CONTENT_TYPE, "text/html; charset=utf-8"), (CACHE_CONTROL, "no-cache")], page.to_string()) }
    };
    let files = ServeDir::new(dir)
        .append_index_html_on_directories(false)
        .precompressed_br()
        .precompressed_gzip()
        .fallback(spa.clone().into_service());
    // No fallback here: a chunk a stale tab asks for after an upgrade is a 404, not the page.
    let assets = ServeDir::new(dir.join("assets"))
        .append_index_html_on_directories(false)
        .precompressed_br()
        .precompressed_gzip();
    Ok(Router::new()
        .route("/", get(spa.clone()))
        .route("/index.html", get(spa))
        .nest_service("/assets", ServiceBuilder::new().map_response(hashed).service(assets))
        .fallback_service(ServiceBuilder::new().map_response(revalidated).service(files)))
}

/// Bundle files are named after their content, so a copy of one never goes stale. Only real
/// files are cached that way, never an error.
fn hashed<B>(mut resp: Response<B>) -> Response<B> {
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
fn revalidated<B>(mut resp: Response<B>) -> Response<B> {
    resp.headers_mut().entry(CACHE_CONTROL).or_insert(HeaderValue::from_static("no-cache"));
    resp.headers_mut().insert(VARY, HeaderValue::from(ACCEPT_ENCODING));
    resp
}
