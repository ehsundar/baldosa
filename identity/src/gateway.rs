//! The gateway's `forward_auth` target (identity/docs/identity.md §6): `GET /verify?app=<id>[&require=1]`
//! on the internal listener.
//!
//! Caddy sends every app request's headers here first. A bearer access token (the web's or a native
//! app's, ADR-0042) is resolved to a user; the answer's `X-Auth-*` headers are copied onto the request the
//! app receives. Anonymous requests get 200 without them (the app decides what a visitor may do) unless
//! `require=1`. A bad token is 401, so clients refresh. Cookies are never read.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::{
    extract::{Query, State},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    app::{AppState, bearer, json_error},
    repo::{self, LiveSession},
    tokens,
    web::WEB_CLIENT,
};

/// Headers set on the app's request. The gateway strips any a client sent itself.
pub const USER_ID: &str = "x-auth-user-id";
pub const SESSION_ID: &str = "x-auth-session-id";
pub const EMAIL: &str = "x-auth-email";
/// Percent-encoded UTF-8.
pub const NAME: &str = "x-auth-name";
pub const PICTURE: &str = "x-auth-picture";
/// The permission patterns the user's roles grant in the app being verified (ADR-0023),
/// comma-separated and sorted; absent when there are none.
pub const PERMISSIONS: &str = "x-auth-permissions";
/// The path that the app will get. Caddy's `forward_auth` sets it, whatever the client sent.
const FORWARDED_URI: &str = "x-forwarded-uri";

/// In-process cache of live sessions, by id.
pub struct VerifyCache {
    ttl: Duration,
    max: usize,
    map: Mutex<HashMap<Uuid, (LiveSession, Instant)>>,
}

