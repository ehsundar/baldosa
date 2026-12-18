//! Passes from the store (`tiles/docs/coins-and-rentals.md` §8, `store/docs/store.md` §14): applying and
//! revoking grants delivered as store events, and the balances the screens show. The rules live in
//! [`tiles_core::passes`]; using a pass happens in [`crate::rentals`], inside the rental's
//! transaction.
//!
//! Every grant is applied at most once: its store id is the primary key of `pass_grants`, so a second
//! delivery of the same `grant.issued` finds the row and answers `applied` again without writing.

use sqlx::PgPool;
use tiles_core::passes::{self as rules, PassCaps, PassKind};
use uuid::Uuid;

use crate::{
    app::AppState,
    auth::{self, GatewayIdentity},
    config::Config,
    repo::{
        passes::{self as repo, NewPassGrant, Rejection},
        users,
    },
};

/// `[limits.store]` as the rules see it.
pub fn caps(config: &Config) -> PassCaps {
    PassCaps {
        days_max: config.limits.store.pass_days_max,
        quantity_max: config.limits.store.pass_quantity_max,
    }
}

/// Unused passes of one kind and length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PassBalance {
    pub kind: PassKind,
    pub days: u32,
    pub available: u32,
}

/// The user's unused passes: tile passes first, then renewal passes, each by days ascending.
pub async fn balances(db: &PgPool, user: Uuid) -> Result<Vec<PassBalance>, sqlx::Error> {
    Ok(repo::balances(db, user)
        .await?
        .into_iter()
        .filter_map(|b| {
            Some(PassBalance {
                kind: PassKind::parse(&b.kind)?,
                days: u32::try_from(b.days).ok()?,
                available: u32::try_from(b.available).unwrap_or(u32::MAX),
            })
        })
        .collect())
}

/// The passes of one kind, in display order.
pub fn of_kind(balances: &[PassBalance], kind: PassKind) -> Vec<PassBalance> {
    balances
        .iter()
        .copied()
        .filter(|b| b.kind == kind)
        .collect()
}

/// A `grant.issued` event for one of Baldosa's grant types.
#[derive(Debug, Clone, PartialEq)]
pub struct Issued {
    pub message_id: Uuid,
    pub grant_id: Uuid,
    pub order_id: Uuid,
    /// The platform user id.
    pub user_id: Uuid,
    pub grant_type: String,
    pub quantity: i64,
    pub params: serde_json::Value,
}

/// A `grant.revoke_requested` event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevokeRequested {
    pub grant_id: Uuid,
    pub user_id: Uuid,
    pub reason: String,
}

/// Baldosa's answer to an event (`store/docs/store-contract.md`, `200` bodies).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Answer {
    Applied { summary: String },
    Rejected { reason: String },
    Revoked { summary: String },
    NotRevocable { used: u32, summary: String },
    Skipped,
}

