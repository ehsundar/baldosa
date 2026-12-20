//! Other people (ADR-0037, `kit::people`): who people are (email, name, picture, platform status), a
//! cache for owners' avatars on published tiles and the admin screens. Filled by identity's events
//! (`tiles.people`, [`crate::auth::people::on_identity`]) and by each person's own writes, from the
//! gateway's headers. A missing row means "nothing known": no avatar, the id instead of an email.

use bui_server::gateway::Caller;
use kit::people::Profile;
use sqlx::{PgConnection, PgExecutor};
use uuid::Uuid;

/// What a change to a person's row changed, for republishing their tiles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Changed {
    pub picture: bool,
    /// `Some(true)` when they became suspended, `Some(false)` when restored.
    pub suspended: Option<bool>,
}

/// Stores what identity says about a person, and says what changed.
pub async fn store(conn: &mut PgConnection, id: Uuid, p: &Profile) -> Result<Changed, sqlx::Error> {
    let before = sqlx::query!(
        "SELECT picture, status FROM people WHERE id = $1 FOR UPDATE",
        id
    )
    .fetch_optional(&mut *conn)
    .await?;
    sqlx::query!(
        "INSERT INTO people (id, email, name, picture, status) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (id) DO UPDATE
           SET email = EXCLUDED.email, name = EXCLUDED.name, picture = EXCLUDED.picture,
               status = EXCLUDED.status, updated_at = now()",
        id,
        p.email,
        p.name,
        p.picture,
        p.status,
    )
    .execute(&mut *conn)
    .await?;
    let (picture, status) = before.map_or((None, "active".to_owned()), |b| (b.picture, b.status));
    Ok(Changed {
        picture: picture != p.picture,
        suspended: (status != p.status).then(|| p.suspended()),
    })
}

/// The caller as their headers say, written only when something differs (their own writes). `true`
/// when the picture changed (their tiles show it).
pub async fn remember(conn: &mut PgConnection, c: &Caller) -> Result<bool, sqlx::Error> {
    let before = sqlx::query_scalar!("SELECT picture FROM people WHERE id = $1", c.user_id)
        .fetch_optional(&mut *conn)
        .await?;
    sqlx::query!(
        "INSERT INTO people (id, email, name, picture) VALUES ($1, $2, $3, $4)
         ON CONFLICT (id) DO UPDATE
           SET email = EXCLUDED.email, name = EXCLUDED.name, picture = EXCLUDED.picture,
               updated_at = now()
         WHERE (people.email, people.name, people.picture)
               IS DISTINCT FROM (EXCLUDED.email, EXCLUDED.name, EXCLUDED.picture)",
        c.user_id,
        c.email,
        c.name,
        c.picture,
    )
    .execute(&mut *conn)
    .await?;
    Ok(before.is_some_and(|p| p != c.picture))
}

pub async fn forget(db: impl PgExecutor<'_>, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!("DELETE FROM people WHERE id = $1", id)
        .execute(db)
        .await?;
    Ok(())
}
