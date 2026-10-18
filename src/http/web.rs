//! Serves the built GUI from disk with an SPA fallback (SPEC §13: `/web` + `ServeDir`).

use std::path::Path;
use std::sync::Arc;

use axum::Router;
use axum::handler::HandlerWithoutStateExt;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::response::IntoResponse;
use axum::routing::get;
use tower_http::services::ServeDir;

/// `index.html` must contain `<base href="/">`; it is rewritten to the base path,
/// which config validation limits to `[a-z0-9_/-]`, so nothing can be injected.
pub fn router(dir: &Path, base_path: &str) -> std::io::Result<Router> {
    let raw = std::fs::read_to_string(dir.join("index.html"))?;
    let href = if base_path == "/" { "/".to_owned() } else { format!("{base_path}/") };
    let index: Arc<str> = raw.replacen(r#"<base href="/""#, &format!(r#"<base href="{href}""#), 1).into();

    let spa = move || {
        let index = index.clone();
        async move {
            ([(CONTENT_TYPE, "text/html; charset=utf-8"), (CACHE_CONTROL, "no-cache")], index.to_string())
                .into_response()
        }
    };
    let files = ServeDir::new(dir).append_index_html_on_directories(false).fallback(spa.clone().into_service());
    Ok(Router::new().route("/", get(spa.clone())).route("/index.html", get(spa)).fallback_service(files))
}
