//! Who is signed in (`tiles/docs/auth.md`): the gateway (Caddy `forward_auth` → the identity service)
//! checks the platform session cookie or bearer token and adds `X-Auth-*` headers to the request;
//! this middleware turns them into a [`SessionUser`] and the `MaybeUser` / `User` / `Admin` extractors.
//!
//! - **Trust:** the API is reachable only through the gateway, which drops any `X-Auth-*` header a
//!   client sends before asking the identity service. Nothing else here proves who the caller is.
//! - **Users:** the platform user id is `users.id`. The first request of a new id creates the Baldosa
//!   user (and its welcome bonus); email, avatar and role (from `auth.admin_emails` or the platform
//!   permission `baldosa.admin.view`, ADR-0023) follow the identity on every change. Look-ups
//!   are cached in-process for `auth.user_cache_secs`; profile edits and suspension evict at once.
//! - **Suspended** Baldosa users act as visitors.
//! - **CSRF:** a state-changing request (anything but `GET`/`HEAD`/`OPTIONS`) not authenticated by a
//!   bearer token must carry a non-empty `X-Baldosa-Client` header, which a cross-site form cannot
//!   send; otherwise 403. (The platform cookie is also `SameSite=Lax`.)

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::{
    extract::{FromRequestParts, Request, State},
    http::{HeaderMap, Method, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use bui_server::permissions::{self, Permissions};
use serde::Serialize;
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    app::AppState,
    config::Config,
    error::ApiError,
    repo::users::{Role, User as UserRecord},
    routes::health::DATABASE_UNAVAILABLE,
};

/// The CSRF header every non-bearer state-changing request must carry (`tiles/docs/auth.md` §2).
pub const CSRF_HEADER: &str = "x-baldosa-client";
/// Gateway headers (set by the identity service, `identity/docs/identity.md` §6).
pub const USER_ID_HEADER: &str = "x-auth-user-id";
pub const SESSION_ID_HEADER: &str = "x-auth-session-id";
pub const EMAIL_HEADER: &str = "x-auth-email";
pub const NAME_HEADER: &str = "x-auth-name";
pub const PICTURE_HEADER: &str = "x-auth-picture";
pub const VIA_HEADER: &str = "x-auth-via";
/// This app's id: every action needs `baldosa.<action id>` (ADR-0023).
pub const APP: &str = "baldosa";
/// Opening the admin screens; whoever has it is a Baldosa admin.
pub const ADMIN_VIEW: &str = "baldosa.admin.view";
/// Uploading and re-cropping pictures (`/v1/media/…`).
pub const MEDIA_UPLOAD: &str = "baldosa.media.upload";

/// The signed-in user behind a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionUser {
    /// The platform session (browser or device), from the gateway.
    pub session_id: Uuid,
    pub user_id: Uuid,
    pub email: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub role: Role,
    /// What the gateway says this user may do here (ADR-0023), plus `baldosa.*` for an email in
    /// `auth.admin_emails`.
    pub permissions: Permissions,
}

impl SessionUser {
    pub fn is_admin(&self) -> bool {
        self.role == Role::Admin
    }

    pub fn can(&self, permission: &str) -> bool {
        self.permissions.allows(permission)
    }
}

/// Request extension set by [`middleware`].
#[derive(Debug, Clone, Default)]
pub struct Viewer(pub Option<SessionUser>);

/// What the gateway says about the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayIdentity {
    pub user_id: Uuid,
    pub session_id: Uuid,
    pub email: String,
    pub name: Option<String>,
    pub picture: Option<String>,
    pub bearer: bool,
    /// Permission patterns for Baldosa (ADR-0023).
    pub permissions: Permissions,
}

fn header<'h>(headers: &'h HeaderMap, name: &str) -> Option<&'h str> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

/// Reverses the identity service's header encoding (percent-encoded UTF-8).
pub fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| char::from(b).to_digit(16);
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(u8::try_from(h * 16 + l).unwrap_or(b'?'));
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The gateway's identity headers, if present and well formed.
pub fn gateway_identity(headers: &HeaderMap) -> Option<GatewayIdentity> {
    let user_id = header(headers, USER_ID_HEADER)?.parse().ok()?;
    let session_id = header(headers, SESSION_ID_HEADER)
        .and_then(|v| v.parse().ok())
        .unwrap_or(Uuid::nil());
    let email = percent_decode(header(headers, EMAIL_HEADER)?);
    Some(GatewayIdentity {
        user_id,
        session_id,
        email,
        name: header(headers, NAME_HEADER).map(percent_decode),
        picture: header(headers, PICTURE_HEADER).map(percent_decode),
        bearer: header(headers, VIA_HEADER) == Some("bearer"),
        permissions: Permissions::from_header(header(headers, permissions::HEADER)),
    })
}

