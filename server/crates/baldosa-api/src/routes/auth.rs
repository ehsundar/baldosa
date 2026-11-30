//! Auth endpoints (`docs/06-api.md` §2.2, `docs/07-auth.md`).
//!
//! | Method | Path | |
//! |---|---|---|
//! | POST | `/v1/auth/nonce` | `{}` → `{nonce, expires_at}`: a single-use sign-in nonce |
//! | POST | `/v1/auth/google` | `{id_token, nonce?, client}` → `SignInResponse` (+ cookie on web, `session_token` on iOS); `nonce` required for `web` |
//! | POST | `/v1/auth/dev` | `{email, display_name?, admin?, client?}` → same; only routed when `dev_auth` is on |
//! | POST | `/v1/auth/logout` (alias `/v1/auth/sign-out`) | Ends the current session; 204 |
//! | GET | `/v1/auth/session` | The signed-in user, or 401 |

use axum::{
    Json,
    extract::State,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;

use crate::{
    app::AppState,
    auth::{
        self, MaybeUser, User,
        google::VerifyError,
        nonce,
        session::{ClientKind, UserView, clear_cookie, session_cookie},
    },
    error::{ApiError, ApiJson},
    repo::{sessions, users::User as UserRecord},
};

/// `POST /v1/auth/google` body.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct GoogleSignIn {
    /// The Google ID token (JWT) from Google Identity Services or GoogleSignIn-iOS.
    pub id_token: String,
    /// A nonce from `POST /v1/auth/nonce` that the client passed to Google. Required for `web`;
    /// optional for `ios`. When sent, the token's `nonce` claim must equal it, and it is consumed:
    /// unknown, expired or already used nonces are refused (401).
    #[serde(default)]
    pub nonce: Option<String>,
    /// `web` → session cookie; `ios` → `session_token` in the body.
    pub client: ClientKind,
}

/// `POST /v1/auth/dev` body (local development only).
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DevSignIn {
    pub email: String,
    /// Used when the user is created.
    #[serde(default)]
    pub display_name: Option<String>,
    /// Sign in as an admin (besides `auth.admin_emails`).
    #[serde(default)]
    pub admin: bool,
    /// Defaults to `web`.
    #[serde(default)]
    pub client: Option<ClientKind>,
}

/// A successful sign-in.
#[derive(Debug, Serialize, ToSchema)]
pub struct SignInResponse {
    pub user: UserView,
    /// When the session expires unless it is used (sessions slide).
    #[serde(with = "time::serde::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub expires_at: OffsetDateTime,
    /// Native clients only (`client: "ios"`): send as `Authorization: Bearer <token>`. Web clients get
    /// the `baldosa_session` cookie instead and never see the token.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_token: Option<String>,
}

/// A single-use sign-in nonce.
#[derive(Debug, Serialize, ToSchema)]
pub struct NonceResponse {
    /// Pass to Google Identity Services (`nonce`), then send with the ID token.
    pub nonce: String,
    /// The nonce is refused after this time.
    #[serde(with = "time::serde::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub expires_at: OffsetDateTime,
}

/// The current session.
#[derive(Debug, Serialize, ToSchema)]
pub struct SessionResponse {
    pub user: UserView,
    #[serde(with = "time::serde::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub expires_at: OffsetDateTime,
}

/// Issues a short-lived, single-use nonce for Google sign-in (`docs/07-auth.md` §2). A `POST`, so the
/// CSRF rule applies and nothing caches it.
#[utoipa::path(
    post,
    path = "/v1/auth/nonce",
    tag = "auth",
    params(("X-Baldosa-Client" = String, Header, description = "Required unless a bearer token is sent (CSRF)")),
    responses(
        (status = 200, description = "A fresh nonce", body = NonceResponse),
        (status = 403, description = "Missing X-Baldosa-Client", body = crate::error::ErrorBody),
    )
)]
pub async fn post_nonce(State(state): State<AppState>) -> Result<Response, ApiError> {
    let issued = nonce::issue(&state.db, &state.config).await?;
    Ok((
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(NonceResponse {
            nonce: issued.nonce,
            expires_at: issued.expires_at,
        }),
    )
        .into_response())
}

