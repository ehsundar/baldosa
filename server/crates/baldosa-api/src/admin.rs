//! Admin operations on users shared by the UI actions and the CLI: suspend and reactivate
//! (`docs/runbooks/admin-operations.md`). Both are audited in the same transaction.

use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    coins::Actor,
    outbox::{self, Queued},
    repo::{audit, sessions, users},
};

#[derive(Debug, thiserror::Error)]
pub enum AdminError {
    #[error("no such user")]
    NoSuchUser,
    #[error("admins cannot suspend themselves")]
    SelfSuspension,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// What a status change did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatusChange {
    /// `false` when the user already had that status (nothing was written).
    pub changed: bool,
    /// Bucket updates queued for the user's tiles.
    pub queued: Queued,
}

/// Suspends `user`: status `suspended`, every session deleted, their tiles withdrawn from the wall
/// (`outbox::user_suspended`). The caller evicts the user from the session cache.
pub async fn suspend(db: &PgPool, actor: Actor, user: Uuid) -> Result<StatusChange, AdminError> {
    if actor.user_id() == Some(user) {
        return Err(AdminError::SelfSuspension);
    }
    set_active(db, actor, user, false).await
}

/// Reactivates `user`: sign-in works again and their tiles return (`outbox::user_reinstated`).
pub async fn reactivate(db: &PgPool, actor: Actor, user: Uuid) -> Result<StatusChange, AdminError> {
    set_active(db, actor, user, true).await
}

async fn set_active(
    db: &PgPool,
    actor: Actor,
    user: Uuid,
    active: bool,
) -> Result<StatusChange, AdminError> {
    let mut tx = db.begin().await?;
    let changed = users::set_active(&mut tx, user, active)
        .await?
        .ok_or(AdminError::NoSuchUser)?;
    if !changed {
        return Ok(StatusChange::default());
    }
    let queued = if active {
        outbox::user_reinstated(&mut tx, user).await?
    } else {
        sessions::delete_all(&mut *tx, user).await?;
        outbox::user_suspended(&mut tx, user).await?
    };
    let summary = users::summary(&mut *tx, user)
        .await?
        .ok_or(AdminError::NoSuchUser)?;
    audit::record(
        &mut *tx,
        actor.user_id(),
        if active {
            "user.reactivate"
        } else {
            "user.suspend"
        },
        json!({
            "user_id": user,
            "email": summary.email,
            "via": match actor { Actor::Admin(_) => "ui", Actor::Cli => "cli" },
        }),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusChange {
        changed: true,
        queued,
    })
}
