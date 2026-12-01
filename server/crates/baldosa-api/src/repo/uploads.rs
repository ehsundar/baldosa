//! Upload slots (`uploads`, `docs/08-media-pipeline.md` §2): presigned `PUT`s to
//! `baldosa-private/incoming/{id}`, completed into images.

use sqlx::{PgConnection, PgExecutor};
use time::OffsetDateTime;
use uuid::Uuid;

/// `incoming/{upload_id}`: where the client `PUT`s the original.
pub fn incoming_key(upload: Uuid) -> String {
    format!("incoming/{upload}")
}

/// `originals/{upload_id}`: where the worker keeps the original once processed.
pub fn original_key(upload: Uuid) -> String {
    format!("originals/{upload}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upload {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub object_key: String,
    pub content_type: String,
    pub declared_bytes: i64,
    pub actual_bytes: Option<i64>,
    pub status: String,
    pub expires_at: OffsetDateTime,
}

/// What a user has in flight, for the slot caps (`docs/14-limits.md` §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    /// Slots still pending and not expired.
    pub pending: i64,
    /// Slots requested in the last 24 hours.
    pub last_day: i64,
    /// Bytes of completed originals plus declared bytes of live pending slots.
    pub stored_bytes: i64,
}

/// Locks the user's row so concurrent slot requests are counted one after the other. `FOR NO KEY
/// UPDATE`: it does not block inserts that reference the user (sessions, ledger rows), and callers hold
/// it only around database work, never across storage calls.
pub async fn lock_owner(conn: &mut PgConnection, owner: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "SELECT id FROM users WHERE id = $1 FOR NO KEY UPDATE",
        owner
    )
    .fetch_optional(conn)
    .await?;
    Ok(())
}

pub async fn usage(db: impl PgExecutor<'_>, owner: Uuid) -> Result<Usage, sqlx::Error> {
    sqlx::query_as!(
        Usage,
        r#"SELECT
             COUNT(*) FILTER (WHERE status = 'pending' AND expires_at > now()) AS "pending!",
             COUNT(*) FILTER (WHERE created_at > now() - interval '1 day') AS "last_day!",
             COALESCE(SUM(CASE
                 WHEN status = 'completed' THEN actual_bytes
                 WHEN status = 'pending' AND expires_at > now() THEN declared_bytes
                 ELSE 0 END), 0)::bigint AS "stored_bytes!"
           FROM uploads WHERE owner_id = $1"#,
        owner
    )
    .fetch_one(db)
    .await
}

pub async fn insert(
    db: impl PgExecutor<'_>,
    id: Uuid,
    owner: Uuid,
    content_type: &str,
    declared_bytes: i64,
    expires_at: OffsetDateTime,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO uploads (id, owner_id, object_key, content_type, declared_bytes, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6)",
        id,
        owner,
        incoming_key(id),
        content_type,
        declared_bytes,
        expires_at
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The upload, locked for the rest of the transaction; `None` unless it exists and is `owner`'s.
pub async fn lock_owned(
    conn: &mut PgConnection,
    id: Uuid,
    owner: Uuid,
) -> Result<Option<Upload>, sqlx::Error> {
    sqlx::query_as!(
        Upload,
        "SELECT id, owner_id, object_key, content_type, declared_bytes, actual_bytes, status, expires_at
         FROM uploads WHERE id = $1 AND owner_id = $2 FOR UPDATE",
        id,
        owner
    )
    .fetch_optional(conn)
    .await
}

pub async fn get(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<Upload>, sqlx::Error> {
    sqlx::query_as!(
        Upload,
        "SELECT id, owner_id, object_key, content_type, declared_bytes, actual_bytes, status, expires_at
         FROM uploads WHERE id = $1",
        id
    )
    .fetch_optional(db)
    .await
}

pub async fn mark_completed(
    db: impl PgExecutor<'_>,
    id: Uuid,
    actual_bytes: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE uploads SET status = 'completed', actual_bytes = $2, completed_at = now()
         WHERE id = $1",
        id,
        actual_bytes
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn mark_expired(db: impl PgExecutor<'_>, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE uploads SET status = 'expired' WHERE id = $1 AND status = 'pending'",
        id
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The original moved from `incoming/` to `originals/`.
pub async fn set_original_key(db: impl PgExecutor<'_>, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE uploads SET object_key = $2 WHERE id = $1",
        id,
        original_key(id)
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The oldest image made from an upload (a retried `complete` answers with it).
pub async fn first_image(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT id FROM images WHERE upload_id = $1 ORDER BY created_at, id LIMIT 1",
        id
    )
    .fetch_optional(db)
    .await
}

/// Slots that never completed and expired more than `older_than` ago, with their object keys, for
/// the cleanup (`docs/08-media-pipeline.md` §6). Deleting them is [`delete`].
pub async fn abandoned(
    db: impl PgExecutor<'_>,
    expired_before: OffsetDateTime,
) -> Result<Vec<(Uuid, String)>, sqlx::Error> {
    let rows = sqlx::query!(
        "SELECT id, object_key FROM uploads
         WHERE status <> 'completed' AND expires_at < $1
         ORDER BY expires_at",
        expired_before
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|r| (r.id, r.object_key)).collect())
}

/// Completed uploads no image is made from any more (their images were cleaned up).
pub async fn unused_completed(db: impl PgExecutor<'_>) -> Result<Vec<(Uuid, String)>, sqlx::Error> {
    let rows = sqlx::query!(
        "SELECT u.id, u.object_key FROM uploads u
         WHERE u.status = 'completed'
           AND NOT EXISTS (SELECT 1 FROM images i WHERE i.upload_id = u.id)
         ORDER BY u.id"
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|r| (r.id, r.object_key)).collect())
}

/// Deletes upload rows that no image references; returns those deleted.
pub async fn delete(db: impl PgExecutor<'_>, ids: &[Uuid]) -> Result<Vec<Uuid>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    sqlx::query_scalar!(
        "DELETE FROM uploads u WHERE u.id = ANY($1)
           AND NOT EXISTS (SELECT 1 FROM images i WHERE i.upload_id = u.id)
         RETURNING u.id",
        ids
    )
    .fetch_all(db)
    .await
}

/// The current object key of every upload (orphan sweep of the private bucket).
pub async fn all_keys(db: impl PgExecutor<'_>) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar!("SELECT object_key FROM uploads")
        .fetch_all(db)
        .await
}
