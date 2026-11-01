//! SPEC §7.6 client behaviour against a mock *arr.

use predatarr::arr::models::SystemStatus;
use predatarr::arr::{ArrClient, ArrError, ArrKind, HttpClient, validate_base_url};
use predatarr::secrets::SecretString;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "0123456789abcdef0123456789abcdef";

fn client(server: &MockServer) -> ArrClient {
    let base = validate_base_url(&server.uri(), true).unwrap();
    ArrClient::new(&HttpClient::new(None).unwrap(), ArrKind::Radarr, base, SecretString::from(KEY))
}

#[tokio::test]
async fn sends_the_key_only_as_a_header() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v3/system/status"))
        .and(header("x-api-key", KEY))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"version": "5.14.0"})))
        .expect(1)
        .mount(&server)
        .await;
    let status: SystemStatus = client(&server).get("/api/v3/system/status", &[]).await.unwrap();
    assert_eq!(status.major(), Some(5));
    for req in server.received_requests().await.unwrap() {
        assert!(!req.url.as_str().contains(KEY), "key leaked into the URL");
        assert!(req.url.query().is_none());
    }
}

#[tokio::test]
async fn base_path_and_query_are_kept() {
    let server = MockServer::start().await;
    Mock::given(path("/radarr/api/v3/extrafile"))
        .and(query_param("movieId", "7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([])))
        .expect(1)
        .mount(&server)
        .await;
    let base = validate_base_url(&format!("{}/radarr/", server.uri()), true).unwrap();
    let c = ArrClient::new(&HttpClient::new(None).unwrap(), ArrKind::Radarr, base, SecretString::from(KEY));
    let v: Vec<serde_json::Value> = c.get("/api/v3/extrafile", &[("movieId", "7".into())]).await.unwrap();
    assert!(v.is_empty());
}

#[tokio::test]
async fn redirects_are_not_followed() {
    let server = MockServer::start().await;
    Mock::given(path("/api/v3/system/status"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "http://169.254.169.254/latest"))
        .mount(&server)
        .await;
    let err = client(&server).get::<SystemStatus>("/api/v3/system/status", &[]).await.unwrap_err();
    assert!(matches!(err, ArrError::Redirect), "{err:?}");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn auth_failures_are_reported_not_retried() {
    let server = MockServer::start().await;
    Mock::given(path("/api/v3/movie")).respond_with(ResponseTemplate::new(401)).expect(1).mount(&server).await;
    let err = client(&server).get::<Vec<serde_json::Value>>("/api/v3/movie", &[]).await.unwrap_err();
    assert!(matches!(err, ArrError::Auth(401)));
    assert_eq!(err.code(), "instance_auth_failed");
}

#[tokio::test]
async fn gets_retry_on_503_then_succeed() {
    let server = MockServer::start().await;
    Mock::given(path("/api/v3/tag")).respond_with(ResponseTemplate::new(503)).up_to_n_times(2).mount(&server).await;
    Mock::given(path("/api/v3/tag"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([{"id": 1, "label": "de"}])))
        .mount(&server)
        .await;
    let tags: Vec<serde_json::Value> = client(&server).get("/api/v3/tag", &[]).await.unwrap();
    assert_eq!(tags.len(), 1);
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

#[tokio::test]
async fn gets_give_up_after_three_retries() {
    let server = MockServer::start().await;
    Mock::given(path("/api/v3/tag")).respond_with(ResponseTemplate::new(504)).mount(&server).await;
    let err = client(&server).get::<Vec<serde_json::Value>>("/api/v3/tag", &[]).await.unwrap_err();
    assert!(matches!(err, ArrError::Status(504)));
    assert_eq!(server.received_requests().await.unwrap().len(), 4);
}

#[tokio::test]
async fn posts_are_never_retried() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v3/command"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let err = client(&server)
        .post::<serde_json::Value, _>("/api/v3/command", &serde_json::json!({"name": "MoviesSearch", "movieIds": [1]}))
        .await
        .unwrap_err();
    assert!(matches!(err, ArrError::Status(503)));
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn bodies_over_the_cap_fail() {
    let server = MockServer::start().await;
    let big = format!("[\"{}\"]", "x".repeat(5 * 1024 * 1024));
    Mock::given(path("/api/v3/tag"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(big, "application/json"))
        .mount(&server)
        .await;
    let err = client(&server).get::<Vec<String>>("/api/v3/tag", &[]).await.unwrap_err();
    assert!(matches!(err, ArrError::TooLarge(_)), "{err:?}");
}

#[tokio::test]
async fn garbage_is_an_invalid_response() {
    let server = MockServer::start().await;
    Mock::given(path("/api/v3/system/status"))
        .respond_with(ResponseTemplate::new(200).set_body_raw("<html>login</html>", "text/html"))
        .mount(&server)
        .await;
    let err = client(&server).get::<SystemStatus>("/api/v3/system/status", &[]).await.unwrap_err();
    assert_eq!(err.code(), "instance_invalid_response");
}

#[tokio::test]
async fn unreachable_hosts_fail_cleanly() {
    let base = validate_base_url("http://127.0.0.1:1", true).unwrap();
    let c = ArrClient::new(&HttpClient::new(None).unwrap(), ArrKind::Sonarr, base, SecretString::from(KEY));
    let err = c.get::<SystemStatus>("/api/v3/system/status", &[]).await.unwrap_err();
    assert_eq!(err.code(), "instance_unreachable");
    assert!(!err.to_string().contains(KEY));
}

#[test]
fn extra_ca_must_be_pem() {
    assert!(HttpClient::new(Some(b"not a pem")).is_err());
}

/// https is verified against the bundled roots plus the extra CA, and nothing else.
#[tokio::test]
async fn https_trusts_the_extra_ca_and_refuses_an_unknown_issuer() {
    predatarr::tls::install_provider();
    let (cert, key) = predatarr::tls::generate(&["127.0.0.1".into()]).unwrap();
    let tls = predatarr::tls::from_pem(cert.as_bytes(), key.as_bytes()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = axum::Router::new().route(
        "/api/v3/system/status",
        axum::routing::get(|| async { axum::Json(serde_json::json!({"version": "5.14.0"})) }),
    );
    let acceptor = predatarr::listener::SniffAcceptor::new(tls, None);
    let limits = predatarr::listener::Limits::new(std::time::Duration::ZERO);
    let serve = predatarr::listener::serve(listener, Some(acceptor), app, limits, std::future::pending());
    tokio::spawn(serve);
    let base = validate_base_url(&format!("https://127.0.0.1:{port}"), false).unwrap();

    let untrusted =
        ArrClient::new(&HttpClient::new(None).unwrap(), ArrKind::Radarr, base.clone(), SecretString::from(KEY));
    let err = untrusted.get::<SystemStatus>("/api/v3/system/status", &[]).await.unwrap_err();
    assert_eq!(err.code(), "instance_unreachable");

    let http = HttpClient::new(Some(cert.as_bytes())).unwrap();
    let trusted = ArrClient::new(&http, ArrKind::Radarr, base, SecretString::from(KEY));
    let status: SystemStatus = trusted.get("/api/v3/system/status", &[]).await.unwrap();
    assert_eq!(status.major(), Some(5));
}
