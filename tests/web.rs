//! Serving the GUI: base href rewrite, the strict CSP, SPA fallback.

mod common;

use common::*;

const INDEX: &str = r#"<!doctype html><html><head><base href="/" /></head><body></body></html>"#;

fn web_dir() -> predatarr::testutil::TempDir {
    let dir = predatarr::testutil::tempdir().unwrap();
    std::fs::write(dir.path().join("index.html"), INDEX).unwrap();
    std::fs::create_dir(dir.path().join("assets")).unwrap();
    std::fs::write(dir.path().join("assets/app.js"), "console.log(1)").unwrap();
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
    for path in ["/findings", "/assets/app.js", "/api/v1/health"] {
        assert_eq!(app.send(get(path)).await.headers["content-security-policy"], csp, "{path}");
    }
}

#[tokio::test]
async fn the_base_href_follows_the_base_path() {
    let dir = web_dir();
    let app = app_with_web(&[("PREDATARR_BASE_PATH", "/predatarr")], dir.path()).await;
    let page = app.send(get("/predatarr/")).await;
    assert!(page.raw.contains(r#"<base href="/predatarr/""#), "{}", page.raw);
}