impl VerifyCache {
    pub fn new(ttl: Duration, max: usize) -> Self {
        Self {
            ttl,
            max,
            map: Mutex::new(HashMap::new()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, (LiveSession, Instant)>> {
        self.map.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn get(&self, id: Uuid) -> Option<LiveSession> {
        let now = OffsetDateTime::now_utc();
        self.lock()
            .get(&id)
            .filter(|(s, at)| at.elapsed() < self.ttl && s.expires_at > now)
            .map(|(s, _)| s.clone())
    }

    fn put(&self, s: LiveSession) {
        let mut map = self.lock();
        if map.len() >= self.max {
            let ttl = self.ttl;
            map.retain(|_, (_, at)| at.elapsed() < ttl);
            if map.len() >= self.max {
                map.clear();
            }
        }
        map.insert(s.session_id, (s, Instant::now()));
    }

    pub fn evict_session(&self, id: Uuid) {
        self.lock().remove(&id);
    }

    pub fn evict_user(&self, id: Uuid) {
        self.lock().retain(|_, (s, _)| s.user_id != id);
    }
}

#[derive(Debug, Deserialize)]
pub struct VerifyQuery {
    pub app: String,
    #[serde(default)]
    pub require: Option<String>,
}

pub async fn verify(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<VerifyQuery>,
) -> Response {
    if state.config.app(&q.app).is_none() {
        tracing::error!(app = %q.app, "gateway asked to verify for an unknown app: check the Caddyfile");
        return json_error(
            StatusCode::FORBIDDEN,
            "unknown_app",
            "This app is not registered.",
        );
    }
    let required = matches!(q.require.as_deref(), Some("1" | "true"));
    let resolved = match bearer(&headers) {
        Some(token) => {
            match by_bearer(&state, &q.app, token, for_devices(&state, &q.app, &headers)).await {
                Ok(Some(s)) => Some(s),
                Ok(None) => {
                    return json_error(
                        StatusCode::UNAUTHORIZED,
                        "invalid_token",
                        "The access token is invalid or expired.",
                    );
                }
                Err(e) => return unavailable(&e),
            }
        }
        None => None,
    };
    match resolved {
        Some((s, by)) => {
            let permissions = match by {
                By::Person => state.config.permissions_for(&s.roles, &q.app),
                By::Device => state.config.device_permissions_for(&s.person_roles, &q.app),
            };
            (StatusCode::OK, identity_headers(&s, &permissions)).into_response()
        }
        None if required => json_error(
            StatusCode::UNAUTHORIZED,
            "unauthenticated",
            "Sign in first.",
        ),
        None => StatusCode::OK.into_response(),
    }
}

fn unavailable(e: &sqlx::Error) -> Response {
    tracing::warn!(error = %e, "verify: database unavailable");
    json_error(
        StatusCode::SERVICE_UNAVAILABLE,
        "unavailable",
        "Try again shortly.",
    )
}

fn identity_headers(s: &LiveSession, permissions: &[String]) -> HeaderMap {
    let mut h = HeaderMap::new();
    let mut put = |name: &'static str, value: String| {
        if let Ok(v) = HeaderValue::from_str(&tokens::header_safe(&value)) {
            h.insert(HeaderName::from_static(name), v);
        }
    };
    put(USER_ID, s.user_id.to_string());
    put(SESSION_ID, s.session_id.to_string());
    put(EMAIL, s.email.clone());
    if let Some(n) = &s.name {
        put(NAME, n.clone());
    }
    if let Some(p) = &s.picture_url {
        put(PICTURE, p.clone());
    }
    if !permissions.is_empty() {
        put(PERMISSIONS, permissions.join(","));
    }
    h
}

/// Is this one of the few calls that `app` has for devices, `/v1/device/…` of its API? The gateway says what was asked
/// for, as the app will see it: without the prefix (`uri` runs before `forward_auth` in platform/caddy/snippets.caddy).
fn for_devices(state: &AppState, app: &str, headers: &HeaderMap) -> bool {
    let uri = headers
        .get(FORWARDED_URI)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let path = uri.split('?').next().unwrap_or_default();
    state.config.app(app).is_some_and(|a| {
        !a.device_permissions.is_empty()
            && path.starts_with("/v1/device/")
            && !path.contains("..")
            && !path.contains('%')
    })
}

/// Who is holding the access token.
enum By {
    Person,
    /// Another app's device, which gets only this app's `device_permissions`.
    Device,
}

/// The session behind an access token used in `app`: the web's (any app), this native app's own, or one that another
/// app opened on its device (ADR-0059), for the calls `app` has for devices.
async fn by_bearer(
    state: &AppState,
    app: &str,
    token: &str,
    for_devices: bool,
) -> Result<Option<(LiveSession, By)>, sqlx::Error> {
    if let Some(s) = web_session(state, token).await? {
        return Ok(Some((s, By::Person)));
    }
    if let Some(s) = native_session(state, app, token).await? {
        return Ok(Some((s, By::Person)));
    }
    if for_devices {
        for (id, _) in state.config.apps.iter().filter(|(_, a)| a.device_sessions) {
            if let Some(s) = native_session(state, id, token).await? {
                return Ok(Some((s, By::Device)));
            }
        }
    }
    Ok(None)
}

async fn native_session(
    state: &AppState,
    app: &str,
    token: &str,
) -> Result<Option<LiveSession>, sqlx::Error> {
    Ok(session_for(state, app, token)
        .await?
        .filter(|s| s.kind == "native" && s.app_id == app))
}

/// The live web session behind an access token of the web's.
pub async fn web_session(
    state: &AppState,
    token: &str,
) -> Result<Option<LiveSession>, sqlx::Error> {
    Ok(session_for(state, WEB_CLIENT, token)
        .await?
        .filter(|s| s.kind == "browser"))
}

/// The live session a valid access token for `audience` names. A cached entry is only ever stored after a
/// database read, so roles and status are at most `verify_cache_secs` old however busy the person is.
async fn session_for(
    state: &AppState,
    audience: &str,
    token: &str,
) -> Result<Option<LiveSession>, sqlx::Error> {
    let Some(claims) = state
        .signer
        .verify(token, &state.config.issuer(), audience, 0)
    else {
        return Ok(None);
    };
    let Ok(sid) = claims.sid.parse::<Uuid>() else {
        return Ok(None);
    };
    let session = match state.cache.get(sid) {
        Some(s) => Some(s),
        None => {
            let s = repo::live_session_by_id(&state.db, sid, &state.config.default_roles).await?;
            if let Some(s) = &s {
                state.cache.put(s.clone());
            }
            s
        }
    };
    Ok(session.filter(|s| s.user_id.to_string() == claims.sub))
}
