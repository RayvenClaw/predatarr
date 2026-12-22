//! What a viewer may call (SPEC §8.1.2). Deny by default: an endpoint not listed here answers 403, so
//! a new one is closed to viewers until someone adds it.
//!
//! A viewer watches what is in the NZB library: lists it, plays an entry, keeps their own place and moments in it,
//! and looks after their own sign-in. Nothing here changes the library, searches an indexer, hands out
//! a file or tells how the install is set up.

use axum::http::Method;

const READ: &[&str] = &[
    "/api/v1/auth/me",
    "/api/v1/auth/2fa",
    "/api/v1/auth/passkeys",
    "/api/v1/nzb-library",
    "/api/v1/nzb-library/folders",
    "/api/v1/nzb-library/{id}/poster",
    "/api/v1/nzb-library/folders/{id}/image",
    "/api/v1/positions/{key}",
    "/api/v1/moments",
    "/api/v1/moments/{id}",
    "/api/v1/stream/{id}/moments",
    "/api/v1/watch/continue",
    "/api/v1/watch/progress",
    "/api/v1/stream/{id}",
    "/api/v1/stream/{id}/master.m3u8",
    "/api/v1/stream/{id}/index.m3u8",
    "/api/v1/stream/{id}/init.mp4",
    "/api/v1/stream/{id}/seg/{file}",
    "/api/v1/stream/{id}/subs/{file}",
    "/api/v1/stream/{id}/pictures/{k}",
    "/api/v1/stream/{id}/preview/{file}",
    "/api/v1/stream/{id}/saved-subtitles",
    "/api/v1/stream/{id}/files",
    "/api/v1/stream/{id}/files/{n}/image",
    "/api/v1/stream/{id}/files/{n}/epub",
    "/api/v1/stream/{id}/files/{n}/epub/chapters/{c}",
    "/api/v1/stream/{id}/files/{n}/epub/resources/{r}",
];

const WRITE: &[(Method, &str)] = &[
    (Method::POST, "/api/v1/auth/logout"),
    (Method::POST, "/api/v1/auth/password"),
    (Method::POST, "/api/v1/auth/2fa/setup"),
    (Method::POST, "/api/v1/auth/2fa/enable"),
    (Method::POST, "/api/v1/auth/2fa/disable"),
    (Method::POST, "/api/v1/auth/2fa/recovery-codes"),
    (Method::POST, "/api/v1/auth/passkeys/register/options"),
    (Method::POST, "/api/v1/auth/passkeys/register"),
    (Method::PATCH, "/api/v1/auth/passkeys/{id}"),
    (Method::DELETE, "/api/v1/auth/passkeys/{id}"),
    (Method::POST, "/api/v1/nzb-library/{id}/stream"),
    (Method::PUT, "/api/v1/nzb-library/{id}/watched"),
    (Method::PUT, "/api/v1/positions/{key}"),
    (Method::PATCH, "/api/v1/moments/{id}"),
    (Method::DELETE, "/api/v1/moments/{id}"),
    (Method::POST, "/api/v1/stream/{id}/moments"),
    (Method::POST, "/api/v1/stream/{id}/browse"),
    (Method::POST, "/api/v1/stream/{id}/detach"),
    (Method::POST, "/api/v1/stream/{id}/password"),
    (Method::POST, "/api/v1/stream/{id}/cast"),
    (Method::POST, "/api/v1/stream/{id}/files/{n}/play"),
    (Method::DELETE, "/api/v1/stream/{id}"),
];

/// Whether a viewer may call the route `template` (the matched path without the base path).
pub fn may(method: &Method, template: &str) -> bool {
    if matches!(*method, Method::GET | Method::HEAD) {
        return READ.contains(&template);
    }
    WRITE.iter().any(|(m, path)| m == method && *path == template)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_route_exists() {
        let doc = serde_json::to_value(crate::http::openapi()).expect("the document serializes");
        let has = |method: &str, path: &str| !doc["paths"][path][method].is_null();
        for path in READ {
            assert!(has("get", path), "GET {path}");
        }
        for (m, path) in WRITE {
            assert!(has(&m.as_str().to_lowercase(), path), "{m} {path}");
        }
    }

    #[test]
    fn anything_else_is_closed() {
        for (m, path) in [
            (Method::GET, "/api/v1/items"),
            (Method::GET, "/api/v1/nzb-library/{id}/download"),
            (Method::GET, "/api/v1/stream/{id}/download"),
            (Method::DELETE, "/api/v1/nzb-library/{id}"),
            (Method::POST, "/api/v1/nzb-library"),
            (Method::GET, "/api/v1/something/new"),
            (Method::GET, ""),
        ] {
            assert!(!may(&m, path), "{m} {path}");
        }
        assert!(may(&Method::HEAD, "/api/v1/nzb-library"));
    }
}
