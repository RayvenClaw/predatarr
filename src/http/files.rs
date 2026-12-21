//! Serving the built GUI from a directory (SPEC §13: `/web`).
//!
//! What `tower-http`'s `ServeDir` did for predatarr, and no more: GET and HEAD, the request path
//! mapped onto the directory with traversal refused, the `.br` or `.gz` copy the image build wrote
//! next to a file when the client accepts it, a validator for revalidation. No ranges, no directory
//! listings, no index files: the files are a JavaScript bundle, styles, fonts and icons.

use std::path::{Component, Path, PathBuf};

use axum::body::Body;
use axum::http::header::{ALLOW, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, ETAG, IF_NONE_MATCH};
use axum::http::{HeaderMap, HeaderValue, Method, Response, StatusCode};

use super::layers::accept_quality;

/// The largest file served. The build writes bundles of a few hundred kilobytes; anything near this
/// is not part of it.
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// A directory to serve. `root` is canonical, so a symbolic link leading out of it can be told.
#[derive(Clone)]
pub struct Files {
    root: PathBuf,
}

/// What a request for a path came to.
pub enum Outcome {
    /// A file, or 304 for a validator that still holds.
    Found(Response<Body>),
    /// No such file here (a missing one, a directory, a refused path): the caller decides what that means.
    Missing,
    /// Neither GET nor HEAD.
    BadMethod(Response<Body>),
}

impl Files {
    /// A directory that does not exist serves nothing.
    pub fn new(root: &Path) -> Self {
        Self { root: root.canonicalize().unwrap_or_else(|_| root.to_path_buf()) }
    }

    pub async fn serve(&self, method: &Method, path: &str, headers: &HeaderMap) -> Outcome {
        if method != Method::GET && method != Method::HEAD {
            let mut resp = Response::new(Body::empty());
            *resp.status_mut() = StatusCode::METHOD_NOT_ALLOWED;
            resp.headers_mut().insert(ALLOW, HeaderValue::from_static("GET, HEAD"));
            return Outcome::BadMethod(resp);
        }
        let Some(relative) = relative_path(path) else { return Outcome::Missing };
        let wanted = self.root.join(&relative);

        // The compressed copies first, when the client takes them: brotli unless gzip is weighted higher.
        let (br, gz) = (accept_quality(headers, "br"), accept_quality(headers, "gzip"));
        let mut tries: Vec<(Option<&str>, PathBuf)> = Vec::with_capacity(3);
        if br > 0.0 && br >= gz {
            tries.push((Some("br"), with_suffix(&wanted, ".br")));
        }
        if gz > 0.0 {
            tries.push((Some("gzip"), with_suffix(&wanted, ".gz")));
        }
        if br > 0.0 && br < gz {
            tries.push((Some("br"), with_suffix(&wanted, ".br")));
        }
        tries.push((None, wanted.clone()));

        for (coding, file) in tries {
            let Some((size, tag)) = self.stat(&file).await else { continue };
            let mut resp = Response::new(Body::empty());
            let h = resp.headers_mut();
            if let Ok(v) = HeaderValue::from_str(&tag) {
                h.insert(ETAG, v);
            }
            if holds(headers, &tag) {
                *resp.status_mut() = StatusCode::NOT_MODIFIED;
                return Outcome::Found(resp);
            }
            let h = resp.headers_mut();
            h.insert(CONTENT_TYPE, HeaderValue::from_static(content_type(&wanted)));
            if let Some(coding) = coding {
                h.insert(CONTENT_ENCODING, HeaderValue::from_static(coding));
            }
            h.insert(CONTENT_LENGTH, HeaderValue::from(size));
            if method == Method::GET {
                match tokio::fs::read(&file).await {
                    Ok(bytes) => *resp.body_mut() = Body::from(bytes),
                    Err(_) => continue,
                }
            }
            return Outcome::Found(resp);
        }
        Outcome::Missing
    }

