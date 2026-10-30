//! Serving the GUI: base href rewrite, the strict CSP, SPA fallback, compression and caching.

mod common;

use axum::http::StatusCode;
use common::*;

const INDEX: &str = r#"<!doctype html><html><head><base href="/" /></head><body></body></html>"#;

fn web_dir() -> predatarr::testutil::TempDir {
    let dir = predatarr::testutil::tempdir().unwrap();
    std::fs::write(dir.path().join("index.html"), INDEX).unwrap();
    std::fs::create_dir(dir.path().join("assets")).unwrap();
    std::fs::write(dir.path().join("assets/app.js"), "console.log(1)").unwrap();
    // The image build writes these next to each bundle file (web/scripts/precompress.mjs).
    std::fs::write(dir.path().join("assets/app.js.gz"), "gzip bytes").unwrap();
    std::fs::write(dir.path().join("assets/app.js.br"), "brotli bytes").unwrap();
    std::fs::write(dir.path().join("favicon.svg"), "<svg/>").unwrap();
    dir
}

async fn app_with_web(env: &[(&str, &str)], dir: &std::path::Path) -> TestApp {
    let app = app(env).await;
    let router = predatarr::http::router(app.state.clone(), Some(dir));
    TestApp { router, state: app.state }
}

#[tokio::test]
async fn the_page_and_everything_else_get_the_same_strict_policy() {
    let dir = web_dir();
    let app = app_with_web(&[], dir.path()).await;
    let page = app.send(get("/")).await;
    assert_eq!(page.raw, INDEX, "served as built");
    let fallback = app.send(get("/findings?status=violation")).await;
    assert_eq!(fallback.headers["content-type"], "text/html; charset=utf-8", "SPA fallback");
    assert_eq!(fallback.raw, INDEX);

    let csp = page.headers["content-security-policy"].to_str().unwrap();
    assert!(csp.contains("default-src 'self'") && !csp.contains("unsafe-inline") && !csp.contains("nonce"), "{csp}");
    assert!(
        csp.contains("media-src 'self' blob:") && !csp.contains("script-src") && !csp.contains("connect-src"),
        "only media may use blob: {csp}"
    );
    // The one inline stylesheet the player injects (the spinner keyframes) is allowed by its hash alone.
    assert!(
        csp.contains("style-src-elem 'self' 'sha256-20mtW7QL/m+GnGSlicaFajrhxQFmju52t2iGt9eIJ9A=';")
            && !csp.contains("style-src ")
            && csp.matches("sha256-").count() == 1,
        "{csp}"
    );
    for path in ["/", "/findings", "/assets/app.js", "/api/v1/health"] {
        let r = app.send(get(path)).await;
        assert_eq!(r.headers["content-security-policy"], csp, "{path}");
        assert_eq!(r.headers["cross-origin-opener-policy"], "same-origin", "{path}");
    }
}

