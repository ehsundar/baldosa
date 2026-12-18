//! Who is signed in (identity/docs/identity.md §5): the gateway asks the identity service about the platform
//! session and adds `X-Auth-*` headers; messaging trusts only those (its public listener is reachable
//! only through the gateway, which drops any `X-Auth-*` header a client sends).
//!
//! - Admin screens need `messaging.admin.view`, every admin action `messaging.<action id>` (ADR-0023).
//! - The inbox is mounted in apps (`/v1/mounts/<app>/…`): its actions need the host app's
//!   `<app>.inbox.*` permissions, as the CMS's mounted `content.*` actions do.
//! - Messaging keeps no users table: people are identity's, recipients are user ids.
//! - **CSRF:** a write (anything but `GET`/`HEAD`/`OPTIONS`) not authenticated by a bearer token must
//!   carry a non-empty `X-Baldosa-Client` header, which a cross-site form cannot send.

use axum::{
    extract::{FromRequestParts, Request},
    http::{HeaderMap, Method, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use uuid::Uuid;

use bui_server::permissions::{self, Permissions};

use crate::error::ApiError;

pub const CSRF_HEADER: &str = "x-baldosa-client";
pub const USER_ID_HEADER: &str = "x-auth-user-id";
pub const NAME_HEADER: &str = "x-auth-name";
pub const VIA_HEADER: &str = "x-auth-via";

/// This app's id: permissions are `messaging.<…>`.
pub const APP: &str = "messaging";

/// Opening the admin screens.
pub const ADMIN_VIEW: &str = "messaging.admin.view";

/// The signed-in user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewer {
    pub user_id: Uuid,
    pub name: Option<String>,
    /// What the gateway says this user may do in the app the request came through.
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

/// Reverses the identity service's header encoding (percent-encoded UTF-8).
fn percent_decode(value: &str) -> String {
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

/// The gateway's identity, if present and well formed.
pub fn gateway_viewer(headers: &HeaderMap) -> Option<Viewer> {
    Some(Viewer {
        user_id: header(headers, USER_ID_HEADER)?.parse().ok()?,
        name: header(headers, NAME_HEADER).map(percent_decode),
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
    fn reads_and_decodes_the_gateway_headers() {
        let mut h = HeaderMap::new();
        assert_eq!(gateway_viewer(&h), None);
        let id = Uuid::now_v7();
        h.insert(
            USER_ID_HEADER,
            HeaderValue::from_str(&id.to_string()).unwrap(),
        );
        h.insert(NAME_HEADER, HeaderValue::from_static("Ana%20L%C3%B3pez"));
        let v = gateway_viewer(&h).unwrap();
        assert_eq!(v.name.as_deref(), Some("Ana López"));
        assert!(!v.can(ADMIN_VIEW));
        h.insert(
            permissions::HEADER,
            HeaderValue::from_static("messaging.admin.*"),
        );
        assert!(gateway_viewer(&h).unwrap().can(ADMIN_VIEW));
    }
}
