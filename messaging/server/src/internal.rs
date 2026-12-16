//! The internal API on `server.internal_bind` (loopback only, never routed by the gateway). Every caller
//! signs its requests (`bui_server::signing`), each with its own header and secret:
//!
//! | Request | Caller | Signature |
//! |---|---|---|
//! | `GET /healthz` | anyone on the host | — |
//! | `POST /internal/messages` | apps (`messaging_client`) | `Messaging-App` + `Messaging-Signature`, `apps.<id>.secret` ([`crate::requests`]) |
//! | `POST /internal/identity/events` | identity (`deliver.messaging`) | `Identity-Signature`, `identity.events_secret` ([`crate::people`]) |
//! | `POST /internal/cms/events` | the CMS (`deliver.messaging`) | `Cms-Signature`, `cms.secret` ([`crate::cms`]) |

use axum::{
    Json, Router,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::post,
};
use serde::Deserialize;
use serde_json::{Value, json};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{app::AppState, cms, people, requests};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/internal/messages", post(requests::post))
        .route("/internal/cms/events", post(cms::events))
        .route("/internal/identity/events", post(people::events))
}

/// Where signed events come from and what is kept of them.
pub struct Relay<'a> {
    /// `cms`, `identity`: the dedup prefix (`cms:<message id>`).
    pub source: &'static str,
    /// `None`: the link is switched off by the configuration (`503`, so the sender retries).
    pub secret: Option<&'a str>,
    pub signature_header: &'static str,
    /// The sender's topics kept, and the topic each becomes on messaging's bus.
    pub topics: &'static [(&'static str, &'static str)],
    /// The payload field that is the bus message's key (one document, one person: in order).
    pub key_field: &'static str,
}

fn answer(status: StatusCode, body: Value) -> Response {
    (status, Json(body)).into_response()
}

#[derive(Deserialize)]
struct Envelope {
    id: Uuid,
    topic: String,
    payload: Value,
}

/// Checks the sender's signature and puts the event on messaging's bus, once (dedup
/// `<source>:<message id>`). It does nothing else, so it cannot fail half-way: `200 {"status":
/// "accepted" | "duplicate" | "ignored"}`, `401` for a bad signature, `400` for an unreadable body,
/// `503` while the link is off or the database is away.
pub async fn relay(
    state: &AppState,
    r: &Relay<'_>,
    method: &Method,
    uri: &Uri,
    headers: &HeaderMap,
    body: &[u8],
) -> Response {
    let Some(secret) = r.secret else {
        return answer(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({ "error": format!("{}_disabled", r.source) }),
        );
    };
    let target = uri.path_and_query().map_or(uri.path(), |p| p.as_str());
    if let Err(e) = bui_server::signing::verify(
        secret,
        headers
            .get(r.signature_header)
            .and_then(|v| v.to_str().ok()),
        method.as_str(),
        target,
        body,
        OffsetDateTime::now_utc().unix_timestamp(),
        state.config.limits.messaging.signature_tolerance_secs,
    ) {
        tracing::warn!(source = r.source, error = %e, "event with a bad signature");
        return answer(
            StatusCode::UNAUTHORIZED,
            json!({ "error": "invalid_signature" }),
        );
    }
    let Ok(env) = serde_json::from_slice::<Envelope>(body) else {
        return answer(StatusCode::BAD_REQUEST, json!({ "error": "invalid" }));
    };
    let Some((_, topic)) = r.topics.iter().find(|(t, _)| *t == env.topic) else {
        return answer(StatusCode::OK, json!({ "status": "ignored" }));
    };
    let key = env
        .payload
        .get(r.key_field)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let run = async {
        let mut tx = state.db.begin().await?;
        let p = state
            .publisher
            .publish(
                &mut tx,
                bus::Message::new(*topic, env.payload)
                    .key(key)
                    .dedup(format!("{}:{}", r.source, env.id)),
            )
            .await?;
        tx.commit().await?;
        Ok::<bool, anyhow::Error>(p.duplicate)
    };
    match run.await {
        Ok(duplicate) => answer(
            StatusCode::OK,
            json!({ "status": if duplicate { "duplicate" } else { "accepted" } }),
        ),
        Err(e) => {
            tracing::error!(source = r.source, error = %e, "could not accept an event");
            answer(
                StatusCode::SERVICE_UNAVAILABLE,
                json!({ "error": "unavailable" }),
            )
        }
    }
}
