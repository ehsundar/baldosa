//! `GET /v1/openapi.json` and the OpenAPI document of the data API.

use axum::{
    Json,
    extract::State,
    http::header,
    response::{IntoResponse, Response},
};
use utoipa::OpenApi;

use crate::{app::AppState, routes::config::cache_control};

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Baldosa data API",
        description = "Auth, media uploads, configuration and health. Public grid data is read from the \
                       bucket, and screens come from the UI API (contract: bui.schema.json)."
    ),
    paths(
        crate::routes::health::healthz,
        crate::routes::health::readyz,
        crate::routes::config::get_config,
        get_openapi,
    ),
    components(schemas(crate::error::ErrorBody, crate::error::ErrorDetail)),
    tags(
        (name = "health", description = "Liveness and readiness"),
        (name = "config", description = "Public configuration and limits"),
    )
)]
pub struct ApiDoc;

/// This document.
#[utoipa::path(
    get,
    path = "/v1/openapi.json",
    tag = "config",
    responses((status = 200, description = "OpenAPI 3.1 document of the data API", content_type = "application/json"))
)]
pub async fn get_openapi(State(state): State<AppState>) -> Response {
    let cache = cache_control(state.config.server.config_cache_secs);
    ([(header::CACHE_CONTROL, cache)], Json(ApiDoc::openapi())).into_response()
}
