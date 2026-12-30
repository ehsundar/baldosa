//! App-to-identity API on the internal listener (identity/docs/identity.md §9). Apps authenticate with
//! their `service_secret` as a bearer token.
//!
//! | Request | Who | |
//! |---|---|---|
//! | `GET /internal/users/{id}` | any app with a secret | A person's profile, including `origin` and `first_sign_in_at` |
//! | `POST /internal/users/{id}/sign-out` | any app with a secret | Ends every session |
//! | `PATCH /internal/users/{id}` `{name}`, `DELETE /internal/users/{id}` | apps with `manage_people` | The name a person chose; their account, deleted at their wish (ADR-0070) |
//! | `POST /internal/users` | apps with `create_people` | Find or create a person by email before they sign in (ADR-0031) |
//! | `POST /internal/sessions`, `POST /internal/sessions/{id}/token`, `DELETE /internal/sessions/{id}` | apps with `device_sessions` | Sessions on the app's own devices (ADR-0049) |
//! | `GET /internal/users?role=&signed_in=&origin=&after=&limit=` | apps with `list_people` | A page of active people's ids |

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use uuid::Uuid;

use serde::Deserialize;

use crate::{
    app::{AppState, bearer, json_error},
    config::AppConfig,
    events::{CreatedBy, Origin},
    people::{self, PeopleError},
    repo, tokens,
};

/// The app whose service secret was presented. Hashes are compared, so timing reveals nothing useful.
fn caller<'a>(state: &'a AppState, headers: &HeaderMap) -> Option<&'a str> {
    let presented = tokens::hash(bearer(headers)?);
    state
        .config
        .apps
        .iter()
        .find(|(_, a)| !a.service_secret.is_empty() && tokens::hash(&a.service_secret) == presented)
        .map(|(id, _)| id.as_str())
}

/// The calling app and its configuration, or the `401` to answer.
fn caller_app<'a>(
    state: &'a AppState,
    headers: &HeaderMap,
) -> Result<(&'a str, &'a AppConfig), Response> {
    caller(state, headers)
        .and_then(|id| Some((id, state.config.app(id)?)))
        .ok_or_else(|| {
            json_error(
                StatusCode::UNAUTHORIZED,
                "invalid_client",
                "Unknown service secret.",
            )
        })
}

fn unavailable(e: &dyn std::fmt::Display, what: &str) -> Response {
    tracing::warn!(error = %e, "{what} failed");
    json_error(
        StatusCode::SERVICE_UNAVAILABLE,
        "unavailable",
        "Try again shortly.",
    )
}

fn rfc3339(t: Option<time::OffsetDateTime>) -> Option<String> {
    t.and_then(|t| {
        t.format(&time::format_description::well_known::Rfc3339)
            .ok()
    })
}

/// `GET /internal/users/{id}`: a user's identity profile.
pub async fn user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    let Some(app) = caller(&state, &headers) else {
        return json_error(
            StatusCode::UNAUTHORIZED,
            "invalid_client",
            "Unknown service secret.",
        );
    };
    let found = async {
        match repo::user_by_id(&state.db, id).await? {
            Some(u) => Ok(Some((repo::roles_of(&state.db, id).await?, u))),
            None => Ok::<_, sqlx::Error>(None),
        }
    }
    .await;
    match found {
        Ok(Some((roles, u))) => {
            tracing::debug!(%app, user = %id, "profile read");
            Json(serde_json::json!({
                "id": u.id, "email": u.email, "email_verified": u.email_verified, "name": u.name,
                "picture": u.picture_url, "status": u.status, "created_at": u.created_at.unix_timestamp(),
                "roles": roles, "origin": u.origin,
                "first_sign_in_at": rfc3339(u.first_sign_in_at),
            }))
            .into_response()
        }
        Ok(None) => json_error(StatusCode::NOT_FOUND, "not_found", "No such user."),
        Err(e) => {
            tracing::warn!(error = %e, "user look-up failed");
            json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                "Try again shortly.",
            )
        }
    }
}

/// `POST /internal/users/{id}/sign-out`: ends every session of the user (an app's "sign out everywhere").
pub async fn sign_out_everywhere(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    let Some(app) = caller(&state, &headers) else {
        return json_error(
            StatusCode::UNAUTHORIZED,
            "invalid_client",
            "Unknown service secret.",
        );
    };
    let result = async {
        let mut conn = state.db.acquire().await?;
        repo::revoke_all(&mut conn, id).await
    }
    .await;
    match result {
        Ok(n) => {
            state.cache.evict_user(id);
            tracing::info!(%app, user = %id, sessions = n, "signed out everywhere");
            Json(serde_json::json!({ "revoked": n })).into_response()
        }
        Err(e) => {
            tracing::warn!(error = %e, "sign-out everywhere failed");
            json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                "Try again shortly.",
            )
        }
    }
}

