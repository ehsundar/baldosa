//! The BUI endpoints (bui/docs/server-driven-ui.md): the admin section's screen, a tile's numbers and the theme.
//! Stats has no actions.

use axum::{
    extract::{Path, State},
    http::HeaderMap,
    response::Response,
};
use bui::{Policy, Screen, Theme};
use uuid::Uuid;

use crate::{
    admin,
    app::AppState,
    auth::{APP, MaybeViewer},
    config::Config,
    error::ApiError,
    numbers, tile,
};

/// `GET /v1/admin`: stats' section of the admin site, as this caller may see it (ADR-0024).
pub async fn get_admin_section(MaybeViewer(viewer): MaybeViewer) -> Response {
    bui_server::admin::respond(
        &admin::admin_section(),
        viewer.as_ref().map(|v| &v.permissions),
    )
}

/// `GET /v1/ui/screens/admin` and `…/admin/week`, for `stats.admin.view`.
pub async fn get_screen(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(route): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let viewer = viewer.ok_or(ApiError::Unauthenticated)?;
    let week = match route.trim_matches('/') {
        "admin" => false,
        "admin/week" => true,
        _ => return Err(ApiError::NotFound),
    };
    if !viewer.can(&bui_server::admin::view_permission(APP)) {
        return Err(ApiError::Forbidden);
    }
    let screen = if week {
        admin::build_week(&state).await?
    } else {
        admin::build(&state).await?
    };
    respond(&state.config, &headers, screen)
}

/// `GET /v1/mounts/tiles/ui/screens/stats/tiles/{listing_id}`: 404 for everyone who did not put the tile up.
pub async fn get_tile(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(listing): Path<Uuid>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let viewer = viewer.ok_or(ApiError::Unauthenticated)?;
    let numbers = numbers::own_tile(&state.db, listing, viewer.user_id)
        .await?
        .ok_or(ApiError::NotFound)?;
    respond(&state.config, &headers, tile::screen(listing, numbers))
}

fn respond(config: &Config, headers: &HeaderMap, screen: Screen) -> Result<Response, ApiError> {
    let screen = screen.for_client(&bui_server::http::capabilities(headers)?);
    let policy = Policy {
        max_document_bytes: config.limits.api.bui_screen_bytes,
        insecure_media_hosts: Vec::new(),
    };
    bui_server::documents::check(screen.validate(&policy), "screen", &screen.id)
        .map_err(|e| ApiError::Internal(e.into()))?;
    Ok(bui_server::http::screen_json(headers, &screen)?)
}

/// `GET /v1/ui/theme`: the platform's look.
pub async fn get_theme(headers: HeaderMap) -> Result<Response, ApiError> {
    Ok(bui_server::http::screen_json(&headers, &Theme::baldosa(2))?)
}
