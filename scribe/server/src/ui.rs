//! The BUI endpoints (bui/docs/server-driven-ui.md): screens for `scribe.view`, actions for `scribe.<action id>`, and
//! the theme.

use std::collections::BTreeMap;

use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, header},
    response::{IntoResponse, Response},
};
use bui::{ActionResult, Params, Policy, Theme};
use time::{Date, OffsetDateTime};

use crate::{
    actions,
    app::AppState,
    auth::{APP, MaybeViewer, Viewer},
    config::Config,
    error::ApiError,
    screens::{self, iso},
};

/// Everything a screen builder or action handler gets.
pub struct Ctx {
    pub state: AppState,
    pub viewer: Viewer,
    /// The calendar day where the person is, as the web app says.
    pub today: Date,
}

impl Ctx {
    fn new(state: AppState, viewer: Viewer, headers: &HeaderMap) -> Self {
        let today = OffsetDateTime::now_utc().date();
        let day = headers.get("baldosa-day").and_then(|v| v.to_str().ok());
        Self {
            state,
            viewer,
            today: day
                .and_then(iso)
                .filter(|d| (*d - today).whole_days().abs() <= 1)
                .unwrap_or(today),
        }
    }
}

fn policy(config: &Config) -> Policy {
    Policy {
        max_document_bytes: config.limits.api.bui_screen_bytes,
        insecure_media_hosts: Vec::new(),
    }
}

/// `GET /v1/ui/screens` (the app's home).
pub async fn get_root_screen(
    state: State<AppState>,
    viewer: MaybeViewer,
    query: Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    get_screen(state, viewer, Path(String::new()), query, headers).await
}

/// `GET /v1/ui/screens/{route…}`.
pub async fn get_screen(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(route): Path<String>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let caps = bui_server::http::capabilities(&headers)?;
    let viewer = viewer.ok_or(ApiError::Unauthenticated)?;
    if !viewer.can(&format!("{APP}.view")) {
        return Err(ApiError::Forbidden);
    }
    let ctx = Ctx::new(state, viewer, &headers);
    let screen = screens::build(&ctx, &route, &query)
        .await?
        .for_client(&caps);
    bui_server::documents::check(
        screen.validate(&policy(&ctx.state.config)),
        "screen",
        &screen.id,
    )
    .map_err(|e| ApiError::Internal(e.into()))?;
    Ok(bui_server::http::screen_json(&headers, &screen)?)
}

/// `GET /v1/ui/theme`: the platform's look.
pub async fn get_theme(headers: HeaderMap) -> Result<Response, ApiError> {
    Ok(bui_server::http::screen_json(&headers, &Theme::baldosa(2))?)
}

/// `POST /v1/ui/actions/{action_id}`. The body is a flat JSON object (empty = `{}`).
pub async fn post_action(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(action_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let viewer = viewer.ok_or(ApiError::Unauthenticated)?;
    if !actions::ACTIONS.contains(&action_id.as_str()) {
        return Err(ApiError::NotFound);
    }
    let result = if viewer.can(&bui_server::permissions::for_action(APP, &action_id)) {
        let params: Params = if body.iter().all(u8::is_ascii_whitespace) {
            Params::new()
        } else {
            serde_json::from_slice(&body).map_err(|e| {
                ApiError::InvalidRequest(format!("the body must be a flat JSON object: {e}"))
            })?
        };
        let ctx = Ctx::new(state.clone(), viewer, &headers);
        actions::run(&ctx, &action_id, &params).await?
    } else {
        ActionResult::error("forbidden", "You don't have permission to do this.")
    };
    bui_server::documents::check(result.validate(&policy(&state.config)), "action result", "")
        .map_err(|e| ApiError::Internal(e.into()))?;
    Ok((
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(result),
    )
        .into_response())
}
