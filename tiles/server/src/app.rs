//! Application state and the HTTP router.

use std::{sync::Arc, time::Duration};

use axum::{
    Router,
    extract::DefaultBodyLimit,
    http::{HeaderName, HeaderValue, Method, header},
    middleware,
    routing::{get, post},
};
use sqlx::PgPool;
use tower_http::{cors::CorsLayer, trace::TraceLayer};

use crate::{
    auth::{identity::IdentityClient, session},
    config::Config,
    error::ApiError,
    ratelimit::RateLimiter,
    routes::{auth as auth_routes, config as config_route, health, me, openapi, preview},
    storage::Storage,
    store::client::StoreClient,
    ui,
};

/// Shared, cheaply clonable state for handlers.
#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub config: Arc<Config>,
    /// The platform identity service's internal API.
    pub identity: IdentityClient,
    /// Both buckets (`[storage]`).
    pub storage: Storage,
    /// The platform wallet's client (balances, holds, grants).
    pub wallet: StoreClient,
    /// Who has reported lately (`limits.rate.reports_per_address`).
    pub reporters: Arc<RateLimiter<std::net::IpAddr>>,
}

impl AppState {
    /// The state `serve` runs with; fails when a client (the store's) cannot be built.
    pub fn new(db: PgPool, config: Config) -> anyhow::Result<Self> {
        Ok(Self {
            identity: IdentityClient::new(&config),
            storage: Storage::new(&config.storage),
            wallet: StoreClient::new(&config),
            reporters: Arc::new(RateLimiter::new(config.limits.rate.reports_per_address)),
            db,
            config: Arc::new(config),
        })
    }
}

/// Builds the full router with middleware.
pub fn router(state: AppState) -> anyhow::Result<Router> {
    let cors = cors_layer(&state.config)?;
    let body_limit = state.config.limits.api.json_body_bytes;

    let router = Router::new()
        .route("/healthz", get(health::healthz))
        .route("/readyz", get(health::readyz))
        .route("/v1/config", get(config_route::get_config))
        .route("/v1/openapi.json", get(openapi::get_openapi))
        .route("/v1/auth/session", get(auth_routes::get_session))
        .route("/v1/me", get(me::get_me))
        .route("/v1/preview/{at}", get(preview::get_preview))
        .route(bui_server::admin::ROUTE, get(ui::get_admin_section))
        .route("/v1/ui/theme", get(ui::get_theme))
        .route("/v1/ui/screens/{*route}", get(ui::get_screen))
        .route("/v1/ui/actions/{action_id}", post(ui::post_action));
    Ok(router
        .fallback(not_found)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            session::middleware,
        ))
        .layer(DefaultBodyLimit::max(body_limit))
        .layer(cors)
        .layer(TraceLayer::new_for_http())
        .with_state(state))
}

async fn not_found() -> ApiError {
    ApiError::NotFound
}

/// Allows the configured web origins with credentials and Baldosa's request headers. In production the
/// web app and the API share the platform origin, so CORS only matters for local tools.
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
        ])
        .expose_headers([header::ETAG])
        .max_age(Duration::from_secs(config.server.cors_max_age_secs)))
}
