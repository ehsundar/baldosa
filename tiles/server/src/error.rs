//! The data API's error type and its single mapping to HTTP (`tiles/docs/api.md` §1):
//!
//! ```json
//! { "error": { "code": "out_of_bounds", "message": "…", "details": {} } }
//! ```

use axum::{
    Json,
    extract::{FromRequest, Request},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Serialize, de::DeserializeOwned};
use utoipa::ToSchema;

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("{0}")]
    InvalidRequest(String),
    #[error("sign-in required")]
    Unauthenticated,
    #[error("not allowed")]
    Forbidden,
    /// A state-changing request without a bearer token lacked the CSRF header (`tiles/docs/auth.md` §2).
    #[error("State-changing requests must send the X-Baldosa-Client header.")]
    Csrf,
    #[error("This account is suspended.")]
    Suspended,
    #[error("not found")]
    NotFound,
    /// An upload is larger than `limits.images.max_original_bytes` (`413 file_too_large`).
    #[error("{0}")]
    FileTooLarge(String),
    /// An upload is not an accepted image type, or its bytes are not what it claimed (`415`).
    #[error("{0}")]
    UnsupportedMediaType(String),
    /// A per-user cap from `tiles/docs/limits.md` is reached (`409 limit_reached`); `details` names the
    /// cap (`limit`, the config key under `limits.images`) and its `value`.
    #[error("{message}")]
    LimitReached {
        message: String,
        limit: &'static str,
        value: u64,
    },
    /// The request conflicts with the state of the resource (`409`), e.g. `upload_not_received`.
    #[error("{message}")]
    Conflict { code: &'static str, message: String },
    /// Too many attempts; retry after this many seconds (`tiles/docs/limits.md` §7).
    #[error("Too many attempts. Try again later.")]
    RateLimited { retry_after_secs: u64 },
    /// The client is below `public.min_client_versions` for its platform.
    #[error("This version of the app is too old. Update to continue.")]
    UpdateRequired,
    /// A dependency (e.g. the database) is not available or not ready. The message is a fixed,
    /// public sentence; the caller logs the cause, which never reaches the response body.
    #[error("{0}")]
    Unavailable(&'static str),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl From<serde_json::Error> for ApiError {
    fn from(e: serde_json::Error) -> Self {
        Self::Internal(e.into())
    }
}

impl From<bui_server::http::BadHeader> for ApiError {
    fn from(e: bui_server::http::BadHeader) -> Self {
        Self::InvalidRequest(e.0)
    }
}

impl ApiError {
    pub fn status(&self) -> StatusCode {
        match self {
            Self::InvalidRequest(_) => StatusCode::BAD_REQUEST,
            Self::Unauthenticated => StatusCode::UNAUTHORIZED,
            Self::Forbidden | Self::Csrf | Self::Suspended => StatusCode::FORBIDDEN,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::FileTooLarge(_) => StatusCode::PAYLOAD_TOO_LARGE,
            Self::UnsupportedMediaType(_) => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Self::LimitReached { .. } | Self::Conflict { .. } => StatusCode::CONFLICT,
            Self::UpdateRequired => StatusCode::UPGRADE_REQUIRED,
            Self::RateLimited { .. } => StatusCode::TOO_MANY_REQUESTS,
            Self::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            Self::Database(_) | Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidRequest(_) => "invalid_request",
            Self::Unauthenticated => "unauthenticated",
            Self::Forbidden | Self::Csrf | Self::Suspended => "forbidden",
            Self::NotFound => "not_found",
            Self::FileTooLarge(_) => "file_too_large",
            Self::UnsupportedMediaType(_) => "unsupported_media_type",
            Self::LimitReached { .. } => "limit_reached",
            Self::Conflict { code, .. } => code,
            Self::UpdateRequired => "client_update_required",
            Self::RateLimited { .. } => "rate_limited",
            Self::Unavailable(_) => "unavailable",
            Self::Database(_) | Self::Internal(_) => "internal",
        }
    }
}

/// `Json<T>` whose rejections (malformed JSON, wrong content type) use the data API's error shape.
pub struct ApiJson<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for ApiJson<T> {
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(v)) => Ok(Self(v)),
            Err(rejection) => Err(ApiError::InvalidRequest(rejection.body_text())),
        }
    }
}

/// Error response body of the data API.
#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorBody {
    pub error: ErrorDetail,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorDetail {
    /// Stable, machine-readable code, e.g. `not_found`.
    pub code: String,
    /// Human-readable message in British English.
    pub message: String,
    /// Code-specific extra data; an empty object when there is none.
    #[schema(value_type = Object)]
    pub details: serde_json::Value,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = self.status();
        // Never leak internals: 5xx bodies carry a fixed message, the cause goes to the log.
        let message = match &self {
            Self::Unavailable(public) => (*public).to_owned(),
            _ if status.is_server_error() => {
                tracing::error!(error = %self, "request failed");
                "Something went wrong on our side.".to_owned()
            }
            _ => self.to_string(),
        };
        let body = ErrorBody {
            error: ErrorDetail {
                code: self.code().to_owned(),
                message,
                details: match &self {
                    Self::LimitReached { limit, value, .. } => {
                        serde_json::json!({ "limit": limit, "value": value })
                    }
                    _ => serde_json::Value::Object(serde_json::Map::new()),
                },
            },
        };
        let mut resp = (status, Json(body)).into_response();
        if let Self::RateLimited { retry_after_secs } = self
            && let Ok(v) = axum::http::HeaderValue::from_str(&retry_after_secs.to_string())
        {
            resp.headers_mut()
                .insert(axum::http::header::RETRY_AFTER, v);
        }
        resp
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;

    async fn body_of(err: ApiError) -> (StatusCode, serde_json::Value) {
        let resp = err.into_response();
        let status = resp.status();
        let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn client_errors_keep_their_message() {
        let (status, body) = body_of(ApiError::InvalidRequest("bad x".into())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"]["code"], "invalid_request");
        assert_eq!(body["error"]["message"], "bad x");
        assert_eq!(body["error"]["details"], serde_json::json!({}));
    }

    #[tokio::test]
    async fn internal_errors_hide_their_cause() {
        let (status, body) = body_of(ApiError::Internal(anyhow::anyhow!("secret detail"))).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(body["error"]["code"], "internal");
        assert!(!body.to_string().contains("secret detail"));
    }

    #[tokio::test]
    async fn unavailable_carries_only_its_fixed_message() {
        let (status, body) = body_of(ApiError::Unavailable("Database unavailable.")).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["error"]["code"], "unavailable");
        assert_eq!(body["error"]["message"], "Database unavailable.");
    }
}
