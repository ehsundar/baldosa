//! Application state and the HTTP router.

use std::{sync::Arc, time::Duration};

use axum::{
    Router,
    extract::DefaultBodyLimit,
    http::{HeaderName, HeaderValue, Method, header},
    routing::get,
};
use sqlx::PgPool;
use tower_http::{cors::CorsLayer, trace::TraceLayer};

use crate::{
    config::Config,
    error::ApiError,
    routes::{config as config_route, health, openapi},
};

/// Shared, cheaply clonable state for handlers.
#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub config: Arc<Config>,
}

impl AppState {
    pub fn new(db: PgPool, config: Config) -> Self {
        Self {
            db,
            config: Arc::new(config),
        }
    }
}

/// Builds the full router with middleware.
pub fn router(state: AppState) -> anyhow::Result<Router> {
    let cors = cors_layer(&state.config)?;
    let body_limit = state.config.limits.api.json_body_bytes;

    Ok(Router::new()
        .route("/healthz", get(health::healthz))
        .route("/readyz", get(health::readyz))
        .route("/v1/config", get(config_route::get_config))
        .route("/v1/openapi.json", get(openapi::get_openapi))
        .fallback(not_found)
        .layer(DefaultBodyLimit::max(body_limit))
        .layer(cors)
        .layer(TraceLayer::new_for_http())
        .with_state(state))
}

async fn not_found() -> ApiError {
    ApiError::NotFound
}

/// Allows the configured web origins with credentials (session cookie) and Baldosa's request headers.
fn cors_layer(config: &Config) -> anyhow::Result<CorsLayer> {
    let origins = config
        .server
        .cors_origins
        .iter()
        .map(|o| HeaderValue::from_str(o))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(CorsLayer::new()
        .allow_origin(origins)
        .allow_credentials(true)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ])
        .allow_headers([
            header::CONTENT_TYPE,
            header::AUTHORIZATION,
            header::IF_NONE_MATCH,
            HeaderName::from_static("idempotency-key"),
            HeaderName::from_static("baldosa-client"),
            HeaderName::from_static("baldosa-ui"),
            HeaderName::from_static("baldosa-islands"),
            HeaderName::from_static("x-baldosa-client"),
        ])
        .expose_headers([header::ETAG])
        .max_age(Duration::from_secs(config.server.cors_max_age_secs)))
}
