//! Application state and the router. The gateway mounts this API at `/mosaic/api` and strips that prefix.
//! People use the BUI routes (`ui`); devices use `/v1/device…` (`device_api`).

use std::sync::Arc;

use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{delete, get, post},
};
use sqlx::PgPool;
use tower_http::trace::TraceLayer;

use crate::{config::Config, device_api, error::ApiError, identity::Identity, ui};

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: PgPool,
    pub identity: Identity,
}

impl AppState {
    pub fn new(config: Config, db: PgPool) -> anyhow::Result<Self> {
        Ok(Self {
            identity: Identity::new(&config.identity)?,
            config: Arc::new(config),
            db,
        })
    }
}

pub fn router(state: AppState) -> Router {
    let body_limit = state.config.limits.api.body_bytes;
    Router::new()
        .route("/v1/ui/screens", get(ui::get_root_screen))
        .route("/v1/ui/screens/", get(ui::get_root_screen))
        .route("/v1/ui/screens/{*route}", get(ui::get_screen))
        .route("/v1/ui/actions/{action_id}", post(ui::post_action))
        .route("/v1/ui/theme", get(ui::get_theme))
        .route("/v1/devices", post(device_api::register))
        .route("/v1/device", get(device_api::show))
        .route("/v1/device/pairing", post(device_api::pair))
        .route("/v1/device/pairing", delete(device_api::release))
        .route("/v1/device/token", post(device_api::token))
        .route("/healthz", get(healthz))
        .layer(DefaultBodyLimit::max(body_limit))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn healthz(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> Result<&'static str, ApiError> {
    sqlx::query_scalar!("SELECT 1 AS \"one!\"")
        .fetch_one(&state.db)
        .await?;
    Ok("ok")
}
