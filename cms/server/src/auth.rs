//! Who is signed in (identity/docs/identity.md §5): the gateway asks the identity service about the
//! platform session and adds `X-Auth-*` headers; the CMS trusts only those (it is reachable only
//! through the gateway, which drops any `X-Auth-*` header a client sends).
//!
//! - Content is public: screens work without a viewer.
//! - Every action needs the permission `cms.<action id>` and the admin screens `cms.admin.view`
//!   (ADR-0023), from `X-Auth-Permissions`.
//! - The caller is built from the headers alone (`bui_server::gateway::Caller`); the CMS keeps no users
//!   table (ADR-0037). A write also brings the caller's row of the people cache up to date.
//! - **CSRF:** a write (anything but `GET`/`HEAD`/`OPTIONS`) not authenticated by a bearer token must
//!   carry a non-empty `X-Baldosa-Client` header, which a cross-site form cannot send.

use axum::{
    extract::{FromRequestParts, Request, State},
    http::{Method, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use bui_server::gateway;

use crate::{app::AppState, error::ApiError, people};

/// This app's id: permissions are `cms.<…>`.
pub const APP: &str = "cms";

/// Opening the admin screens.
pub const ADMIN_VIEW: &str = "cms.admin.view";

/// The signed-in user, from the gateway's headers.
pub type Viewer = gateway::Caller;

/// Request extension set by [`middleware`].
#[derive(Debug, Clone, Default)]
pub struct MaybeViewer(pub Option<Viewer>);

/// Reads the identity headers and checks the CSRF header on writes.
pub async fn middleware(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    if gateway::csrf_refused(req.method(), req.headers()) {
        return ApiError::Forbidden.into_response();
    }
    let viewer = Viewer::from_headers(req.headers());
    if let Some(v) = &viewer
        && !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS)
        && let Err(e) = people::remember(&state.db, v).await
    {
        // Only a cache of names: the request goes on.
        tracing::warn!(error = %e, "could not remember the caller");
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
