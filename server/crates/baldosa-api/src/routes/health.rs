//! `GET /healthz` and `GET /readyz`.

use axum::{Json, extract::State};
use serde::Serialize;
use utoipa::ToSchema;

use crate::{app::AppState, db, error::ApiError};

#[derive(Debug, Serialize, ToSchema)]
pub struct Health {
    /// Always `"ok"` on success.
    pub status: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Readiness {
    /// Always `"ready"` on success.
    pub status: String,
    /// Newest migration version applied to the database.
    pub migration: i64,
}

/// Health: the process is up and the database answers.
#[utoipa::path(
    get,
    path = "/healthz",
    tag = "health",
    responses(
        (status = 200, description = "Healthy", body = Health),
        (status = 503, description = "Database unreachable", body = crate::error::ErrorBody),
    )
)]
pub async fn healthz(State(state): State<AppState>) -> Result<Json<Health>, ApiError> {
    db::ping(&state.db)
        .await
        .map_err(|e| ApiError::Unavailable(format!("database unreachable: {e}")))?;
    Ok(Json(Health {
        status: "ok".to_owned(),
    }))
}

/// Readiness: the database answers and every embedded migration has been applied.
#[utoipa::path(
    get,
    path = "/readyz",
    tag = "health",
    responses(
        (status = 200, description = "Ready to serve", body = Readiness),
        (status = 503, description = "Database unreachable or migrations pending", body = crate::error::ErrorBody),
    )
)]
pub async fn readyz(State(state): State<AppState>) -> Result<Json<Readiness>, ApiError> {
    let applied = db::latest_applied_migration(&state.db)
        .await
        .map_err(|e| ApiError::Unavailable(format!("database not ready: {e}")))?;
    let expected = db::latest_embedded_migration();
    if applied < expected {
        return Err(ApiError::Unavailable(format!(
            "migrations pending: database at {applied}, binary expects {expected}"
        )));
    }
    Ok(Json(Readiness {
        status: "ready".to_owned(),
        migration: applied,
    }))
}
