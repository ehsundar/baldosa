//! Passes from the store (migration 0022): applied grants (lots), refused grants and pass uses.

use sqlx::{PgConnection, PgExecutor};
use time::OffsetDateTime;
use uuid::Uuid;

/// One applied grant (a lot of passes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassGrant {
    pub grant_id: Uuid,
    pub order_id: Uuid,
    pub user_id: Uuid,
    /// `tile` · `renewal`.
    pub kind: String,
    pub days: i32,
    pub quantity: i32,
    pub used: i32,
    pub revoked: i32,
    pub created_at: OffsetDateTime,
    pub revoked_at: Option<OffsetDateTime>,
}

/// A grant to insert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewPassGrant<'a> {
    pub grant_id: Uuid,
    pub order_id: Uuid,
    pub user_id: Uuid,
    pub kind: &'a str,
    pub days: i32,
    pub quantity: i32,
    pub message_id: Uuid,
}

/// Inserts a grant; `false` when this grant id was applied before (nothing changes).
pub async fn insert_grant(
    db: impl PgExecutor<'_>,
    g: &NewPassGrant<'_>,
) -> Result<bool, sqlx::Error> {
    let done = sqlx::query!(
        "INSERT INTO pass_grants (grant_id, order_id, user_id, kind, days, quantity, message_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (grant_id) DO NOTHING",
        g.grant_id,
        g.order_id,
        g.user_id,
        g.kind,
        g.days,
        g.quantity,
        g.message_id
    )
    .execute(db)
    .await?;
    Ok(done.rows_affected() == 1)
}

pub async fn grant(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<PassGrant>, sqlx::Error> {
    sqlx::query_as!(
        PassGrant,
        "SELECT grant_id, order_id, user_id, kind, days, quantity, used, revoked, created_at,
                revoked_at
         FROM pass_grants WHERE grant_id = $1",
        id
    )
    .fetch_optional(db)
    .await
}

/// The grant, locked for a revoke.
pub async fn lock_grant(
    conn: &mut PgConnection,
    id: Uuid,
) -> Result<Option<PassGrant>, sqlx::Error> {
    sqlx::query_as!(
        PassGrant,
        "SELECT grant_id, order_id, user_id, kind, days, quantity, used, revoked, created_at,
                revoked_at
         FROM pass_grants WHERE grant_id = $1 FOR UPDATE",
        id
    )
    .fetch_optional(conn)
    .await
}

/// Takes back `count` more passes of the grant and records the revoke.
pub async fn revoke(
    db: impl PgExecutor<'_>,
    id: Uuid,
    count: i32,
    reason: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE pass_grants
         SET revoked = revoked + $2, revoked_at = COALESCE(revoked_at, now()),
             revoke_reason = COALESCE(revoke_reason, $3)
         WHERE grant_id = $1",
        id,
        count,
        reason
    )
    .execute(db)
    .await?;
    Ok(())
}

/// A refused grant to record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rejection<'a> {
    pub grant_id: Uuid,
    pub order_id: Uuid,
    pub user_id: Uuid,
    pub grant_type: &'a str,
    pub reason: &'a str,
    pub message_id: Uuid,
}

/// Records a refused grant (the first reason stays).
pub async fn insert_rejection(
    db: impl PgExecutor<'_>,
    r: &Rejection<'_>,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO pass_grant_rejections (grant_id, order_id, user_id, grant_type, reason, message_id)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (grant_id) DO NOTHING",
        r.grant_id,
        r.order_id,
        r.user_id,
        r.grant_type,
        r.reason,
        r.message_id
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Why a grant was refused, if it was.
pub async fn rejection(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT reason FROM pass_grant_rejections WHERE grant_id = $1",
        id
    )
    .fetch_optional(db)
    .await
}

/// Passes a user holds of one kind and length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Balance {
    pub kind: String,
    pub days: i32,
    pub available: i64,
}

/// The user's unused passes per kind and length (kind, then days ascending); empty groups left out.
pub async fn balances(db: impl PgExecutor<'_>, user: Uuid) -> Result<Vec<Balance>, sqlx::Error> {
    sqlx::query_as!(
        Balance,
        r#"SELECT kind, days, SUM(quantity - used - revoked)::bigint AS "available!"
           FROM pass_grants
           WHERE user_id = $1 AND used + revoked < quantity
           GROUP BY kind, days
           ORDER BY kind DESC, days"#,
        user
    )
    .fetch_all(db)
    .await
}

/// Locks the user's oldest lot of `kind` and `days` with a pass left.
///
/// Not one `… LIMIT 1 FOR UPDATE`: when that row is revoked or used up while we wait for its lock,
/// Postgres re-checks it, drops it and returns nothing, although a younger lot may still have
/// passes. Instead the candidates are read without locks and locked one by one (oldest first), each
/// re-checked under its lock.
pub async fn lock_oldest_available(
    conn: &mut PgConnection,
    user: Uuid,
    kind: &str,
    days: i32,
) -> Result<Option<Uuid>, sqlx::Error> {
    let candidates = sqlx::query_scalar!(
        "SELECT grant_id FROM pass_grants
         WHERE user_id = $1 AND kind = $2 AND days = $3 AND used + revoked < quantity
         ORDER BY created_at, grant_id",
        user,
        kind,
        days
    )
    .fetch_all(&mut *conn)
    .await?;
    for id in candidates {
        let locked = sqlx::query_scalar!(
            "SELECT grant_id FROM pass_grants
             WHERE grant_id = $1 AND used + revoked < quantity
             FOR UPDATE",
            id
        )
        .fetch_optional(&mut *conn)
        .await?;
        if locked.is_some() {
            return Ok(locked);
        }
    }
    Ok(None)
}

/// A pass use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassUse {
    pub grant_id: Uuid,
    pub user_id: Uuid,
    pub kind: String,
    pub days: i32,
    pub rental_id: Uuid,
}

/// Records a pass used for `rental` (the `pass_uses_count` trigger counts it against its lot).
pub async fn insert_use(
    db: impl PgExecutor<'_>,
    grant: Uuid,
    user: Uuid,
    kind: &str,
    days: i32,
    rental: Uuid,
    key: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO pass_uses (id, grant_id, user_id, kind, days, rental_id, idempotency_key)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
        Uuid::now_v7(),
        grant,
        user,
        kind,
        days,
        rental,
        key
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The pass use made under an idempotency key (a retried action finds it).
pub async fn use_by_key(
    db: impl PgExecutor<'_>,
    key: &str,
) -> Result<Option<PassUse>, sqlx::Error> {
    sqlx::query_as!(
        PassUse,
        "SELECT grant_id, user_id, kind, days, rental_id FROM pass_uses WHERE idempotency_key = $1",
        key
    )
    .fetch_optional(db)
    .await
}
