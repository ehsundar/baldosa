//! Application state and the router. The gateway mounts this API at `/cms/api` and strips that
//! prefix, so routes start at `/v1`. It also sends other apps' `/pages/` screens here as
//! `/v1/ui/screens/mounts/<app>/pages/…` (ADR-0021).

use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};

use axum::{
    Router,
    extract::DefaultBodyLimit,
    middleware,
    routing::{get, post},
};
use sqlx::PgPool;
use tower_http::trace::TraceLayer;
use uuid::Uuid;

use crate::{
    auth::{self, Viewer},
    config::Config,
    error::ApiError,
    ui,
};

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: PgPool,
    /// Users known to exist in `users`, so the row is written once per process, not per request.
    known: Arc<Mutex<HashSet<Uuid>>>,
}

impl AppState {
    pub fn new(config: Config, db: PgPool) -> Self {
        Self {
            config: Arc::new(config),
            db,
            known: Arc::default(),
        }
    }

    /// Creates the user on first sight (the platform owns identity; this is only the foreign key).
    pub async fn ensure_user(&self, v: &Viewer) -> Result<(), ApiError> {
        let known = self
            .known
            .lock()
            .map(|k| k.contains(&v.user_id))
            .unwrap_or(false);
        if known {
            return Ok(());
        }
        sqlx::query!(
            "INSERT INTO users (id, email) VALUES ($1, $2)
             ON CONFLICT (id) DO UPDATE SET email = EXCLUDED.email",
            v.user_id,
            v.email
        )
        .execute(&self.db)
        .await?;
        if let Ok(mut k) = self.known.lock() {
            k.insert(v.user_id);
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
