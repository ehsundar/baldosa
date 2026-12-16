//! The internal API on `server.internal_bind` (loopback only, never routed by the gateway). Every caller
//! signs its requests (`bui_server::signing`), each with its own header and secret:
//!
//! | Request | Caller | Signature |
//! |---|---|---|
//! | `GET /healthz` | anyone on the host | — |

use axum::Router;

use crate::app::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
}
