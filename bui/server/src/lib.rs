//! Serving BUI from axum (docs/12-server-driven-ui.md), the same way in every app:
//!
//! - [`http`]: the capability headers (§9), the `Idempotency-Key` header, strong ETags with
//!   `If-None-Match`, and JSON responses.
//! - [`routes`]: matching screen routes with `{captures}`.
//! - [`documents`]: whether a document that failed validation may still be served.
//! - [`idempotency`]: running an action at most once per `(user, action, key)` (§4.3), over a
//!   [`idempotency::Store`] the app implements with its own SQL.
//!
//! Screens, actions, access rules and errors stay in the app.

pub mod documents;
pub mod http;
pub mod idempotency;
pub mod routes;
