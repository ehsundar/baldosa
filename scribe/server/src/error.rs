//! Errors: HTTP errors with the one error shape, `{"error": {"code", "message"}}`.

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("not signed in")]
    Unauthenticated,
    #[error("forbidden")]
    Forbidden,
    #[error("not found")]
    NotFound,
    #[error("bad request: {0}")]
    InvalidRequest(String),
    /// The device's piece does not follow what the server has: it sends again what it still holds.
    #[error("start again")]
    StartAgain,
    /// The recognition ended at this piece, twice. The device tries again a little later, and then leaves it out.
    #[error("the recognition failed at this piece")]
    NotUnderstood,
    #[error("cannot listen: {0}")]
    CannotListen(&'static str),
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

impl From<bus::Error> for ApiError {
    fn from(e: bus::Error) -> Self {
        Self::Internal(e.into())
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        Self::Internal(e.into())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match &self {
            Self::Unauthenticated => (
                StatusCode::UNAUTHORIZED,
                "unauthenticated",
                "Sign in to continue.".to_owned(),
            ),
            Self::Forbidden => (
                StatusCode::FORBIDDEN,
                "forbidden",
                "You can't do that.".to_owned(),
            ),
            Self::NotFound => (StatusCode::NOT_FOUND, "not_found", "Not found.".to_owned()),
            Self::InvalidRequest(m) => (StatusCode::BAD_REQUEST, "invalid_request", m.clone()),
            Self::StartAgain => (
                StatusCode::PRECONDITION_FAILED,
                "start_again",
                "Send what you still have, from the start.".to_owned(),
            ),
            Self::NotUnderstood => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "not_understood",
                "Something went wrong with understanding this. It is tried again.".to_owned(),
            ),
            Self::CannotListen(why) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "cannot_listen",
                (*why).to_owned(),
            ),
            Self::Internal(e) => {
                tracing::error!(error = %e, "internal error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal",
                    "Something went wrong.".to_owned(),
                )
            }
        };
        (
            status,
            Json(json!({ "error": { "code": code, "message": message } })),
        )
            .into_response()
    }
}
