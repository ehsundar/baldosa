//! The platform's coin wallet (store/docs/store.md §7, ADR-0026): the ledger ([`ledger`]), holds apps
//! place and capture or release ([`holds`]), vouchers ([`vouchers`]), credits (admin and app grants,
//! coin products) and the ledger check ([`check`]). Every coin movement goes through
//! [`ledger::transfer`].

pub mod check;
pub mod holds;
pub mod import;
pub mod ledger;
pub mod requests;
pub mod vouchers;

use serde_json::json;
use sqlx::{PgConnection, PgExecutor};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::audit;
use ledger::{LedgerError, MINT, TransferError, TransferKind, TransferRequest};

/// Why a coin operation failed.
#[derive(Debug, thiserror::Error)]
pub enum WalletError {
    #[error(transparent)]
    Ledger(#[from] LedgerError),
    #[error("the idempotency key was already used for a different request")]
    IdempotencyConflict,
    #[error("a memo is up to {max} characters, without control characters")]
    Memo { max: usize },
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl From<TransferError> for WalletError {
    fn from(e: TransferError) -> Self {
        match e {
            TransferError::Rule(r) => Self::Ledger(r),
            TransferError::IdempotencyConflict => Self::IdempotencyConflict,
            TransferError::UnknownAccount(id) => {
                Self::Internal(anyhow::anyhow!("unknown account {id}"))
            }
            TransferError::Database(d) => Self::Database(d),
        }
    }
}

/// Checks a memo against `limits.wallet.memo_chars`; returns it trimmed (`None` when empty).
pub fn check_memo(memo: &str, max: usize, required: bool) -> Result<Option<String>, WalletError> {
    let memo = memo.trim();
    if memo.chars().count() > max
        || memo.chars().any(char::is_control)
        || (required && memo.is_empty())
    {
        return Err(WalletError::Memo { max });
    }
    Ok((!memo.is_empty()).then(|| memo.to_owned()))
}

/// A credit from the mint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credited {
    pub transfer_id: Uuid,
    pub balance_after: i64,
    pub replayed: bool,
}

/// Credits `amount` coins from the mint to `user` (`welcome`, `grant`, `voucher`, `purchase`,
/// `migration`), in the caller's transaction. On a replay nothing is written.
#[allow(clippy::too_many_arguments)]
pub async fn credit(
    conn: &mut PgConnection,
    kind: TransferKind,
    user: Uuid,
    amount: i64,
    idempotency_key: String,
    memo: Option<&str>,
    created_by: Option<Uuid>,
    member_max: i64,
) -> Result<Credited, WalletError> {
    let account = ledger::ensure_member_account(conn, user).await?;
    let outcome = ledger::transfer(
        conn,
        &TransferRequest {
            kind,
            idempotency_key,
            created_by,
            memo,
            from: MINT,
            to: account,
            amount,
            metadata: None,
        },
        member_max,
    )
    .await?;
    Ok(Credited {
        transfer_id: outcome.transfer().id,
        balance_after: ledger::balance_of(&mut *conn, user).await?,
        replayed: outcome.replayed(),
    })
}

/// An admin grants coins (with a memo shown in the member's wallet), audited. `key` is the action's
/// Idempotency-Key.
#[allow(clippy::too_many_arguments)]
pub async fn admin_grant(
    conn: &mut PgConnection,
    actor: Option<Uuid>,
    user: Uuid,
    amount: i64,
    memo: &str,
    key: &str,
    limits: &crate::config::WalletLimits,
) -> Result<Credited, WalletError> {
    ledger::check_amount(amount, limits.admin_grant_max)?;
    let memo = check_memo(memo, limits.memo_chars, true)?;
    let actor_ns = actor.map_or_else(|| "cli".to_owned(), |a| a.to_string());
    let c = credit(
        conn,
        TransferKind::Grant,
        user,
        amount,
        format!("grant:{actor_ns}:{key}"),
        memo.as_deref(),
        actor,
        limits.balance_max,
    )
    .await?;
    if !c.replayed {
        audit::record(
            conn,
            actor,
            "wallet.grant",
            json!({ "user_id": user, "amount": amount, "memo": memo, "transfer_id": c.transfer_id }),
        )
        .await?;
    }
    Ok(c)
}

/// One line of a member's coin history, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryRow {
    pub amount: i64,
    pub kind: String,
    pub memo: Option<String>,
    pub created_at: OffsetDateTime,
    /// The code redeemed, for a voucher's coins (none for one that was imported).
    pub voucher: Option<String>,
}

/// The member's balance and their newest `limit` postings.
pub async fn history(
    db: &sqlx::PgPool,
    user: Uuid,
    limit: i64,
) -> Result<(i64, Vec<HistoryRow>), sqlx::Error> {
    let balance = ledger::balance_of(db, user).await?;
    let rows = sqlx::query_as!(
        HistoryRow,
        r#"SELECT p.amount, t.kind, t.memo, t.created_at, v.code AS "voucher?"
             FROM wallet_postings p
             JOIN wallet_accounts a ON a.id = p.account_id
             JOIN wallet_transfers t ON t.id = p.transfer_id
             LEFT JOIN voucher_redemptions r ON r.transfer_id = t.id
             LEFT JOIN vouchers v ON v.id = r.voucher_id
            WHERE a.user_id = $1
            ORDER BY p.id DESC
            LIMIT $2"#,
        user,
        limit
    )
    .fetch_all(db)
    .await?;
    Ok((balance, rows))
}

/// Totals for the admin overview: coins issued (minus the mint's balance), held, spent, in members'
/// wallets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Totals {
    pub issued: i64,
    pub held: i64,
    pub spent: i64,
    pub in_wallets: i64,
    pub members: i64,
}

pub async fn totals(db: impl PgExecutor<'_>) -> Result<Totals, sqlx::Error> {
    let r = sqlx::query!(
        r#"SELECT
             coalesce(-sum(balance) FILTER (WHERE kind = 'mint'), 0)::bigint AS "issued!",
             coalesce(sum(balance) FILTER (WHERE kind = 'holds'), 0)::bigint AS "held!",
             coalesce(sum(balance) FILTER (WHERE kind = 'revenue'), 0)::bigint AS "spent!",
             coalesce(sum(balance) FILTER (WHERE kind = 'member'), 0)::bigint AS "in_wallets!",
             count(*) FILTER (WHERE kind = 'member') AS "members!"
           FROM wallet_accounts"#
    )
    .fetch_one(db)
    .await?;
    Ok(Totals {
        issued: r.issued,
        held: r.held,
        spent: r.spent,
        in_wallets: r.in_wallets,
        members: r.members,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memos_are_checked() {
        assert_eq!(check_memo("  hi ", 5, true).unwrap(), Some("hi".into()));
        assert_eq!(check_memo("", 5, false).unwrap(), None);
        assert!(check_memo("", 5, true).is_err());
        assert!(check_memo("123456", 5, false).is_err());
        assert!(check_memo("a\u{7}b", 5, false).is_err());
    }
}
