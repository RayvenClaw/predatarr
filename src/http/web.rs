//! Serves the built GUI from disk with an SPA fallback (SPEC §13: `/web` + `ServeDir`).

use std::path::Path;
use std::sync::Arc;

use axum::Router;
use axum::handler::HandlerWithoutStateExt;
use axum::http::HeaderValue;
use axum::http::header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use tower_http::services::ServeDir;

const NONCE_SLOT: &str = r#"<meta name="csp-nonce" content="""#;

/// The policy for the GUI page: the global one, plus styles carrying this
/// response's nonce (Radix injects a scroll-lock <style> tag).
fn page_csp(nonce: &str) -> String {
    format!(
        "default-src 'self'; img-src 'self' data:; style-src 'self' 'nonce-{nonce}'; frame-ancestors 'none'; \
         base-uri 'self'; form-action 'self'"
    )
}

fn page(template: &str) -> Response {
    let nonce = hex::encode(crate::secrets::random_bytes::<16>());
    let html = template.replacen(NONCE_SLOT, &format!(r#"<meta name="csp-nonce" content="{nonce}""#), 1);
    let mut resp = ([(CONTENT_TYPE, "text/html; charset=utf-8"), (CACHE_CONTROL, "no-cache")], html).into_response();
    if let Ok(v) = HeaderValue::from_str(&page_csp(&nonce)) {
        resp.headers_mut().insert(CONTENT_SECURITY_POLICY, v);
    }
    resp
}

/// `index.html` must contain `<base href="/">` and `<meta name="csp-nonce" content="">`.
/// The base is rewritten to the base path, which config validation limits to
/// `[a-z0-9_/-]`; the nonce is fresh hex per response. Nothing else is injected.
pub fn router(dir: &Path, base_path: &str) -> std::io::Result<Router> {
    let raw = std::fs::read_to_string(dir.join("index.html"))?;
    let href = if base_path == "/" { "/".to_owned() } else { format!("{base_path}/") };
    let template: Arc<str> = raw.replacen(r#"<base href="/""#, &format!(r#"<base href="{href}""#), 1).into();
    if !template.contains(NONCE_SLOT) {
        tracing::warn!("index.html has no csp-nonce meta tag; dialogs can't lock page scroll");
    }

    let spa = move || {
        let template = template.clone();
        async move { page(&template) }
    };
    let files = ServeDir::new(dir).append_index_html_on_directories(false).fallback(spa.clone().into_service());
    Ok(Router::new().route("/", get(spa.clone())).route("/index.html", get(spa)).fallback_service(files))
}
