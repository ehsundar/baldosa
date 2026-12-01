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
    auth::{
        google::{GoogleVerifier, HttpJwks, VerifierSettings},
        session::{self, SessionStore},
    },
    config::Config,
    error::ApiError,
    ratelimit::RateLimiter,
    routes::{auth as auth_routes, config as config_route, health, media, openapi},
    storage::Storage,
    ui,
};

/// Shared, cheaply clonable state for handlers.
#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub config: Arc<Config>,
    /// Google ID token verification with a cached JWKS.
    pub google: Arc<GoogleVerifier>,
    /// Sessions and their in-process cache.
    pub sessions: Arc<SessionStore>,
    /// `voucher.redeem` attempts per user (`limits.rate.voucher_redeem_per_user`).
    pub voucher_redeem_limit: Arc<RateLimiter>,
    /// `voucher.redeem` attempts per client address (`limits.rate.voucher_redeem_per_ip`), keyed by
    /// [`crate::ratelimit::ip_key`].
    pub voucher_redeem_ip_limit: Arc<RateLimiter<std::net::IpAddr>>,
    /// Upload slot requests per user (`limits.rate.upload_slots_per_user`).
    pub upload_slot_limit: Arc<RateLimiter>,
    /// Both buckets: presigned uploads and checks of the private bucket (`[storage]`).
    pub storage: Storage,
}

impl AppState {
    /// State with the real Google JWKS source (fetched lazily on the first sign-in).
    pub fn new(db: PgPool, config: Config) -> Self {
        let google = GoogleVerifier::new(
            Arc::new(HttpJwks::new(&config.auth)),
            VerifierSettings::from(&config.auth),
        );
        Self::with_google(db, config, google)
    }

    /// State with a given verifier (tests use a local key set).
    pub fn with_google(db: PgPool, config: Config, google: GoogleVerifier) -> Self {
        Self {
            sessions: Arc::new(SessionStore::new(&config)),
            voucher_redeem_limit: Arc::new(RateLimiter::new(
                config.limits.rate.voucher_redeem_per_user,
            )),
            voucher_redeem_ip_limit: Arc::new(RateLimiter::new(
                config.limits.rate.voucher_redeem_per_ip,
            )),
            upload_slot_limit: Arc::new(RateLimiter::new(config.limits.rate.upload_slots_per_user)),
            storage: Storage::new(&config.storage),
            db,
            config: Arc::new(config),
            google: Arc::new(google),
        }
    }
}

/// Builds the full router with middleware.
pub fn router(state: AppState) -> anyhow::Result<Router> {
    let cors = cors_layer(&state.config)?;
    let body_limit = state.config.limits.api.json_body_bytes;

    let mut router = Router::new()
        .route("/healthz", get(health::healthz))
        .route("/readyz", get(health::readyz))
        .route("/v1/config", get(config_route::get_config))
        .route("/v1/openapi.json", get(openapi::get_openapi))
        .route("/v1/auth/nonce", post(auth_routes::post_nonce))
        .route("/v1/auth/google", post(auth_routes::post_google))
        .route("/v1/auth/logout", post(auth_routes::post_logout))
        .route("/v1/auth/sign-out", post(auth_routes::post_logout))
        .route("/v1/auth/session", get(auth_routes::get_session))
        .route("/v1/media/uploads", post(media::post_upload))
        .route(
            "/v1/media/uploads/{id}/complete",
            post(media::post_complete),
        )
        .route("/v1/media/images/{id}", get(media::get_image))
        .route("/v1/media/images/{id}/recrop", post(media::post_recrop))
        .route("/v1/ui/theme", get(ui::get_theme))
        .route("/v1/ui/screens/{*route}", get(ui::get_screen))
        .route("/v1/ui/actions/{action_id}", post(ui::post_action));
    // Dev sign-in exists only when enabled (production refuses dev_auth at start-up).
    if state.config.dev_auth {
        router = router.route("/v1/auth/dev", post(auth_routes::post_dev));
    }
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