    /// Size and validator of a regular file inside the root, or `None`.
    async fn stat(&self, file: &Path) -> Option<(u64, String)> {
        let real = tokio::fs::canonicalize(file).await.ok()?;
        if !real.starts_with(&self.root) {
            return None;
        }
        let meta = tokio::fs::metadata(&real).await.ok()?;
        if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
            return None;
        }
        let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
        Some((meta.len(), format!("\"{:x}-{:x}-{:x}\"", meta.len(), modified.as_secs(), modified.subsec_nanos())))
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Whether `If-None-Match` names the validator (weak comparison, as for GET).
fn holds(headers: &HeaderMap, tag: &str) -> bool {
    headers
        .get_all(IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|list| list.split(',').map(str::trim).any(|t| t == "*" || t.strip_prefix("W/").unwrap_or(t) == tag))
}

/// The request path as a path below the root, or `None` for the root itself and for anything that
/// could leave it: `..`, NUL, a backslash, bytes that are not UTF-8 once decoded.
pub fn relative_path(request_path: &str) -> Option<PathBuf> {
    let decoded = percent_decode(request_path)?;
    if decoded.contains(['\0', '\\']) {
        return None;
    }
    let mut out = PathBuf::new();
    for segment in decoded.split('/') {
        match segment {
            "" | "." => {}
            ".." => return None,
            s => out.push(s),
        }
    }
    // `push` of a segment that is itself absolute or has a prefix cannot happen after the split on
    // `/` on Unix, but the check is what the guarantee rests on.
    if out.as_os_str().is_empty() || out.components().any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    Some(out)
}

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(pair) = bytes.get(i + 1..i + 3)
            && let (Some(hi), Some(lo)) = (hex_digit(pair[0]), hex_digit(pair[1]))
        {
            out.push(hi << 4 | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// The media type of the files the GUI build produces, by extension; anything else is opaque bytes.
fn content_type(path: &Path) -> &'static str {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html",
        "js" | "mjs" => "text/javascript",
        "css" => "text/css",
        "json" | "map" => "application/json",
        "webmanifest" => "application/manifest+json",
        "txt" => "text/plain",
        "xml" => "application/xml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> crate::testutil::TempDir {
        let d = crate::testutil::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("site/assets")).unwrap();
        std::fs::write(d.path().join("secret.txt"), "outside").unwrap();
        std::fs::write(d.path().join("site/index.html"), "<html>").unwrap();
        std::fs::write(d.path().join("site/assets/app.js"), "console.log(1)").unwrap();
        std::fs::write(d.path().join("site/assets/app.js.gz"), "gzip bytes").unwrap();
        std::fs::write(d.path().join("site/assets/app.js.br"), "brotli bytes").unwrap();
        std::os::unix::fs::symlink("../secret.txt", d.path().join("site/leak.txt")).unwrap();
        std::os::unix::fs::symlink("assets", d.path().join("site/alias")).unwrap();
        d
    }

    fn found(o: Outcome) -> Response<Body> {
        match o {
            Outcome::Found(r) => r,
            Outcome::Missing => panic!("missing"),
            Outcome::BadMethod(_) => panic!("method"),
        }
    }

    async fn body(r: Response<Body>) -> Vec<u8> {
        axum::body::to_bytes(r.into_body(), usize::MAX).await.unwrap().to_vec()
    }

    #[test]
    fn paths_map_below_the_root_and_nothing_else() {
        assert_eq!(relative_path("/assets/app.js"), Some("assets/app.js".into()));
        assert_eq!(relative_path("//assets///app.js"), Some("assets/app.js".into()));
        assert_eq!(relative_path("/./assets/./app.js"), Some("assets/app.js".into()));
        assert_eq!(relative_path("/a%20b.js"), Some("a b.js".into()));
        assert_eq!(relative_path("/100%"), Some("100%".into()), "a lone percent sign is a character");
        for refused in [
            "/",
            "",
            "/..",
            "/../secret.txt",
            "/assets/../../secret.txt",
            "/%2e%2e/secret.txt",
            "/%2E%2E/secret.txt",
            "/assets/%2e%2e/%2e%2e/secret.txt",
            "/..%2fsecret.txt",
            "/%2e%2e%2fsecret.txt",
            "/assets/..\\secret.txt",
            "/assets%5c..%5csecret.txt",
            "/app.js%00.png",
            "/%00",
            "/%ff",
            "/%c0%ae%c0%ae/secret.txt",
        ] {
            assert_eq!(relative_path(refused), None, "{refused:?}");
        }
    }

