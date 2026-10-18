//! The discovery network layer (anime-discovery spec §8): body caps,
//! redirects never followed, ETag/304 and Retry-After handling.

use predatarr::arr::HttpClient;
use predatarr::discover::net::{self, SourceError};
use reqwest::{Method, StatusCode, Url};
use std::time::Duration;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn call(server: &MockServer, p: &str, etag: Option<&str>, cap: usize) -> Result<net::Response, SourceError> {
    let http = HttpClient::new(None).unwrap();
    let url = Url::parse(&format!("{}{p}", server.uri())).unwrap();
    net::send(&http, Method::GET, url, None, etag, cap, Duration::from_secs(5)).await
}

#[tokio::test]
async fn caps_redirects_etags_and_rate_limits() {
    let server = MockServer::start().await;
    Mock::given(path("/big"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![b'x'; 2048]))
        .mount(&server)
        .await;
    Mock::given(path("/moved"))
        .respond_with(ResponseTemplate::new(302).insert_header("Location", "http://169.254.169.254/"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/list"))
        .and(header("If-None-Match", "\"v1\""))
        .respond_with(ResponseTemplate::new(304))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(path("/list"))
        .respond_with(ResponseTemplate::new(200).insert_header("ETag", "\"v1\"").set_body_string("[]"))
        .mount(&server)
        .await;
    Mock::given(path("/slow-down"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "7"))
        .mount(&server)
        .await;

    assert!(matches!(call(&server, "/big", None, 1024).await, Err(SourceError::TooLarge(1024))));
    assert_eq!(call(&server, "/big", None, 4096).await.unwrap().body.len(), 2048);
    // A redirect is an error, never followed (the Location points at cloud metadata).
    assert!(matches!(call(&server, "/moved", None, 1024).await, Err(SourceError::Status(302))));
    let first = call(&server, "/list", None, 1024).await.unwrap();
    assert_eq!((first.status, first.etag.as_deref()), (StatusCode::OK, Some("\"v1\"")));
    let again = call(&server, "/list", Some("\"v1\""), 1024).await.unwrap();
    assert_eq!(again.status, StatusCode::NOT_MODIFIED);
    assert!(matches!(call(&server, "/slow-down", None, 1024).await, Err(SourceError::RateLimited(Some(7)))));
}
