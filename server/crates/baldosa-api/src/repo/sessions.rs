//! Server-issued sessions (`docs/07-auth.md` §4). Only the SHA-256 of a token is stored.

use sqlx::{PgConnection, PgExecutor};
use time::OffsetDateTime;
use uuid::Uuid;

/// A live session joined with its (active) user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRow {
    pub session_id: Uuid,
    pub user_id: Uuid,
    pub email: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub role: String,
    pub expires_at: OffsetDateTime,
    pub last_seen_at: OffsetDateTime,
}

/// One of a user's sessions, for the sessions list on `/me`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSummary {
    pub id: Uuid,
    pub client: String,
    pub created_at: OffsetDateTime,
    pub last_seen_at: OffsetDateTime,
}

/// Creates a session and evicts the user's expired sessions and the oldest ones beyond `cap`
/// (`limits.api.sessions_per_user`), in the caller's transaction.
pub async fn create(
    conn: &mut PgConnection,
    user: Uuid,
    token_hash: &[u8],
    client: &str,
    expires_at: OffsetDateTime,
    cap: u32,
) -> Result<Uuid, sqlx::Error> {
    let id = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO sessions (id, user_id, token_hash, client, expires_at) VALUES ($1, $2, $3, $4, $5)",
        id,
        user,
        token_hash,
        client,
        expires_at
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query!(
        "DELETE FROM sessions
         WHERE user_id = $1
           AND (expires_at <= now()
                OR id NOT IN (SELECT id FROM sessions WHERE user_id = $1
                              ORDER BY created_at DESC, id DESC LIMIT $2))",
        user,
        i64::from(cap)
    )
    .execute(&mut *conn)
    .await?;
    Ok(id)
}

/// The unexpired session with this token hash, if its user is active.
pub async fn lookup(
    db: impl PgExecutor<'_>,
    token_hash: &[u8],
) -> Result<Option<SessionRow>, sqlx::Error> {
    sqlx::query_as!(
        SessionRow,
        "SELECT s.id AS session_id, u.id AS user_id, u.email, u.display_name, u.avatar_url, u.role,
                s.expires_at, s.last_seen_at
         FROM sessions s JOIN users u ON u.id = s.user_id
         WHERE s.token_hash = $1 AND s.expires_at > now() AND u.status = 'active'",
        token_hash
    )
    .fetch_optional(db)
    .await
}

/// Sliding renewal: marks the session seen and moves its expiry. `false` if it is gone.
pub async fn renew(
    db: impl PgExecutor<'_>,
    id: Uuid,
    expires_at: OffsetDateTime,
) -> Result<bool, sqlx::Error> {
    let done = sqlx::query!(
        "UPDATE sessions SET last_seen_at = now(), expires_at = $2 WHERE id = $1 AND expires_at > now()",
        id,
        expires_at
    )
    .execute(db)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Ends one session of `user`; `false` if there was none.
pub async fn delete(db: impl PgExecutor<'_>, user: Uuid, id: Uuid) -> Result<bool, sqlx::Error> {
    let done = sqlx::query!(
        "DELETE FROM sessions WHERE id = $1 AND user_id = $2",
        id,
        user
    )
    .execute(db)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// "Sign out everywhere": ends every session of `user`. Returns how many.
pub async fn delete_all(db: impl PgExecutor<'_>, user: Uuid) -> Result<u64, sqlx::Error> {
    Ok(
        sqlx::query!("DELETE FROM sessions WHERE user_id = $1", user)
            .execute(db)
            .await?
            .rows_affected(),
    )
}

/// The user's unexpired sessions, most recently used first.
pub async fn list(db: impl PgExecutor<'_>, user: Uuid) -> Result<Vec<SessionSummary>, sqlx::Error> {
    sqlx::query_as!(
        SessionSummary,
        "SELECT id, client, created_at, last_seen_at FROM sessions
         WHERE user_id = $1 AND expires_at > now()
         ORDER BY last_seen_at DESC, id DESC",
        user
    )
    .fetch_all(db)
    .await
}
