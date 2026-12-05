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
        crate::routes::auth::get_session,
        crate::routes::media::post_upload,
        crate::routes::media::post_complete,
        crate::routes::media::get_image,
        crate::routes::media::post_recrop,
    ),
    components(schemas(
        crate::error::ErrorBody,
        crate::error::ErrorDetail,
        crate::auth::session::UserView,
        crate::routes::media::CreateUpload,
        crate::routes::media::UploadSlot,
        crate::routes::media::CropBody,
        crate::routes::media::CompleteUpload,
        crate::routes::media::Recrop,
        crate::routes::media::ImageAccepted,
        crate::routes::media::ImageView,
    )),
    tags(
        (name = "health", description = "Liveness and readiness"),
        (name = "config", description = "Public configuration and limits"),
        (name = "auth", description = "Who is signed in (docs/07-auth.md). Sign-in itself is the platform identity \
                                         service's (/auth/login); the gateway sends the user as X-Auth-* headers. \
                                         Requests not authenticated by a bearer token must send X-Baldosa-Client \
                                         on state-changing requests (CSRF)."),
        (name = "media", description = "Direct uploads to the private bucket, completion with a square crop, \
                                          image status (docs/08-media-pipeline.md). Signed in only."),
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
