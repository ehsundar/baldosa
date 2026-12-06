//! Authentication (`docs/07-auth.md`): sign-in belongs to the platform identity service and the
//! gateway; this module maps the gateway's identity onto Baldosa's own user (profile, role, coins).
//!
//! The role is `admin` when the email is in `auth.admin_emails` or the platform grants `admin` or
//! `baldosa.admin` (ADR-0022, `X-Auth-Roles`), re-read every time the user is resolved. Start-up syncs
//! stored roles with the email list; a role-based admin is promoted again on their next request.
//! Suspended Baldosa users act as visitors.

pub mod identity;
pub mod session;

use sqlx::PgPool;

pub use session::{Admin, GatewayIdentity, MaybeUser, SessionUser, User};

use crate::{
    coins,
    config::Config,
    error::ApiError,
    outbox,
    repo::users::{self, Role, User as UserRecord},
};

/// Platform roles that make a Baldosa admin.
pub const ADMIN_ROLES: [&str; 2] = ["admin", "baldosa.admin"];

/// `admin` iff the email is listed in `auth.admin_emails` or a platform role grants it.
pub fn role_for(config: &Config, email: &str, roles: &[String]) -> Role {
    if config.auth.is_admin_email(email) || roles.iter().any(|r| ADMIN_ROLES.contains(&r.as_str()))
    {
        Role::Admin
    } else {
        Role::Member
    }
}

/// Start-up: brings stored roles in line with `auth.admin_emails` (see [`users::sync_admin_roles`]).
pub async fn sync_roles(db: &PgPool, config: &Config) -> Result<(), sqlx::Error> {
    let (promoted, demoted) = users::sync_admin_roles(db, &config.auth.admin_emails).await?;
    if promoted + demoted > 0 {
        tracing::info!(
            promoted,
            demoted,
            "admin roles synced with auth.admin_emails"
        );
    }
    Ok(())
}

/// A display name for a new user: the provider's name, else the email's local part, cut to
/// `limits.text.display_name_max` characters.
pub fn initial_display_name(config: &Config, name: Option<&str>, email: &str) -> String {
    let max = usize::try_from(config.limits.text.display_name_max).unwrap_or(usize::MAX);
    let candidate = name
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| email.split('@').next().unwrap_or(email).trim());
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

/// The Baldosa user behind a platform identity: created on first sight (with the welcome bonus and a
/// display name from the platform name), else email, avatar and role are brought up to date. The
/// display name belongs to the user. An avatar change republishes the user's tiles (`owner.avatar`).
pub async fn upsert_platform_user(
    db: &PgPool,
    config: &Config,
    id: &GatewayIdentity,
) -> Result<UserRecord, ApiError> {
    let role = role_for(config, &id.email, &id.roles);
    // Only https avatars can be shown in BUI documents.
    let avatar = id
        .picture
        .as_deref()
        .filter(|p| p.to_ascii_lowercase().starts_with("https://"));
    let mut tx = db.begin().await?;
    let mut found = users::lock(&mut tx, id.user_id).await?;
    if found.is_none() {
        let name = initial_display_name(config, id.name.as_deref(), &id.email);
        match users::insert(&mut *tx, id.user_id, &id.email, &name, avatar, role).await? {
            Some(created) => {
                welcome(&mut tx, config, created.id).await?;
                tx.commit().await?;
                tracing::info!(user = %created.id, "new Baldosa user");
                return Ok(created);
            }
            // A concurrent first request for the same user won the insert: refresh that row.
            None => found = users::lock(&mut tx, id.user_id).await?,
        }
    }
    let Some(existing) = found else {
        return Err(ApiError::Internal(anyhow::anyhow!(
            "user vanished while being resolved"
        )));
    };
    if existing.email == id.email
        && existing.avatar_url.as_deref() == avatar
        && existing.role == role
    {
        tx.commit().await?;
        return Ok(existing);
    }
    let user = users::update_from_identity(&mut *tx, existing.id, &id.email, avatar, role).await?;
    if user.avatar_url != existing.avatar_url {
        outbox::owner_profile_changed(&mut tx, existing.id).await?;
    }
    tx.commit().await?;
    Ok(user)
}

/// The welcome bonus for a user created in this transaction (`coins.welcome_bonus`, 0 = off).
async fn welcome(
    conn: &mut sqlx::PgConnection,
    config: &Config,
    user: uuid::Uuid,
) -> Result<(), ApiError> {
    coins::welcome(conn, config, user)
        .await
        .map_err(|e| ApiError::Internal(anyhow::anyhow!("welcome bonus: {e}")))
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

    #[test]
    fn admin_role_comes_from_config_case_insensitively() {
        let mut c = Config::defaults().unwrap();
        c.auth.admin_emails = vec!["Boss@Example.com".into()];
        assert_eq!(role_for(&c, "boss@example.com", &[]), Role::Admin);
        assert_eq!(role_for(&c, "other@example.com", &[]), Role::Member);
        assert_eq!(
            role_for(&c, "other@example.com", &["baldosa.admin".into()]),
            Role::Admin
        );
        assert_eq!(
            role_for(&c, "other@example.com", &["admin".into()]),
            Role::Admin
        );
        assert_eq!(
            role_for(&c, "other@example.com", &["crm.editor".into()]),
            Role::Member
        );
    }
}
