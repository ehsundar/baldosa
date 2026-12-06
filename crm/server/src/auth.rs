//! Who is signed in (docs/16-identity.md §5): the gateway asks the identity service about the
//! platform session and adds `X-Auth-*` headers; the CRM trusts only those (it is reachable only
//! through the gateway, which drops any `X-Auth-*` header a client sends).
//!
//! - Content is public: screens work without a viewer.
//! - Editing needs a platform role (ADR-0022) from `X-Auth-Roles`: `admin` or `crm.editor`.
//! - The platform user id is `users.id`; the row is created on first sight.
//! - **CSRF:** a write (anything but `GET`/`HEAD`/`OPTIONS`) not authenticated by a bearer token must
//!   carry a non-empty `X-Baldosa-Client` header, which a cross-site form cannot send.

use axum::{
    extract::{FromRequestParts, Request, State},
    http::{HeaderMap, Method, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use uuid::Uuid;

use crate::{app::AppState, error::ApiError};

pub const CSRF_HEADER: &str = "x-baldosa-client";
pub const USER_ID_HEADER: &str = "x-auth-user-id";
pub const EMAIL_HEADER: &str = "x-auth-email";
pub const VIA_HEADER: &str = "x-auth-via";
pub const ROLES_HEADER: &str = "x-auth-roles";

/// Roles that may edit content.
pub const EDITOR_ROLES: [&str; 2] = ["admin", "crm.editor"];

/// The signed-in user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewer {
    pub user_id: Uuid,
    pub email: String,
    /// Platform roles, as the gateway sent them.
    pub roles: Vec<String>,
}

impl Viewer {
    /// May see the admin screens and run `admin.*` actions.
    pub fn can_edit(&self) -> bool {
        self.roles
            .iter()
            .any(|r| EDITOR_ROLES.contains(&r.as_str()))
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
        email: percent_decode(header(headers, EMAIL_HEADER)?),
        roles: header(headers, ROLES_HEADER)
            .map(|r| {
                r.split(',')
                    .map(str::trim)
                    .filter(|r| !r.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
    })
}

/// Request extension set by [`middleware`].
#[derive(Debug, Clone, Default)]
pub struct MaybeViewer(pub Option<Viewer>);

/// Reads the identity headers, creates the user on first sight and checks the CSRF header on writes.
pub async fn middleware(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let headers = req.headers();
    let viewer = gateway_viewer(headers);
    let write = !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    let bearer = header(headers, VIA_HEADER) == Some("bearer");
    if write && !bearer && header(headers, CSRF_HEADER).is_none() {
        return ApiError::Forbidden.into_response();
    }
    if let Some(v) = &viewer
        && let Err(e) = state.ensure_user(v).await
    {
        return e.into_response();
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
        h.insert(
            EMAIL_HEADER,
            HeaderValue::from_static("ana%2Bx@example.com"),
        );
        assert_eq!(
            gateway_viewer(&h),
            Some(Viewer {
                user_id: id,
                email: "ana+x@example.com".into(),
                roles: vec![],
            })
        );
        assert!(!gateway_viewer(&h).unwrap().can_edit());
        h.insert(
            ROLES_HEADER,
            HeaderValue::from_static("baldosa.admin, crm.editor"),
        );
        let v = gateway_viewer(&h).unwrap();
        assert_eq!(v.roles, ["baldosa.admin", "crm.editor"]);
        assert!(v.can_edit());
        h.insert(ROLES_HEADER, HeaderValue::from_static("baldosa.admin"));
        assert!(!gateway_viewer(&h).unwrap().can_edit());
    }
}
