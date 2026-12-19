//! Application state and the router. The gateway mounts this API at `/c/api` and strips that
//! prefix, so routes start at `/v1`. It also sends other apps' `/pages/` screens here as
//! `/v1/ui/screens/mounts/<app>/pages/…` (ADR-0021).

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use axum::{
    Router,
    extract::DefaultBodyLimit,
    middleware,
    routing::{get, post},
};
use media::storage::{Prefixed, S3Bucket, Storage};
use sqlx::PgPool;
use tower_http::trace::TraceLayer;
use uuid::Uuid;

use crate::{
    auth::{self, Viewer},
    config::Config,
    documents,
    error::ApiError,
    media_routes,
    templates::{TemplateError, Templates},
    ui,
};

/// The CMS's pictures: its part (`storage.key_prefix`) of the shared buckets.
#[derive(Clone)]
pub struct Buckets {
    pub public: Prefixed<S3Bucket>,
    pub private: Prefixed<S3Bucket>,
}

impl Buckets {
    pub fn new(config: &Config) -> Self {
        let s = Storage::new(&config.storage.s3);
        let prefix = config.storage.key_prefix.clone();
        Self {
            public: Prefixed::new(s.public(), prefix.clone()),
            private: Prefixed::new(s.private(), prefix),
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: PgPool,
    pub templates: Arc<Templates>,
    /// Publishes on the CMS's bus within a caller's transaction.
    pub publisher: bus::Publisher,
    pub buckets: Buckets,
    /// Identity's internal API (sharing restricted pages).
    pub identity: crate::identity::Identity,
    /// Users known to exist in `users` with this name, so the row is written once per process.
    known: Arc<Mutex<HashMap<Uuid, Option<String>>>>,
}

impl AppState {
    /// Fails when a template does not load (a start-up error).
    pub fn new(config: Config, db: PgPool) -> Result<Self, TemplateError> {
        let templates = Templates::load(&config.limits.documents)?;
        Ok(Self {
            publisher: bus::Publisher::new(crate::SCHEMA, config.limits.bus.clone()),
            buckets: Buckets::new(&config),
            identity: crate::identity::Identity::new(&config),
            config: Arc::new(config),
            db,
            templates: Arc::new(templates),
            known: Arc::default(),
        })
    }

    /// Creates the user on first sight (the platform owns identity; this is only the foreign key).
    pub async fn ensure_user(&self, v: &Viewer) -> Result<(), ApiError> {
        let known = self
            .known
            .lock()
            .map(|k| k.get(&v.user_id) == Some(&v.name))
            .unwrap_or(false);
        if known {
            return Ok(());
        }
        sqlx::query!(
            "INSERT INTO users (id, email, display_name) VALUES ($1, $2, $3)
             ON CONFLICT (id) DO UPDATE
               SET email = EXCLUDED.email,
                   display_name = coalesce(EXCLUDED.display_name, users.display_name)",
            v.user_id,
            v.email,
            v.name
        )
        .execute(&self.db)
        .await?;
        if let Ok(mut k) = self.known.lock() {
            k.insert(v.user_id, v.name.clone());
        }
        Ok(())
    }
}

pub fn router(state: AppState) -> Router {
    let body_limit = state.config.limits.api.body_bytes;
    Router::new()
        .route("/v1/ui/screens", get(ui::get_root_screen))
        // The home route `/` (clients ask for `/v1/ui/screens` + `/`).
        .route("/v1/ui/screens/", get(ui::get_root_screen))
        .route("/v1/ui/screens/{*route}", get(ui::get_screen))
        .route("/v1/ui/actions/{action_id}", post(ui::post_action))
        // An app's mounted documents (gateway `cms_content`, ADR-0029): its `content.*` actions and its
        // picture uploads, with the app's permissions.
        .route(
            "/v1/mounts/{app}/ui/actions/{action_id}",
            post(documents::actions::post_mounted_action),
        )
        .merge(media_routes::routes())
        .route("/v1/ui/theme", get(ui::get_theme))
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
