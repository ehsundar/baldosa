//! `GET /healthz` and `GET /readyz`.

use axum::{Json, extract::State};
use serde::Serialize;
use utoipa::ToSchema;

use crate::{app::AppState, db, error::ApiError};

/// Public 503 messages. Causes (sqlx errors, migration versions) are logged, never returned.
pub const DATABASE_UNAVAILABLE: &str = "Database unavailable.";
pub const MIGRATIONS_PENDING: &str = "Migrations pending.";

/// PostgreSQL SQLSTATE `undefined_table`.
const UNDEFINED_TABLE: &str = "42P01";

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
    db::ping(&state.db).await.map_err(|e| {
        tracing::warn!(error = %e, "healthz: database unreachable");
        ApiError::Unavailable(DATABASE_UNAVAILABLE)
    })?;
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
    let applied = match db::latest_applied_migration(&state.db).await {
        Ok(version) => version,
        // No `_sqlx_migrations` table yet (undefined_table): nothing has been applied.
        Err(sqlx::Error::Database(e)) if e.code().as_deref() == Some(UNDEFINED_TABLE) => 0,
        Err(e) => {
            tracing::warn!(error = %e, "readyz: database unreachable");
            return Err(ApiError::Unavailable(DATABASE_UNAVAILABLE));
        }
    };
    let expected = db::latest_embedded_migration();
    if applied < expected {
        tracing::warn!(applied, expected, "readyz: migrations pending");
        return Err(ApiError::Unavailable(MIGRATIONS_PENDING));
    }
    Ok(Json(Readiness {
        status: "ready".to_owned(),
        migration: applied,
    }))
}
