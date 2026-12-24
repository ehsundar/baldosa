//! Provider webhooks (messaging/docs/messaging.md §7.2): `POST /hooks/{connector}` on the public listener (the
//! gateway maps `/messaging/hooks/*` here, with no sign-in: the connector's signature is the check).
//! The handler verifies the signature and puts the event on the bus as `messaging.provider.event` (dedup
//! `provider:<connector>:<event id>`), and does nothing else, so it cannot fail half-way:
//! `200` accepted, duplicate or ignored; `401` a bad signature; `400` unreadable; `404` no such
//! connector; `503` webhooks off or the database away (the provider retries).
//!
//! `dispatch-status` ([`dispatch_status`]) then records the event once (`provider_events`) and moves the
//! dispatch it names forward: `sent` → `delivered`; `sent`/`delivered` → `bounced` (hard bounces
//! suppress the address) or `complained` (suppresses, and turns marketing email off for the person);
//! the provider's `failed` and `suppressed` → `failed` (the latter suppresses too).

use axum::{
    Json,
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use bus::{Ctx, Delivered, HandlerError, HandlerResult, Outcome};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    app::AppState,
    config::ConnectorConfig,
    connectors::{EventKind, ProviderEvent, resend},
    suppressions::{self, Suppress},
};

pub const PROVIDER_EVENT: &str = "messaging.provider.event";

fn answer(status: StatusCode, body: Value) -> Response {
    (status, Json(body)).into_response()
}

/// What goes on the bus for one provider event.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub connector: String,
    pub event_id: String,
    pub provider_kind: String,
    pub provider_id: Option<String>,
    /// `delivered`, `bounced_hard`, `bounced_soft`, `complained`, `failed`, `suppressed`, `opened`,
    /// `clicked`, `other`.
    pub kind: String,
    pub detail: Option<String>,
    pub payload: Value,
}

fn kind_name(k: EventKind) -> &'static str {
    match k {
        EventKind::Delivered => "delivered",
        EventKind::Bounced { hard: true } => "bounced_hard",
        EventKind::Bounced { hard: false } => "bounced_soft",
        EventKind::Complained => "complained",
        EventKind::Failed => "failed",
        EventKind::Suppressed => "suppressed",
        EventKind::Opened => "opened",
        EventKind::Clicked => "clicked",
        EventKind::Other => "other",
    }
}

