//! Identity's side (messaging/docs/messaging.md §11a, ADR-0031): identity's `user.*` events arrive at
//! `POST /internal/identity/events` (signed with `identity.events_secret`, header `Identity-Signature`), are
//! put on messaging's bus as `identity.user.created` / `identity.user.erased` (dedup `identity:<message
//! id>`, key = the user id), and `people-sync` acts on them:
//!
//! - `user.created` with `origin` `invited` → a `platform.invitation` request from messaging itself (key
//!   `invitation:<user id>`, so a re-delivery asks once), with `inviter` = whoever invited and `join_url` =
//!   the inviting app's home (`<public_origin>/<app>/`, or `<public_origin>/` for the platform's admin).
//!   Without an inviter (identity's CLI) there is nobody to name, so nothing is sent.
//! - `user.erased` → the person's messages (with their dispatches, inbox items and dev outbox entries),
//!   preferences and their name as an inviter are forgotten.
//!
//! Other `user.*` topics are answered `ignored`: planning asks identity for the person's state each time.

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::Response,
};
use bus::{Ctx, Delivered, HandlerError, HandlerResult, Outcome};
use messaging_client::MessageRequest;
use serde::Deserialize;
use serde_json::{Map, json};
use uuid::Uuid;

use crate::{
    app::AppState,
    internal::{Relay, relay},
    jobs::services,
};

/// Identity's signature header.
pub const SIGNATURE_HEADER: &str = "identity-signature";
pub const USER_CREATED: &str = "identity.user.created";
pub const USER_ERASED: &str = "identity.user.erased";
/// The template sent to invited people.
pub const INVITATION: &str = "platform.invitation";
/// Identity's own admin site (`created_by_app`): its invitations open the platform's home.
const PLATFORM: &str = "platform";

/// `POST /internal/identity/events`: checks identity's signature and puts the event on messaging's bus,
/// once.
pub async fn events(
    State(state): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let secret = state.config.identity_events_secret().map(str::to_owned);
    relay(
        &state,
        &Relay {
            source: "identity",
            secret: secret.as_deref(),
            signature_header: SIGNATURE_HEADER,
            topics: &[("user.created", USER_CREATED), ("user.erased", USER_ERASED)],
            key_field: "user_id",
        },
        &method,
        &uri,
        &headers,
        &body,
    )
    .await
}

#[derive(Deserialize)]
struct Created {
    user_id: Uuid,
    origin: String,
    #[serde(default)]
    created_by_app: Option<String>,
    #[serde(default)]
    created_by_user: Option<Uuid>,
}

#[derive(Deserialize)]
struct Erased {
    user_id: Uuid,
}

/// `identity.user.*` → `people-sync`.
pub async fn people_sync(ctx: &mut Ctx, d: &Delivered) -> HandlerResult {
    match d.topic.as_str() {
        USER_CREATED => created(ctx, d).await,
        USER_ERASED => erased(ctx, d).await,
        other => Ok(Outcome::Skip(format!(
            "{other} needs nothing from messaging"
        ))),
    }
}

async fn created(ctx: &mut Ctx, d: &Delivered) -> HandlerResult {
    let c: Created = serde_json::from_value(d.payload.clone())
        .map_err(|e| HandlerError::fatal(format!("unreadable user.created: {e}")))?;
    if c.origin != "invited" {
        return Ok(Outcome::Skip(format!(
            "origin {}: not an invitation",
            c.origin
        )));
    }
    let Some(inviter) = c.created_by_user else {
        return Ok(Outcome::Skip(
            "invited without an inviter (identity's CLI)".into(),
        ));
    };
    let s = services(ctx)?;
    let origin = s.config.public_origin.trim_end_matches('/');
    let join_url = match c.created_by_app.as_deref() {
        Some(app) if app != PLATFORM && !app.is_empty() => format!("{origin}/{app}/"),
        _ => format!("{origin}/"),
    };
    let mut params = Map::new();
    params.insert("inviter".into(), json!(inviter));
    params.insert("join_url".into(), json!(join_url));
    let req = MessageRequest {
        template: INVITATION.into(),
        to: vec![c.user_id],
        params,
        correlation_id: None,
        send_at: None,
    };
    let key = format!("invitation:{}", c.user_id);
    match crate::requests::accept(
        ctx.tx(),
        &s.publisher,
        &s.config,
        &s.templates,
        crate::auth::APP,
        &key,
        &req,
    )
    .await
    {
        Ok(queued) => Ok(Outcome::done_with(json!({
            "message_id": queued.first().map(|q| q.message_id),
        }))),
        Err(r) if r.status == StatusCode::SERVICE_UNAVAILABLE => {
            Err(HandlerError::retry(r.refusal.message))
        }
        Err(r) => Err(HandlerError::fatal(format!(
            "{}: {} {}",
            r.refusal.error,
            r.refusal.message,
            r.refusal.problems.join(" ")
        ))),
    }
}

async fn erased(ctx: &mut Ctx, d: &Delivered) -> HandlerResult {
    let e: Erased = serde_json::from_value(d.payload.clone())
        .map_err(|e| HandlerError::fatal(format!("unreadable user.erased: {e}")))?;
    let messages = sqlx::query!("DELETE FROM messages WHERE user_id = $1", e.user_id)
        .execute(&mut *ctx.tx())
        .await?
        .rows_affected();
    let preferences = sqlx::query!("DELETE FROM preferences WHERE user_id = $1", e.user_id)
        .execute(&mut *ctx.tx())
        .await?
        .rows_affected();
    let inviter = e.user_id.to_string();
    let invited = sqlx::query!(
        "UPDATE messages SET inviter = NULL WHERE inviter = $1",
        inviter
    )
    .execute(&mut *ctx.tx())
    .await?
    .rows_affected();
    Ok(Outcome::done_with(json!({
        "messages": messages,
        "preferences": preferences,
        "invitations_unnamed": invited,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn created_reads_identity_payloads() {
        let c: Created = serde_json::from_value(json!({
            "user_id": "01930000-0000-7000-8000-000000000002",
            "origin": "invited",
            "created_by_app": "baldosa",
            "created_by_user": null,
            "signed_in": false,
        }))
        .unwrap();
        assert_eq!(c.origin, "invited");
        assert!(c.created_by_user.is_none());
        assert_eq!(c.created_by_app.as_deref(), Some("baldosa"));
    }
}
