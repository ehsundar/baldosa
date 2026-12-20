//! Who is signed in (`tiles/docs/auth.md`, ADR-0037): the gateway (Caddy `forward_auth` → the identity
//! service) checks the platform session cookie or bearer token and adds `X-Auth-*` headers to the
//! request; this middleware turns them, with the caller's member row, into a [`SessionUser`] and the
//! `MaybeUser` / `User` / `Admin` extractors.
//!
//! - **Trust:** the API is reachable only through the gateway, which drops any `X-Auth-*` header a
//!   client sends before asking the identity service. Nothing else here proves who the caller is.
//! - **No users table, no cache:** each request reads the member row by primary key ([`super::resolve`]);
//!   the first request of a new id creates it (and its welcome bonus).
//! - **Suspended** members act as visitors.
//! - **CSRF:** a state-changing request (anything but `GET`/`HEAD`/`OPTIONS`) not authenticated by a
//!   bearer token must carry a non-empty `X-Baldosa-Client` header, which a cross-site form cannot
//!   send; otherwise 403. (The platform cookie is also `SameSite=Lax`.)

use axum::{
    extract::{FromRequestParts, Request, State},
    http::{Method, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use bui_server::{gateway, permissions::Permissions};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{app::AppState, error::ApiError, routes::health::DATABASE_UNAVAILABLE};

/// The CSRF header every non-bearer state-changing request must carry (`tiles/docs/auth.md` §2).
pub const CSRF_HEADER: &str = gateway::CSRF;
/// This app's id: every action needs `baldosa.<action id>` (ADR-0023).
pub const APP: &str = "baldosa";
/// Opening the admin screens; whoever has it is a Baldosa admin.
pub const ADMIN_VIEW: &str = "baldosa.admin.view";
/// Uploading and re-cropping pictures (`/v1/media/…`).
pub const MEDIA_UPLOAD: &str = "baldosa.media.upload";

/// The signed-in member behind a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionUser {
    /// The platform session (browser or device), from the gateway.
    pub session_id: Uuid,
    pub user_id: Uuid,
    /// From the gateway.
    pub email: String,
    /// The member's Baldosa name.
    pub display_name: String,
    /// The platform picture, when it is an https URL.
    pub avatar_url: Option<String>,
    /// What the gateway says this member may do here (ADR-0023).
    pub permissions: Permissions,
}

impl SessionUser {
    /// A Baldosa admin: has the platform permission `baldosa.admin.view`.
    pub fn is_admin(&self) -> bool {
        self.can(ADMIN_VIEW)
    }

    pub fn can(&self, permission: &str) -> bool {
        self.permissions.allows(permission)
    }
}

/// Request extension set by [`middleware`].
#[derive(Debug, Clone, Default)]
pub struct Viewer(pub Option<SessionUser>);

/// Resolves the viewer from the gateway headers and enforces the CSRF rule. Runs on every request,
/// inside the CORS layer (preflights never reach it).
pub async fn middleware(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    if gateway::csrf_refused(req.method(), req.headers()) {
        return ApiError::Csrf.into_response();
    }
    let write = !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    let viewer = match gateway::Caller::from_headers(req.headers()) {
        None => Viewer(None),
        Some(c) => match super::resolve(&state.db, &state.config, &c, write).await {
            Ok(user) => Viewer(user),
            Err(ApiError::Database(err)) => {
                tracing::warn!(error = %err, "member look-up failed");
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

/// A signed-in admin (401 when signed out, 403 without `baldosa.admin.view`).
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
    /// `admin` with the platform permission `baldosa.admin.view`, else `member`.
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
            role: if u.is_admin() { "admin" } else { "member" }.to_owned(),
        }
    }
}
