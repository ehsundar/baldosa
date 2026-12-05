//! Ledger tables (`docs/04-data-model.md`, migration 0007): accounts, transfers and postings. Only
//! [`crate::ledger::transfer`] writes transfers; balances move through the `postings_apply` trigger.

use sqlx::{PgConnection, PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

/// The mint's account (fixed id, created by migration 0007).
pub const MINT: Uuid = Uuid::from_u128(0x0000_0000_0000_7000_8000_0000_0000_0001);
/// The revenue account (fixed id, created by migration 0007).
pub const REVENUE: Uuid = Uuid::from_u128(0x0000_0000_0000_7000_8000_0000_0000_0002);

/// A locked account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRow {
    pub id: Uuid,
    pub kind: String,
    pub balance: i64,
}

/// An existing transfer, found by idempotency key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferRow {
    pub id: Uuid,
    pub request_hash: Vec<u8>,
    pub created_at: OffsetDateTime,
}

/// One line of an account's history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryRow {
    pub posting_id: i64,
    pub amount: i64,
    pub kind: String,
    pub memo: Option<String>,
    pub created_at: OffsetDateTime,
    /// The voucher's code, for `voucher` transfers.
    pub voucher_code: Option<String>,
}

/// The member's account id, creating the (empty) account on first use.
pub async fn ensure_member_account(
    conn: &mut PgConnection,
    user: Uuid,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query!(
        "INSERT INTO accounts (id, user_id, kind) VALUES ($1, $2, 'member')
         ON CONFLICT (user_id) DO NOTHING",
        Uuid::now_v7(),
        user
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query_scalar!("SELECT id FROM accounts WHERE user_id = $1", user)
        .fetch_one(&mut *conn)
        .await
}

/// The member's account and balance, if they ever held coins.
pub async fn member_account(
    db: impl PgExecutor<'_>,
    user: Uuid,
) -> Result<Option<(Uuid, i64)>, sqlx::Error> {
    Ok(
        sqlx::query!("SELECT id, balance FROM accounts WHERE user_id = $1", user)
            .fetch_optional(db)
            .await?
            .map(|r| (r.id, r.balance)),
    )
}

/// The member's balance (0 without an account).
pub async fn balance_of(db: impl PgExecutor<'_>, user: Uuid) -> Result<i64, sqlx::Error> {
    Ok(member_account(db, user).await?.map_or(0, |(_, b)| b))
}

/// Locks `ids` in id order (a fixed order, so concurrent transfers never deadlock).
pub async fn lock_accounts(
    conn: &mut PgConnection,
    ids: &[Uuid],
) -> Result<Vec<AccountRow>, sqlx::Error> {
    sqlx::query_as!(
        AccountRow,
        "SELECT id, kind, balance FROM accounts WHERE id = ANY($1) ORDER BY id FOR UPDATE",
        ids
    )
    .fetch_all(conn)
    .await
}

pub async fn find_transfer(
    conn: &mut PgConnection,
    idempotency_key: &str,
) -> Result<Option<TransferRow>, sqlx::Error> {
    sqlx::query_as!(
        TransferRow,
        "SELECT id, request_hash, created_at FROM transfers WHERE idempotency_key = $1",
        idempotency_key
    )
    .fetch_optional(conn)
    .await
}

/// Inserts a transfer; `None` if the idempotency key is already taken (by a committed transfer, or
/// by a concurrent one that this statement waited for).
#[allow(clippy::too_many_arguments)]
pub async fn insert_transfer(
    conn: &mut PgConnection,
    id: Uuid,
    kind: &str,
    idempotency_key: &str,
    request_hash: &[u8],
    created_by: Option<Uuid>,
    memo: Option<&str>,
) -> Result<Option<OffsetDateTime>, sqlx::Error> {
    sqlx::query_scalar!(
        "INSERT INTO transfers (id, kind, idempotency_key, request_hash, created_by, memo)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (idempotency_key) DO NOTHING
         RETURNING created_at",
        id,
        kind,
        idempotency_key,
        request_hash,
        created_by,
        memo
    )
    .fetch_optional(conn)
    .await
}

/// Inserts the postings of a transfer (the trigger moves the balances).
pub async fn insert_postings(
    conn: &mut PgConnection,
    transfer: Uuid,
    accounts: &[Uuid],
    amounts: &[i64],
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO postings (transfer_id, account_id, amount)
         SELECT $1, a, n FROM UNNEST($2::uuid[], $3::bigint[]) AS t (a, n)",
        transfer,
        accounts,
        amounts
    )
    .execute(conn)
    .await?;
    Ok(())
}

