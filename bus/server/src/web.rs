//! The `bus` app's HTTP API: the Bus section of the admin site (ADR-0024, ADR-0034). The gateway sends
//! `/bus/api/*` here with that prefix stripped, so routes start at `/v1`.
//!
//! - `GET /v1/admin` → the section, as the caller may see it.
//! - `GET /v1/ui/screens/admin…` → a screen of `bus::admin` (see there for the routes), for people with
//!   `bus.admin.view`; validated, with a strong `ETag`.
//! - `POST /v1/ui/actions/{id}` → one of `bus::admin::ACTIONS`, for people with `bus.<id>`. These are
//!   safe to repeat (each moves a delivery, subscription or schedule only out of a given state, and
//!   says so when it no longer is), so the app keeps no idempotency records.
//! - `GET /healthz` → `ok` when the bus's tables answer.

use std::{collections::BTreeMap, sync::Arc};

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, HeaderValue, header},
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use bui::{ActionResult, Icon, Params, Policy, Screen};
use sqlx::PgPool;
use tower_http::trace::TraceLayer;

use crate::{
    auth::{self, ADMIN_VIEW, MaybeViewer},
    config::Config,
    error::ApiError,
};

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: PgPool,
}

/// The Bus section of the admin site. Every entry is a screen of `bus::admin`.
pub fn admin_section() -> bui_server::admin::Section {
    bui_server::admin::Section::new(auth::APP, "Bus")
        .icon(Icon::Refresh)
        .entry("Overview", bus::admin::ROUTE, Icon::Info)
        .entry("Messages", "/admin/messages", Icon::Mail)
        .entry("Dead letters", "/admin/deliveries?status=dead", Icon::Error)
        .entry("Schedules", "/admin/schedules", Icon::Clock)
        .entry("Admin log", "/admin/log", Icon::History)
}

/// The public API (`server.bind`), behind the gateway.
pub fn router(state: AppState) -> Router {
    let body_limit = state.config.limits.api.body_bytes;
    Router::new()
        .route("/v1/ui/screens", get(get_root_screen))
        .route("/v1/ui/screens/", get(get_root_screen))
        .route("/v1/ui/screens/{*route}", get(get_screen))
        .route("/v1/ui/actions/{action_id}", post(post_action))
        .route(bui_server::admin::ROUTE, get(get_admin_section))
        .layer(middleware::from_fn(auth::middleware))
        .route("/healthz", get(healthz))
        .layer(DefaultBodyLimit::max(body_limit))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn healthz(State(state): State<AppState>) -> Result<&'static str, ApiError> {
    bus::inspect::ping(&state.db).await?;
    Ok("ok")
}

/// `GET /v1/admin`.
async fn get_admin_section(MaybeViewer(viewer): MaybeViewer) -> Response {
    bui_server::admin::respond(&admin_section(), viewer.as_ref().map(|v| &v.permissions))
}

fn policy(config: &Config) -> Policy {
    Policy {
        max_document_bytes: config.limits.api.bui_screen_bytes,
        insecure_media_hosts: Vec::new(),
    }
}

/// `GET /v1/ui/screens`: the app has no home but its admin overview.
async fn get_root_screen(
    state: State<AppState>,
    viewer: MaybeViewer,
    query: Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    get_screen(state, viewer, Path("admin".to_owned()), query, headers).await
}

/// `GET /v1/ui/screens/{route…}`.
async fn get_screen(
    State(state): State<AppState>,
    viewer: MaybeViewer,
    Path(route): Path<String>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let caps = bui_server::http::capabilities(&headers)?;
    let path = format!("/{}", route.trim_matches('/'));
    if !bui_server::admin::is_admin_route(&path) {
        return Err(ApiError::NotFound);
    }
    viewer.require(ADMIN_VIEW)?;
    let screen = screen(&state, &path, &query).await?.for_client(&caps);
    bui_server::documents::check(
        screen.validate(&policy(&state.config)),
        "screen",
        &screen.id,
    )
    .map_err(|e| ApiError::Internal(e.into()))?;
    bui_server::http::screen_json(&headers, &screen).map_err(|e| ApiError::Internal(e.into()))
}

