//! Application state and the two routers. The gateway mounts the public API at `/store/api` and strips
//! that prefix, so its routes start at `/v1`; the internal API (`/internal/…`, [`crate::internal`]) has
//! its own listener, never routed by the gateway.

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
    internal,
    ratelimit::RateLimiter,
    shop::{
        provider::{self, PaymentProvider},
        stripe,
    },
    subscribers,
    ui::{self, coins},
};

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: PgPool,
    /// Publishes bus messages with `[limits.bus]`.
    pub publisher: bus::Publisher,
    /// Calls to apps' internal APIs.
    pub http: reqwest::Client,
    pub provider: Arc<dyn PaymentProvider>,
    /// `wallet.voucher.redeem` attempts per member (`limits.rate.voucher_redeem_per_user`).
    pub voucher_redeem_limit: Arc<RateLimiter>,
    /// `wallet.voucher.redeem` attempts per client address (`limits.rate.voucher_redeem_per_ip`),
    /// keyed by [`crate::ratelimit::ip_key`].
    pub voucher_redeem_ip_limit: Arc<RateLimiter<std::net::IpAddr>>,
}

impl AppState {
    pub fn new(config: Config, db: PgPool) -> Self {
        let http = subscribers::http_client(&config.limits.events);
        let provider = provider::from_config(&config);
        let rate = config.limits.rate.clone();
        Self {
            publisher: bus::Publisher::new(crate::SCHEMA, config.limits.bus.clone()),
            config: Arc::new(config),
            db,
            http,
            provider,
            voucher_redeem_limit: Arc::new(RateLimiter::new(rate.voucher_redeem_per_user)),
            voucher_redeem_ip_limit: Arc::new(RateLimiter::new(rate.voucher_redeem_per_ip)),
        }
    }
}

/// The public API (`server.bind`).
pub fn router(state: AppState) -> Router {
    let body_limit = state.config.limits.api.body_bytes;
    Router::new()
        .route("/v1/ui/screens", get(ui::get_root_screen))
        // The home route `/` (clients ask for `/v1/ui/screens` + `/`).
        .route("/v1/ui/screens/", get(ui::get_root_screen))
        .route("/v1/ui/screens/{*route}", get(ui::get_screen))
        .route("/v1/ui/actions/{action_id}", post(ui::post_action))
        .route("/v1/mounts/tiles/ui/screens/coins", get(coins::get_home))
        .route(
            "/v1/mounts/tiles/ui/screens/coins/{*rest}",
            get(coins::get_screen),
        )
        .route(
            "/v1/mounts/tiles/ui/actions/{action_id}",
            post(coins::post_action),
        )
        .route("/v1/ui/theme", get(ui::get_theme))
        .route(bui_server::admin::ROUTE, get(ui::get_admin_section))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::middleware,
        ))
        // Stripe's webhook: no platform sign-in; the store checks Stripe's signature.
        .route("/webhooks/stripe", post(stripe::webhook))
        .route("/healthz", get(healthz))
        .layer(DefaultBodyLimit::max(body_limit))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// The internal API for apps (`server.internal_bind`).
pub fn internal_router(state: AppState) -> Router {
    let body_limit = state.config.limits.api.internal_body_bytes;
    internal::routes()
        .layer(middleware::from_fn_with_state(
            state.clone(),
            internal::verify_signature,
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