    #[tokio::test]
    async fn files_come_with_type_length_and_validator() {
        let d = dir();
        let files = Files::new(&d.path().join("site"));
        let r = found(files.serve(&Method::GET, "/assets/app.js", &HeaderMap::new()).await);
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.headers()[CONTENT_TYPE], "text/javascript");
        assert_eq!(r.headers()[CONTENT_LENGTH], "14");
        assert!(!r.headers().contains_key(CONTENT_ENCODING));
        let tag = r.headers()[ETAG].to_str().unwrap().to_owned();
        assert_eq!(body(r).await, b"console.log(1)");

        // HEAD: the same headers, no body.
        let h = found(files.serve(&Method::HEAD, "/assets/app.js", &HeaderMap::new()).await);
        assert_eq!(
            (h.headers()[CONTENT_LENGTH].to_str().unwrap(), h.headers()[ETAG].to_str().unwrap()),
            ("14", tag.as_str())
        );
        assert!(body(h).await.is_empty());

        // A validator that still holds: 304, and no body; one that does not: the file again.
        let mut same = HeaderMap::new();
        same.insert(IF_NONE_MATCH, HeaderValue::from_str(&tag).unwrap());
        let r = found(files.serve(&Method::GET, "/assets/app.js", &same).await);
        assert_eq!(r.status(), StatusCode::NOT_MODIFIED);
        assert!(body(r).await.is_empty());
        let mut weak = HeaderMap::new();
        weak.insert(IF_NONE_MATCH, HeaderValue::from_str(&format!("\"x\", W/{tag}")).unwrap());
        assert_eq!(found(files.serve(&Method::GET, "/assets/app.js", &weak).await).status(), StatusCode::NOT_MODIFIED);
        let mut other = HeaderMap::new();
        other.insert(IF_NONE_MATCH, HeaderValue::from_static("\"stale\""));
        assert_eq!(found(files.serve(&Method::GET, "/assets/app.js", &other).await).status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn the_precompressed_copy_goes_out_when_the_client_takes_it() {
        let d = dir();
        let files = Files::new(&d.path().join("site"));
        let with = |v: &'static str| {
            let mut h = HeaderMap::new();
            h.insert("accept-encoding", HeaderValue::from_static(v));
            h
        };
        for (accept, coding, want) in [
            ("gzip, deflate, br", Some("br"), "brotli bytes"),
            ("gzip", Some("gzip"), "gzip bytes"),
            ("br;q=0.5, gzip", Some("gzip"), "gzip bytes"),
            ("br;q=0, gzip", Some("gzip"), "gzip bytes"),
            ("identity", None, "console.log(1)"),
            ("*", Some("br"), "brotli bytes"),
            ("", None, "console.log(1)"),
        ] {
            let r = found(files.serve(&Method::GET, "/assets/app.js", &with(accept)).await);
            assert_eq!(r.headers().get(CONTENT_ENCODING).map(|v| v.to_str().unwrap()), coding, "{accept:?}");
            assert_eq!(r.headers()[CONTENT_TYPE], "text/javascript", "the type of the file, not of its copy");
            assert_eq!(body(r).await, want.as_bytes(), "{accept:?}");
        }
        // A copy of a file that has none is the file.
        let r = found(files.serve(&Method::GET, "/index.html", &with("br, gzip")).await);
        assert!(!r.headers().contains_key(CONTENT_ENCODING));
        assert_eq!(body(r).await, b"<html>");
    }

