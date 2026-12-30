//! Identity's side (messaging/docs/messaging.md §11a, ADR-0031, ADR-0034): `messaging.people-sync`
//! subscribes to identity's `identity.user.*` on the one bus (key = the user id) and acts on them:
//!
//! - `user.created` with `origin` `invited` → a `platform.invitation` request from messaging itself (key
//!   `invitation:<user id>`, so a re-delivery asks once), with `inviter` = whoever invited and `join_url` =
//!   the inviting app's home (`<public_origin>/<app>/`, or `<public_origin>/` for the platform's admin).
//!   Without an inviter (identity's CLI) there is nobody to name, so nothing is sent.
//! - `user.erased` → the person's messages (with their dispatches, inbox items and dev outbox entries),
//!   preferences and their name as an inviter are forgotten.
//!
//! Other `identity.user.*` topics are skipped: planning asks identity for the person's state each time.

use bus::{Ctx, Delivered, HandlerError, HandlerResult, Outcome};
use messaging_client::MessageRequest;
use serde::Deserialize;
use serde_json::{Map, json};
use uuid::Uuid;

use crate::jobs::services;

pub const USER_CREATED: &str = "identity.user.created";
pub const USER_ERASED: &str = "identity.user.erased";
/// The template sent to invited people.
pub const INVITATION: &str = "platform.invitation";
/// Identity's own admin site (`created_by_app`): its invitations open the platform's home.
const PLATFORM: &str = "platform";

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
        to_role: None,
        to_address: None,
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
        Err(r) if r.status == axum::http::StatusCode::SERVICE_UNAVAILABLE => {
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
    let contact = crate::contact::forget(ctx.tx(), e.user_id).await?;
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
        "contact": contact,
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
            "created_by_app": "tiles",
            "created_by_user": null,
            "signed_in": false,
        }))
        .unwrap();
        assert_eq!(c.origin, "invited");
        assert!(c.created_by_user.is_none());
        assert_eq!(c.created_by_app.as_deref(), Some("tiles"));
    }
}