/// The event cannot be handled now; the store retries (`409` for [`EventError::Retry`], `5xx` else).
#[derive(Debug, thiserror::Error)]
pub enum EventError {
    #[error("try again later: {0}")]
    Retry(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

/// The `days` of a grant's params: exactly `{"days": <integer>}`.
pub fn days_param(params: &serde_json::Value) -> Option<i64> {
    let obj = params.as_object()?;
    if obj.len() != 1 {
        return None;
    }
    obj.get("days")?.as_i64()
}

fn applied(g: &repo::PassGrant) -> Answer {
    let kind = PassKind::parse(&g.kind).unwrap_or(PassKind::Tile);
    Answer::Applied {
        summary: rules::applied_summary(
            kind,
            u32::try_from(g.quantity).unwrap_or_default(),
            u32::try_from(g.days).unwrap_or_default(),
        ),
    }
}

/// Applies a `grant.issued`: idempotent by `grant_id`. Refusals (`rejected`) are recorded so a later
/// revoke of the grant knows it was never applied. A user Baldosa has not seen yet is created from
/// their platform profile first, as their first sign-in would; when the identity service cannot be
/// asked, the event is retried.
///
/// A grant answered `rejected` once is rejected for ever (the stored reason is repeated), even if it
/// would pass now: the store has already settled the order line. The database keeps a grant from
/// being both applied and rejected (migration 0024).
pub async fn apply_issued(state: &AppState, ev: &Issued) -> Result<Answer, EventError> {
    let db = &state.db;
    if let Some(done) = settled(db, ev.grant_id).await? {
        return Ok(done);
    }
    match check_issued(state, ev).await? {
        Ok(grant) => {
            let inserted = repo::insert_grant(
                db,
                &NewPassGrant {
                    grant_id: ev.grant_id,
                    order_id: ev.order_id,
                    user_id: ev.user_id,
                    kind: grant.kind.as_str(),
                    days: i32::try_from(grant.days).unwrap_or(i32::MAX),
                    quantity: i32::try_from(grant.quantity).unwrap_or(i32::MAX),
                    message_id: ev.message_id,
                },
            )
            .await;
            let done = match inserted {
                Ok(done) => done,
                // Rejected meanwhile by a concurrent delivery: answer that.
                Err(e) if is_exclusive(&e) => false,
                Err(e) => return Err(e.into()),
            };
            if done {
                tracing::info!(grant = %ev.grant_id, user = %ev.user_id, kind = grant.kind.as_str(),
                    quantity = grant.quantity, days = grant.days, "store grant applied");
            }
            // A concurrent delivery may have won the insert: answer from the stored state.
            settled(db, ev.grant_id)
                .await?
                .ok_or_else(|| anyhow::anyhow!("grant {} vanished", ev.grant_id).into())
        }
        Err(reason) => {
            tracing::info!(grant = %ev.grant_id, user = %ev.user_id, %reason, "store grant rejected");
            reject(
                db,
                &Rejection {
                    grant_id: ev.grant_id,
                    order_id: ev.order_id,
                    user_id: ev.user_id,
                    grant_type: &ev.grant_type,
                    reason: &reason,
                    message_id: ev.message_id,
                },
            )
            .await
        }
    }
}

/// The answer for a grant Baldosa already settled: `applied`, or `rejected` with the stored reason.
async fn settled(db: &PgPool, grant: Uuid) -> Result<Option<Answer>, EventError> {
    if let Some(reason) = repo::rejection(db, grant).await? {
        return Ok(Some(Answer::Rejected { reason }));
    }
    Ok(repo::grant(db, grant).await?.map(|g| applied(&g)))
}

/// SQLSTATE and constraint of the guard that keeps a grant from being both applied and rejected.
fn is_exclusive(e: &sqlx::Error) -> bool {
    e.as_database_error()
        .is_some_and(|d| d.constraint() == Some("pass_grant_applied_or_rejected"))
}

/// Records a refusal and answers it (or the grant's settled state, if a concurrent delivery applied
/// or rejected it first).
pub async fn reject(db: &PgPool, r: &Rejection<'_>) -> Result<Answer, EventError> {
    match repo::insert_rejection(db, r).await {
        Ok(()) => {}
        Err(e) if is_exclusive(&e) => {}
        Err(e) => return Err(e.into()),
    }
    settled(db, r.grant_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("rejection of {} vanished", r.grant_id).into())
}

/// The grant, or why Baldosa refuses it (permanently).
async fn check_issued(
    state: &AppState,
    ev: &Issued,
) -> Result<Result<rules::PassGrant, String>, EventError> {
    let caps = caps(&state.config);
    let days = match days_param(&ev.params) {
        Some(d) => d,
        None if PassKind::from_grant_type(&ev.grant_type).is_none() => -1,
        None => return Ok(Err("params must be {\"days\": <whole number>}".to_owned())),
    };
    let grant = match rules::check_grant(&ev.grant_type, ev.quantity, days, &caps) {
        Ok(g) => g,
        Err(e) => return Ok(Err(e.to_string())),
    };
    match users::get(&state.db, ev.user_id).await? {
        Some(u) if u.active => Ok(Ok(grant)),
        Some(_) => Ok(Err("the account is suspended in Baldosa".to_owned())),
        None => match create_user(state, ev.user_id).await? {
            Ok(()) => Ok(Ok(grant)),
            Err(reason) => Ok(Err(reason)),
        },
    }
}

/// Creates the Baldosa user for a platform id from the identity service's profile, exactly as their
/// first request through the gateway would (welcome bonus included). `Err(reason)` when identity
/// knows no such active user.
async fn create_user(state: &AppState, user: Uuid) -> Result<Result<(), String>, EventError> {
    let profile = match state.identity.user(user).await {
        Ok(Some(p)) => p,
        Ok(None) => return Ok(Err("no such platform user".to_owned())),
        Err(e) => {
            tracing::warn!(%user, error = %e, "cannot create the user for a store grant yet");
            return Err(EventError::Retry(e.to_string()));
        }
    };
    if profile.status != "active" || profile.id != user {
        return Ok(Err("the platform account is not active".to_owned()));
    }
    let id = GatewayIdentity {
        user_id: user,
        session_id: Uuid::nil(),
        email: profile.email,
        name: profile.name,
        picture: profile.picture,
        bearer: false,
        permissions: bui_server::permissions::Permissions::from_header(None),
    };
    auth::upsert_platform_user(&state.db, &state.config, &id)
        .await
        .map_err(|e| anyhow::anyhow!("creating the user for a store grant: {e}"))?;
    Ok(Ok(()))
}

/// Revokes a grant: takes back its unused passes. A grant Baldosa refused answers `not_revocable`
/// with nothing used; one it has never heard of is retried (its issue may still be on its way).
pub async fn revoke(db: &PgPool, ev: &RevokeRequested) -> Result<Answer, EventError> {
    let mut tx = db.begin().await?;
    let Some(g) = repo::lock_grant(&mut tx, ev.grant_id).await? else {
        drop(tx);
        return match repo::rejection(db, ev.grant_id).await? {
            Some(reason) => Ok(Answer::NotRevocable {
                used: 0,
                summary: format!("Nothing was granted: {reason}"),
            }),
            None => Err(EventError::Retry(format!(
                "grant {} has not been applied yet",
                ev.grant_id
            ))),
        };
    };
    let kind = PassKind::parse(&g.kind).unwrap_or(PassKind::Tile);
    let n = |v: i32| u32::try_from(v).unwrap_or_default();
    let quantity = n(g.quantity);
    let r = rules::revoke(quantity, n(g.used), n(g.revoked));
    repo::revoke(
        &mut *tx,
        g.grant_id,
        i32::try_from(r.take_back).unwrap_or_default(),
        &ev.reason,
    )
    .await?;
    tx.commit().await?;
    tracing::info!(grant = %g.grant_id, user = %g.user_id, taken_back = r.take_back, used = r.used,
        "store grant revoked");
    let summary = rules::revoke_summary(kind, quantity, &r);
    Ok(if r.complete {
        Answer::Revoked { summary }
    } else {
        Answer::NotRevocable {
            used: r.used,
            summary,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn days_come_from_exactly_one_integer_param() {
        assert_eq!(days_param(&json!({ "days": 30 })), Some(30));
        assert_eq!(days_param(&json!({ "days": -2 })), Some(-2));
        assert_eq!(days_param(&json!({ "days": 30.5 })), None);
        assert_eq!(days_param(&json!({ "days": "30" })), None);
        assert_eq!(days_param(&json!({ "days": 30, "extra": 1 })), None);
        assert_eq!(days_param(&json!({})), None);
        assert_eq!(days_param(&json!(30)), None);
    }

    #[test]
    fn answers_serialise_as_the_contract_says() {
        let s = |a: Answer| serde_json::to_value(a).unwrap();
        assert_eq!(
            s(Answer::Applied {
                summary: "3 tile passes added".into()
            }),
            json!({ "status": "applied", "summary": "3 tile passes added" })
        );
        assert_eq!(
            s(Answer::NotRevocable {
                used: 2,
                summary: "x".into()
            }),
            json!({ "status": "not_revocable", "used": 2, "summary": "x" })
        );
        assert_eq!(s(Answer::Skipped), json!({ "status": "skipped" }));
        assert_eq!(
            s(Answer::Rejected { reason: "r".into() }),
            json!({ "status": "rejected", "reason": "r" })
        );
    }
}
