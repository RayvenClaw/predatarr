//! One port, https and plain http (docs/specs/indexer-proxy.md §9.4): a real listener with the
//! sniffing acceptor, spoken to over both protocols.

mod common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use common::TestApp;
use common::indexer::setup;
use ipnet::IpNet;
use predatarr::listener::SniffAcceptor;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Server {
    addr: SocketAddr,
    _dir: predatarr::testutil::TempDir,
}

async fn serve(app: &TestApp, nets: Vec<IpNet>, plain: bool) -> Server {
    predatarr::tls::install_provider();
    let dir = predatarr::testutil::tempdir().unwrap();
    let (cert, key) = predatarr::tls::generate(&["localhost".to_owned()]).unwrap();
    std::fs::write(dir.path().join("c.pem"), cert).unwrap();
    std::fs::write(dir.path().join("k.pem"), key).unwrap();
    let config = predatarr::tls::load(&dir.path().join("c.pem"), &dir.path().join("k.pem")).await.unwrap();
    let acceptor = SniffAcceptor::new(config, plain.then(|| (nets, app.state.plain_conns.clone())));
    let std_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    std_listener.set_nonblocking(true).unwrap();
    let addr = std_listener.local_addr().unwrap();
    let service = app.router.clone().into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move {
        axum_server::from_tcp(std_listener).unwrap().acceptor(acceptor).serve(service).await.unwrap();
    });
    Server { addr, _dir: dir }
}

fn private() -> Vec<IpNet> {
    ["127.0.0.0/8", "::1/128", "10.0.0.0/8"].iter().map(|n| n.parse().unwrap()).collect()
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().danger_accept_invalid_certs(true).timeout(Duration::from_secs(10)).build().unwrap()
}

const SEARCH: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100&tmdbid=603&imdbid=0133093";

#[tokio::test]
async fn one_port_answers_both_protocols() {
    let s = setup().await;
    let srv = serve(&s.app, private(), true).await;
    let c = client();
    for scheme in ["https", "http"] {
        let url = format!("{scheme}://{}/api/v1/health", srv.addr);
        let r = c.get(&url).send().await.unwrap_or_else(|e| panic!("{scheme}: {e}"));
        assert_eq!(r.status(), 200, "{scheme}");
    }
    // The indexer proxy works over both, and its download links name the scheme that was used.
    for scheme in ["https", "http"] {
        let url =
            format!("{scheme}://{}/torznab/{}/{}/api?{SEARCH}&apikey={}", srv.addr, s.instance, s.indexer, s.proxy_key);
        let r = c.get(&url).send().await.unwrap();
        assert_eq!(r.status(), 200, "{scheme}");
        let body = r.text().await.unwrap();
        assert!(body.contains(&format!("<link>{scheme}://{}/torznab/", srv.addr)), "{scheme}: {body}");
    }
    // A download over plain http returns the file.
    let url = format!("http://{}/torznab/{}/{}/api?{SEARCH}&apikey={}", srv.addr, s.instance, s.indexer, s.proxy_key);
    let body = c.get(&url).send().await.unwrap().text().await.unwrap();
    let link = body.split("<link>").nth(1).unwrap().split("</link>").next().unwrap().to_owned();
    let file = c.get(&link).send().await.unwrap();
    assert_eq!(file.status(), 200);
    assert_eq!(file.bytes().await.unwrap().as_ref(), b"d8:announce3:fooe");
}

#[tokio::test]
async fn plain_http_never_reaches_the_gui_the_api_or_a_login() {
    let s = setup().await;
    let srv = serve(&s.app, private(), true).await;
    let c = client();
    for (method, path) in [
        ("GET", "/api/v1/instances"),
        ("GET", "/api/v1/indexers"),
        ("GET", "/api/v1/openapi.json"),
        ("GET", "/torznab/../api/v1/instances"),
        ("POST", "/api/v1/auth/login"),
        ("DELETE", &format!("/torznab/{}/{}/api", s.instance, s.indexer)),
        ("POST", &format!("/torznab/{}/{}/api", s.instance, s.indexer)),
    ] {
        let req = c.request(method.parse().unwrap(), format!("http://{}{path}", srv.addr)).header("Cookie", &s.cookie);
        let req = if method == "POST" {
            req.header("Origin", format!("http://{}", srv.addr))
                .json(&serde_json::json!({ "username": "admin", "password": common::PASSWORD }))
        } else {
            req
        };
        let r = req.send().await.unwrap();
        assert_eq!(r.status(), 421, "{method} {path}");
        let text = r.text().await.unwrap();
        assert!(text.contains("https_required") && !text.contains("session"), "{text}");
    }
    // The same requests over https are what they always were.
    let r = c.get(format!("https://{}/api/v1/instances", srv.addr)).header("Cookie", &s.cookie).send().await.unwrap();
    assert_eq!(r.status(), 200);
}

