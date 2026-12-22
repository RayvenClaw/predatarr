//! The JSON error envelope (SPEC §7.5). Clients get a code and a generic
//! message; causes go to the log under the same `request_id`.

use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::JsonRejection;
use axum::extract::{FromRequest, Request};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde::de::DeserializeOwned;
use utoipa::ToSchema;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: &'static str,
}

/// Marker the request-context middleware turns into the JSON envelope.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ErrorInfo {
    pub code: &'static str,
    pub message: &'static str,
}

/// Marker for responses whose body must reach the client as it is (the XML of `/torznab`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct RawResponse;

#[derive(Serialize, ToSchema)]
pub struct ErrorBody {
    pub error: ErrorDetail,
}

#[derive(Serialize, ToSchema)]
pub struct ErrorDetail {
    pub code: String,
    pub message: String,
    pub request_id: String,
}

impl ApiError {
    pub const UNAUTHORIZED: Self = Self::new(StatusCode::UNAUTHORIZED, "unauthorized", "Authentication required.");
    pub const INVALID_CREDENTIALS: Self =
        Self::new(StatusCode::UNAUTHORIZED, "invalid_credentials", "Invalid username or password.");
    pub const WRONG_PASSWORD: Self =
        Self::new(StatusCode::FORBIDDEN, "invalid_credentials", "The current password is wrong.");
    pub const WRONG_LOGIN_CODE: Self = Self::new(StatusCode::UNAUTHORIZED, "invalid_code", "That code is not right.");
    pub const WRONG_CODE: Self = Self::new(StatusCode::FORBIDDEN, "invalid_code", "That code is not right.");
    pub const TWO_FACTOR_EXPIRED: Self =
        Self::new(StatusCode::UNAUTHORIZED, "two_factor_expired", "This sign-in ran out. Start again.");
    pub const TWO_FACTOR_ON: Self =
        Self::new(StatusCode::CONFLICT, "two_factor_on", "Two-factor sign-in is already on.");
    pub const TWO_FACTOR_OFF: Self = Self::new(StatusCode::CONFLICT, "two_factor_off", "Two-factor sign-in is off.");
    pub const TWO_FACTOR_NO_SETUP: Self =
        Self::new(StatusCode::CONFLICT, "two_factor_no_setup", "Start the setup first.");
    pub const NOT_LOCAL_USER: Self =
        Self::new(StatusCode::FORBIDDEN, "not_a_local_user", "Only users signed in with a password can do this.");
    pub const CSRF: Self = Self::new(
        StatusCode::FORBIDDEN,
        "origin_rejected",
        "The request origin is not allowed. Behind a reverse proxy, set PREDATARR_PUBLIC_ORIGIN to the address in your browser.",
    );
    pub const SETUP_REQUIRED: Self = Self::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "setup_required",
        "No user exists yet. Create the admin user first.",
    );
    pub const TOO_MANY_ATTEMPTS: Self =
        Self::new(StatusCode::TOO_MANY_REQUESTS, "too_many_attempts", "Too many failed attempts. Try again later.");
    pub const READ_ONLY_KEY: Self = Self::new(StatusCode::FORBIDDEN, "read_only_key", "This API key can only read.");
    pub const VIEWER_ROLE: Self =
        Self::new(StatusCode::FORBIDDEN, "viewer_role", "This account can only watch the NZB library.");
    pub const BUSY: Self =
        Self::new(StatusCode::SERVICE_UNAVAILABLE, "busy", "The server is busy. Try again in a moment.");
    pub const NOT_FOUND: Self = Self::new(StatusCode::NOT_FOUND, "not_found", "Not found.");
    pub const METHOD_NOT_ALLOWED: Self =
        Self::new(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed", "Method not allowed.");
    pub const UNSUPPORTED_MEDIA_TYPE: Self = Self::new(
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "unsupported_media_type",
        "Content-Type must be application/json.",
    );
    pub const PAYLOAD_TOO_LARGE: Self =
        Self::new(StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large", "The request body is too large.");
    /// 504, not 408: a 408 says the client was slow to send, and browsers resend the request.
    pub const TIMEOUT: Self = Self::new(StatusCode::GATEWAY_TIMEOUT, "timeout", "The request took too long.");
    pub const INVALID_REQUEST: Self = Self::invalid("The request is not valid.");
    pub const INTERNAL: Self =
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", "Something went wrong. See the logs.");

    pub const fn new(status: StatusCode, code: &'static str, message: &'static str) -> Self {
        Self { status, code, message }
    }

    pub const fn invalid(message: &'static str) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_request", message)
    }

    /// Log `err` (it lands under the request's span) and return a generic 500.
    pub fn internal(err: impl std::fmt::Display) -> Self {
        tracing::error!(error = %err, "internal error");
        Self::INTERNAL
    }

    /// The envelope for an error response that didn't come from an `ApiError`
    /// (framework rejections, timeouts, unmatched routes).
    pub(crate) fn for_status(status: StatusCode) -> Self {
        match status {
            StatusCode::UNAUTHORIZED => Self::UNAUTHORIZED,
            StatusCode::NOT_FOUND => Self::NOT_FOUND,
            StatusCode::METHOD_NOT_ALLOWED => Self::METHOD_NOT_ALLOWED,
            StatusCode::GATEWAY_TIMEOUT => Self::TIMEOUT,
            StatusCode::PAYLOAD_TOO_LARGE => Self::PAYLOAD_TOO_LARGE,
            StatusCode::UNSUPPORTED_MEDIA_TYPE => Self::UNSUPPORTED_MEDIA_TYPE,
            s if s.is_client_error() => Self { status: s, ..Self::INVALID_REQUEST },
            s => Self { status: s, ..Self::INTERNAL },
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut resp = self.status.into_response();
        resp.extensions_mut().insert(ErrorInfo { code: self.code, message: self.message });
        resp
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        Self::internal(e)
    }
}

impl From<tokio::task::JoinError> for ApiError {
    fn from(e: tokio::task::JoinError) -> Self {
        Self::internal(e)
    }
}

/// `Json<T>` whose rejections use the error envelope. Bodies must be
/// `application/json`; serde details go to the debug log only.
pub struct ApiJson<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for ApiJson<T> {
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(value)) => Ok(Self(value)),
            Err(JsonRejection::MissingJsonContentType(_)) => Err(ApiError::UNSUPPORTED_MEDIA_TYPE),
            Err(JsonRejection::BytesRejection(e)) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => {
                Err(ApiError::PAYLOAD_TOO_LARGE)
            }
            Err(e) => {
                tracing::debug!(error = %e, "rejected request body");
                Err(ApiError::INVALID_REQUEST)
            }
        }
    }
}

/// `ApiJson<T>` for a call that took no body before it took one: an empty body, or `null` (what
/// OpenAPI documents for `request_body = Option<T>`), stands for `T::default()`, so the bodiless
/// call keeps doing what it did. Any other body is checked as `ApiJson` checks it.
pub struct ApiJsonOrDefault<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned + Default> FromRequest<S> for ApiJsonOrDefault<T> {
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let json = super::auth::is_json(req.headers());
        let bytes = match Bytes::from_request(req, state).await {
            Ok(b) => b,
            Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => return Err(ApiError::PAYLOAD_TOO_LARGE),
            Err(e) => {
                tracing::debug!(error = %e, "rejected request body");
                return Err(ApiError::INVALID_REQUEST);
            }
        };
        if bytes.is_empty() {
            return Ok(Self(T::default()));
        }
        if !json {
            return Err(ApiError::UNSUPPORTED_MEDIA_TYPE);
        }
        match Json::<Option<T>>::from_bytes(&bytes) {
            Ok(Json(value)) => Ok(Self(value.unwrap_or_default())),
            Err(e) => {
                tracing::debug!(error = %e, "rejected request body");
                Err(ApiError::INVALID_REQUEST)
            }
        }
    }
}
