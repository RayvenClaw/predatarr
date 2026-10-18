//! Serving the GUI: base href rewrite, per-request CSP nonce, SPA fallback.

mod common;

use common::*;

fn web_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("index.html"),
        r#"<!doctype html><html><head><base href="/" /><meta name="csp-nonce" content="" /></head><body></body></html>"#,
    )
    .unwrap();
    std::fs::create_dir(dir.path().join("assets")).unwrap();
    std::fs::write(dir.path().join("assets/app.js"), "console.log(1)").unwrap();
    dir
}

async fn app_with_web(env: &[(&str, &str)], dir: &std::path::Path) -> TestApp {
    let app = app(env).await;
    let router = predatarr::http::router(app.state.clone(), Some(dir));
    TestApp { router, state: app.state }
}

fn nonce_in(html: &str) -> String {
    let start = html.find(r#"csp-nonce" content=""#).unwrap() + r#"csp-nonce" content=""#.len();
    html[start..start + 32].to_owned()
}

#[tokio::test]
async fn the_page_gets_a_fresh_nonce_and_a_matching_policy() {
    let dir = web_dir();
    let app = app_with_web(&[], dir.path()).await;
    let a = app.send(get("/")).await;
    let b = app.send(get("/findings?status=violation")).await;
    let (na, nb) = (nonce_in(&a.raw), nonce_in(&b.raw));
    assert_ne!(na, nb, "nonces are per response");
    // Only the attribute value changes; the markup around it survives intact.
    assert!(a.raw.contains(&format!(r#"<meta name="csp-nonce" content="{na}" /></head>"#)), "{}", a.raw);
    assert!(na.bytes().all(|c| c.is_ascii_hexdigit()));
    let csp = a.headers["content-security-policy"].to_str().unwrap();
    assert!(csp.contains(&format!("style-src 'self' 'nonce-{na}'")), "{csp}");
    assert!(csp.contains("default-src 'self'") && !csp.contains("unsafe-inline"));
    assert_eq!(b.headers["content-type"], "text/html; charset=utf-8", "SPA fallback");

    // Other responses keep the strict policy, with no nonce.
    let js = app.send(get("/assets/app.js")).await;
    let csp = js.headers["content-security-policy"].to_str().unwrap();
    assert!(!csp.contains("nonce") && csp.contains("default-src 'self'"));
    let api = app.send(get("/api/v1/health")).await;
    assert!(!api.headers["content-security-policy"].to_str().unwrap().contains("nonce"));
}

#[tokio::test]
async fn the_base_href_follows_the_base_path() {
    let dir = web_dir();
    let app = app_with_web(&[("PREDATARR_BASE_PATH", "/predatarr")], dir.path()).await;
    let page = app.send(get("/predatarr/")).await;
    assert!(page.raw.contains(r#"<base href="/predatarr/""#), "{}", page.raw);
}