struct Cached {
    user: UserRecord,
    picture: Option<String>,
    permissions: Permissions,
    at: Instant,
}

/// Baldosa users behind gateway identities, cached in-process.
pub struct UserCache {
    ttl: Duration,
    max: usize,
    map: Mutex<HashMap<Uuid, Cached>>,
}

impl UserCache {
    pub fn new(config: &Config) -> Self {
        Self {
            ttl: Duration::from_secs(config.auth.user_cache_secs),
            max: config.auth.user_cache_max_entries,
            map: Mutex::new(HashMap::new()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, Cached>> {
        // A poisoned cache only means another request panicked mid-update; the data is still usable.
        self.map.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The Baldosa user for this identity (created on first sight); `None` when suspended.
    pub async fn resolve(
        &self,
        db: &PgPool,
        config: &Config,
        id: &GatewayIdentity,
    ) -> Result<Option<SessionUser>, ApiError> {
        let hit = self.lock().get(&id.user_id).and_then(|c| {
            (c.at.elapsed() < self.ttl
                && c.user.email == id.email
                && c.picture == id.picture
                && c.permissions == id.permissions)
                .then(|| c.user.clone())
        });
        let user = match hit {
            Some(u) => u,
            None => {
                let u = super::upsert_platform_user(db, config, id).await?;
                let mut map = self.lock();
                if map.len() >= self.max {
                    let ttl = self.ttl;
                    map.retain(|_, c| c.at.elapsed() < ttl);
                    if map.len() >= self.max {
                        map.clear();
                    }
                }
                map.insert(
                    id.user_id,
                    Cached {
                        user: u.clone(),
                        picture: id.picture.clone(),
                        permissions: id.permissions.clone(),
                        at: Instant::now(),
                    },
                );
                u
            }
        };
        Ok(user.active.then_some(SessionUser {
            session_id: id.session_id,
            user_id: user.id,
            email: user.email,
            display_name: user.display_name,
            avatar_url: user.avatar_url,
            role: user.role,
            permissions: super::permissions_for(config, id),
        }))
    }

    /// Forgets a user (profile edit, suspension), so the next request reads the database.
    pub fn evict(&self, user_id: Uuid) {
        self.lock().remove(&user_id);
    }
}

fn has_csrf_header(headers: &HeaderMap) -> bool {
    header(headers, CSRF_HEADER).is_some()
}

/// Resolves the viewer from the gateway headers and enforces the CSRF rule. Runs on every request,
/// inside the CORS layer (preflights never reach it).
pub async fn middleware(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let safe = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    let identity = gateway_identity(req.headers());
    let bearer = identity.as_ref().is_some_and(|i| i.bearer);
    if !safe && !bearer && !has_csrf_header(req.headers()) {
        return ApiError::Csrf.into_response();
    }
    let viewer = match identity {
        None => Viewer(None),
        Some(id) => match state.users.resolve(&state.db, &state.config, &id).await {
            Ok(user) => Viewer(user),
            Err(ApiError::Database(err)) => {
                tracing::warn!(error = %err, "user look-up failed");
                return ApiError::Unavailable(DATABASE_UNAVAILABLE).into_response();
            }
            Err(err) => return err.into_response(),
        },
    };
    req.extensions_mut().insert(viewer);
    next.run(req).await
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

    use axum::http::HeaderValue;

    use super::*;

    #[test]
    fn gateway_headers_are_parsed_and_decoded() {
        let mut h = HeaderMap::new();
        assert_eq!(gateway_identity(&h), None);
        let id = Uuid::now_v7();
        h.insert(
            USER_ID_HEADER,
            HeaderValue::from_str(&id.to_string()).unwrap(),
        );
        assert_eq!(gateway_identity(&h), None, "an email is required");
        h.insert(EMAIL_HEADER, HeaderValue::from_static("ana@example.com"));
        h.insert(
            NAME_HEADER,
            HeaderValue::from_static("Ana P%C3%A9rez 100%25"),
        );
        h.insert(VIA_HEADER, HeaderValue::from_static("bearer"));
        let g = gateway_identity(&h).unwrap();
        assert_eq!(g.user_id, id);
        assert_eq!(g.session_id, Uuid::nil());
        assert_eq!(g.name.as_deref(), Some("Ana Pérez 100%"));
        assert!(g.bearer);
        h.insert(USER_ID_HEADER, HeaderValue::from_static("not-a-uuid"));
        assert_eq!(gateway_identity(&h), None);
    }

    #[test]
    fn percent_decoding_tolerates_junk() {
        assert_eq!(percent_decode("a%2"), "a%2");
        assert_eq!(percent_decode("%zz"), "%zz");
        assert_eq!(percent_decode("%41%42"), "AB");
    }
}
