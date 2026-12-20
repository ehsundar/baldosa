//! Who is signed in (identity/docs/identity.md §5): the gateway asks the identity service about the
//! platform session and adds `X-Auth-*` headers; the store trusts only those (it is reachable only
//! through the gateway, which drops any `X-Auth-*` header a client sends).
//!
//! - The caller is built from the headers alone (`bui_server::gateway::Caller`); the store keeps no users
//!   table (ADR-0037). A write (a checkout, say) also brings the caller's row of the people cache up to
//!   date, so their orders and invoices name them.
//! - Every action needs a permission (ADR-0023, `crate::ui::permission_for`), from `X-Auth-Permissions`;
//!   identity's `member` role grants the shop's and the wallet's member actions.
//! - Browsing the catalogue needs no sign-in; buying, history and the wallet do.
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

/// This app's id: permissions are `store.<…>`.
pub const APP: &str = "store";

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
