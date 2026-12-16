//! Errors. Transport failures are HTTP errors with the one error shape, `{"error": {"code", "message"}}`;
//! anything the user can fix is an [`ActionError::Invalid`] (a BUI `invalid` result) and refusals are
//! [`ActionError::Business`] (a BUI `error` result).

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
    /// A refusal shown as it is: `(status, code, message)`, e.g. `422 invalid_params`.
    #[error("{1}: {2}")]
    Refused(StatusCode, &'static str, String),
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

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        Self::Internal(e.into())
    }
}

impl From<bus::Error> for ApiError {
    fn from(e: bus::Error) -> Self {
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
            Self::Refused(status, code, m) => (*status, *code, m.clone()),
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

/// Why an action did not run.
#[derive(Debug, thiserror::Error)]
pub enum ActionError {
    /// The input named `field` is wrong: a BUI `invalid` result with this message under it.
    #[error("{field}: {message}")]
    Invalid { field: String, message: String },
    /// Something the user cannot fix in a field: a BUI `error` result.
    #[error("{code}: {text}")]
    Business { code: &'static str, text: String },
    #[error(transparent)]
    Api(#[from] ApiError),
}

impl From<sqlx::Error> for ActionError {
    fn from(e: sqlx::Error) -> Self {
        Self::Api(e.into())
    }
}

impl From<bus::Error> for ActionError {
    fn from(e: bus::Error) -> Self {
        Self::Api(e.into())
    }
}

/// An [`ActionError::Invalid`] for `field`.
pub fn invalid(field: &str, message: impl Into<String>) -> ActionError {
    ActionError::Invalid {
        field: field.to_owned(),
        message: message.into(),
    }
}

/// An [`ActionError::Business`].
pub fn refused(code: &'static str, text: impl Into<String>) -> ActionError {
    ActionError::Business {
        code,
        text: text.into(),
    }
}
