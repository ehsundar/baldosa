//! Baldosa as a subscriber of the platform store (`store/docs/store.md` §5, §14,
//! `store/docs/store-contract.md`).
//!
//! The store's calls arrive on the internal listener, `store.internal_listen` (loopback, never routed
//! by the gateway); every request must carry a valid `Store-Signature` ([`signature`]), else `401`:
//!
//! | Route | |
//! |---|---|
//! | `GET /internal/store/grant-types` | `baldosa.tile_pass {days}`, `baldosa.renewal_pass {days}` |
//! | `POST /internal/store/grants/describe` | How grants read in the store (`422` for one Baldosa refuses) |
//!
//! Grant events come from the one bus (ADR-0034): the subscription `tiles.grants` takes
//! `store.grant.issued` and `store.grant.revoke_requested` ([`on_grant`] → [`crate::passes`]) and
//! answers on `tiles.grant.result`. A grant whose user or issue is not known yet is retried; other
//! apps' grant types are skipped.

pub mod client;
pub mod signature;

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use bus::{Ctx, Delivered, HandlerError, HandlerResult, Outcome};
use serde::Deserialize;
use serde_json::{Value, json};
use tiles_core::passes::{self as rules, PassKind};
use time::OffsetDateTime;
use tower_http::trace::TraceLayer;
use uuid::Uuid;

use crate::{
    app::AppState,
    passes::{self, Answer, EventError, Issued, RevokeRequested},
};

/// Prefix of every route of the internal listener.
pub const PREFIX: &str = "/internal/store";

/// The internal listener's router.
pub fn router(state: AppState) -> Router {
    let body_limit = state.config.limits.api.json_body_bytes;
    Router::new()
        .route(&format!("{PREFIX}/grant-types"), get(grant_types))
        .route(&format!("{PREFIX}/grants/describe"), post(describe))
        .fallback(|| async { error(StatusCode::NOT_FOUND, "not_found", "No such route.") })
        .layer(DefaultBodyLimit::max(body_limit))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

fn error(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "error": code, "message": message }))).into_response()
}

/// Checks the request's `Store-Signature` against `store.secret`; the `401` answer when it fails.
/// The method and the request target as sent (path and `?query`) are signed too.
fn rejected(
    state: &AppState,
    method: &Method,
    uri: &Uri,
    headers: &HeaderMap,
    body: &[u8],
) -> Option<Response> {
    let header = headers.get(signature::HEADER).and_then(|v| v.to_str().ok());
    let target = uri.path_and_query().map_or(uri.path(), |p| p.as_str());
    signature::verify(
        &state.config.store.secret,
        header,
        method.as_str(),
        target,
        body,
        OffsetDateTime::now_utc().unix_timestamp(),
        state.config.limits.store.signature_tolerance_secs,
    )
    .err()
    .map(|e| {
        tracing::warn!(error = %e, "store request with a bad signature");
        error(
            StatusCode::UNAUTHORIZED,
            "invalid_signature",
            &e.to_string(),
        )
    })
}

/// The grant types Baldosa declares (the `days` maximum comes from `limits.store.pass_days_max`).
pub fn grant_type_list(state: &AppState) -> Value {
    let max = state.config.limits.store.pass_days_max;
    let prefix = format!("{}.", state.config.store.subscriber_id);
    Value::Array(
        PassKind::ALL
            .into_iter()
            .filter(|k| k.grant_type().starts_with(&prefix))
            .map(|k| {
                json!({
                    "type": k.grant_type(),
                    "name": k.name(),
                    "unit": rules::UNIT,
                    "revocable": true,
                    "params_schema": {
                        "type": "object",
                        "required": ["days"],
                        "additionalProperties": false,
                        "properties": {
                            "days": { "type": "integer", "minimum": 1, "maximum": max }
                        }
                    }
                })
            })
            .collect(),
    )
}

/// `GET /internal/store/grant-types`.
async fn grant_types(
    State(state): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = rejected(&state, &method, &uri, &headers, b"") {
        return r;
    }
    Json(grant_type_list(&state)).into_response()
}

#[derive(Debug, Deserialize)]
struct DescribeRequest {
    grants: Vec<DescribeGrant>,
}

#[derive(Debug, Deserialize)]
struct DescribeGrant {
    #[serde(rename = "type")]
    grant_type: String,
    quantity: i64,
    #[serde(default)]
    params: Value,
}

/// `POST /internal/store/grants/describe`.
async fn describe(
    State(state): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(r) = rejected(&state, &method, &uri, &headers, &body) {
        return r;
    }
    let Ok(req) = serde_json::from_slice::<DescribeRequest>(&body) else {
        return error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Expected {\"grants\": [{\"type\", \"quantity\", \"params\"}]}.",
        );
    };
    let max = state.config.limits.store.describe_grants_max as usize;
    if req.grants.len() > max {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "errors": [{
                "index": max,
                "message": format!("At most {max} grants per request."),
            }] })),
        )
            .into_response();
    }
    let caps = passes::caps(&state.config);
    let mut out = Vec::with_capacity(req.grants.len());
    let mut errors = Vec::new();
    for (index, g) in req.grants.iter().enumerate() {
        let days = passes::days_param(&g.params);
        let checked = match days {
            None if PassKind::from_grant_type(&g.grant_type).is_some() => {
                Err("params must be {\"days\": <whole number>}".to_owned())
            }
            _ => rules::check_grant(&g.grant_type, g.quantity, days.unwrap_or(-1), &caps)
                .map_err(|e| e.to_string()),
        };
        match checked {
            Ok(grant) => {
                let d = rules::describe(&grant);
                out.push(json!({ "title": d.title, "lines": d.lines, "icon": d.icon }));
            }
            Err(message) => errors.push(json!({ "index": index, "message": message })),
        }
    }
    if errors.is_empty() {
        Json(Value::Array(out)).into_response()
    } else {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "errors": errors })),
        )
            .into_response()
    }
}

