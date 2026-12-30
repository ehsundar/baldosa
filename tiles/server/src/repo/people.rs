//! Other people (ADR-0037, `kit::people`): who people are (email, name, picture, platform status), a
//! cache for owners on published tiles and the admin screens (`display_name` is the name to show). Filled by identity's events
//! (`tiles.people`, [`crate::auth::people::on_identity`]) and by each person's own writes, from the
//! gateway's headers. A missing row means "nothing known": "Member", no avatar, the id instead of an email.

use bui_server::gateway::Caller;
use kit::people::Profile;
use sqlx::{PgConnection, PgExecutor};
use uuid::Uuid;

/// What a change to a person's row changed, for republishing their tiles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Changed {
    /// The name shown or the picture: both are in their tile documents.
    pub profile: bool,
    /// `Some(true)` when they became suspended, `Some(false)` when restored.
    pub suspended: Option<bool>,
}

/// Stores what identity says about a person, and says what changed.
pub async fn store(conn: &mut PgConnection, id: Uuid, p: &Profile) -> Result<Changed, sqlx::Error> {
    let before = sqlx::query!(
        r#"SELECT display_name AS "display_name!", picture, status FROM people WHERE id = $1 FOR UPDATE"#,
        id
    )
    .fetch_optional(&mut *conn)
    .await?;
    let after = sqlx::query!(
        r#"INSERT INTO people (id, email, name, picture, status) VALUES ($1, $2, $3, $4, $5)
           ON CONFLICT (id) DO UPDATE
             SET email = EXCLUDED.email, name = EXCLUDED.name, picture = EXCLUDED.picture,
                 status = EXCLUDED.status, updated_at = now()
           RETURNING display_name AS "display_name!", picture"#,
        id,
        p.email,
        p.name,
        p.picture,
        p.status,
    )
    .fetch_one(&mut *conn)
    .await?;
    let status = before.as_ref().map_or("active", |b| b.status.as_str());
    Ok(Changed {
        suspended: (status != p.status).then(|| p.suspended()),
        profile: before
            .is_none_or(|b| (b.display_name, b.picture) != (after.display_name, after.picture)),
    })
}

/// The caller as their headers say, written only when something differs (their own writes). `true`
/// when the name shown or the picture changed (their tiles show both).
pub async fn remember(conn: &mut PgConnection, c: &Caller) -> Result<bool, sqlx::Error> {
    let before = sqlx::query!(
        r#"SELECT display_name AS "display_name!", picture FROM people WHERE id = $1"#,
        c.user_id
    )
    .fetch_optional(&mut *conn)
    .await?;
    let written = sqlx::query!(
        r#"INSERT INTO people (id, email, name, picture) VALUES ($1, $2, $3, $4)
           ON CONFLICT (id) DO UPDATE
             SET email = EXCLUDED.email, name = EXCLUDED.name, picture = EXCLUDED.picture,
                 updated_at = now()
           WHERE (people.email, people.name, people.picture)
                 IS DISTINCT FROM (EXCLUDED.email, EXCLUDED.name, EXCLUDED.picture)
           RETURNING display_name AS "display_name!", picture"#,
        c.user_id,
        c.email,
        c.name,
        c.picture,
    )
    .fetch_optional(&mut *conn)
    .await?;
    Ok(match (before, written) {
        (Some(b), Some(w)) => (b.display_name, b.picture) != (w.display_name, w.picture),
        _ => false,
    })
}

pub async fn forget(db: impl PgExecutor<'_>, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!("DELETE FROM people WHERE id = $1", id)
        .execute(db)
        .await?;
    Ok(())
}

/// What `id` is called.
pub async fn display_name(
    db: impl sqlx::PgExecutor<'_>,
    id: Uuid,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT display_name AS "display_name!" FROM people WHERE id = $1"#,
        id
    )
    .fetch_optional(db)
    .await
}
