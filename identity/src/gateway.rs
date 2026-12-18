//! The gateway's `forward_auth` target (identity/docs/identity.md §6): `GET /verify?app=<id>[&require=1]`
//! on the internal listener.
//!
//! Caddy sends every app request's headers here first. A bearer access token (native apps) or the
//! single sign-on cookie (browsers) is resolved to a user; the answer's `X-Auth-*` headers are copied
//! onto the request the app receives. Anonymous requests get 200 without them (the app decides what a
//! visitor may do) unless `require=1`. A bad bearer token is 401, so native apps refresh.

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
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    app::{AppState, SESSION_COOKIE, bearer, json_error, read_cookies},
    repo::{self, LiveSession},
    tokens,
};

/// Headers set on the app's request. The gateway strips any a client sent itself.
pub const USER_ID: &str = "x-auth-user-id";
pub const SESSION_ID: &str = "x-auth-session-id";
pub const EMAIL: &str = "x-auth-email";
/// Percent-encoded UTF-8.
pub const NAME: &str = "x-auth-name";
pub const PICTURE: &str = "x-auth-picture";
/// `cookie` or `bearer`: apps keep their CSRF rule for cookie-authenticated writes.
pub const VIA: &str = "x-auth-via";
/// The permission patterns the user's roles grant in the app being verified (ADR-0023),
/// comma-separated and sorted; absent when there are none.
pub const PERMISSIONS: &str = "x-auth-permissions";

/// In-process cache of resolved sessions, keyed by a hash of the credential.
pub struct VerifyCache {
    ttl: Duration,
    max: usize,
    map: Mutex<HashMap<[u8; 32], (LiveSession, Instant)>>,
}

impl VerifyCache {
    pub fn new(ttl: Duration, max: usize) -> Self {
        Self {
            ttl,
            max,
            map: Mutex::new(HashMap::new()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<[u8; 32], (LiveSession, Instant)>> {
        self.map.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn get(&self, key: &[u8; 32]) -> Option<LiveSession> {
        let now = OffsetDateTime::now_utc();
        self.lock()
            .get(key)
            .filter(|(s, at)| at.elapsed() < self.ttl && s.expires_at > now)
            .map(|(s, _)| s.clone())
    }

    fn put(&self, key: [u8; 32], s: LiveSession) {
        let mut map = self.lock();
        if map.len() >= self.max {
            let ttl = self.ttl;
            map.retain(|_, (_, at)| at.elapsed() < ttl);
            if map.len() >= self.max {
                map.clear();
            }
        }
        map.insert(key, (s, Instant::now()));
    }

    pub fn evict_session(&self, id: Uuid) {
        self.lock().retain(|_, (s, _)| s.session_id != id);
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
        Some(token) => match by_bearer(&state, &q.app, token).await {
            Ok(Some(s)) => Some((s, "bearer")),
            Ok(None) => {
                return json_error(
                    StatusCode::UNAUTHORIZED,
                    "invalid_token",
                    "The access token is invalid or expired.",
                );
            }
            Err(e) => return unavailable(&e),
        },
        None => match by_cookie(&state, &headers).await {
            Ok(s) => s.map(|s| (s, "cookie")),
            Err(e) => return unavailable(&e),
        },
    };
    match resolved {
        Some((s, via)) => {
            let permissions = state.config.permissions_for(&s.roles, &q.app);
            (StatusCode::OK, identity_headers(&s, via, &permissions)).into_response()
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

fn identity_headers(s: &LiveSession, via: &'static str, permissions: &[String]) -> HeaderMap {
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
    put(VIA, via.to_owned());
    if !permissions.is_empty() {
        put(PERMISSIONS, permissions.join(","));
    }
    h
}

async fn by_bearer(
    state: &AppState,
    app: &str,
    token: &str,
) -> Result<Option<LiveSession>, sqlx::Error> {
    let config = &state.config;
    let Some(claims) = state.signer.verify(token, &config.issuer(), app, 0) else {
        return Ok(None);
    };
    let Ok(sid) = claims.sid.parse::<Uuid>() else {
        return Ok(None);
    };
    let key: [u8; 32] = Sha256::digest(format!("sid:{sid}").as_bytes()).into();
    let session = match state.cache.get(&key) {
        Some(s) => Some(s),
        None => {
            let s = repo::live_session_by_id(&state.db, sid).await?;
            if let Some(s) = &s {
                state.cache.put(key, s.clone());
            }
            s
        }
    };
    Ok(session
        .filter(|s| s.kind == "native" && s.app_id == app && s.user_id.to_string() == claims.sub))
}

async fn by_cookie(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Option<LiveSession>, sqlx::Error> {
    let config = &state.config;
    for token in read_cookies(config, headers, SESSION_COOKIE) {
        let key = tokens::hash(&token);
        // A cached entry is only ever stored after a database read, so it is at most
        // `verify_cache_secs` old: re-storing it on every hit would keep a busy person's roles and
        // status from ever being read again.
        let (session, fresh) = match state.cache.get(&key) {
            Some(s) => (Some(s), false),
            None => (
                repo::live_session_by_token(&state.db, "browser", &key).await?,
                true,
            ),
        };
        let Some(mut s) = session else { continue };
        let mut renewed = false;
        let now = OffsetDateTime::now_utc();
        if now - s.last_seen_at >= time::Duration::seconds(config.limits.session_renew_after_secs) {
            let expires = now + time::Duration::days(config.limits.session_lifetime_days);
            if !repo::renew_session(&state.db, s.session_id, expires).await? {
                state.cache.evict_session(s.session_id);
                continue;
            }
            s.expires_at = expires;
            s.last_seen_at = now;
            renewed = true;
        }
        if fresh {
            state.cache.put(key, s.clone());
        } else if renewed {
            // The renewed expiry is in the database; the next request reads it with the rest.
            state.cache.evict_session(s.session_id);
        }
        return Ok(Some(s));
    }
    Ok(None)
}