/// Sign in with a Google ID token.
#[utoipa::path(
    post,
    path = "/v1/auth/google",
    tag = "auth",
    request_body = GoogleSignIn,
    params(("X-Baldosa-Client" = String, Header, description = "Required unless a bearer token is sent (CSRF)")),
    responses(
        (status = 200, description = "Signed in; web clients also get Set-Cookie: baldosa_session", body = SignInResponse),
        (status = 400, description = "Malformed body, or a web sign-in without a nonce", body = crate::error::ErrorBody),
        (status = 401, description = "Invalid, expired or unverified ID token; unknown, expired or reused nonce", body = crate::error::ErrorBody),
        (status = 403, description = "Suspended account or missing X-Baldosa-Client", body = crate::error::ErrorBody),
        (status = 503, description = "Google sign-in not configured or Google's keys unavailable", body = crate::error::ErrorBody),
    )
)]
pub async fn post_google(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<GoogleSignIn>,
) -> Result<Response, ApiError> {
    if body.client == ClientKind::Web
        && state.google.is_configured()
        && body.nonce.as_deref().is_none_or(str::is_empty)
    {
        return Err(ApiError::InvalidRequest(
            "web sign-in needs a nonce from POST /v1/auth/nonce".to_owned(),
        ));
    }
    let identity = state
        .google
        .verify(&body.id_token, body.nonce.as_deref())
        .await
        .map_err(|err| match err {
            VerifyError::NotConfigured => {
                ApiError::Unavailable("Google sign-in is not configured.")
            }
            VerifyError::Jwks(cause) => {
                tracing::warn!(%cause, "Google JWKS unavailable");
                ApiError::Unavailable("Google sign-in is unavailable. Try again shortly.")
            }
            VerifyError::Invalid(cause) => {
                tracing::info!(%cause, "Google ID token refused");
                ApiError::Unauthenticated
            }
        })?;
    // A token minted for a nonce is only accepted with it (so a captured web token cannot be
    // replayed as `client: "ios"` without one).
    if identity.nonce.is_some() && body.nonce.is_none() {
        tracing::info!("Google ID token bound to a nonce sent without it");
        return Err(ApiError::Unauthenticated);
    }
    // Consume the nonce, so the token cannot be replayed.
    if let Some(n) = body.nonce.as_deref()
        && !nonce::consume(&state.db, n).await?
    {
        tracing::info!("Google sign-in with an unknown, expired or used nonce refused");
        return Err(ApiError::Unauthenticated);
    }
    let user = auth::sign_in_google(&state.db, &state.config, &identity).await?;
    start_session(&state, &user, body.client).await
}

/// Dev-only sign-in by email (no password). Routed only when `dev_auth` is enabled, which production
/// refuses at start-up.
#[utoipa::path(
    post,
    path = "/v1/auth/dev",
    tag = "auth",
    request_body = DevSignIn,
    responses(
        (status = 200, description = "Signed in", body = SignInResponse),
        (status = 400, description = "Malformed email", body = crate::error::ErrorBody),
        (status = 404, description = "dev_auth is off", body = crate::error::ErrorBody),
    )
)]
pub async fn post_dev(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<DevSignIn>,
) -> Result<Response, ApiError> {
    let user = auth::sign_in_dev(
        &state.db,
        &state.config,
        &body.email,
        body.display_name.as_deref(),
        body.admin,
    )
    .await?;
    start_session(&state, &user, body.client.unwrap_or(ClientKind::Web)).await
}

async fn start_session(
    state: &AppState,
    user: &UserRecord,
    client: ClientKind,
) -> Result<Response, ApiError> {
    let session = state.sessions.create(&state.db, user.id, client).await?;
    let mut body = SignInResponse {
        user: UserView::from(user),
        expires_at: session.expires_at,
        session_token: None,
    };
    tracing::info!(user = %user.id, client = client.as_str(), "signed in");
    Ok(match client {
        ClientKind::Web => {
            let cookie = session_cookie(&state.config, &session.token, state.sessions.lifetime())?;
            ([(header::SET_COOKIE, cookie)], Json(body)).into_response()
        }
        ClientKind::Ios => {
            body.session_token = Some(session.token);
            Json(body).into_response()
        }
    })
}

/// Ends the current session (cookie or bearer) and clears the cookie. Idempotent.
#[utoipa::path(
    post,
    path = "/v1/auth/logout",
    tag = "auth",
    responses((status = 204, description = "Signed out (also when there was no session)"))
)]
pub async fn post_logout(
    State(state): State<AppState>,
    MaybeUser(viewer): MaybeUser,
) -> Result<Response, ApiError> {
    if let Some(user) = viewer {
        sessions::delete(&state.db, user.user_id, user.session_id).await?;
        state.sessions.evict_session(user.session_id);
    }
    Ok((
        StatusCode::NO_CONTENT,
        [(header::SET_COOKIE, clear_cookie(&state.config)?)],
    )
        .into_response())
}

/// Who is signed in. The web client cannot read its `HttpOnly` cookie, so the shell asks here.
#[utoipa::path(
    get,
    path = "/v1/auth/session",
    tag = "auth",
    responses(
        (status = 200, description = "Signed in", body = SessionResponse),
        (status = 401, description = "Not signed in", body = crate::error::ErrorBody),
    )
)]
pub async fn get_session(User(user): User) -> Json<SessionResponse> {
    Json(SessionResponse {
        user: UserView::from(&user),
        expires_at: user.expires_at,
    })
}