/// A browser navigation sends this `Accept`.
const NAVIGATION: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";

/// What a page a browser opens over plain http answers: the status and `Location`.
async fn plain(srv: &Server, method: &str, path: &str) -> (u16, Option<String>) {
    plain_accepting(srv, method, path, NAVIGATION).await
}

async fn plain_accepting(srv: &Server, method: &str, path: &str, accept: &str) -> (u16, Option<String>) {
    let c = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let url = format!("http://{}{path}", srv.addr);
    let r = c.request(method.parse().unwrap(), url).header("Accept", accept).send().await.unwrap();
    let location = r.headers().get("location").map(|v| v.to_str().unwrap().to_owned());
    if location.is_some() {
        assert_eq!(r.headers()["cache-control"], "no-store", "{path}");
    }
    (r.status().as_u16(), location)
}

#[tokio::test]
async fn a_browser_on_plain_http_is_sent_to_the_same_page_over_https() {
    let s = setup().await;
    let srv = serve(&s.app, private(), true).await;
    for path in ["/", "/findings?status=violation", "/apiary"] {
        let to = format!("https://{}{path}", srv.addr);
        assert_eq!(plain(&srv, "GET", path).await, (307, Some(to.clone())), "{path}");
        assert_eq!(plain(&srv, "HEAD", path).await, (307, Some(to)), "{path}");
    }
    // Only pages: the API, the proxy's other paths and other methods keep the 421.
    for (method, path) in [("GET", "/api"), ("GET", "/api/v1/instances"), ("GET", "/torznab"), ("POST", "/")] {
        assert_eq!(plain(&srv, method, path).await, (421, None), "{method} {path}");
    }
    // So does a client that is not a browser opening a page: the JSON error tells it why.
    for accept in ["*/*", "application/json"] {
        assert_eq!(plain_accepting(&srv, "GET", "/", accept).await, (421, None), "{accept}");
    }

    // A Host that is not a plain host[:port] is never echoed into a Location.
    let long = "h".repeat(300);
    for host in ["user@evil.example", "a b", long.as_str()] {
        let mut conn = tokio::net::TcpStream::connect(srv.addr).await.unwrap();
        conn.write_all(
            format!("GET / HTTP/1.1\r\nHost: {host}\r\nAccept: {NAVIGATION}\r\nConnection: close\r\n\r\n").as_bytes(),
        )
        .await
        .unwrap();
        let mut out = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), conn.read_to_end(&mut out)).await.unwrap().unwrap();
        let out = String::from_utf8_lossy(&out);
        assert!(out.starts_with("HTTP/1.1 421") && !out.to_lowercase().contains("location:"), "{host}: {out}");
    }

    // PREDATARR_PUBLIC_ORIGIN, when set, is where the browser goes; the base path stays.
    let env = [("PREDATARR_PUBLIC_ORIGIN", "https://arr.example.com"), ("PREDATARR_BASE_PATH", "/predatarr")];
    let srv = serve(&common::app_with_user(&env).await, private(), true).await;
    let to = Some("https://arr.example.com/predatarr/findings".to_owned());
    assert_eq!(plain(&srv, "GET", "/predatarr/findings").await, (307, to));
    for path in ["/", "/predatarrx", "/predatarr/api/v1/instances"] {
        assert_eq!(plain(&srv, "GET", path).await.1, None, "{path}");
    }
}

