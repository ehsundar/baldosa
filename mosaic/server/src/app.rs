//! Application state and the router. The gateway mounts this API at `/mosaic/api` and strips that prefix.
//! People use the BUI routes (`ui`); devices use `/v1/device…` (`device_api`), and there the store's screens
//! under `/v1/device/ui` (`store_ui`).

use std::sync::Arc;

use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{delete, get, post},
};
use media::storage::{S3Bucket, Storage};
use sqlx::PgPool;
use tower_http::trace::TraceLayer;

use crate::{
    SCHEMA, admin, apps, config::Config, device_api, error::ApiError, identity::Identity, store_ui,
    ui,
};

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: PgPool,
    pub identity: Identity,
    /// Where devices download packages from.
    pub bucket: S3Bucket,
    pub bus: bus::Publisher,
}

impl AppState {
    pub fn new(config: Config, db: PgPool) -> anyhow::Result<Self> {
        Ok(Self {
            identity: Identity::new(&config.identity)?,
            bucket: Storage::new(&config.storage.s3).public(),
            bus: bus::Publisher::new(SCHEMA, config.limits.bus.clone()),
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
        .route(bui_server::admin::ROUTE, get(admin::get_section))
        .route("/v1/apps", get(uploaded_apps))
        .route("/v1/devices", post(device_api::register))
        .route("/v1/device", get(device_api::show))
        .route("/v1/device/pairing", post(device_api::pair))
        .route("/v1/device/pairing", delete(device_api::release))
        .route("/v1/device/token", post(device_api::token))
        .route("/v1/device/apps", post(device_api::sync_apps))
        .route("/v1/device/starts", post(device_api::started))
        .route("/v1/device/notifications", post(device_api::notifications))
        .route("/v1/device/ui/screens/", get(store_ui::get_root_screen))
        .route("/v1/device/ui/screens/{*route}", get(store_ui::get_screen))
        .route(
            "/v1/device/ui/actions/{action_id}",
            post(store_ui::post_action),
        )
        .route("/healthz", get(healthz))
        .layer(DefaultBodyLimit::max(body_limit))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// `GET /v1/apps`: which versions there are, for a release to leave out (platform/apps.sh). They are built from a
/// public repository, so nobody has to sign in.
async fn uploaded_apps(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let versions = apps::uploaded(&state.db).await?;
    Ok(axum::Json(serde_json::json!({ "apps": versions })))
}

async fn healthz(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> Result<&'static str, ApiError> {
    sqlx::query_scalar!("SELECT 1 AS \"one!\"")
        .fetch_one(&state.db)
        .await?;
    Ok("ok")
}
