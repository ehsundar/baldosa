//! Authentication (`docs/07-auth.md`): Google ID token verification, the dev sign-in, sessions and
//! the request extractors.
//!
//! Sign-in upserts the user and derives the role from `auth.admin_emails` every time (config is the
//! only way to grant admin). The role is also re-checked whenever a session resolves
//! ([`effective_role`]) and synced at start-up, so removing an email from the list demotes at once.
//! Suspended users cannot sign in, and their sessions stop resolving.

pub mod google;
pub mod nonce;
pub mod session;

use sqlx::PgPool;

pub use session::{Admin, MaybeUser, SessionUser, User};

use crate::{
    coins,
    config::Config,
    error::ApiError,
    outbox,
    repo::users::{self, Role, User as UserRecord},
};

use self::google::GoogleIdentity;

/// Longest email accepted by the dev sign-in (RFC 5321 path limit).
const EMAIL_MAX: usize = 254;

/// `admin` iff the email is listed in `auth.admin_emails`.
pub fn role_for(config: &Config, email: &str) -> Role {
    if config.auth.is_admin_email(email) {
        Role::Admin
    } else {
        Role::Member
    }
}

/// The role a session acts with: a stored `admin` counts only while the email is still listed in
/// `auth.admin_emails` — or while `dev_auth` is on, so the dev sign-in's `admin` hint works locally
/// (production refuses `dev_auth`).
pub fn effective_role(
    auth: &crate::config::AuthConfig,
    dev_auth: bool,
    stored: Role,
    email: &str,
) -> Role {
    if stored == Role::Admin && (dev_auth || auth.is_admin_email(email)) {
        Role::Admin
    } else {
        Role::Member
    }
}

/// Start-up: brings stored roles in line with `auth.admin_emails` (see [`users::sync_admin_roles`]).
pub async fn sync_roles(db: &PgPool, config: &Config) -> Result<(), sqlx::Error> {
    let (promoted, demoted) =
        users::sync_admin_roles(db, &config.auth.admin_emails, config.dev_auth).await?;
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

/// Upserts the user behind a verified Google identity: by Google subject, else linking a user with
/// that email and no subject yet (dev-created), else a new user. Email, avatar and role are refreshed;
/// an avatar change republishes the user's tiles (`owner.avatar`).
pub async fn sign_in_google(
    db: &PgPool,
    config: &Config,
    id: &GoogleIdentity,
) -> Result<UserRecord, ApiError> {
    let role = role_for(config, &id.email);
    // Only https avatars can be shown in BUI documents.
    let avatar = id
        .picture
        .as_deref()
        .filter(|p| p.to_ascii_lowercase().starts_with("https://"));
    let mut tx = db.begin().await?;
    let mut found = users::lock_for_google(&mut tx, &id.sub, &id.email).await?;
    if found.is_none() {
        let name = initial_display_name(config, id.name.as_deref(), &id.email);
        match users::insert_google(&mut *tx, &id.sub, &id.email, &name, avatar, role).await? {
            Some(created) => {
                welcome(&mut tx, config, created.id).await?;
                tx.commit().await?;
                return Ok(created);
            }
            // A concurrent first sign-in for the same subject won the insert (ON CONFLICT waited
            // for it to commit): lock and refresh that user like any returning one.
            None => found = users::lock_for_google(&mut tx, &id.sub, &id.email).await?,
        }
    }
    let Some((existing, _)) = found else {
        return Err(ApiError::Internal(anyhow::anyhow!(
            "user for Google subject vanished during sign-in"
        )));
    };
    if !existing.active {
        return Err(ApiError::Suspended);
    }
    let user = users::update_sign_in(
        &mut *tx,
        existing.id,
        Some(&id.sub),
        &id.email,
        avatar,
        role,
    )
    .await?;
    if user.avatar_url != existing.avatar_url {
        outbox::owner_profile_changed(&mut tx, existing.id).await?;
    }
    tx.commit().await?;
    Ok(user)
}

/// The dev sign-in (only routed when `dev_auth` is on): the oldest user with this email, else a new
/// one. `admin` asks for the admin role on top of `auth.admin_emails`.
pub async fn sign_in_dev(
    db: &PgPool,
    config: &Config,
    email: &str,
    display_name: Option<&str>,
    admin: bool,
) -> Result<UserRecord, ApiError> {
    let email = email.trim();
    let well_formed = email.len() <= EMAIL_MAX
        && email
            .split_once('@')
            .is_some_and(|(local, domain)| !local.is_empty() && domain.contains('.'))
        && !email.chars().any(|c| c.is_whitespace() || c.is_control());
    if !well_formed {
        return Err(ApiError::InvalidRequest(
            "email must look like name@example.com".to_owned(),
        ));
    }
    let role = if admin {
        Role::Admin
    } else {
        role_for(config, email)
    };
    let mut tx = db.begin().await?;
    let user = match users::lock_by_email(&mut tx, email).await? {
        Some(existing) if !existing.active => return Err(ApiError::Suspended),
        Some(existing) => users::set_role(&mut *tx, existing.id, role).await?,
        None => {
            let name = initial_display_name(config, display_name, email);
            let user = users::insert(&mut *tx, None, email, &name, None, role).await?;
            welcome(&mut tx, config, user.id).await?;
            user
        }
    };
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
        assert_eq!(role_for(&c, "boss@example.com"), Role::Admin);
        assert_eq!(role_for(&c, "other@example.com"), Role::Member);
    }

    #[test]
    fn stored_admin_counts_only_while_listed_or_in_dev() {
        let mut c = Config::defaults().unwrap();
        c.auth.admin_emails = vec!["boss@example.com".into()];
        let r = |dev, stored, email| effective_role(&c.auth, dev, stored, email);
        assert_eq!(r(false, Role::Admin, "Boss@example.com"), Role::Admin);
        assert_eq!(r(false, Role::Admin, "former@example.com"), Role::Member);
        assert_eq!(r(true, Role::Admin, "former@example.com"), Role::Admin);
        assert_eq!(r(false, Role::Member, "boss@example.com"), Role::Member);
    }
}

#[cfg(test)]
mod flow_tests;