#[tokio::test]
async fn a_browser_behind_a_proxy_on_plain_http_is_told_what_to_set_not_looped() {
    let s = setup().await;
    let srv = serve(&s.app, private(), true).await;
    // A TLS-terminating proxy forwarding in clear: an https Location would come straight back.
    let c = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    for (name, value) in [
        ("X-Forwarded-Proto", "https"),
        ("X-Forwarded-For", "192.0.2.1"),
        ("X-Forwarded-Host", "arr.example.com"),
        ("X-Real-IP", "192.0.2.1"),
        ("Forwarded", "for=192.0.2.1;proto=https"),
        ("Via", "1.1 caddy"),
    ] {
        let r = c
            .get(format!("http://{}/findings", srv.addr))
            .header("Accept", NAVIGATION)
            .header(name, value)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 421, "{name}");
        assert!(r.headers().get("location").is_none(), "{name}");
        let text = r.text().await.unwrap();
        assert!(text.contains("https_required") && text.contains("PREDATARR_TLS=off"), "{name}: {text}");
    }
    // A client that came directly is not told about proxies.
    let r = c.get(format!("http://{}/api/v1/instances", srv.addr)).send().await.unwrap();
    assert!(!r.text().await.unwrap().contains("PREDATARR_TLS"));

    // A peer in PREDATARR_TRUSTED_PROXIES is a proxy, with or without those headers.
    let srv =
        serve(&common::app_with_user(&[("PREDATARR_TRUSTED_PROXIES", "127.0.0.0/8")]).await, private(), true).await;
    assert_eq!(plain(&srv, "GET", "/").await, (421, None));
}

#[tokio::test]
async fn peers_outside_the_allowed_networks_get_no_plain_http() {
    let s = setup().await;
    // Loopback is not in the list; https still works.
    let srv = serve(&s.app, vec!["10.0.0.0/8".parse().unwrap()], true).await;
    let c = client();
    assert!(c.get(format!("http://{}/api/v1/health", srv.addr)).send().await.is_err(), "the connection is closed");
    assert_eq!(c.get(format!("https://{}/api/v1/health", srv.addr)).send().await.unwrap().status(), 200);
}

#[tokio::test]
async fn plain_http_can_be_switched_off() {
    let s = setup().await;
    let srv = serve(&s.app, private(), false).await;
    let c = client();
    assert!(c.get(format!("http://{}/api/v1/health", srv.addr)).send().await.is_err());
    assert_eq!(c.get(format!("https://{}/api/v1/health", srv.addr)).send().await.unwrap().status(), 200);
}

#[tokio::test]
async fn a_silent_connection_is_dropped_and_garbage_is_not_http() {
    let s = setup().await;
    let srv = serve(&s.app, private(), true).await;
    let mut silent = tokio::net::TcpStream::connect(srv.addr).await.unwrap();
    let mut buf = [0u8; 8];
    let n = tokio::time::timeout(Duration::from_secs(8), silent.read(&mut buf))
        .await
        .expect("closed within the sniff timeout")
        .unwrap_or(0);
    assert_eq!(n, 0, "nothing is ever sent to a client that sent nothing");

    let mut junk = tokio::net::TcpStream::connect(srv.addr).await.unwrap();
    junk.write_all(b"\x00\x01\x02 not http at all\r\n\r\n").await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), junk.read_to_end(&mut out)).await;
    assert!(!String::from_utf8_lossy(&out).contains("200 OK"));

    // The server is fine afterwards.
    assert_eq!(client().get(format!("http://{}/api/v1/health", srv.addr)).send().await.unwrap().status(), 200);
    let _ = Arc::strong_count(&s.app.state.plain_conns);
}

#[tokio::test]
async fn closed_connections_leave_no_trace() {
    let s = setup().await;
    let srv = serve(&s.app, private(), true).await;
    {
        let c = reqwest::Client::builder().pool_max_idle_per_host(0).build().unwrap();
        for _ in 0..5 {
            assert_eq!(c.get(format!("http://{}/api/v1/health", srv.addr)).send().await.unwrap().status(), 200);
        }
    }
    for _ in 0..40 {
        if s.app.state.plain_conns.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(s.app.state.plain_conns.is_empty(), "{} plain connections still registered", s.app.state.plain_conns.len());
}
