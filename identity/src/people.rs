//! People created before they sign in, and erased if they never do (ADR-0031, identity/docs/identity.md §14).
//! One implementation for the internal API (`POST /internal/users`), the admin site's Invite and Erase,
//! the CLI and the scheduled erasure, each publishing its event in the same transaction.

use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::{
    config::Config,
    events::{self, CreatedBy, Origin},
    repo::{self, NewPerson, User},
};

#[derive(Debug, thiserror::Error)]
pub enum PeopleError {
    #[error("Enter a valid email address.")]
    InvalidEmail,
    #[error("The name is too long or contains control characters.")]
    InvalidName,
    #[error("Too many people created today; try again tomorrow.")]
    OverCap,
    #[error(transparent)]
    Db(#[from] sqlx::Error),
    #[error(transparent)]
    Bus(#[from] bus::Error),
}

/// A plausible email address, trimmed: one `@`, something on each side, a dot in the domain, no
/// spaces, control characters or characters that would break a header; at most `max` characters.
/// Whether it receives mail is only known when a message bounces.
pub fn normalise_email(raw: &str, max: usize) -> Option<String> {
    let email = raw.trim();
    let (local, domain) = email.split_once('@')?;
    let ok = !local.is_empty()
        && email.chars().count() <= max
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains('@')
        && email
            .chars()
            .all(|c| !c.is_whitespace() && !c.is_control() && !"<>,;:\"()[]\\".contains(c));
    ok.then(|| email.to_owned())
}

/// A display name, trimmed, at most `max` characters; `None` for an empty one.
pub fn normalise_name(raw: Option<&str>, max: usize) -> Result<Option<String>, PeopleError> {
    let Some(name) = raw.map(str::trim).filter(|n| !n.is_empty()) else {
        return Ok(None);
    };
    if name.chars().count() > max || name.chars().any(char::is_control) {
        return Err(PeopleError::InvalidName);
    }
    Ok(Some(name.to_owned()))
}

/// What [`create`] did.
#[derive(Debug)]
pub struct Created {
    pub user: User,
    /// A new row; false when someone with this email already existed (who may have signed in).
    pub created: bool,
}

/// The person with `email`, created before they sign in when there is none, on behalf of `by.app`
/// (capped per day) and `by.user`. Publishes `user.created` for a new row.
pub async fn create(
    db: &PgPool,
    publisher: &bus::Publisher,
    config: &Config,
    email: &str,
    name: Option<&str>,
    origin: Origin,
    by: CreatedBy<'_>,
) -> Result<Created, PeopleError> {
    let limits = &config.limits;
    let email = normalise_email(email, limits.email_max).ok_or(PeopleError::InvalidEmail)?;
    let name = normalise_name(name, limits.name_max)?;
    let mut tx = db.begin().await?;
    if let Some(user) = repo::user_by_email(&mut tx, &email).await? {
        return Ok(Created {
            user,
            created: false,
        });
    }
    if repo::people_created_today(&mut tx, by.app).await? >= limits.people_created_per_app_per_day {
        return Err(PeopleError::OverCap);
    }
    let (user, created) = repo::find_or_create_person(
        &mut tx,
        &NewPerson {
            email: &email,
            name: name.as_deref(),
            origin: origin.as_str(),
            created_by_app: by.app,
            created_by_user: by.user,
        },
        &config.default_roles,
    )
    .await?;
    if created {
        events::created(publisher, &mut tx, user.id, origin, Some(by)).await?;
    }
    tx.commit().await?;
    if created {
        tracing::info!(user = %user.id, app = by.app, origin = origin.as_str(), "person created before sign-in");
    }
    Ok(Created { user, created })
}

/// Erases `id` if they never signed in, publishing `user.erased`, in `conn`'s transaction. Whether
/// they were erased (people who signed in never are).
pub async fn erase_in(
    conn: &mut PgConnection,
    publisher: &bus::Publisher,
    id: Uuid,
) -> Result<bool, PeopleError> {
    if !repo::erase_never_signed_in(&mut *conn, id).await? {
        return Ok(false);
    }
    events::erased(publisher, conn, id).await?;
    tracing::info!(user = %id, "person who never signed in erased");
    Ok(true)
}

/// [`erase_in`] in a transaction of its own.
pub async fn erase(db: &PgPool, publisher: &bus::Publisher, id: Uuid) -> Result<bool, PeopleError> {
    let mut tx = db.begin().await?;
    let erased = erase_in(&mut tx, publisher, id).await?;
    tx.commit().await?;
    Ok(erased)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emails_are_checked_and_trimmed() {
        assert_eq!(
            normalise_email("  Ana@Example.com ", 254).as_deref(),
            Some("Ana@Example.com")
        );
        for bad in [
            "",
            "ana",
            "@example.com",
            "ana@",
            "ana@example",
            "ana@.com",
            "ana@example.",
            "a na@example.com",
            "ana@ex@ample.com",
            "Ana <ana@example.com>",
            "ana@example.com\r\nBcc: x@y.z",
        ] {
            assert!(normalise_email(bad, 254).is_none(), "{bad:?}");
        }
        assert!(normalise_email("a@b.co", 5).is_none(), "over the cap");
    }

    #[test]
    fn names_are_optional_and_capped() {
        assert_eq!(normalise_name(None, 10).unwrap(), None);
        assert_eq!(normalise_name(Some("  "), 10).unwrap(), None);
        assert_eq!(
            normalise_name(Some(" Ana "), 10).unwrap().as_deref(),
            Some("Ana")
        );
        assert!(normalise_name(Some("a\u{7}b"), 10).is_err());
        assert!(normalise_name(Some("abcdefghijk"), 10).is_err());
    }
}
