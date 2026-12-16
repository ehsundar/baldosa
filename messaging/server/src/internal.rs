//! The internal API on `server.internal_bind` (loopback only, never routed by the gateway). Every caller
//! signs its requests (`bui_server::signing`), each with its own header and secret:
//!
//! | Request | Caller | Signature |
//! |---|---|---|
//! | `GET /healthz` | anyone on the host | — |
//! | `POST /internal/cms/events` | the CMS (`deliver.messaging`) | `Cms-Signature`, `cms.secret` ([`crate::cms`]) |

use axum::{Router, routing::post};

use crate::{app::AppState, cms};

pub fn routes() -> Router<AppState> {
    Router::new().route("/internal/cms/events", post(cms::events))
}
