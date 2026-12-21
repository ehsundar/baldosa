//! Authentication (`tiles/docs/auth.md`, ADR-0037): sign-in belongs to the platform identity service and
//! the gateway; the caller is built from the gateway's `X-Auth-*` headers on every request, plus their
//! Baldosa member row (the display name they chose here, Baldosa's own suspension).
//!
//! - **Admins** are whoever has the platform permission `tiles.admin.view` (screens) and
//!   `tiles.admin.*` (actions), from `X-Auth-Permissions` (ADR-0023). Baldosa stores no role.
//! - **First sight:** a new id gets its member row and the welcome bonus, in one transaction.
//! - **Suspended** members (in Baldosa) act as visitors. People suspended on the platform never reach
//!   Baldosa signed in (identity ends their sessions); their tiles leave the wall on
//!   `identity.user.suspended` ([`people::on_identity`]).
//! - A write brings the caller's row of the people cache up to date (an avatar change republishes their
//!   tiles).

pub mod identity;
pub mod people;
pub mod session;

use bui_server::gateway::Caller;
use sqlx::PgPool;

pub use session::{Admin, MaybeUser, SessionUser, User};

use crate::{
    coins,
    config::Config,
    error::ApiError,
    outbox,
    repo::{
        members::{self, Member},
        people as people_repo,
    },
};

/// A display name for a new member: the platform name, else the email's local part, cut to
/// `limits.text.display_name_max` characters.
pub fn initial_display_name(config: &Config, name: Option<&str>, email: &str) -> String {
    let max = usize::try_from(config.limits.text.display_name_max).unwrap_or(usize::MAX);
    let candidate = bui_server::gateway::display_name(name, email);
    let cleaned: String = candidate
        .chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect();
    if cleaned.trim().is_empty() {
        "Member".to_owned()
    } else {
        cleaned.trim().to_owned()
    }
}

/// The signed-in member behind the gateway's headers (`None` when suspended in Baldosa): their member row,
/// created on first sight with the welcome bonus. `write`: the request changes something, so the
/// caller's row of the people cache is brought up to date first.
pub async fn resolve(
    db: &PgPool,
    config: &Config,
    caller: &Caller,
    write: bool,
) -> Result<Option<SessionUser>, ApiError> {
    let member = match members::get(db, caller.user_id).await? {
        Some(m) => m,
        None => join(db, config, caller).await?,
    };
    if write && let Err(e) = remember(db, &config.limits.bus, caller).await {
        // Only a cache of names and pictures: the request goes on.
        tracing::warn!(error = %e, user = %caller.user_id, "could not remember the caller");
    }
    Ok(member.active.then(|| SessionUser {
        session_id: caller.session_id,
        user_id: caller.user_id,
        email: caller.email.clone(),
        display_name: member.display_name,
        avatar_url: caller.https_picture().map(str::to_owned),
        permissions: caller.permissions.clone(),
    }))
}

/// The member row for someone Baldosa has not seen: created with a display name from the platform name
/// and the welcome bonus, and their row of the people cache, in one transaction.
pub async fn join(db: &PgPool, config: &Config, caller: &Caller) -> Result<Member, ApiError> {
    let name = initial_display_name(config, caller.name.as_deref(), &caller.email);
    let mut tx = db.begin().await?;
    match members::insert(&mut *tx, caller.user_id, &name).await? {
        Some(created) => {
            coins::welcome(&mut tx, config, created.user_id)
                .await
                .map_err(|e| ApiError::Internal(anyhow::anyhow!("welcome bonus: {e}")))?;
            people_repo::remember(&mut tx, caller).await?;
            tx.commit().await?;
            tracing::info!(user = %created.user_id, "new Baldosa member");
            Ok(created)
        }
        // A concurrent first request for the same person won the insert.
        None => {
            drop(tx);
            members::get(db, caller.user_id).await?.ok_or_else(|| {
                ApiError::Internal(anyhow::anyhow!("member vanished while being created"))
            })
        }
    }
}

/// Brings the caller's row of the people cache up to date; a new picture republishes their tiles.
async fn remember(db: &PgPool, limits: &bus::Limits, caller: &Caller) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    if people_repo::remember(&mut tx, caller).await? {
        outbox::owner_profile_changed(
            &crate::publisher::Queue::new(limits),
            &mut tx,
            caller.user_id,
        )
        .await?;
    }
    tx.commit().await
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn display_names_come_from_the_name_or_the_email() {
        let c = Config::defaults().unwrap();
        assert_eq!(initial_display_name(&c, Some(" Ana "), "x@y.z"), "Ana");
        assert_eq!(initial_display_name(&c, None, "ana.p@example.com"), "ana.p");
        assert_eq!(initial_display_name(&c, Some("  "), "bo@example.com"), "bo");
        let long = "x".repeat(200);
        assert_eq!(
            initial_display_name(&c, Some(&long), "a@b.c")
                .chars()
                .count(),
            c.limits.text.display_name_max as usize
        );
    }
}
