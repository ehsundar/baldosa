//! Who is signed in (identity/docs/identity.md §5): the gateway asks the identity service about the
//! platform session (`/verify?app=bus`) and adds `X-Auth-*` headers; the `bus` app trusts only those
//! (its listener is reachable only through the gateway, which drops any `X-Auth-*` header a client
//! sends).
//!
//! - The Bus section's screens need `bus.admin.view`, every action `bus.<action id>` (ADR-0023).
//! - **CSRF:** a write (anything but `GET`/`HEAD`/`OPTIONS`) not authenticated by a bearer token must
//!   carry a non-empty `X-Baldosa-Client` header, which a cross-site form cannot send.

use axum::{
    extract::{FromRequestParts, Request},
    http::{HeaderMap, Method, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use bui_server::permissions::{self, Permissions};
use uuid::Uuid;

use crate::error::ApiError;

pub const CSRF_HEADER: &str = "x-baldosa-client";
pub const USER_ID_HEADER: &str = "x-auth-user-id";
pub const VIA_HEADER: &str = "x-auth-via";

/// This app's id at the identity service: permissions are `bus.<…>`.
pub const APP: &str = "bus";

/// Opening the Bus section's screens.
pub const ADMIN_VIEW: &str = "bus.admin.view";

/// The signed-in user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewer {
    pub user_id: Uuid,
    /// What the gateway says this user may do in the `bus` app.
    pub permissions: Permissions,
}

impl Viewer {
    pub fn can(&self, permission: &str) -> bool {
        self.permissions.allows(permission)
    }
}

fn header<'h>(headers: &'h HeaderMap, name: &str) -> Option<&'h str> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

/// The gateway's identity, if present and well formed.
pub fn gateway_viewer(headers: &HeaderMap) -> Option<Viewer> {
    Some(Viewer {
        user_id: header(headers, USER_ID_HEADER)?.parse().ok()?,
        permissions: Permissions::from_header(header(headers, permissions::HEADER)),
    })
}

/// Request extension set by [`middleware`].
#[derive(Debug, Clone, Default)]
pub struct MaybeViewer(pub Option<Viewer>);

impl MaybeViewer {
    /// The signed-in user (401 otherwise).
    pub fn signed_in(&self) -> Result<&Viewer, ApiError> {
        self.0.as_ref().ok_or(ApiError::Unauthenticated)
    }

    /// The signed-in user with `permission`: 401 when signed out, 403 without it.
    pub fn require(&self, permission: &str) -> Result<&Viewer, ApiError> {
        let v = self.signed_in()?;
        if v.can(permission) {
            Ok(v)
        } else {
            Err(ApiError::Forbidden)
        }
    }
}

/// Reads the identity headers and checks the CSRF header on writes.
pub async fn middleware(mut req: Request, next: Next) -> Response {
    let headers = req.headers();
    let viewer = gateway_viewer(headers);
    let write = !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    let bearer = header(headers, VIA_HEADER) == Some("bearer");
    if write && !bearer && header(headers, CSRF_HEADER).is_none() {
        return ApiError::Forbidden.into_response();
    }
    req.extensions_mut().insert(MaybeViewer(viewer));
    next.run(req).await
}

impl<S: Send + Sync> FromRequestParts<S> for MaybeViewer {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(parts
            .extensions
            .get::<MaybeViewer>()
            .cloned()
            .unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn reads_the_gateway_headers() {
        let mut h = HeaderMap::new();
        assert_eq!(gateway_viewer(&h), None);
        h.insert(
            USER_ID_HEADER,
            HeaderValue::from_str(&Uuid::now_v7().to_string()).unwrap(),
        );
        assert!(!gateway_viewer(&h).unwrap().can(ADMIN_VIEW));
        h.insert(permissions::HEADER, HeaderValue::from_static("bus.admin.*"));
        assert!(gateway_viewer(&h).unwrap().can(ADMIN_VIEW));
    }
}
