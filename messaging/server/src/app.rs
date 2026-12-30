//! Application state and the two routers. The gateway sends `/messaging/api/*` here with that prefix
//! stripped (admin screens and actions, the admin section), so routes start at `/v1`; each app's inbox
//! mount arrives as `/v1/mounts/<app>/…`. The internal listener (health only) is on loopback, never
//! routed by the gateway.

use std::{net::IpAddr, sync::Arc};

use axum::{
    Router,
    extract::{DefaultBodyLimit, State},
    middleware,
    routing::{get, post},
};
use bui_server::ratelimit::RateLimiter;
use sqlx::PgPool;
use tower_http::trace::TraceLayer;

use crate::{
    auth,
    config::Config,
    contact,
    error::ApiError,
    inbox,
    templates::{TemplateError, Templates},
    ui,
};

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: PgPool,
    /// The message templates (compiled in, checked at start-up).
    pub templates: Arc<Templates>,
    /// Publishes on messaging's bus within a caller's transaction.
    pub publisher: bus::Publisher,
    /// "Write to us": who has written lately ([`crate::contact`]).
    pub writers: Arc<RateLimiter>,
    pub visitors: Arc<RateLimiter<IpAddr>>,
}

impl AppState {
    pub fn new(config: Config, db: PgPool) -> Result<Self, TemplateError> {
        Ok(Self {
            templates: Arc::new(Templates::load(&config.limits.messaging)?),
            publisher: bus::Publisher::new(crate::SCHEMA, config.limits.bus.clone()),
            writers: Arc::new(RateLimiter::new(config.limits.messaging.contact.people)),
            visitors: Arc::new(RateLimiter::new(config.limits.messaging.contact.visitors)),
            config: Arc::new(config),
            db,
        })
    }
}

/// The public API (`server.bind`).
pub fn router(state: AppState) -> Router {
    let body_limit = state.config.limits.api.body_bytes;
    Router::new()
        .route("/v1/ui/screens", get(ui::get_root_screen))
        .route("/v1/ui/screens/", get(ui::get_root_screen))
        .route("/v1/ui/screens/{*route}", get(ui::get_screen))
        .route("/v1/ui/actions/{action_id}", post(ui::post_action))
        .route(bui_server::admin::ROUTE, get(ui::get_admin_section))
        // A host app's inbox (gateway mount, messaging/docs/messaging.md §8).
        .route("/v1/mounts/{app}/ui/screens/inbox", get(inbox::get_list))
        .route(
            "/v1/mounts/{app}/ui/screens/inbox/{*rest}",
            get(inbox::get_screen),
        )
        .route(
            "/v1/mounts/{app}/ui/screens/contact",
            get(contact::get_screen),
        )
        .route(
            "/v1/mounts/{app}/ui/actions/{action_id}",
            post(inbox::post_action),
        )
        .route("/v1/mounts/{app}/inbox/unread", get(inbox::get_unread))
        .route(
            "/v1/admin/outbox/{dispatch}/html",
            get(crate::admin::messages::outbox_html),
        )
        .layer(middleware::from_fn(auth::middleware))
        // No sign-in: the provider's signature, or the unsubscribe token, is the check.
        .route(
            "/hooks/{connector}",
            post(crate::hooks::post).layer(DefaultBodyLimit::max(
                state.config.limits.messaging.webhook_body_bytes,
            )),
        )
        .route(
            "/u/{token}",
            get(crate::unsubscribe::get).post(crate::unsubscribe::post),
        )
        .route("/healthz", get(healthz))
        .layer(DefaultBodyLimit::max(body_limit))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// The internal listener (`server.internal_bind`, loopback only): health only. Apps reach messaging
/// over the one bus (`*.messaging.request`), never over HTTP (ADR-0034).
pub fn internal_router(state: AppState) -> Router {
    let body_limit = state.config.limits.api.internal_body_bytes;
    Router::new()
        .route("/healthz", get(healthz))
        .layer(DefaultBodyLimit::max(body_limit))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn healthz(State(state): State<AppState>) -> Result<&'static str, ApiError> {
    sqlx::query_scalar!("SELECT 1 AS \"one!\"")
        .fetch_one(&state.db)
        .await?;
    Ok("ok")
}
