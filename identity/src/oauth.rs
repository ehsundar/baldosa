//! OAuth 2.0 authorisation code with PKCE (public clients, RFC 7636 / RFC 8252), short-lived EdDSA access
//! tokens and rotating refresh tokens, for the web (one client, `web`, for every app on the origin) and
//! native apps (a client per app): identity/docs/identity.md §4 and §6, ADR-0042.

use axum::{
    Form, Json,
    extract::{Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
};
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{
    app::{AppState, Meta, PageError, json_error},
    repo::{self, LiveSession, NewFlow, NewSession, Refresh},
    signing::AccessClaims,
    tokens,
    web::{WEB_CLIENT, redirect_with, start_flow},
};

#[derive(Debug, Deserialize)]
pub struct AuthorizeQuery {
    pub client_id: String,
    /// The web only: the app being signed in to (its name and sign-in methods).
    #[serde(default)]
    pub app: Option<String>,
    pub redirect_uri: String,
    /// Straight to one way of signing in (`google`, `email`), where the app offers it.
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub response_type: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub code_challenge: Option<String>,
    #[serde(default)]
    pub code_challenge_method: Option<String>,
}

/// `GET /auth/authorize`: sign-in for the web (from `/auth/login`'s script) and for native apps in the
/// system browser (ASWebAuthenticationSession). The
/// redirect URI must be registered exactly; only then are errors sent back to it.
pub async fn authorize(
    State(state): State<AppState>,
    Query(q): Query<AuthorizeQuery>,
) -> Result<Response, PageError> {
    let config = &state.config;
    let web = q.client_id == WEB_CLIENT;
    let app_id = if web {
        q.app.as_deref().unwrap_or_default()
    } else {
        &q.client_id
    };
    let app = config
        .app(app_id)
        .ok_or_else(|| PageError::BadRequest("Unknown app.".into()))?;
    let registered = if web {
        q.redirect_uri == config.web_redirect_uri()
    } else {
        app.redirect_uris.contains(&q.redirect_uri)
    };
    if !registered {
        return Err(PageError::BadRequest(
            "That redirect address is not registered for this app.".into(),
        ));
    }
    let client_state = q.state.as_deref().filter(|s| !s.is_empty());
    let fail = |error: &str| -> Result<Response, PageError> {
        redirect_with(&q.redirect_uri, &[("error", error)], client_state)
            .map(|u| Redirect::to(&u).into_response())
            .ok_or_else(|| PageError::BadRequest("The app's redirect address is invalid.".into()))
    };
    if q.response_type.as_deref() != Some("code") {
        return fail("unsupported_response_type");
    }
    let challenge = q.code_challenge.as_deref().unwrap_or_default();
    if q.code_challenge_method.as_deref() != Some("S256")
        || !tokens::valid_challenge(challenge)
        || client_state.is_some_and(|s| s.len() > config.limits.state_max)
    {
        return fail("invalid_request");
    }
    let flow = NewFlow {
        app_id,
        redirect_uri: &q.redirect_uri,
        client_state,
        code_challenge: challenge,
    };
    start_flow(&state, app, &flow, q.method.as_deref()).await
}

#[derive(Debug, Deserialize)]
pub struct TokenForm {
    pub grant_type: String,
    pub client_id: String,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub redirect_uri: Option<String>,
    #[serde(default)]
    pub code_verifier: Option<String>,
    #[serde(default)]
    pub refresh_token: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TokenUser {
    pub id: Uuid,
    pub email: String,
    pub name: Option<String>,
    pub picture: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TokenResponse {
    pub access_token: String,
    pub token_type: String,
    pub expires_in: i64,
    pub refresh_token: String,
    pub user: TokenUser,
}

/// `POST /auth/token` (form): `authorization_code` (+ PKCE verifier) or `refresh_token` (rotated; a
/// replayed one revokes the session, except within `limits.refresh_reuse_grace_secs`: an answer lost
/// on the way, a page closed at the wrong moment).
pub async fn token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(f): Form<TokenForm>,
) -> Response {
    match token_inner(&state, &headers, f).await {
        Ok(r) => r,
        Err(TokenError::Grant(why)) => {
            tracing::info!(%why, "token request refused");
            json_error(StatusCode::BAD_REQUEST, "invalid_grant", why)
        }
        Err(TokenError::Request(why)) => {
            json_error(StatusCode::BAD_REQUEST, "invalid_request", why)
        }
        Err(TokenError::Internal(e)) => {
            tracing::error!(error = ?e, "token endpoint");
            json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "server_error",
                "Try again.",
            )
        }
    }
}

enum TokenError {
    Grant(&'static str),
    Request(&'static str),
    Internal(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for TokenError {
    fn from(e: E) -> Self {
        Self::Internal(e.into())
    }
}

async fn token_inner(
    state: &AppState,
    headers: &HeaderMap,
    f: TokenForm,
) -> Result<Response, TokenError> {
    let config = &state.config;
    let limits = &config.limits;
    let web = f.client_id == WEB_CLIENT;
    let (kind, lifetime_days) = if web {
        ("browser", limits.session_lifetime_days)
    } else if config.app(&f.client_id).is_some() {
        ("native", limits.native_session_lifetime_days)
    } else {
        return Err(TokenError::Grant("unknown client"));
    };
    let now = OffsetDateTime::now_utc();
    let expires_at = now + Duration::days(lifetime_days);
    let (refresh, refresh_hash) =
        tokens::new_token().map_err(|e| anyhow::anyhow!("random: {e}"))?;
    let session = match f.grant_type.as_str() {
        "authorization_code" => {
            let (Some(code), Some(redirect_uri), Some(verifier)) =
                (f.code, f.redirect_uri, f.code_verifier)
            else {
                return Err(TokenError::Request(
                    "code, redirect_uri and code_verifier are required",
                ));
            };
            let Some(c) = repo::take_code(&state.db, &tokens::hash(&code)).await? else {
                return Err(TokenError::Grant("unknown, expired or used code"));
            };
            let issued_to_client = if web {
                c.redirect_uri == config.web_redirect_uri()
            } else {
                c.app_id == f.client_id && c.redirect_uri != config.web_redirect_uri()
            };
            if !issued_to_client || c.redirect_uri != redirect_uri {
                return Err(TokenError::Grant(
                    "code issued to another client or redirect",
                ));
            }
            if !tokens::pkce_matches(&verifier, &c.code_challenge) {
                return Err(TokenError::Grant("PKCE verifier does not match"));
            }
            let meta = Meta::from_headers(config, headers);
            let mut tx = state.db.begin().await?;
            let id = repo::create_session(
                &mut tx,
                &NewSession {
                    user_id: c.user_id,
                    kind,
                    app_id: &c.app_id,
                    token_hash: &refresh_hash,
                    user_agent: meta.user_agent.as_deref(),
                    ip: meta.ip.as_deref(),
                    expires_at,
                    everyday: c.everyday,
                },
                limits.sessions_per_user,
            )
            .await?;
            tx.commit().await?;
            repo::live_session_by_id(&state.db, id, &config.default_roles)
                .await?
                .ok_or(TokenError::Grant("account unavailable"))?
        }
        "refresh_token" => {
            let Some(old) = f.refresh_token else {
                return Err(TokenError::Request("refresh_token is required"));
            };
            match repo::rotate_refresh(
                &state.db,
                kind,
                (!web).then_some(f.client_id.as_str()),
                &tokens::hash(&old),
                &refresh_hash,
                expires_at,
                limits.refresh_reuse_grace_secs,
                &config.default_roles,
            )
            .await?
            {
                Refresh::Rotated(s) => *s,
                Refresh::Reused => {
                    tracing::warn!(app = %f.client_id, "refresh token replayed: session revoked");
                    return Err(TokenError::Grant("refresh token already used; signed out"));
                }
                Refresh::Invalid => {
                    return Err(TokenError::Grant("unknown or expired refresh token"));
                }
            }
        }
        _ => return Err(TokenError::Request("unsupported grant_type")),
    };
    let access = sign_access(state, &session)?;
    Ok((
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(TokenResponse {
            access_token: access,
            token_type: "Bearer".into(),
            expires_in: limits.access_token_ttl_secs,
            refresh_token: refresh,
            user: TokenUser {
                id: session.user_id,
                email: session.email,
                name: session.name,
                picture: session.picture_url,
            },
        }),
    )
        .into_response())
}

/// The access token of a live session.
pub(crate) fn sign_access(state: &AppState, s: &LiveSession) -> anyhow::Result<String> {
    let now = OffsetDateTime::now_utc().unix_timestamp();
    Ok(state.signer.sign(&AccessClaims {
        iss: state.config.issuer(),
        sub: s.user_id.to_string(),
        aud: if s.kind == "browser" {
            WEB_CLIENT.to_owned()
        } else {
            s.app_id.clone()
        },
        iat: now,
        exp: now + state.config.limits.access_token_ttl_secs,
        sid: s.session_id.to_string(),
    })?)
}

/// `GET /auth/.well-known/jwks.json`.
pub async fn jwks(State(state): State<AppState>) -> Response {
    (
        [(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=300"),
        )],
        Json(state.signer.jwks().clone()),
    )
        .into_response()
}

/// `GET /auth/.well-known/oauth-authorization-server` (RFC 8414).
pub async fn metadata(State(state): State<AppState>) -> Response {
    let issuer = state.config.issuer();
    Json(serde_json::json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/authorize"),
        "token_endpoint": format!("{issuer}/token"),
        "jwks_uri": format!("{issuer}/.well-known/jwks.json"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
    }))
    .into_response()
}
