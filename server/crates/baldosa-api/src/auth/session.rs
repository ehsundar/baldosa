//! Server-issued sessions (`docs/07-auth.md` §2–4): opaque tokens, the session cookie, the request
//! middleware (session resolution, sliding renewal, CSRF rule) and the `MaybeUser` / `User` / `Admin`
//! extractors.
//!
//! - Token: 32 random bytes, base64url without padding. Only its SHA-256 is stored.
//! - Web: `baldosa_session` cookie (`HttpOnly; SameSite=Lax; Path=/`, `Secure` in production, `Domain`
//!   from `auth.session_cookie_domain`). Native: `Authorization: Bearer <token>`. Bearer wins if both.
//! - Sliding: a session used more than `auth.session_renew_after_secs` after its last renewal gets
//!   `expires_at = now + limits.api.session_lifetime_days` (and the cookie is re-sent).
//! - Look-ups are cached in-process for `auth.session_cache_secs`; sign-out evicts at once here.
//! - CSRF: a state-changing request (anything but `GET`/`HEAD`/`OPTIONS`) without a bearer token must
//!   carry a non-empty `X-Baldosa-Client` header, which a cross-site form cannot send and a cross-site
//!   `fetch` cannot send without passing the CORS preflight; otherwise 403.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::{
    extract::{FromRequestParts, Request, State},
    http::{HeaderMap, HeaderValue, Method, header, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    app::AppState,
    config::{Config, Environment, SECS_PER_DAY},
    error::ApiError,
    repo::{
        sessions,
        users::{Role, User as UserRecord},
    },
    routes::health::DATABASE_UNAVAILABLE,
};

/// Name of the web session cookie.
pub const COOKIE_NAME: &str = "baldosa_session";
/// The CSRF header every non-bearer state-changing request must carry (`docs/07-auth.md` §2).
pub const CSRF_HEADER: &str = "x-baldosa-client";
/// Random bytes in a session token.
const TOKEN_BYTES: usize = 32;

/// Which client a session was issued to (`sessions.client`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClientKind {
    /// Cookie session.
    Web,
    /// Bearer token in the response body.
    Ios,
}

impl ClientKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Ios => "ios",
        }
    }
}

/// How the request authenticated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Cookie,
    Bearer,
}

/// The signed-in user behind a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionUser {
    pub session_id: Uuid,
    pub user_id: Uuid,
    pub email: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub role: Role,
    pub expires_at: OffsetDateTime,
}

impl SessionUser {
    pub fn is_admin(&self) -> bool {
        self.role == Role::Admin
    }
}

/// Request extension set by [`middleware`].
#[derive(Debug, Clone, Default)]
pub struct Viewer(pub Option<SessionUser>);

/// A new session token and its SHA-256.
pub fn new_token() -> Result<(String, [u8; 32]), getrandom::Error> {
    let mut bytes = [0u8; TOKEN_BYTES];
    getrandom::fill(&mut bytes)?;
    let token = URL_SAFE_NO_PAD.encode(bytes);
    let hash = hash_token(&token);
    Ok((token, hash))
}