/// The calling app if it may change people, or the answer that refuses it.
fn managing_app<'a>(state: &'a AppState, headers: &HeaderMap) -> Result<&'a str, Response> {
    let (app, cfg) = caller_app(state, headers)?;
    if cfg.manage_people {
        return Ok(app);
    }
    Err(json_error(
        StatusCode::FORBIDDEN,
        "forbidden",
        "This app may not change people.",
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rename {
    name: String,
}

/// `PATCH /internal/users/{id}`: the name a person chose, `204`.
pub async fn rename(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(req): Json<Rename>,
) -> Response {
    let app = match managing_app(&state, &headers) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let max = state.config.limits.name_max;
    match people::rename(&state.db, &state.publisher, max, id, &req.name).await {
        Ok(true) => {
            state.cache.evict_user(id);
            tracing::info!(%app, user = %id, "name changed");
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => json_error(StatusCode::NOT_FOUND, "not_found", "No such user."),
        Err(e @ PeopleError::InvalidName) => json_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_name",
            &e.to_string(),
        ),
        Err(e) => unavailable(&e, "changing a name"),
    }
}

/// `DELETE /internal/users/{id}`: the person's account and everything of theirs in every app, `204`; `409`
/// while they have a role that not everybody has.
pub async fn delete_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    if let Err(r) = managing_app(&state, &headers) {
        return r;
    }
    let config = &state.config;
    match people::delete_account(&state.db, &state.publisher, &config.default_roles, id).await {
        // Gone already is as good.
        Ok(people::Deleted::Done | people::Deleted::NoSuchPerson) => {
            state.cache.evict_user(id);
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(people::Deleted::HasRoles) => json_error(
            StatusCode::CONFLICT,
            "has_roles",
            "This person looks after something: take their roles back first.",
        ),
        Err(e) => unavailable(&e, "deleting an account"),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreatePerson {
    email: String,
    #[serde(default)]
    name: Option<String>,
    /// `invited` or `imported`.
    origin: String,
    /// The person who asked (an inviter), if any.
    #[serde(default)]
    on_behalf_of: Option<Uuid>,
}

/// `POST /internal/users`: the person with this email, created before they sign in when there is none
/// (ADR-0031). `201` when created, `200` when they existed; either way `{id, created, signed_in}`.
pub async fn create_person(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let (app, cfg) = match caller_app(&state, &headers) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if !cfg.create_people {
        return json_error(
            StatusCode::FORBIDDEN,
            "forbidden",
            "This app may not create people.",
        );
    }
    let req: CreatePerson = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(e) => return json_error(StatusCode::BAD_REQUEST, "invalid_request", &e.to_string()),
    };
    let Some(origin) = Origin::parse_requested(&req.origin) else {
        return json_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_origin",
            "origin must be \"invited\" or \"imported\".",
        );
    };
    if let Some(by) = req.on_behalf_of {
        match repo::user_by_id(&state.db, by).await {
            Ok(Some(_)) => {}
            Ok(None) => {
                return json_error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "invalid_on_behalf_of",
                    "No such user.",
                );
            }
            Err(e) => return unavailable(&e, "inviter look-up"),
        }
    }
    let result = people::create(
        &state.db,
        &state.publisher,
        &state.config,
        &req.email,
        req.name.as_deref(),
        origin,
        CreatedBy {
            app,
            user: req.on_behalf_of,
        },
    )
    .await;
    match result {
        Ok(c) => {
            let status = if c.created {
                StatusCode::CREATED
            } else {
                StatusCode::OK
            };
            (
                status,
                Json(serde_json::json!({
                    "id": c.user.id,
                    "created": c.created,
                    "signed_in": c.user.first_sign_in_at.is_some(),
                })),
            )
                .into_response()
        }
        Err(e @ (PeopleError::InvalidEmail | PeopleError::InvalidName)) => json_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_person",
            &e.to_string(),
        ),
        Err(e @ PeopleError::OverCap) => {
            tracing::warn!(%app, "people creation cap reached");
            json_error(StatusCode::TOO_MANY_REQUESTS, "over_cap", &e.to_string())
        }
        Err(e) => unavailable(&e, "creating a person"),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListQuery {
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    signed_in: Option<bool>,
    #[serde(default)]
    origin: Option<String>,
    #[serde(default)]
    after: Option<Uuid>,
    #[serde(default)]
    limit: Option<i64>,
}

/// `GET /internal/users?role=&signed_in=&origin=&after=&limit=`: a page of active people's ids in id order, and
/// `next` (the `after` of the following page, `null` at the end). Ids only, never emails.
pub async fn list_people(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ListQuery>,
) -> Response {
    let cfg = match caller_app(&state, &headers) {
        Ok((_, c)) => c,
        Err(r) => return r,
    };
    if !cfg.list_people {
        return json_error(
            StatusCode::FORBIDDEN,
            "forbidden",
            "This app may not list people.",
        );
    }
    let max = state.config.limits.internal_users_page;
    let limit = q.limit.unwrap_or(max).clamp(1, max);
    match repo::user_ids(
        &state.db,
        q.role.as_deref(),
        q.signed_in,
        q.origin.as_deref(),
        q.after,
        limit,
    )
    .await
    {
        Ok(ids) => {
            let next = (i64::try_from(ids.len()).unwrap_or(i64::MAX) == limit)
                .then(|| ids.last().copied())
                .flatten();
            Json(serde_json::json!({ "ids": ids, "next": next })).into_response()
        }
        Err(e) => unavailable(&e, "listing people"),
    }
}

/// The calling app if it may open sessions for its devices, or the answer that refuses it.
fn device_app<'a>(state: &'a AppState, headers: &HeaderMap) -> Result<&'a str, Response> {
    let (app, cfg) = caller_app(state, headers)?;
    if cfg.device_sessions {
        return Ok(app);
    }
    Err(json_error(
        StatusCode::FORBIDDEN,
        "forbidden",
        "This app may not open sessions.",
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateSession {
    user_id: Uuid,
    /// The device's name, kept where a browser's user agent would be.
    label: String,
}

/// `POST /internal/sessions`: a native session of the calling app for this person, `201 {id}`; `404` when
/// they do not exist or are suspended. It has no refresh token: the app asks for access tokens by id.
pub async fn create_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreateSession>,
) -> Response {
    let app = match device_app(&state, &headers) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let limits = &state.config.limits;
    let label: String = req.label.chars().take(limits.user_agent_max).collect();
    let created = async {
        let active = repo::user_by_id(&state.db, req.user_id)
            .await?
            .is_some_and(|u| u.status == "active");
        if !active {
            return anyhow::Ok(None);
        }
        // Every session row has a token; this one is thrown away, so nobody can refresh with it.
        let (_, unused) = tokens::new_token().map_err(|e| anyhow::anyhow!("random: {e}"))?;
        let mut tx = state.db.begin().await?;
        let id = repo::create_session(
            &mut tx,
            &repo::NewSession {
                user_id: req.user_id,
                kind: "native",
                app_id: app,
                token_hash: &unused,
                user_agent: Some(&label),
                ip: None,
                expires_at: device_session_expiry(&state),
                everyday: true,
            },
            limits.sessions_per_user,
        )
        .await?;
        tx.commit().await?;
        Ok(Some(id))
    }
    .await;
    match created {
        Ok(Some(id)) => {
            tracing::info!(%app, user = %req.user_id, session = %id, "device session opened");
            (StatusCode::CREATED, Json(serde_json::json!({ "id": id }))).into_response()
        }
        Ok(None) => json_error(StatusCode::NOT_FOUND, "not_found", "No such active user."),
        Err(e) => unavailable(&e, "opening a device session"),
    }
}

fn device_session_expiry(state: &AppState) -> time::OffsetDateTime {
    time::OffsetDateTime::now_utc()
        + time::Duration::days(state.config.limits.native_session_lifetime_days)
}

/// `POST /internal/sessions/{id}/token`: an access token of one of the app's own device sessions, which it
/// also keeps alive; `404` when the session has ended.
pub async fn session_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    let app = match device_app(&state, &headers) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let token = async {
        if !repo::extend_native_session(&state.db, id, app, device_session_expiry(&state)).await? {
            return anyhow::Ok(None);
        }
        repo::live_session_by_id(&state.db, id, &state.config.default_roles)
            .await?
            .map(|s| crate::oauth::sign_access(&state, &s))
            .transpose()
    }
    .await;
    match token {
        Ok(Some(access_token)) => Json(serde_json::json!({
            "access_token": access_token,
            "expires_in": state.config.limits.access_token_ttl_secs,
        }))
        .into_response(),
        Ok(None) => json_error(StatusCode::NOT_FOUND, "not_found", "The session has ended."),
        Err(e) => unavailable(&e, "issuing a device's token"),
    }
}

/// `DELETE /internal/sessions/{id}`: ends one of the app's own device sessions at once.
pub async fn end_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    let app = match device_app(&state, &headers) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match repo::revoke_native_session(&state.db, id, app).await {
        Ok(true) => {
            state.cache.evict_session(id);
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => json_error(StatusCode::NOT_FOUND, "not_found", "No such session."),
        Err(e) => unavailable(&e, "ending a device session"),
    }
}
