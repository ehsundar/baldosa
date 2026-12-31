//! Application state and the router. The gateway mounts this API at `/scribe/api` and strips that prefix, so
//! routes start at `/v1`.

use std::sync::Arc;

use axum::{
    Router,
    extract::DefaultBodyLimit,
    middleware,
    routing::{get, post},
};
use sqlx::PgPool;
use tower_http::trace::TraceLayer;

use crate::{
    auth,
    config::Config,
    error::ApiError,
    listening::{self, Listeners},
    recogniser::{Engine, TinyAsr},
    ui,
};

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: PgPool,
    pub listeners: Arc<Listeners>,
}

impl AppState {
    pub fn new(config: Config, db: PgPool) -> Self {
        let engine = TinyAsr {
            dir: config.models.dir.clone(),
            settings: config.listening.clone(),
        };
        Self::with_engine(config, db, Arc::new(engine))
    }

    /// With another recognition than TinyASR (tests).
    pub fn with_engine(config: Config, db: PgPool, engine: Arc<dyn Engine>) -> Self {
        Self {
            listeners: Arc::new(Listeners::new(engine, config.limits.listening)),
            config: Arc::new(config),
            db,
        }
    }
}

pub fn router(state: AppState) -> Router {
    let limits = &state.config.limits;
    let (body_limit, piece_limit) = (limits.api.body_bytes, limits.listening.piece_bytes);
    Router::new()
        .route(
            "/v1/device/sound/{session}",
            post(listening::post).layer(DefaultBodyLimit::max(piece_limit)),
        )
        .route("/v1/ui/screens", get(ui::get_root_screen))
        // The home route `/` (clients ask for `/v1/ui/screens` + `/`).
        .route("/v1/ui/screens/", get(ui::get_root_screen))
        .route("/v1/ui/screens/{*route}", get(ui::get_screen))
        .route("/v1/ui/actions/{action_id}", post(ui::post_action))
        .route("/v1/ui/theme", get(ui::get_theme))
        .layer(middleware::from_fn(auth::middleware))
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