#[tokio::test]
async fn the_base_href_follows_the_base_path() {
    let dir = web_dir();
    let app = app_with_web(&[("PREDATARR_BASE_PATH", "/predatarr")], dir.path()).await;
    let page = app.send(get("/predatarr/")).await;
    assert!(page.raw.contains(r#"<base href="/predatarr/""#), "{}", page.raw);
}

#[tokio::test]
async fn bundle_files_go_out_precompressed() {
    let dir = web_dir();
    let app = app_with_web(&[], dir.path()).await;
    let js = |encoding: &str| get("/assets/app.js").header("accept-encoding", encoding);
    let br = app.send(js("gzip, deflate, br")).await;
    assert_eq!((br.status, br.raw.as_str()), (StatusCode::OK, "brotli bytes"));
    assert_eq!(br.headers["content-encoding"], "br");
    assert_eq!(br.headers["content-type"], "text/javascript");
    assert_eq!(br.headers["vary"], "accept-encoding", "caches must key on the encoding");
    let gz = app.send(js("gzip")).await;
    assert_eq!(gz.raw, "gzip bytes");
    assert_eq!(gz.headers["content-encoding"], "gzip");
    let plain = app.send(get("/assets/app.js")).await;
    assert_eq!(plain.raw, "console.log(1)");
    assert!(!plain.headers.contains_key("content-encoding"));
}

#[tokio::test]
async fn hashed_files_are_cached_for_good_and_the_rest_revalidates() {
    let dir = web_dir();
    let app = app_with_web(&[], dir.path()).await;
    let immutable = "public, max-age=31536000, immutable";
    assert_eq!(app.send(get("/assets/app.js")).await.headers["cache-control"], immutable);
    for path in ["/", "/index.html", "/findings", "/favicon.svg"] {
        let r = app.send(get(path)).await;
        assert_eq!(r.status, StatusCode::OK, "{path}");
        assert_eq!(r.headers["cache-control"], "no-cache", "{path}");
    }

    // A chunk removed by an upgrade is a 404 nobody caches, not the page with a 200.
    let gone = app.send(get("/assets/index-OLD.js")).await;
    assert_eq!((gone.status, gone.code()), (StatusCode::NOT_FOUND, "not_found"));
    assert_eq!(gone.headers["cache-control"], "no-cache");
    assert_eq!(app.send(get("/assets")).await.status, StatusCode::NOT_FOUND);

    let app = app_with_web(&[("PREDATARR_BASE_PATH", "/predatarr")], dir.path()).await;
    assert_eq!(app.send(get("/predatarr/assets/app.js")).await.headers["cache-control"], immutable);
    assert_eq!(app.send(get("/predatarr/assets/nope.js")).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn api_answers_go_out_gzipped_to_clients_that_take_it() {
    use std::io::Read;

    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let doc = || get("/api/v1/openapi.json").cookie(&cookie);
    let plain = app.send(doc()).await;
    assert_eq!(plain.status, StatusCode::OK);
    assert!(!plain.headers.contains_key("content-encoding"), "no Accept-Encoding, no gzip");

    let gz = app.send(doc().header("accept-encoding", "gzip, deflate, br")).await;
    assert_eq!(gz.status, StatusCode::OK);
    assert_eq!(gz.headers["content-encoding"], "gzip");
    assert_eq!(gz.headers["vary"], "accept-encoding");
    assert_eq!(gz.headers["cache-control"], "no-store", "still never cached");
    assert!(gz.bytes.len() * 4 < plain.bytes.len(), "{} vs {} bytes", gz.bytes.len(), plain.bytes.len());
    let mut unzipped = Vec::new();
    flate2::read::GzDecoder::new(gz.bytes.as_slice()).read_to_end(&mut unzipped).unwrap();
    assert_eq!(unzipped, plain.bytes);

    // Errors are compressed or not by size alone; either way they still read as the envelope.
    let missing = app.send(get("/api/v1/nope").cookie(&cookie).header("accept-encoding", "gzip")).await;
    assert_eq!((missing.status, missing.code()), (StatusCode::NOT_FOUND, "not_found"));
}

#[tokio::test]
async fn the_event_stream_is_never_held_in_a_compressor() {
    use axum::body::Body;
    use axum::extract::ConnectInfo;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let mut request = axum::http::Request::get("/api/v1/events")
        .header("host", HOST)
        .header("cookie", &cookie)
        .header("accept-encoding", "gzip")
        .body(Body::empty())
        .unwrap();
    request.extensions_mut().insert(ConnectInfo::<std::net::SocketAddr>(PEER.parse().unwrap()));
    let resp = app.router.clone().oneshot(request).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()["content-type"], "text/event-stream");
    assert!(!resp.headers().contains_key("content-encoding"));
    // The opening ping arrives at once, readable as text.
    let mut body = resp.into_body();
    let frame = tokio::time::timeout(std::time::Duration::from_secs(5), body.frame()).await.unwrap().unwrap().unwrap();
    let text = String::from_utf8(frame.into_data().unwrap().to_vec()).unwrap();
    assert!(text.contains("ping"), "{text}");
}