pub fn hash_token(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

struct Cached {
    user: SessionUser,
    last_seen_at: OffsetDateTime,
    cached_at: Instant,
}

/// Session creation, resolution (with an in-process cache) and eviction.
pub struct SessionStore {
    cache: Mutex<HashMap<[u8; 32], Cached>>,
    ttl: Duration,
    max_entries: usize,
    renew_after: time::Duration,
    lifetime: time::Duration,
    cap: u32,
}

/// A freshly created session.
#[derive(Debug, Clone)]
pub struct NewSession {
    pub token: String,
    pub session_id: Uuid,
    pub expires_at: OffsetDateTime,
}

impl SessionStore {
    pub fn new(config: &Config) -> Self {
        let lifetime_secs = u64::from(config.limits.api.session_lifetime_days) * SECS_PER_DAY;
        Self {
            cache: Mutex::new(HashMap::new()),
            ttl: Duration::from_secs(config.auth.session_cache_secs),
            max_entries: config.auth.session_cache_max_entries,
            renew_after: secs(config.auth.session_renew_after_secs),
            lifetime: secs(lifetime_secs),
            cap: config.limits.api.sessions_per_user,
        }
    }

    pub fn lifetime(&self) -> time::Duration {
        self.lifetime
    }

    /// Creates a session for `user` (evicting the oldest beyond the per-user cap).
    pub async fn create(
        &self,
        db: &PgPool,
        user: Uuid,
        client: ClientKind,
    ) -> Result<NewSession, ApiError> {
        let (token, hash) = new_token().map_err(|e| ApiError::Internal(anyhow::anyhow!(e)))?;
        let expires_at = whole_seconds(OffsetDateTime::now_utc() + self.lifetime);
        let mut tx = db.begin().await?;
        let session_id =
            sessions::create(&mut tx, user, &hash, client.as_str(), expires_at, self.cap).await?;
        tx.commit().await?;
        // Evicted sessions may be cached: drop the user's entries so they stop working here at once.
        self.evict_user(user);
        Ok(NewSession {
            token,
            session_id,
            expires_at,
        })
    }

    /// The user behind `token`, and whether the session was just renewed.
    pub async fn resolve(
        &self,
        db: &PgPool,
        token: &str,
    ) -> Result<Option<(SessionUser, bool)>, sqlx::Error> {
        let hash = hash_token(token);
        let now = OffsetDateTime::now_utc();
        let cached = self.lock().get(&hash).and_then(|c| {
            (c.cached_at.elapsed() < self.ttl && c.user.expires_at > now)
                .then(|| (c.user.clone(), c.last_seen_at))
        });
        let (mut user, last_seen_at) = match cached {
            Some(hit) => hit,
            None => match sessions::lookup(db, &hash).await? {
                Some(row) => (
                    SessionUser {
                        session_id: row.session_id,
                        user_id: row.user_id,
                        email: row.email,
                        display_name: row.display_name,
                        avatar_url: row.avatar_url,
                        role: Role::parse(&row.role),
                        expires_at: row.expires_at,
                    },
                    row.last_seen_at,
                ),
                None => {
                    self.lock().remove(&hash);
                    return Ok(None);
                }
            },
        };
        let mut seen = last_seen_at;
        let mut renewed = false;
        if now - last_seen_at >= self.renew_after {
            let expires_at = whole_seconds(now + self.lifetime);
            if !sessions::renew(db, user.session_id, expires_at).await? {
                self.lock().remove(&hash);
                return Ok(None);
            }
            user.expires_at = expires_at;
            seen = now;
            renewed = true;
        }
        let mut cache = self.lock();
        if cache.len() >= self.max_entries {
            let ttl = self.ttl;
            cache.retain(|_, c| c.cached_at.elapsed() < ttl);
            if cache.len() >= self.max_entries {
                cache.clear();
            }
        }
        cache.insert(
            hash,
            Cached {
                user: user.clone(),
                last_seen_at: seen,
                cached_at: Instant::now(),
            },
        );
        Ok(Some((user, renewed)))
    }

    /// Forgets a session (sign-out, revoke).
    pub fn evict_session(&self, session_id: Uuid) {
        self.lock().retain(|_, c| c.user.session_id != session_id);
    }

    /// Forgets every session of a user (profile change, sign out everywhere).
    pub fn evict_user(&self, user_id: Uuid) {
        self.lock().retain(|_, c| c.user.user_id != user_id);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<[u8; 32], Cached>> {
        // A poisoned cache only means another request panicked mid-update; the data is still usable.
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Session expiries are stored and sent in whole seconds, like every other public timestamp.
fn whole_seconds(t: OffsetDateTime) -> OffsetDateTime {
    t.replace_nanosecond(0).unwrap_or(t)
}

fn secs(s: u64) -> time::Duration {
    time::Duration::seconds(i64::try_from(s).unwrap_or(i64::MAX))
}

/// `Set-Cookie` value carrying `token`, valid for `max_age`.
pub fn session_cookie(config: &Config, token: &str, max_age: time::Duration) -> HeaderValue {
    cookie_value(config, token, max_age.whole_seconds().max(0))
}

/// `Set-Cookie` value deleting the session cookie.
pub fn clear_cookie(config: &Config) -> HeaderValue {
    cookie_value(config, "", 0)
}

fn cookie_value(config: &Config, value: &str, max_age: i64) -> HeaderValue {
    let mut c = format!("{COOKIE_NAME}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}");
    if let Some(domain) = &config.auth.session_cookie_domain {
        c.push_str("; Domain=");
        c.push_str(domain);
    }
    // Local development runs over plain http (Safari drops Secure cookies on http://localhost).
    if config.environment == Environment::Production {
        c.push_str("; Secure");
    }
    // Tokens are base64url and the domain is validated config, so this cannot fail.
    HeaderValue::from_str(&c).unwrap_or(HeaderValue::from_static("baldosa_session=; Max-Age=0"))
}

/// The bearer token, if any.
pub fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then_some(token)
}

/// The session cookie's value, if any.
pub fn cookie_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, value)| *name == COOKIE_NAME && !value.is_empty())
        .map(|(_, value)| value)
}

fn has_csrf_header(headers: &HeaderMap) -> bool {
    headers
        .get(CSRF_HEADER)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| !v.trim().is_empty())
}

