//! The internal API apps call (cms/docs/content-templates.md §8.2), on its own loopback listener
//! (`internal.bind`, never routed by Caddy). Every request names the app in `Cms-App` and is signed with
//! that app's `apps.<id>.secret` in `Cms-Signature` (`bui_server::signing`: `t=…,v1=…` over
//! `<t>.<METHOD>.<path?query>.<raw body>`); anything else is `401`. An app may only touch documents of
//! its own space.
//!
//! ```text
//! POST   /internal/documents                 {template, owner: {id, email, name?}, data}
//!        → 201 {document_id, version} | 422 {error:"invalid", fields:{name: message}}
//! GET    /internal/documents/{id}            → 200 {document_id, template, owner_id, version, hidden, data, projection}
//! PUT    /internal/documents/{id}            {data, version?} → 200 {version} | 409 {error:"stale"} | 422
//! DELETE /internal/documents/{id}            → 200 {deleted}
//! POST   /internal/documents/{id}/republish  → 200 {published}: `document.saved` again (recovery)
//! GET    /internal/media/images/{id}/master  → 200 image/webp (the lossless square master) | 404
//! ```

use std::collections::BTreeMap;

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{Path, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use media::storage::ObjectStore;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    app::AppState,
    documents::{
        actions::{self, Actor, WriteError},
        events, repo,
    },
    jobs,
    media_routes::master_key,
    templates::{Template, validate},
};

pub const APP_HEADER: &str = "cms-app";
pub const SIGNATURE_HEADER: &str = "cms-signature";
/// Set by [`verify`] on a request it checked; any copy a client sends is removed first.
const VERIFIED_HEADER: &str = "x-cms-verified-app";

pub fn router(state: AppState) -> Router {
    let body_limit = state.config.limits.api.body_bytes;
    Router::new()
        .route("/internal/documents", post(create))
        .route(
            "/internal/documents/{id}",
            get(read).put(update).delete(remove),
        )
        .route("/internal/documents/{id}/republish", post(republish))
        .route("/internal/media/images/{id}/master", get(master))
        .layer(middleware::from_fn_with_state(state.clone(), verify))
        .layer(axum::extract::DefaultBodyLimit::max(body_limit))
        .with_state(state)
}

fn error(status: StatusCode, code: &str) -> Response {
    (status, Json(json!({ "error": code }))).into_response()
}

fn internal(e: impl std::fmt::Display) -> Response {
    tracing::error!(error = %e, "internal API error");
    error(StatusCode::INTERNAL_SERVER_ERROR, "internal")
}

/// Checks the signature with the secret of the app named in `Cms-App`.
async fn verify(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let (mut parts, body) = req.into_parts();
    parts.headers.remove(VERIFIED_HEADER);
    let unauthorised = || error(StatusCode::UNAUTHORIZED, "unauthorized");
    let Ok(bytes) = axum::body::to_bytes(body, state.config.limits.api.body_bytes).await else {
        return error(StatusCode::PAYLOAD_TOO_LARGE, "too_large");
    };
    let get = |name: &str| parts.headers.get(name).and_then(|v| v.to_str().ok());
    let Some(id) = get(APP_HEADER).map(str::to_owned) else {
        return unauthorised();
    };
    let Some(app) = state.config.app(&id) else {
        return unauthorised();
    };
    let target = parts
        .uri
        .path_and_query()
        .map_or_else(|| parts.uri.path().to_owned(), |pq| pq.as_str().to_owned());
    if let Err(e) = bui_server::signing::verify(
        &app.secret,
        get(SIGNATURE_HEADER),
        parts.method.as_str(),
        &target,
        &bytes,
        OffsetDateTime::now_utc().unix_timestamp(),
        state.config.limits.documents.signature_tolerance_secs,
    ) {
        tracing::warn!(app = %id, error = %e, "refused an internal request");
        return unauthorised();
    }
    if let Ok(v) = HeaderValue::from_str(&id) {
        parts.headers.insert(VERIFIED_HEADER, v);
    }
    next.run(Request::from_parts(parts, Body::from(bytes)))
        .await
}

fn caller(headers: &HeaderMap) -> Result<String, Response> {
    headers
        .get(VERIFIED_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
        .ok_or_else(|| error(StatusCode::UNAUTHORIZED, "unauthorized"))
}

fn write_error(e: WriteError) -> Response {
    match e {
        WriteError::Fields(p) => {
            let fields: BTreeMap<String, String> = p.into_iter().collect();
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "error": "invalid", "fields": fields })),
            )
                .into_response()
        }
        WriteError::Stale => error(StatusCode::CONFLICT, "stale"),
        WriteError::Limit(m) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "error": "limit", "message": m })),
        )
            .into_response(),
        WriteError::NotFound => error(StatusCode::NOT_FOUND, "not_found"),
        WriteError::Internal(e) => internal(e),
    }
}