/// The account's postings, newest first, older than posting `before` (exclusive) if given.
pub async fn history(
    db: impl PgExecutor<'_>,
    account: Uuid,
    before: Option<i64>,
    limit: i64,
) -> Result<Vec<HistoryRow>, sqlx::Error> {
    sqlx::query_as!(
        HistoryRow,
        r#"SELECT p.id AS posting_id, p.amount, t.kind, t.memo, t.created_at,
                  v.code AS "voucher_code?"
           FROM postings p
           JOIN transfers t ON t.id = p.transfer_id
           LEFT JOIN voucher_redemptions r ON r.transfer_id = t.id
           LEFT JOIN vouchers v ON v.id = r.voucher_id
           WHERE p.account_id = $1 AND ($2::bigint IS NULL OR p.id < $2)
           ORDER BY p.id DESC
           LIMIT $3"#,
        account,
        before,
        limit
    )
    .fetch_all(db)
    .await
}

/// Problems found by [`check`]; empty when the ledger is sound.
pub type Issues = Vec<String>;

/// Verifies the balance invariant (`baldosa admin check-ledger`, `docs/04-data-model.md` §2): all
/// postings sum to zero, every transfer is balanced with at least two postings, every materialised
/// balance equals its postings, no member balance is negative, and voucher counts match redemptions.
pub async fn check(conn: &mut PgConnection) -> Result<Issues, sqlx::Error> {
    let mut issues = Issues::new();
    let total = sqlx::query_scalar!(
        r#"SELECT COALESCE(SUM(amount), 0)::numeric::text AS "total!" FROM postings"#
    )
    .fetch_one(&mut *conn)
    .await?;
    if total != "0" {
        issues.push(format!("postings sum to {total}, not 0"));
    }
    let balances = sqlx::query_scalar!(
        r#"SELECT COALESCE(SUM(balance), 0)::numeric::text AS "total!" FROM accounts"#
    )
    .fetch_one(&mut *conn)
    .await?;
    if balances != "0" {
        issues.push(format!("account balances sum to {balances}, not 0"));
    }
    for r in sqlx::query!(
        r#"SELECT t.id, COUNT(p.id) AS "n!", COALESCE(SUM(p.amount), 0)::numeric::text AS "sum!"
           FROM transfers t LEFT JOIN postings p ON p.transfer_id = t.id
           GROUP BY t.id
           HAVING COUNT(p.id) < 2 OR COALESCE(SUM(p.amount), 0) <> 0
           ORDER BY t.id"#
    )
    .fetch_all(&mut *conn)
    .await?
    {
        issues.push(format!(
            "transfer {} has {} postings summing to {}",
            r.id, r.n, r.sum
        ));
    }
    for r in sqlx::query!(
        r#"SELECT a.id, a.kind, a.balance, COALESCE(SUM(p.amount), 0)::numeric::text AS "postings!"
           FROM accounts a LEFT JOIN postings p ON p.account_id = a.id
           GROUP BY a.id
           HAVING a.balance <> COALESCE(SUM(p.amount), 0)
           ORDER BY a.id"#
    )
    .fetch_all(&mut *conn)
    .await?
    {
        issues.push(format!(
            "{} account {} has balance {} but its postings sum to {}",
            r.kind, r.id, r.balance, r.postings
        ));
    }
    for r in sqlx::query!(
        "SELECT id, balance FROM accounts WHERE kind = 'member' AND balance < 0 ORDER BY id"
    )
    .fetch_all(&mut *conn)
    .await?
    {
        issues.push(format!(
            "member account {} has a negative balance {}",
            r.id, r.balance
        ));
    }
    for r in sqlx::query!(
        r#"SELECT v.code, v.redeemed_count, COUNT(r.user_id) AS "n!"
           FROM vouchers v LEFT JOIN voucher_redemptions r ON r.voucher_id = v.id
           GROUP BY v.id
           HAVING v.redeemed_count <> COUNT(r.user_id)
           ORDER BY v.code"#
    )
    .fetch_all(&mut *conn)
    .await?
    {
        issues.push(format!(
            "voucher {} counts {} redemptions but has {}",
            r.code, r.redeemed_count, r.n
        ));
    }
    Ok(issues)
}

/// [`check`] on one consistent snapshot (`REPEATABLE READ`), so concurrent transfers never show up
/// as half-applied.
pub async fn check_snapshot(pool: &PgPool) -> Result<Issues, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query!("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let issues = check(&mut tx).await?;
    tx.commit().await?;
    Ok(issues)
}

/// Totals for the check-ledger report: coins issued (−mint) and spent (revenue).
pub async fn totals(db: impl PgExecutor<'_>) -> Result<(i64, i64), sqlx::Error> {
    let r = sqlx::query!(
        r#"SELECT
             COALESCE((SELECT -balance FROM accounts WHERE kind = 'mint'), 0) AS "issued!",
             COALESCE((SELECT balance FROM accounts WHERE kind = 'revenue'), 0) AS "spent!""#
    )
    .fetch_one(db)
    .await?;
    Ok((r.issued, r.spent))
}
