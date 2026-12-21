//! The small HTTP layers predatarr needs: fixed response headers and gzip for API answers.
//!
//! Built on axum and `flate2`, which are linked anyway; they replace what the `tower-http` crate
//! (and its `async-compression` and `mime_guess` dependencies) provided here.

use std::io::Write;

use axum::body::{Body, BodyDataStream, Bytes, HttpBody};
use axum::extract::{Request, State};
use axum::http::header::{
    ACCEPT_ENCODING, ACCEPT_RANGES, CACHE_CONTROL, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG,
    VARY,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, Response, StatusCode, response::Parts};
use axum::middleware::Next;
use flate2::Compression;
use flate2::write::GzEncoder;
use futures_util::StreamExt;
use tower::util::MapResponseLayer;

/// Sets `name` on every response that does not carry it already.
pub fn header_if_absent<B>(
    name: HeaderName,
    value: HeaderValue,
) -> MapResponseLayer<impl Fn(Response<B>) -> Response<B> + Clone> {
    MapResponseLayer::new(move |mut resp: Response<B>| {
        resp.headers_mut().entry(name.clone()).or_insert_with(|| value.clone());
        resp
    })
}

/// Sets `name` on every response, replacing what a handler wrote.
pub fn header_overriding<B>(
    name: HeaderName,
    value: HeaderValue,
) -> MapResponseLayer<impl Fn(Response<B>) -> Response<B> + Clone> {
    MapResponseLayer::new(move |mut resp: Response<B>| {
        resp.headers_mut().insert(name.clone(), value.clone());
        resp
    })
}

/// The quality the client gives `coding` in `Accept-Encoding`: 0.0 for "not accepted", 1.0 when the
/// header names it without a weight. `*` stands for every coding not named.
pub fn accept_quality(headers: &HeaderMap, coding: &str) -> f32 {
    let mut star = None;
    let mut named = None;
    for value in headers.get_all(ACCEPT_ENCODING) {
        let Ok(value) = value.to_str() else { continue };
        for item in value.split(',') {
            let mut parts = item.split(';');
            let name = parts.next().unwrap_or("").trim();
            let q = parts
                .find_map(|p| p.trim().strip_prefix("q=").or_else(|| p.trim().strip_prefix("Q=")))
                .map_or(Some(1.0), |q| q.trim().parse::<f32>().ok())
                .map(|q| q.clamp(0.0, 1.0));
            let Some(q) = q else { continue };
            if name.eq_ignore_ascii_case(coding) || (coding == "gzip" && name.eq_ignore_ascii_case("x-gzip")) {
                named = Some(q);
            } else if name == "*" {
                star = Some(q);
            }
        }
    }
    named.or(star).unwrap_or(0.0)
}

/// Which answers are worth compressing. The defaults leave out what is small, already compressed or
/// an event stream whose events must not wait in a compressor's buffer.
#[derive(Clone, Copy)]
pub struct Gzip {
    /// Answers known to be shorter than this many bytes go out as they are.
    pub min_size: u64,
    /// More content types (prefixes) to leave alone, beside images, `text/event-stream` and gRPC.
    pub skip_types: &'static [&'static str],
}

impl Gzip {
    #[cfg(test)]
    pub const DEFAULT: Gzip = Gzip { min_size: 32, skip_types: &[] };

    fn wants(&self, parts: &Parts, size: Option<u64>) -> bool {
        let h = &parts.headers;
        if matches!(parts.status, StatusCode::NO_CONTENT | StatusCode::RESET_CONTENT | StatusCode::NOT_MODIFIED)
            || parts.status == StatusCode::PARTIAL_CONTENT
            || h.contains_key(CONTENT_ENCODING)
            || h.contains_key(CONTENT_RANGE)
            || h.get(CACHE_CONTROL)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.to_ascii_lowercase().contains("no-transform"))
        {
            return false;
        }
        if size.is_some_and(|n| n < self.min_size) {
            return false;
        }
        let kind = h.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").trim().to_ascii_lowercase();
        let image = kind.starts_with("image/") && !kind.starts_with("image/svg+xml");
        !(image
            || kind.starts_with("text/event-stream")
            || kind.starts_with("application/grpc")
            || self.skip_types.iter().any(|t| kind.starts_with(t)))
    }
}

