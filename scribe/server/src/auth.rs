//! Who is signed in (identity/docs/identity.md §5): the gateway adds `X-Auth-*` headers, and Scribe trusts only
//! those. Screens need `scribe.view`, an action `scribe.<action id>`, and a device's token has `scribe.device.*`
//! only (ADR-0059). Scribe keeps no people.

use axum::{
    extract::{FromRequestParts, Request},
    http::request::Parts,
    middleware::Next,
    response::Response,
};
use bui_server::gateway;

use crate::error::ApiError;

/// The signed-in user, from the gateway's headers.
pub type Viewer = gateway::Caller;

/// This app's id: permissions are `scribe.<…>`.
pub const APP: &str = "scribe";

/// Request extension set by [`middleware`].
#[derive(Debug, Clone, Default)]
pub struct MaybeViewer(pub Option<Viewer>);

/// Reads the identity headers.
pub async fn middleware(mut req: Request, next: Next) -> Response {
    let viewer = Viewer::from_headers(req.headers());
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