/// Resolves the session, enforces the CSRF rule and re-sends the cookie on renewal. Runs on every
/// request, inside the CORS layer (preflights never reach it).
pub async fn middleware(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let headers = req.headers();
    let bearer = bearer_token(headers).map(str::to_owned);
    let cookie = cookie_token(headers).map(str::to_owned);
    let safe = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    if !safe && bearer.is_none() && !has_csrf_header(headers) {
        return ApiError::Csrf.into_response();
    }
    let (token, via) = match (bearer, cookie) {
        (Some(t), _) => (Some(t), Via::Bearer),
        (None, Some(t)) => (Some(t), Via::Cookie),
        (None, None) => (None, Via::Cookie),
    };
    let mut viewer = Viewer(None);
    let mut set_cookie = None;
    if let Some(token) = &token {
        match state.sessions.resolve(&state.db, token).await {
            Ok(Some((user, renewed))) => {
                if renewed && via == Via::Cookie {
                    let left = user.expires_at - OffsetDateTime::now_utc();
                    set_cookie = Some(session_cookie(&state.config, token, left));
                }
                viewer = Viewer(Some(user));
            }
            // Unknown or expired: anonymous. A dead cookie is cleared so the browser stops sending it.
            Ok(None) => {
                if via == Via::Cookie {
                    set_cookie = Some(clear_cookie(&state.config));
                }
            }
            Err(err) => {
                tracing::warn!(error = %err, "session look-up failed");
                return ApiError::Unavailable(DATABASE_UNAVAILABLE).into_response();
            }
        }
    }
    req.extensions_mut().insert(viewer);
    let mut resp = next.run(req).await;
    if let Some(value) = set_cookie
        && !resp.headers().contains_key(header::SET_COOKIE)
    {
        resp.headers_mut().append(header::SET_COOKIE, value);
    }
    resp
}

/// The signed-in user, if any.
#[derive(Debug, Clone)]
pub struct MaybeUser(pub Option<SessionUser>);

/// A signed-in user (401 otherwise).
#[derive(Debug, Clone)]
pub struct User(pub SessionUser);

/// A signed-in admin (401 when signed out, 403 for members).
#[derive(Debug, Clone)]
pub struct Admin(pub SessionUser);

fn viewer(parts: &Parts) -> Option<SessionUser> {
    parts.extensions.get::<Viewer>().and_then(|v| v.0.clone())
}

impl<S: Send + Sync> FromRequestParts<S> for MaybeUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(Self(viewer(parts)))
    }
}

impl<S: Send + Sync> FromRequestParts<S> for User {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        viewer(parts).map(Self).ok_or(ApiError::Unauthenticated)
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Admin {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        match viewer(parts) {
            Some(u) if u.is_admin() => Ok(Self(u)),
            Some(_) => Err(ApiError::Forbidden),
            None => Err(ApiError::Unauthenticated),
        }
    }
}

/// The public view of a user (`UserView` in the OpenAPI contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct UserView {
    pub id: Uuid,
    pub email: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    /// `member` or `admin`.
    #[schema(example = "member")]
    pub role: String,
}

impl From<&SessionUser> for UserView {
    fn from(u: &SessionUser) -> Self {
        Self {
            id: u.user_id,
            email: u.email.clone(),
            display_name: u.display_name.clone(),
            avatar_url: u.avatar_url.clone(),
            role: u.role.as_str().to_owned(),
        }
    }
}

impl From<&UserRecord> for UserView {
    fn from(u: &UserRecord) -> Self {
        Self {
            id: u.id,
            email: u.email.clone(),
            display_name: u.display_name.clone(),
            avatar_url: u.avatar_url.clone(),
            role: u.role.as_str().to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn tokens_are_32_random_bytes_in_base64url() {
        let (a, ha) = new_token().unwrap();
        let (b, _) = new_token().unwrap();
        assert_ne!(a, b);
        assert_eq!(URL_SAFE_NO_PAD.decode(&a).unwrap().len(), TOKEN_BYTES);
        assert_eq!(ha, hash_token(&a));
    }

    #[test]
    fn cookie_attributes_follow_the_environment() {
        let mut config = Config::defaults().unwrap();
        let dev = session_cookie(&config, "tok", time::Duration::days(30));
        assert_eq!(
            dev.to_str().unwrap(),
            "baldosa_session=tok; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000"
        );
        config.environment = Environment::Production;
        config.auth.session_cookie_domain = Some("ehsandar.dev".into());
        let prod = clear_cookie(&config);
        assert_eq!(
            prod.to_str().unwrap(),
            "baldosa_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0; Domain=ehsandar.dev; Secure"
        );
    }

    #[test]
    fn credentials_are_read_from_headers() {
        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            "a=1; baldosa_session=abc; b=2".parse().unwrap(),
        );
        assert_eq!(cookie_token(&h), Some("abc"));
        h.insert(header::AUTHORIZATION, "Bearer xyz".parse().unwrap());
        assert_eq!(bearer_token(&h), Some("xyz"));
        h.insert(header::AUTHORIZATION, "Basic xyz".parse().unwrap());
        assert_eq!(bearer_token(&h), None);
        h.insert(header::COOKIE, "baldosa_session=".parse().unwrap());
        assert_eq!(cookie_token(&h), None);
    }
}
