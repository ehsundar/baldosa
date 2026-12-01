//! Vouchers and their redemptions (`docs/05-coins-and-rentals.md` §4, migration 0007).

use sqlx::{PgConnection, PgExecutor};
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Voucher {
    pub id: Uuid,
    pub code: String,
    pub amount: i64,
    pub max_redemptions: i32,
    pub redeemed_count: i32,
    pub expires_at: Option<OffsetDateTime>,
    pub disabled_at: Option<OffsetDateTime>,
    pub note: Option<String>,
    pub created_at: OffsetDateTime,
}

/// One redemption with the member's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redemption {
    pub transfer_id: Uuid,
    pub user_id: Uuid,
    pub display_name: String,
    pub email: String,
    pub created_at: OffsetDateTime,
}

/// A new voucher's terms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewVoucher<'a> {
    pub code: &'a str,
    pub amount: i64,
    pub max_redemptions: i32,
    pub expires_at: Option<OffsetDateTime>,
    pub note: Option<&'a str>,
    pub created_by: Option<Uuid>,
    pub idempotency_key: Option<&'a str>,
    /// SHA-256 of the creating request (with `idempotency_key`), so a reused key is detected.
    pub request_hash: Option<&'a [u8]>,
}

/// Inserts a voucher; `None` when the code is taken.
pub async fn insert(
    conn: &mut PgConnection,
    v: &NewVoucher<'_>,
) -> Result<Option<Voucher>, sqlx::Error> {
    sqlx::query_as!(
        Voucher,
        "INSERT INTO vouchers (id, code, amount, max_redemptions, expires_at, note, created_by,
                               idempotency_key, request_hash)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT (code) DO NOTHING
         RETURNING id, code, amount, max_redemptions, redeemed_count, expires_at, disabled_at, note,
                   created_at",
        Uuid::now_v7(),
        v.code,
        v.amount,
        v.max_redemptions,
        v.expires_at,
        v.note,
        v.created_by,
        v.idempotency_key,
        v.request_hash
    )
    .fetch_optional(conn)
    .await
}

/// The voucher created under this idempotency key, with its request hash (`None` for vouchers
/// created before migration 0012).
pub async fn by_idempotency_key(
    db: impl PgExecutor<'_>,
    key: &str,
) -> Result<Option<(Voucher, Option<Vec<u8>>)>, sqlx::Error> {
    Ok(sqlx::query!(
        "SELECT id, code, amount, max_redemptions, redeemed_count, expires_at, disabled_at, note,
                created_at, request_hash
         FROM vouchers WHERE idempotency_key = $1",
        key
    )
    .fetch_optional(db)
    .await?
    .map(|r| {
        (
            Voucher {
                id: r.id,
                code: r.code,
                amount: r.amount,
                max_redemptions: r.max_redemptions,
                redeemed_count: r.redeemed_count,
                expires_at: r.expires_at,
                disabled_at: r.disabled_at,
                note: r.note,
                created_at: r.created_at,
            },
            r.request_hash,
        )
    }))
}

pub async fn get(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<Voucher>, sqlx::Error> {
    sqlx::query_as!(
        Voucher,
        "SELECT id, code, amount, max_redemptions, redeemed_count, expires_at, disabled_at, note,
                created_at
         FROM vouchers WHERE id = $1",
        id
    )
    .fetch_optional(db)
    .await
}

pub async fn by_code(db: impl PgExecutor<'_>, code: &str) -> Result<Option<Voucher>, sqlx::Error> {
    sqlx::query_as!(
        Voucher,
        "SELECT id, code, amount, max_redemptions, redeemed_count, expires_at, disabled_at, note,
                created_at
         FROM vouchers WHERE code = $1",
        code
    )
    .fetch_optional(db)
    .await
}

/// Locks the voucher with this (normalised) code for a redemption.
pub async fn lock_by_code(
    conn: &mut PgConnection,
    code: &str,
) -> Result<Option<Voucher>, sqlx::Error> {
    sqlx::query_as!(
        Voucher,
        "SELECT id, code, amount, max_redemptions, redeemed_count, expires_at, disabled_at, note,
                created_at
         FROM vouchers WHERE code = $1 FOR UPDATE",
        code
    )
    .fetch_optional(conn)
    .await
}

/// Newest first, older than voucher `before` if given.
pub async fn list(
    db: impl PgExecutor<'_>,
    before: Option<Uuid>,
    limit: i64,
) -> Result<Vec<Voucher>, sqlx::Error> {
    sqlx::query_as!(
        Voucher,
        "SELECT id, code, amount, max_redemptions, redeemed_count, expires_at, disabled_at, note,
                created_at
         FROM vouchers WHERE ($1::uuid IS NULL OR id < $1)
         ORDER BY id DESC LIMIT $2",
        before,
        limit
    )
    .fetch_all(db)
    .await
}

/// Disables the voucher; `None` if it does not exist, `Some(false)` if it already was disabled.
pub async fn disable(conn: &mut PgConnection, id: Uuid) -> Result<Option<bool>, sqlx::Error> {
    let Some(row) = sqlx::query!(
        "SELECT disabled_at FROM vouchers WHERE id = $1 FOR UPDATE",
        id
    )
    .fetch_optional(&mut *conn)
    .await?
    else {
        return Ok(None);
    };
    if row.disabled_at.is_some() {
        return Ok(Some(false));
    }
    sqlx::query!("UPDATE vouchers SET disabled_at = now() WHERE id = $1", id)
        .execute(&mut *conn)
        .await?;
    Ok(Some(true))
}

/// The member's redemption of the voucher: `(transfer id, request key)`.
pub async fn redemption_of(
    conn: &mut PgConnection,
    voucher: Uuid,
    user: Uuid,
) -> Result<Option<(Uuid, String)>, sqlx::Error> {
    Ok(sqlx::query!(
        "SELECT transfer_id, request_key FROM voucher_redemptions
         WHERE voucher_id = $1 AND user_id = $2",
        voucher,
        user
    )
    .fetch_optional(conn)
    .await?
    .map(|r| (r.transfer_id, r.request_key)))
}

/// Records a redemption (the trigger counts it; the cap is a `CHECK`).
pub async fn insert_redemption(
    conn: &mut PgConnection,
    voucher: Uuid,
    user: Uuid,
    transfer: Uuid,
    request_key: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO voucher_redemptions (voucher_id, user_id, transfer_id, request_key)
         VALUES ($1, $2, $3, $4)",
        voucher,
        user,
        transfer,
        request_key
    )
    .execute(conn)
    .await?;
    Ok(())
}

/// Redemptions of a voucher, newest first, older than transfer `before` if given.
pub async fn redemptions(
    db: impl PgExecutor<'_>,
    voucher: Uuid,
    before: Option<Uuid>,
    limit: i64,
) -> Result<Vec<Redemption>, sqlx::Error> {
    sqlx::query_as!(
        Redemption,
        "SELECT r.transfer_id, r.user_id, u.display_name, u.email, r.created_at
         FROM voucher_redemptions r JOIN users u ON u.id = r.user_id
         WHERE r.voucher_id = $1 AND ($2::uuid IS NULL OR r.transfer_id < $2)
         ORDER BY r.transfer_id DESC LIMIT $3",
        voucher,
        before,
        limit
    )
    .fetch_all(db)
    .await
}