#[derive(Debug, Deserialize)]
struct IssuedPayload {
    grant_id: Uuid,
    order_id: Uuid,
    user_id: Uuid,
    grant_type: String,
    quantity: i64,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, Deserialize)]
struct RevokePayload {
    grant_id: Uuid,
    user_id: Uuid,
    #[serde(default)]
    reason: Option<String>,
}

/// A `grant.issued` whose payload does not fit: rejected. When its ids can be read, the rejection is
/// recorded like any other, so a later revoke of the grant answers `not_revocable` instead of being
/// retried for ever (and a repeat of the issue is rejected the same way).
async fn malformed_issued(
    state: &AppState,
    message_id: Uuid,
    raw: &Value,
    e: &serde_json::Error,
) -> Result<Answer, EventError> {
    let reason = format!("malformed grant.issued payload: {e}");
    let id = |k: &str| {
        raw.get(k)
            .and_then(Value::as_str)
            .and_then(|s| s.parse::<Uuid>().ok())
    };
    let (Some(grant_id), Some(order_id), Some(user_id)) =
        (id("grant_id"), id("order_id"), id("user_id"))
    else {
        return Ok(Answer::Rejected { reason });
    };
    let grant_type = raw
        .get("grant_type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    passes::reject(
        &state.db,
        &crate::repo::passes::Rejection {
            grant_id,
            order_id,
            user_id,
            grant_type,
            reason: &reason,
            message_id,
        },
    )
    .await
}

/// The store's grant events (both topics).
pub const GRANT_EVENTS: &str = "store.grant.*";
pub const GRANT_ISSUED: &str = "store.grant.issued";
pub const GRANT_REVOKE_REQUESTED: &str = "store.grant.revoke_requested";
/// Baldosa's answers, which the store's `store.lines` takes.
pub const GRANT_RESULT: &str = "tiles.grant.result";

/// `store.grant.*` → `tiles.grants`: applies or revokes one of Baldosa's grants ([`crate::passes`],
/// idempotent by `grant_id`) and publishes the answer, `tiles.grant.result`, in the delivery's
/// transaction. Grant types that are not Baldosa's are skipped; a grant not ready yet is retried.
pub async fn on_grant(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let state = ctx
        .state::<AppState>()
        .cloned()
        .ok_or_else(|| HandlerError::fatal("the bus was built without the app state"))?;
    let raw = msg.payload.clone();
    let grant_type = raw
        .get("grant_type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let prefix = format!("{}.", state.config.store.subscriber_id);
    if !grant_type.starts_with(&prefix) {
        return Ok(Outcome::Skip(format!("{grant_type} is not Baldosa's")));
    }
    let Some(grant_id) = raw
        .get("grant_id")
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<Uuid>().ok())
    else {
        return Err(HandlerError::fatal(format!(
            "{} without a grant_id",
            msg.topic
        )));
    };
    let answer = match msg.topic.as_str() {
        GRANT_ISSUED => match serde_json::from_value::<IssuedPayload>(raw.clone()) {
            Ok(p) => {
                passes::apply_issued(
                    &state,
                    &Issued {
                        message_id: msg.message_id,
                        grant_id: p.grant_id,
                        order_id: p.order_id,
                        user_id: p.user_id,
                        grant_type: p.grant_type,
                        quantity: p.quantity,
                        params: p.params,
                    },
                )
                .await
            }
            Err(e) => malformed_issued(&state, msg.message_id, &raw, &e).await,
        },
        GRANT_REVOKE_REQUESTED => match serde_json::from_value::<RevokePayload>(raw.clone()) {
            Ok(p) => {
                passes::revoke(
                    &state.db,
                    &RevokeRequested {
                        grant_id: p.grant_id,
                        user_id: p.user_id,
                        reason: p.reason.unwrap_or_default(),
                    },
                )
                .await
            }
            Err(e) => Ok(Answer::Rejected {
                reason: format!("malformed grant.revoke_requested payload: {e}"),
            }),
        },
        other => return Ok(Outcome::Skip(format!("{other} is not a grant event"))),
    };
    let answer = match answer {
        Ok(Answer::Skipped) => return Ok(Outcome::Skip("not Baldosa's".into())),
        Ok(a) => a,
        Err(EventError::Retry(why)) => return Err(HandlerError::retry(why)),
        Err(e) => return Err(HandlerError::retry(e)),
    };
    let mut result = json!(answer);
    result["grant_id"] = json!(grant_id);
    ctx.publish(bus::Message::new(GRANT_RESULT, result.clone()))
        .await?;
    Ok(Outcome::done_with(result))
}
