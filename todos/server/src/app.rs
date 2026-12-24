//! Application state and the router. The gateway mounts this API at `/todos/api` and strips that
//! prefix, so routes start at `/v1`.

use std::sync::Arc;

use crate::{auth, config::Config, device, error::ApiError, memos, ui};
use axum::{
    Router,
    extract::DefaultBodyLimit,
    middleware,
    routing::{get, post},
};
use sqlx::PgPool;
use tower_http::trace::TraceLayer;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: PgPool,
}

impl AppState {
    pub fn new(config: Config, db: PgPool) -> Self {
        Self {
            config: Arc::new(config),
            db,
        }
    }
}

pub fn router(state: AppState) -> Router {
    let body_limit = state.config.limits.api.body_bytes;
    let memo_limit = state.config.limits.device.memo_bytes;
    Router::new()
        .route("/v1/ui/screens", get(ui::get_root_screen))
        // The home route `/` (clients ask for `/v1/ui/screens` + `/`).
        .route("/v1/ui/screens/", get(ui::get_root_screen))
        .route("/v1/ui/screens/{*route}", get(ui::get_screen))
        .route("/v1/ui/actions/{action_id}", post(ui::post_action))
        .route("/v1/ui/theme", get(ui::get_theme))
        .route("/v1/device/board", get(device::get_board))
        .route("/v1/device/changes", post(device::post_changes))
        .route(
            "/v1/device/memos/{id}",
            post(memos::post).layer(DefaultBodyLimit::max(memo_limit)),
        )
        .route("/v1/memos/{id}", get(memos::get))
        .route(bui_server::admin::ROUTE, get(ui::get_admin_section))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::middleware,
        ))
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