/// The screen at `path` (`/admin…`).
async fn screen(
    state: &AppState,
    path: &str,
    query: &BTreeMap<String, String>,
) -> Result<Screen, ApiError> {
    let db = &state.db;
    let limits = &state.config.limits.admin;
    let page = limits.page_size;
    let get = |k: &str| query.get(k).cloned();
    let rest = path
        .strip_prefix(bus::admin::ROUTE)
        .unwrap_or_default()
        .trim_matches('/');
    let segments: Vec<&str> = if rest.is_empty() {
        Vec::new()
    } else {
        rest.split('/').collect()
    };
    let app = || bus::admin::app_filter(get).ok_or(ApiError::NotFound);
    let screen = match segments.as_slice() {
        [] => Some(bus::admin::overview(db, app()?.as_deref(), limits.topics_shown).await),
        ["messages"] => {
            let f = bus::admin::message_filter(get).ok_or(ApiError::NotFound)?;
            Some(bus::admin::messages(db, &f, page).await)
        }
        ["messages", id] => bus::admin::message(db, id.parse().map_err(|_| ApiError::NotFound)?)
            .await
            .transpose(),
        ["deliveries"] => {
            let f = bus::admin::delivery_filter(get).ok_or(ApiError::NotFound)?;
            Some(bus::admin::deliveries(db, &f, page).await)
        }
        ["deliveries", id] => bus::admin::delivery(db, id.parse().map_err(|_| ApiError::NotFound)?)
            .await
            .transpose(),
        ["timeline", id] => Some(
            bus::admin::timeline(
                db,
                id.parse().map_err(|_| ApiError::NotFound)?,
                limits.timeline_rows,
            )
            .await,
        ),
        ["schedules"] => Some(bus::admin::schedules(db, app()?.as_deref()).await),
        ["schedules", name] => bus::admin::schedule(db, name).await.transpose(),
        ["log"] => {
            let before = match query.get("before") {
                Some(b) => Some(b.parse::<i64>().map_err(|_| ApiError::NotFound)?),
                None => None,
            };
            Some(bus::admin::log(db, before, page).await)
        }
        _ => None,
    };
    Ok(screen.ok_or(ApiError::NotFound)??)
}

fn action_json(result: &ActionResult) -> Response {
    (
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(result),
    )
        .into_response()
}

/// A flat JSON object (empty = `{}`).
fn params(body: &Bytes) -> Result<Params, ApiError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(Params::new());
    }
    serde_json::from_slice(body)
        .map_err(|e| ApiError::InvalidRequest(format!("the body must be a flat JSON object: {e}")))
}

/// `POST /v1/ui/actions/{action_id}`.
async fn post_action(
    State(state): State<AppState>,
    viewer: MaybeViewer,
    Path(action_id): Path<String>,
    body: Bytes,
) -> Result<Response, ApiError> {
    if !bus::admin::ACTIONS.contains(&action_id.as_str()) {
        return Err(ApiError::NotFound);
    }
    let v = viewer.signed_in()?;
    if !v.can(&bui_server::permissions::for_action(auth::APP, &action_id)) {
        return Ok(action_json(&ActionResult::error(
            "forbidden",
            "You don't have permission to do this.",
        )));
    }
    let params = params(&body)?;
    let result = bus::admin::action(&state.db, &v.user_id.to_string(), &action_id, &params)
        .await?
        .ok_or(ApiError::NotFound)?;
    bui_server::documents::check(result.validate(&policy(&state.config)), "action result", "")
        .map_err(|e| ApiError::Internal(e.into()))?;
    Ok(action_json(&result))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_admin_section_is_well_formed() {
        super::admin_section().check().unwrap();
    }
}
