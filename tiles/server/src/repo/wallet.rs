//! Holds in the platform wallet and the admin's attention list (migration 0023,
//! `tiles/docs/data-model.md`): `wallet_holds`, `wallet_attention`.

use sqlx::{PgConnection, PgExecutor};
use time::OffsetDateTime;
use uuid::Uuid;

/// A hold Baldosa recorded with a rental or an extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoldRow {
    pub hold_id: Uuid,
    pub idempotency_key: String,
    pub user_id: Uuid,
    pub rental_id: Uuid,
    pub purpose: String,
    pub amount: i64,
    pub days: i32,
    pub status: String,
    pub created_at: OffsetDateTime,
}

/// A hold to record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewHold<'a> {
    pub hold_id: Uuid,
    pub idempotency_key: &'a str,
    pub user_id: Uuid,
    pub rental_id: Uuid,
    pub purpose: &'a str,
    pub amount: i64,
    pub days: i32,
}

pub async fn insert_hold(conn: &mut PgConnection, h: &NewHold<'_>) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO wallet_holds (hold_id, idempotency_key, user_id, rental_id, purpose, amount, days)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
        h.hold_id,
        h.idempotency_key,
        h.user_id,
        h.rental_id,
        h.purpose,
        h.amount,
        h.days
    )
    .execute(conn)
    .await?;
    Ok(())
}

/// The hold recorded under an action's key (`rent:{user}:{key}` / `renew:{user}:{key}`).
pub async fn hold_by_key(
    db: impl PgExecutor<'_>,
    key: &str,
) -> Result<Option<HoldRow>, sqlx::Error> {
    sqlx::query_as!(
        HoldRow,
        "SELECT hold_id, idempotency_key, user_id, rental_id, purpose, amount, days, status, created_at
           FROM wallet_holds WHERE idempotency_key = $1",
        key
    )
    .fetch_optional(db)
    .await
}

pub async fn hold(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<HoldRow>, sqlx::Error> {
    sqlx::query_as!(
        HoldRow,
        "SELECT hold_id, idempotency_key, user_id, rental_id, purpose, amount, days, status, created_at
           FROM wallet_holds WHERE hold_id = $1",
        id
    )
    .fetch_optional(db)
    .await
}

/// Marks a held hold `captured` or `lost`; `false` when it was not `held` any more.
pub async fn settle(db: impl PgExecutor<'_>, id: Uuid, status: &str) -> Result<bool, sqlx::Error> {
    let r = sqlx::query!(
        "UPDATE wallet_holds SET status = $2, settled_at = now()
          WHERE hold_id = $1 AND status = 'held'",
        id,
        status
    )
    .execute(db)
    .await?;
    Ok(r.rows_affected() == 1)
}

/// Marks a hold `captured` (from `held`, or from `lost` when a later capture succeeded after all);
/// `false` when it already was.
pub async fn mark_captured(db: impl PgExecutor<'_>, id: Uuid) -> Result<bool, sqlx::Error> {
    let r = sqlx::query!(
        "UPDATE wallet_holds SET status = 'captured', settled_at = now()
          WHERE hold_id = $1 AND status IN ('held', 'lost')",
        id
    )
    .execute(db)
    .await?;
    Ok(r.rows_affected() == 1)
}

/// Holds still `held` more than `older_than_secs` after they were placed, with no attention row:
/// their capture died without settling them (oldest first).
pub async fn stale_held(
    db: impl PgExecutor<'_>,
    older_than_secs: i64,
    limit: i64,
) -> Result<Vec<HoldRow>, sqlx::Error> {
    sqlx::query_as!(
        HoldRow,
        "SELECT h.hold_id, h.idempotency_key, h.user_id, h.rental_id, h.purpose, h.amount, h.days,
                h.status, h.created_at
           FROM wallet_holds h
          WHERE h.status = 'held'
            AND h.created_at < now() - make_interval(secs => $1::bigint::double precision)
            AND NOT EXISTS (SELECT 1 FROM wallet_attention a WHERE a.hold_id = h.hold_id)
          ORDER BY h.created_at
          LIMIT $2",
        older_than_secs,
        limit
    )
    .fetch_all(db)
    .await
}

/// Holds by status (`held`, `captured`, `lost`): counts for the admin.
pub async fn counts(db: impl PgExecutor<'_>) -> Result<Vec<(String, i64)>, sqlx::Error> {
    Ok(sqlx::query!(
        r#"SELECT status, count(*) AS "n!" FROM wallet_holds GROUP BY status ORDER BY status"#
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| (r.status, r.n))
    .collect())
}

/// An open or resolved attention row, with its hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttentionRow {
    pub id: i64,
    pub hold_id: Uuid,
    pub reason: String,
    pub detail: String,
    pub created_at: OffsetDateTime,
    pub resolved_at: Option<OffsetDateTime>,
    pub user_id: Uuid,
    pub rental_id: Uuid,
    pub amount: i64,
    pub purpose: String,
}

/// Records that `hold` needs an admin (once per hold; `false` when it was already recorded).
pub async fn insert_attention(
    db: impl PgExecutor<'_>,
    hold: Uuid,
    reason: &str,
    detail: &str,
) -> Result<bool, sqlx::Error> {
    let r = sqlx::query!(
        "INSERT INTO wallet_attention (hold_id, reason, detail) VALUES ($1, $2, $3)
         ON CONFLICT (hold_id) DO NOTHING",
        hold,
        reason,
        detail
    )
    .execute(db)
    .await?;
    Ok(r.rows_affected() == 1)
}

/// Open attention rows, oldest first.
pub async fn open_attention(
    db: impl PgExecutor<'_>,
    limit: i64,
) -> Result<Vec<AttentionRow>, sqlx::Error> {
    sqlx::query_as!(
        AttentionRow,
        "SELECT a.id, a.hold_id, a.reason, a.detail, a.created_at, a.resolved_at,
                h.user_id, h.rental_id, h.amount, h.purpose
           FROM wallet_attention a JOIN wallet_holds h USING (hold_id)
          WHERE a.resolved_at IS NULL
          ORDER BY a.created_at, a.id
          LIMIT $1",
        limit
    )
    .fetch_all(db)
    .await
}

/// Resolves an open attention row; `false` when there is no such open row.
pub async fn resolve_attention(
    db: impl PgExecutor<'_>,
    id: i64,
    by: Option<Uuid>,
) -> Result<bool, sqlx::Error> {
    let r = sqlx::query!(
        "UPDATE wallet_attention SET resolved_at = now(), resolved_by = $2
          WHERE id = $1 AND resolved_at IS NULL",
        id,
        by
    )
    .execute(db)
    .await?;
    Ok(r.rows_affected() == 1)
}
