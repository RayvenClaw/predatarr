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
        let mut server = axum_server::from_tcp(std_listener).unwrap().acceptor(acceptor);
        predatarr::listener::harden(server.http_builder(), HEADER_READ);
        server.serve(service).await.unwrap();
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
/// The header-read timeout the test servers run with.
const HEADER_READ: Duration = Duration::from_secs(1);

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

/// A plain-http navigation to `path` with this `Host` (and `Cookie`), as written on the wire.
async fn navigate_raw(srv: &Server, path: &str, host: &str, cookie: Option<&str>) -> String {
    let cookie = cookie.map(|c| format!("Cookie: {c}\r\n")).unwrap_or_default();
    let mut conn = tokio::net::TcpStream::connect(srv.addr).await.unwrap();
    let head =
        format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nAccept: {NAVIGATION}\r\n{cookie}Connection: close\r\n\r\n");
    conn.write_all(head.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), conn.read_to_end(&mut out)).await.unwrap().unwrap();
    String::from_utf8_lossy(&out).into_owned()
}

/// The `name=value` of the hop marker a raw response sets, checked for its attributes.
fn hop_marker(response: &str) -> String {
    let line = response
        .split("\r\n")
        .find_map(|l| l.strip_prefix("set-cookie: predatarr_https_hop="))
        .unwrap_or_else(|| panic!("no marker: {response}"));
    let (tag, attrs) = line.split_once(';').unwrap();
    assert_eq!(attrs, " HttpOnly; SameSite=Lax; Path=/; Max-Age=10", "{response}");
    assert!(tag.len() == 16 && tag.bytes().all(|b| b.is_ascii_hexdigit()), "{response}");
    format!("predatarr_https_hop={tag}")
}

#[tokio::test]
async fn a_proxy_that_adds_no_headers_gets_one_redirect_not_a_loop() {
    // nginx's plain `proxy_pass http://predatarr:9797`: no Forwarded/X-Forwarded-*/Via, and the
    // upstream's own name as Host. Only the public origin tells where the browser should go.
    let env = [("PREDATARR_PUBLIC_ORIGIN", "https://arr.example.com")];
    let srv = serve(&common::app_with_user(&env).await, private(), true).await;
    let first = navigate_raw(&srv, "/findings", "predatarr:9797", None).await;
    assert!(first.starts_with("HTTP/1.1 307"), "{first}");
    assert!(first.to_lowercase().contains("location: https://arr.example.com/findings\r\n"), "{first}");
    let marker = hop_marker(&first);
    assert!(!marker.contains("arr.example.com") && !marker.contains("findings"), "{marker}");
    // The browser follows it to the proxy, which forwards it here in clear again, marker and all:
    // the answer is the error that says what to set, not another redirect.
    let back = navigate_raw(&srv, "/findings", "predatarr:9797", Some(&format!("other=x; {marker}"))).await;
    assert!(back.starts_with("HTTP/1.1 421") && !back.to_lowercase().contains("location:"), "{back}");
    assert!(back.contains("https_required") && back.contains("PREDATARR_TLS=off"), "{back}");

    // The marker of a redirect to another page is no loop: the https leg went somewhere and the
    // user opened something else since (a certificate warning backed out of, a public origin that
    // is not the host they typed). Neither is a marker predatarr never set.
    for (path, cookie) in
        [("/", marker.clone()), ("/findings?x=1", marker.clone()), ("/findings", "predatarr_https_hop=1".into())]
    {
        let again = navigate_raw(&srv, path, "predatarr:9797", Some(&cookie)).await;
        assert!(again.starts_with("HTTP/1.1 307"), "{path} {cookie}: {again}");
        assert!(again.contains(&format!("location: https://arr.example.com{path}\r\n")), "{path}: {again}");
    }

    // Without a proxy the redirect lands on https, which drops the marker: the next plain-http
    // visit is redirected again.
    let r = client()
        .get(format!("https://{}/findings", srv.addr))
        .header("Accept", NAVIGATION)
        .header("Cookie", &marker)
        .send()
        .await
        .unwrap();
    let cleared: Vec<&str> = r.headers().get_all("set-cookie").iter().map(|v| v.to_str().unwrap()).collect();
    assert!(cleared.iter().any(|c| c.starts_with("predatarr_https_hop=;") && c.ends_with("Max-Age=0")), "{cleared:?}");
    let plain = client().get(format!("https://{}/api/v1/health", srv.addr)).send().await.unwrap();
    assert!(plain.headers().get("set-cookie").is_none(), "nothing to drop without the marker");
}

