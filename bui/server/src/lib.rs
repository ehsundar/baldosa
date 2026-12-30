//! Serving BUI from axum (bui/docs/server-driven-ui.md), the same way in every app:
//!
//! - [`http`]: the capability headers (§9), the `Idempotency-Key` header, strong ETags with
//!   `If-None-Match`, and JSON responses.
//! - [`routes`]: matching screen routes with `{captures}`.
//! - [`documents`]: whether a document that failed validation may still be served.
//! - [`idempotency`]: running an action at most once per `(user, action, key)` (§4.3), over a
//!   [`idempotency::Store`] the app implements with its own SQL.
//! - [`permissions`]: the caller's permissions from `X-Auth-Permissions` (ADR-0023).
//! - [`gateway`]: the caller from the gateway's `X-Auth-*` headers (ADR-0037).
//!
//! - [`admin`]: the admin kit, an app's section of the admin site (ADR-0024).
//! - `markdown` (feature `markdown`): Markdown → BUI components, on the server.
//! - [`ratelimit`]: a sliding-window limit per user or address.
//! - [`signing`]: HMAC signatures of internal requests between apps (the store's and the CMS's).
//!
//! Screens, actions, which permission each needs, and errors stay in the app.

pub mod admin;
pub mod documents;
pub mod gateway;
pub mod http;
pub mod idempotency;
#[cfg(feature = "markdown")]
pub mod markdown;
pub mod permissions;
pub mod ratelimit;
pub mod routes;
pub mod signing;