/// `POST /hooks/{connector}`.
pub async fn post(
    State(state): State<AppState>,
    Path(connector): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let config = &state.config;
    let Some(kind) = config.connectors.get(&connector) else {
        return answer(StatusCode::NOT_FOUND, json!({ "error": "not_found" }));
    };
    let Some(secret) = config.webhook_secret(&connector) else {
        return answer(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({ "error": "webhooks_disabled" }),
        );
    };
    let limits = &config.limits.messaging;
    if body.len() > limits.webhook_body_bytes {
        return answer(
            StatusCode::PAYLOAD_TOO_LARGE,
            json!({ "error": "too_large" }),
        );
    }
    let now = OffsetDateTime::now_utc().unix_timestamp();
    let read: Result<ProviderEvent, String> = match kind {
        ConnectorConfig::Resend(_) => {
            resend::verify(secret, &headers, &body, now, limits.webhook_tolerance_secs)
                .map_err(|e| e.to_string())
        }
        ConnectorConfig::Dev | ConnectorConfig::Mosaic => {
            Err("this connector has no webhooks".into())
        }
    };
    let e = match read {
        Ok(e) => e,
        Err(why) => {
            tracing::warn!(%connector, error = %why, "webhook refused");
            let status = if why.contains("unreadable event") {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::UNAUTHORIZED
            };
            return answer(status, json!({ "error": "invalid_signature" }));
        }
    };
    let track = config
        .channels
        .values()
        .any(|c| c.connector == connector && c.track);
    if e.kind == EventKind::Other || (e.kind.tracking() && !track) || e.provider_id.is_none() {
        return answer(StatusCode::OK, json!({ "status": "ignored" }));
    }
    let event = Event {
        connector: connector.clone(),
        event_id: e.id.clone(),
        provider_kind: e.provider_kind,
        provider_id: e.provider_id.clone(),
        kind: kind_name(e.kind).to_owned(),
        detail: e.detail,
        payload: e.payload,
    };
    let run = async {
        let payload = serde_json::to_value(&event)?;
        let mut tx = state.db.begin().await?;
        let p = state
            .publisher
            .publish(
                &mut tx,
                bus::Message::new(PROVIDER_EVENT, payload)
                    .key(format!("{connector}:{}", e.provider_id.unwrap_or_default()))
                    .dedup(format!("provider:{connector}:{}", e.id)),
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
        Err(err) => {
            tracing::error!(%connector, error = %err, "could not accept a webhook");
            answer(
                StatusCode::SERVICE_UNAVAILABLE,
                json!({ "error": "unavailable" }),
            )
        }
    }
}

/// `messaging.provider.event` → `dispatch-status`.
pub async fn dispatch_status(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let e: Event = msg.payload_as()?;
    let d = sqlx::query!(
        "SELECT d.id, d.status, d.channel, d.address_hash, d.address_masked, m.user_id
           FROM dispatches d JOIN messages m ON m.id = d.message_id
          WHERE d.connector = $1 AND d.provider_id = $2
          FOR UPDATE OF d",
        e.connector,
        e.provider_id
    )
    .fetch_optional(ctx.tx())
    .await?;
    let stored = sqlx::query!(
        "INSERT INTO provider_events (connector, event_id, kind, dispatch_id, payload)
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING",
        e.connector,
        e.event_id,
        e.provider_kind,
        d.as_ref().map(|d| d.id),
        json!({ "kind": e.kind, "detail": e.detail, "data": e.payload }),
    )
    .execute(&mut *ctx.tx())
    .await?
    .rows_affected();
    if stored == 0 {
        return Ok(Outcome::Skip("already recorded".into()));
    }
    let Some(d) = d else {
        return Ok(Outcome::done_with(
            json!({ "recorded": true, "dispatch": null }),
        ));
    };
    let (to, suppress, from): (Option<&str>, Option<&str>, &[&str]) = match e.kind.as_str() {
        "delivered" => (Some("delivered"), None, &["sent"]),
        "bounced_hard" => (Some("bounced"), Some("bounced"), &["sent", "delivered"]),
        "complained" => (
            Some("complained"),
            Some("complained"),
            &["sent", "delivered"],
        ),
        "failed" => (Some("failed"), None, &["sent"]),
        "suppressed" => (Some("failed"), Some("provider"), &["sent"]),
        _ => (None, None, &[]),
    };
    let mut moved = None;
    if let Some(to) = to
        && from.contains(&d.status.as_str())
    {
        let reason = e.detail.clone().unwrap_or_else(|| e.provider_kind.clone());
        sqlx::query!(
            "UPDATE dispatches SET status = $2, reason = $3, final_at = now() WHERE id = $1",
            d.id,
            to,
            reason
        )
        .execute(&mut *ctx.tx())
        .await?;
        moved = Some(to);
    }
    let mut suppressed = false;
    if let (Some(reason), Some(hash)) = (suppress, d.address_hash.as_deref()) {
        suppressed = suppressions::suppress(
            ctx.tx(),
            Suppress {
                channel: &d.channel,
                hash,
                masked: d.address_masked.as_deref().unwrap_or("•••"),
                reason,
                detail: e.detail.as_deref(),
                provider_event: Some(&e.event_id),
            },
        )
        .await?;
    }
    if e.kind == "complained" {
        marketing_off(ctx, d.user_id, &d.channel).await?;
    }
    Ok(Outcome::done_with(json!({
        "dispatch": d.id,
        "status": moved,
        "suppressed": suppressed,
    })))
}

/// A complaint turns marketing off on that channel for the person.
async fn marketing_off(ctx: &mut Ctx, user: Uuid, channel: &str) -> Result<(), HandlerError> {
    sqlx::query!(
        "INSERT INTO preferences (user_id, category, channel, enabled, source)
         VALUES ($1, 'marketing', $2, false, 'unsubscribe')
         ON CONFLICT (user_id, category, channel)
         DO UPDATE SET enabled = false, source = 'unsubscribe', updated_at = now()",
        user,
        channel
    )
    .execute(ctx.tx())
    .await?;
    Ok(())
}