#[tokio::test]
async fn a_hop_marker_for_another_host_is_no_loop() {
    // No public origin: the redirect goes to the Host the browser typed, so a marker of the
    // redirect to one name says nothing about a visit under another.
    let s = setup().await;
    let srv = serve(&s.app, private(), true).await;
    let marker = hop_marker(&navigate_raw(&srv, "/findings", "nas.lan:9797", None).await);
    let other = navigate_raw(&srv, "/findings", "192.168.1.5:9797", Some(&marker)).await;
    assert!(other.starts_with("HTTP/1.1 307"), "{other}");
    assert!(other.contains("location: https://192.168.1.5:9797/findings\r\n"), "{other}");
    let same = navigate_raw(&srv, "/findings", "nas.lan:9797", Some(&marker)).await;
    assert!(same.starts_with("HTTP/1.1 421"), "{same}");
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

#[tokio::test]
async fn the_arr_webhook_may_call_in_clear_and_nothing_else_under_hooks() {
    // docs/specs/arr-webhook.md §4: `POST /hooks/<id>` reaches its handler (here: 401, no
    // credentials) like `/torznab`; any other method or path shape still gets 421.
    let s = setup().await;
    let srv = serve(&s.app, private(), true).await;
    let c = client();
    let url = |p: &str| format!("http://{}{p}", srv.addr);
    let r = c.post(url("/hooks/1")).json(&serde_json::json!({ "eventType": "Test" })).send().await.unwrap();
    assert_eq!(r.status(), 401);
    assert!(r.text().await.unwrap().contains("unauthorized"));
    let big = vec![b' '; 2 * 1024 * 1024];
    let r = c.post(url("/hooks/1")).header("Content-Type", "application/json").body(big).send().await.unwrap();
    assert_eq!(r.status(), 413, "the body cap holds in clear too");
    for (method, path) in [("GET", "/hooks/1"), ("POST", "/hooks/x"), ("POST", "/hooks/1/x"), ("PUT", "/hooks/1")] {
        let r = c.request(method.parse().unwrap(), url(path)).send().await.unwrap();
        assert_eq!(r.status(), 421, "{method} {path}");
    }
}

#[tokio::test]
async fn a_client_that_drips_its_request_head_is_cut_off() {
    let s = setup().await;
    let srv = serve(&s.app, private(), true).await;
    let mut conn = tokio::net::TcpStream::connect(srv.addr).await.unwrap();
    conn.write_all(b"GET /api/v1/health HTTP/1.1\r\nHost: localhost\r\n").await.unwrap();
    let started = std::time::Instant::now();
    let mut buf = [0u8; 256];
    // One header byte every 200 ms: never a complete head.
    let closed = loop {
        if started.elapsed() > Duration::from_secs(8) {
            break false;
        }
        if conn.write_all(b"X").await.is_err() {
            break true;
        }
        match tokio::time::timeout(Duration::from_millis(200), conn.read(&mut buf)).await {
            Ok(Ok(0)) | Ok(Err(_)) => break true,
            // hyper may answer 408 before closing; the close follows.
            Ok(Ok(_)) => continue,
            Err(_) => continue,
        }
    };
    assert!(closed, "the connection is still open after {:?}", started.elapsed());
    assert!(started.elapsed() < HEADER_READ * 4, "closed after {:?}", started.elapsed());

    // A client that sends its request whole is unaffected.
    let r = client().get(format!("http://{}/api/v1/health", srv.addr)).send().await.unwrap();
    assert_eq!(r.status(), 200);
}
