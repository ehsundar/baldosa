//! Application state and the router. The gateway mounts this API at `/stats/api` and strips that prefix, so
//! routes start at `/v1`; `/v1/mounts/tiles/…` is what Baldosa shows of it (platform/caddy/snippets.caddy,
//! `stats_screens`).

use std::{net::IpAddr, sync::Arc};

use axum::{
    Router,
    extract::DefaultBodyLimit,
    middleware,
    routing::{get, post},
};
use bui_server::ratelimit::RateLimiter;
use sqlx::PgPool;
use tower_http::trace::TraceLayer;

use crate::{auth, config::Config, error::ApiError, ingest, ui};

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: PgPool,
    pub bus: bus::Publisher,
    pub visitors: Arc<RateLimiter<IpAddr>>,
    pub members: Arc<RateLimiter>,
}

impl AppState {
    pub fn new(config: Config, db: PgPool) -> Self {
        let limits = config.limits.events;
        Self {
            bus: bus::Publisher::new(crate::SCHEMA, config.limits.bus.clone()),
            visitors: Arc::new(RateLimiter::new(limits.visitors)),
            members: Arc::new(RateLimiter::new(limits.members)),
            config: Arc::new(config),
            db,
        }
    }
}

pub fn router(state: AppState) -> Router {
    let body_limit = state.config.limits.api.body_bytes;
    Router::new()
        .route("/v1/events", post(ingest::post_events))
        .route("/v1/ui/screens/{*route}", get(ui::get_screen))
        .route(
            "/v1/mounts/tiles/ui/screens/stats/tiles/{listing_id}",
            get(ui::get_tile),
        )
        .route("/v1/ui/theme", get(ui::get_theme))
        .route(bui_server::admin::ROUTE, get(ui::get_admin_section))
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