    #[tokio::test]
    async fn what_is_not_a_file_below_the_root_is_missing() {
        let d = dir();
        let files = Files::new(&d.path().join("site"));
        let none = HeaderMap::new();
        for path in [
            "/",
            "/assets",
            "/assets/",
            "/nope.js",
            "/assets/nope.js",
            "/../secret.txt",
            "/%2e%2e/secret.txt",
            // A link that leaves the directory is not followed, a link that stays is.
            "/leak.txt",
        ] {
            assert!(matches!(files.serve(&Method::GET, path, &none).await, Outcome::Missing), "{path}");
        }
        assert_eq!(found(files.serve(&Method::GET, "/alias/app.js", &none).await).status(), StatusCode::OK);
        let post = files.serve(&Method::POST, "/assets/app.js", &none).await;
        let Outcome::BadMethod(r) = post else { panic!("a POST is refused") };
        assert_eq!((r.status(), r.headers()[ALLOW].to_str().unwrap()), (StatusCode::METHOD_NOT_ALLOWED, "GET, HEAD"));
    }

    #[test]
    fn types_follow_the_extension() {
        for (name, kind) in [
            ("a.js", "text/javascript"),
            ("A.CSS", "text/css"),
            ("m.webmanifest", "application/manifest+json"),
            ("i.svg", "image/svg+xml"),
            ("f.woff2", "font/woff2"),
            ("noext", "application/octet-stream"),
        ] {
            assert_eq!(content_type(Path::new(name)), kind, "{name}");
        }
    }

    /// The crate this replaces, as the oracle: same status and bytes over a corpus of paths.
    mod against_serve_dir {
        use axum::http::Request;
        use tower::ServiceExt;
        use tower_http::services::ServeDir;

        use super::*;

        #[tokio::test]
        async fn status_and_bytes_match_tower_http_for_a_corpus_of_paths() {
            let d = dir();
            let root = d.path().join("site");
            let files = Files::new(&root);
            let theirs =
                ServeDir::new(&root).append_index_html_on_directories(false).precompressed_br().precompressed_gzip();
            let paths = [
                "/index.html",
                "/assets/app.js",
                "/assets/app.js.gz",
                "/assets",
                "/",
                "/nope",
                "/../secret.txt",
                "/%2e%2e/secret.txt",
                "/assets/%2e%2e/%2e%2e/secret.txt",
                "/..%2fsecret.txt",
                "/assets/..%5csecret.txt",
                "/a%00b",
                "/%ff",
                "/alias/app.js",
                "//assets//app.js",
            ];
            for encoding in ["", "gzip", "br, gzip", "identity"] {
                for path in paths {
                    let mut req = Request::get(path).body(Body::empty()).unwrap();
                    if !encoding.is_empty() {
                        req.headers_mut().insert("accept-encoding", HeaderValue::from_static(encoding));
                    }
                    let want = theirs.clone().oneshot(req).await.unwrap();
                    let want_ok = want.status() == StatusCode::OK;
                    let want_encoding = want.headers().get(CONTENT_ENCODING).cloned();
                    let want_body = if want_ok { body(want.map(Body::new)).await } else { Vec::new() };

                    let mut headers = HeaderMap::new();
                    if !encoding.is_empty() {
                        headers.insert("accept-encoding", HeaderValue::from_static(encoding));
                    }
                    match files.serve(&Method::GET, path, &headers).await {
                        Outcome::Found(r) => {
                            assert!(want_ok, "{path} [{encoding}]: served what ServeDir refuses");
                            assert_eq!(
                                r.headers().get(CONTENT_ENCODING).cloned(),
                                want_encoding,
                                "{path} [{encoding}]"
                            );
                            assert_eq!(body(r).await, want_body, "{path} [{encoding}]");
                        }
                        Outcome::Missing => assert!(!want_ok, "{path} [{encoding}]: refuses what ServeDir serves"),
                        Outcome::BadMethod(_) => panic!("GET is allowed"),
                    }
                }
            }
        }
    }
}