/// Gzips the answer for a client that takes it. The body is compressed as it is produced, with a
/// flush after each piece, so a slow producer's output is not held back.
pub async fn gzip(State(policy): State<Gzip>, req: Request, next: Next) -> Response<Body> {
    let accepts = accept_quality(req.headers(), "gzip") > 0.0;
    let head = req.method() == Method::HEAD;
    let resp = next.run(req).await;
    let (mut parts, body) = resp.into_parts();
    let size = body.size_hint().exact().or_else(|| {
        parts.headers.get(CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok())
    });
    if !policy.wants(&parts, size) {
        return Response::from_parts(parts, body);
    }
    // Whether it is compressed depends on the request's header, so caches must key on it.
    parts.headers.append(VARY, HeaderValue::from_static("accept-encoding"));
    if !accepts || head || size == Some(0) {
        return Response::from_parts(parts, body);
    }
    parts.headers.remove(CONTENT_LENGTH);
    parts.headers.remove(ACCEPT_RANGES);
    parts.headers.insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    // The bytes are not the stored representation any more: a strong validator would lie.
    if let Some(tag) = parts.headers.get(ETAG).and_then(|v| v.to_str().ok()).filter(|t| !t.starts_with("W/"))
        && let Ok(weak) = HeaderValue::from_str(&format!("W/{tag}"))
    {
        parts.headers.insert(ETAG, weak);
    }
    Response::from_parts(parts, Body::from_stream(gzip_stream(body.into_data_stream())))
}

type StreamError = Box<dyn std::error::Error + Send + Sync>;

