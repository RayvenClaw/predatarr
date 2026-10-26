//! `POST /hooks/{instance}`: where the *arr's `Webhook (predatarr)` calls (docs/specs/arr-webhook.md
//! §4). Not part of the JSON API: its own credential (HTTP Basic with the instance's hook secret),
//! never a session or an API key. A call only wakes the instance's worker.

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::header::AUTHORIZATION;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;

use crate::http::auth::PeerIp;
use crate::http::{ApiError, AppState};
use crate::webhook::payload;

pub fn router() -> Router<AppState> {
    Router::new().route("/hooks/{instance}", post(receive))
}

/// A path that names a webhook: `/hooks/<digits>` (what `plain_guard` lets through in clear).
pub fn is_hook_path(rest: &str) -> bool {
    rest.strip_prefix("/hooks/")
        .is_some_and(|id| (1..=18).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()))
}

async fn receive(
    State(st): State<AppState>,
    Path(raw): Path<String>,
    PeerIp(ip): PeerIp,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    // Unknown, malformed and wrong all answer alike.
    let instance_id = raw.parse::<i64>().ok().filter(|&i| i > 0).unwrap_or(0);
    let now = crate::now();
    let user = format!("hook:{instance_id}");
    let authorization = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok());
    if instance_id == 0 || !st.webhooks.verify(instance_id, authorization).await {
        let locked = st.key_throttle.is_locked(&user, ip, now);
        st.key_throttle.record_failure(&user, ip, now);
        return if locked { ApiError::TOO_MANY_ATTEMPTS } else { ApiError::UNAUTHORIZED }.into_response();
    }
    let received = payload::parse(&body);
    tracing::debug!(
        instance = instance_id,
        event = %received.event_type,
        movies = received.hint.movies.len(),
        series = received.hint.series.len(),
        "webhook call"
    );
    if !received.test && !received.ignored {
        st.hunt.nudge(instance_id, received.hint);
    }
    // Counted off the request path: the *arr waits for this answer.
    let db = st.db.clone();
    tokio::spawn(async move {
        let r = crate::db::webhook::record_event(
            &db,
            instance_id,
            &received.event_type,
            received.test,
            received.ignored,
            crate::now(),
        )
        .await;
        if let Err(e) = r {
            tracing::warn!(instance = instance_id, error = %e, "recording a webhook call failed");
        }
    });
    StatusCode::NO_CONTENT.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hook_paths() {
        assert!(is_hook_path("/hooks/1"));
        assert!(is_hook_path("/hooks/123456789012345678"));
        for bad in [
            "/hooks/",
            "/hooks/x",
            "/hooks/1/",
            "/hooks/1/x",
            "/hooks/-1",
            "/hooks/1234567890123456789",
            "/hook/1",
            "/api/v1/hooks/1",
        ] {
            assert!(!is_hook_path(bad), "{bad}");
        }
    }
}