fn params_of(data: &Map<String, Value>) -> Result<bui::Params, Response> {
    validate::json_params(data).ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid", "message": "data holds strings, numbers, booleans and lists of strings" })),
        )
            .into_response()
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Owner {
    id: Uuid,
    email: String,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateBody {
    template: String,
    owner: Owner,
    data: Map<String, Value>,
}

fn own_template<'a>(state: &'a AppState, app: &str, id: &str) -> Option<&'a Template> {
    state.templates.get(id).filter(|t| t.space == app)
}

async fn create(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let app = match caller(&headers) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let Ok(b) = serde_json::from_slice::<CreateBody>(&body) else {
        return error(StatusCode::BAD_REQUEST, "invalid");
    };
    let Some(t) = own_template(&state, &app, &b.template) else {
        return error(StatusCode::NOT_FOUND, "not_found");
    };
    let params = match params_of(&b.data) {
        Ok(p) => p,
        Err(r) => return r,
    };
    if let Err(e) = sqlx::query!(
        "INSERT INTO users (id, email, display_name) VALUES ($1, $2, $3)
         ON CONFLICT (id) DO UPDATE SET email = EXCLUDED.email,
           display_name = coalesce(EXCLUDED.display_name, users.display_name)",
        b.owner.id,
        b.owner.email,
        b.owner.name
    )
    .execute(&state.db)
    .await
    {
        return internal(e);
    }
    match actions::create(&state, t, Some(b.owner.id), None, &params).await {
        Ok(id) => (
            StatusCode::CREATED,
            Json(json!({ "document_id": id, "version": 1 })),
        )
            .into_response(),
        Err(e) => write_error(e),
    }
}

/// The document, when it belongs to `app`'s space.
async fn own_doc(
    state: &AppState,
    app: &str,
    id: Uuid,
) -> Result<(repo::Doc, &'static str), Response> {
    let doc = repo::get(&state.db, id)
        .await
        .map_err(internal)?
        .filter(|d| d.space == app)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "not_found"))?;
    Ok((doc, ""))
}

async fn read(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<Uuid>) -> Response {
    let app = match caller(&headers) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let (doc, _) = match own_doc(&state, &app, id).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    let Some(t) = state.templates.get(&doc.template) else {
        return error(StatusCode::NOT_FOUND, "not_found");
    };
    let mut conn = match state.db.acquire().await {
        Ok(c) => c,
        Err(e) => return internal(e),
    };
    let saved = events::Saved {
        id,
        owner: doc.owner_id,
        external_ref: doc.external_ref.as_deref(),
        version: doc.version,
        hidden: doc.hidden_at.is_some(),
        data: &doc.data,
    };
    match events::saved_payload(&mut conn, &state.config, t, &saved).await {
        Ok(mut p) => {
            p["data"] = Value::Object(doc.data.clone());
            Json(p).into_response()
        }
        Err(e) => internal(e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateBody {
    data: Map<String, Value>,
    #[serde(default)]
    version: Option<i32>,
}

async fn update(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    body: Bytes,
) -> Response {
    let app = match caller(&headers) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let Ok(b) = serde_json::from_slice::<UpdateBody>(&body) else {
        return error(StatusCode::BAD_REQUEST, "invalid");
    };
    let params = match params_of(&b.data) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match actions::save(&state, id, Actor::App(&app), b.version, &params).await {
        Ok(v) => Json(json!({ "version": v })).into_response(),
        Err(e) => write_error(e),
    }
}

async fn remove(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    let app = match caller(&headers) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match actions::delete(&state, id, Actor::App(&app), None).await {
        Ok(deleted) => Json(json!({ "deleted": deleted })).into_response(),
        Err(e) => write_error(e),
    }
}

async fn republish(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    let app = match caller(&headers) {
        Ok(a) => a,
        Err(r) => return r,
    };
    if let Err(r) = own_doc(&state, &app, id).await {
        return r;
    }
    let run = async {
        let mut tx = state.db.begin().await.map_err(|e| e.to_string())?;
        let done = jobs::republish(
            &mut tx,
            &state.publisher,
            &state.config,
            &state.templates,
            id,
        )
        .await
        .map_err(|e| e.to_string())?;
        tx.commit().await.map_err(|e| e.to_string())?;
        Ok::<bool, String>(done)
    };
    match run.await {
        Ok(p) => Json(json!({ "published": p })).into_response(),
        Err(e) => internal(e),
    }
}

async fn master(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    if let Err(r) = caller(&headers) {
        return r;
    }
    let ready = sqlx::query_scalar!(
        "SELECT status = 'ready' AND withdrawn_at IS NULL AS \"ok!\" FROM images WHERE id = $1",
        id
    )
    .fetch_optional(&state.db)
    .await;
    match ready {
        Ok(Some(true)) => {}
        Ok(_) => return error(StatusCode::NOT_FOUND, "not_found"),
        Err(e) => return internal(e),
    }
    match state.buckets.private.get(&master_key(id)).await {
        Ok(Some(bytes)) => (
            [(header::CONTENT_TYPE, HeaderValue::from_static("image/webp"))],
            bytes,
        )
            .into_response(),
        Ok(None) => error(StatusCode::NOT_FOUND, "not_found"),
        Err(e) => internal(e),
    }
}