fn gzip_stream(data: BodyDataStream) -> impl futures_util::Stream<Item = Result<Bytes, StreamError>> {
    futures_util::stream::unfold(Some((data, GzEncoder::new(Vec::new(), Compression::default()))), |state| async move {
        let (mut data, mut encoder) = state?;
        loop {
            match data.next().await {
                Some(Ok(chunk)) => {
                    if let Err(e) = encoder.write_all(&chunk).and_then(|()| encoder.flush()) {
                        return Some((Err(e.into()), None));
                    }
                    let out = std::mem::take(encoder.get_mut());
                    if !out.is_empty() {
                        return Some((Ok(Bytes::from(out)), Some((data, encoder))));
                    }
                }
                Some(Err(e)) => return Some((Err(e.into()), None)),
                None => {
                    return Some(match encoder.finish() {
                        Ok(out) => (Ok(Bytes::from(out)), None),
                        Err(e) => (Err(e.into()), None),
                    });
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use axum::Router;
    use axum::http::Request;
    use axum::http::header::CONTENT_TYPE;
    use axum::middleware::from_fn_with_state;
    use axum::routing::get;
    use tower::ServiceExt;

    use super::*;

    const POLICY: Gzip = Gzip { min_size: 1024, skip_types: &["application/octet-stream", "video/"] };

    fn big() -> String {
        "{\"key\":\"value\"}".repeat(400)
    }

    fn app(policy: Gzip) -> Router {
        let typed = |kind: &'static str, body: String| move || async move { ([(CONTENT_TYPE, kind)], body) };
        Router::new()
            .route("/json", get(typed("application/json", big())))
            .route("/small", get(typed("application/json", "{}".into())))
            .route("/image", get(typed("image/png", big())))
            .route("/svg", get(typed("image/svg+xml", big())))
            .route("/octet", get(typed("application/octet-stream", big())))
            .route("/video", get(typed("video/mp4", big())))
            .route("/sse", get(typed("text/event-stream", big())))
            .route(
                "/encoded",
                get(|| async { ([(CONTENT_TYPE, "application/json"), (CONTENT_ENCODING, "br")], big()) }),
            )
            .route("/range", get(|| async { (StatusCode::PARTIAL_CONTENT, [(CONTENT_RANGE, "bytes 0-9/10")], big()) }))
            .route("/etag", get(|| async { ([(ETAG, "\"abc\"")], big()) }))
            .route("/transform", get(|| async { ([(CACHE_CONTROL, "private, No-Transform")], big()) }))
            .route(
                "/stream",
                get(|| async {
                    let parts = futures_util::stream::iter(
                        ["alpha ", "beta ", "gamma"]
                            .map(|s| Ok::<_, std::convert::Infallible>(Bytes::from(s.repeat(300)))),
                    );
                    ([(CONTENT_TYPE, "text/plain")], Body::from_stream(parts))
                }),
            )
            .layer(from_fn_with_state(policy, gzip))
    }

    async fn call(app: &Router, path: &str, accept: Option<&str>, method: Method) -> Response<Body> {
        let mut req = Request::builder().method(method).uri(path);
        if let Some(a) = accept {
            req = req.header(ACCEPT_ENCODING, a);
        }
        app.clone().oneshot(req.body(Body::empty()).unwrap()).await.unwrap()
    }

    async fn unzip(resp: Response<Body>) -> Vec<u8> {
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(bytes.as_ref()).read_to_end(&mut out).unwrap();
        out
    }

    #[tokio::test]
    async fn a_big_answer_to_a_client_that_takes_gzip_is_compressed() {
        let app = app(POLICY);
        let resp = call(&app, "/json", Some("gzip, deflate, br"), Method::GET).await;
        assert_eq!(resp.headers()[CONTENT_ENCODING], "gzip");
        assert_eq!(resp.headers()[VARY], "accept-encoding");
        assert!(!resp.headers().contains_key(CONTENT_LENGTH));
        assert_eq!(unzip(resp).await, big().into_bytes());
    }

    #[tokio::test]
    async fn the_client_decides_by_its_header_and_its_weights() {
        let app = app(POLICY);
        for (accept, gzipped) in [
            (None, false),
            (Some(""), false),
            (Some("identity"), false),
            (Some("br"), false),
            (Some("gzip;q=0"), false),
            (Some("*;q=0"), false),
            (Some("gzip;q=junk"), false),
            (Some("GZIP"), true),
            (Some("x-gzip"), true),
            (Some("*"), true),
            (Some("br, gzip;q=0.1"), true),
            (Some("gzip;q=0, *"), false),
        ] {
            let resp = call(&app, "/json", accept, Method::GET).await;
            assert_eq!(resp.headers().contains_key(CONTENT_ENCODING), gzipped, "{accept:?}");
            assert_eq!(resp.headers()[VARY], "accept-encoding", "a cache must key on it either way: {accept:?}");
        }
    }

    #[tokio::test]
    async fn what_does_not_gain_is_left_alone() {
        let app = app(POLICY);
        for path in ["/small", "/image", "/octet", "/video", "/sse", "/encoded", "/range", "/transform"] {
            let resp = call(&app, path, Some("gzip"), Method::GET).await;
            let encoding = resp.headers().get(CONTENT_ENCODING).map(|v| v.to_str().unwrap().to_owned());
            assert_eq!(encoding.as_deref(), if path == "/encoded" { Some("br") } else { None }, "{path}");
            assert_eq!(
                axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap().len(),
                if path == "/small" { 2 } else { big().len() },
                "{path}"
            );
        }
        // Vector images are text: they do shrink.
        assert_eq!(call(&app, "/svg", Some("gzip"), Method::GET).await.headers()[CONTENT_ENCODING], "gzip");
        // HEAD names the encoding it would use only when a body would follow; here none does.
        let head = call(&app, "/json", Some("gzip"), Method::HEAD).await;
        assert!(!head.headers().contains_key(CONTENT_ENCODING));
    }

    #[tokio::test]
    async fn the_default_policy_leaves_out_only_the_tiny() {
        let app = app(Gzip::DEFAULT);
        assert!(!call(&app, "/small", Some("gzip"), Method::GET).await.headers().contains_key(CONTENT_ENCODING));
        assert_eq!(call(&app, "/octet", Some("gzip"), Method::GET).await.headers()[CONTENT_ENCODING], "gzip");
        assert!(!call(&app, "/image", Some("gzip"), Method::GET).await.headers().contains_key(CONTENT_ENCODING));
    }

    #[tokio::test]
    async fn a_strong_etag_turns_weak_when_the_bytes_change() {
        let app = app(POLICY);
        assert_eq!(call(&app, "/etag", Some("gzip"), Method::GET).await.headers()[ETAG], "W/\"abc\"");
        assert_eq!(call(&app, "/etag", None, Method::GET).await.headers()[ETAG], "\"abc\"");
    }

    #[tokio::test]
    async fn a_streamed_body_arrives_piece_by_piece_and_whole() {
        use http_body_util::BodyExt;

        let app = app(POLICY);
        let resp = call(&app, "/stream", Some("gzip"), Method::GET).await;
        assert_eq!(resp.headers()[CONTENT_ENCODING], "gzip");
        let mut body = resp.into_body();
        let (mut frames, mut all) = (0, Vec::new());
        while let Some(frame) = body.frame().await {
            if let Ok(data) = frame.unwrap().into_data() {
                frames += 1;
                all.extend_from_slice(&data);
            }
        }
        assert!(frames >= 3, "each piece is flushed on its own: {frames}");
        let mut text = Vec::new();
        flate2::read::GzDecoder::new(all.as_slice()).read_to_end(&mut text).unwrap();
        assert_eq!(text, ["alpha ", "beta ", "gamma"].map(|s| s.repeat(300)).concat().into_bytes());
    }

    #[tokio::test]
    async fn header_layers_set_or_replace() {
        let app = Router::new()
            .route("/a", get(|| async { ([(CACHE_CONTROL, "max-age=5")], "x") }))
            .route("/b", get(|| async { "x" }))
            .layer(header_if_absent(CACHE_CONTROL, HeaderValue::from_static("no-store")))
            .layer(header_overriding(HeaderName::from_static("x-fixed"), HeaderValue::from_static("1")));
        assert_eq!(call(&app, "/a", None, Method::GET).await.headers()[CACHE_CONTROL], "max-age=5");
        let b = call(&app, "/b", None, Method::GET).await;
        assert_eq!(
            (b.headers()[CACHE_CONTROL].to_str().unwrap(), b.headers()["x-fixed"].to_str().unwrap()),
            ("no-store", "1")
        );
    }
}
