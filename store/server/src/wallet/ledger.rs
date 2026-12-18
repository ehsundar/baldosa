//! The one path every coin movement takes: [`transfer`] (Baldosa's ledger, ADR-0013, moved here by
//! ADR-0026 with its rules intact, plus the `holds` system account).
//!
//! Inside the caller's transaction it
//! 1. returns the earlier transfer if the idempotency key is already used by the *same* request
//!    ([`Outcome::Replayed`]) and refuses it for a different one ([`TransferError::IdempotencyConflict`]);
//! 2. locks both accounts in id order (`FOR UPDATE`), so concurrent transfers serialise without deadlocks;
//! 3. checks the flow and the new balances (no overdraft, balance ceiling, no overflow);
//! 4. inserts the transfer and its two postings; the database moves the balances and checks the transfer
//!    is balanced at commit.
//!
//! On [`Outcome::Replayed`] the caller must not write anything else for the request (roll back).

use std::fmt;

use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgExecutor};
use time::OffsetDateTime;
use uuid::Uuid;

/// The mint's account (fixed id, created by the migration).
pub const MINT: Uuid = Uuid::from_u128(0x0000_0000_0000_7000_8000_0000_0000_0001);
/// Coins spent.
pub const REVENUE: Uuid = Uuid::from_u128(0x0000_0000_0000_7000_8000_0000_0000_0002);
/// Coins reserved by apps and not yet captured or released.
pub const HOLDS: Uuid = Uuid::from_u128(0x0000_0000_0000_7000_8000_0000_0000_0003);

/// SQLSTATE of a `CHECK` violation.
const CHECK_VIOLATION: &str = "23514";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LedgerError {
    #[error("the amount must be at least one coin")]
    NonPositiveAmount,
    #[error("the amount must be at most {max} coins")]
    AmountTooLarge { max: i64 },
    #[error("insufficient funds: the balance is {balance}, {needed} more needed")]
    InsufficientFunds { balance: i64, needed: i64 },
    #[error("a member balance may not exceed {max} coins")]
    BalanceCap { max: i64 },
    #[error("the balance does not fit in a coin amount")]
    Overflow,
    #[error("a {transfer} transfer cannot move coins from {from} to {to}")]
    WrongAccounts {
        transfer: TransferKind,
        from: AccountKind,
        to: AccountKind,
    },
}

/// `wallet_accounts.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountKind {
    Member,
    Mint,
    Revenue,
    Holds,
}

impl AccountKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Member => "member",
            Self::Mint => "mint",
            Self::Revenue => "revenue",
            Self::Holds => "holds",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Member, Self::Mint, Self::Revenue, Self::Holds]
            .into_iter()
            .find(|k| k.as_str() == s)
    }
}

impl fmt::Display for AccountKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// `wallet_transfers.kind` (store/docs/store.md §7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferKind {
    /// mint → member: an app's welcome bonus.
    Welcome,
    /// mint → member: an admin's (or an app's) grant.
    Grant,
    /// mint → member: a redeemed voucher.
    Voucher,
    /// mint → member: a coin product bought with money.
    Purchase,
    /// member → revenue: a store product paid in coins.
    Spend,
    /// member → holds: an app reserves coins.
    Hold,
    /// holds → revenue: the app spends what it reserved.
    Capture,
    /// holds → member: the app (or expiry) gives it back.
    Release,
    /// revenue → member: coins given back for something spent.
    Refund,
    /// member → mint: coins of a revoked grant taken back.
    Reversal,
    /// mint → member: balances moved from an app's old ledger.
    Migration,
}

impl TransferKind {
    pub const ALL: [Self; 11] = [
        Self::Welcome,
        Self::Grant,
        Self::Voucher,
        Self::Purchase,
        Self::Spend,
        Self::Hold,
        Self::Capture,
        Self::Release,
        Self::Refund,
        Self::Reversal,
        Self::Migration,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Welcome => "welcome",
            Self::Grant => "grant",
            Self::Voucher => "voucher",
            Self::Purchase => "purchase",
            Self::Spend => "spend",
            Self::Hold => "hold",
            Self::Capture => "capture",
            Self::Release => "release",
            Self::Refund => "refund",
            Self::Reversal => "reversal",
            Self::Migration => "migration",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// `(debited, credited)` account kinds.
    pub fn flow(self) -> (AccountKind, AccountKind) {
        use AccountKind::*;
        match self {
            Self::Welcome | Self::Grant | Self::Voucher | Self::Purchase | Self::Migration => {
                (Mint, Member)
            }
            Self::Spend => (Member, Revenue),
            Self::Hold => (Member, Holds),
            Self::Capture => (Holds, Revenue),
            Self::Release => (Holds, Member),
            Self::Refund => (Revenue, Member),
            Self::Reversal => (Member, Mint),
        }
    }

    /// How a member sees it in their history.
    pub fn label(self) -> &'static str {
        match self {
            Self::Welcome => "Welcome bonus",
            Self::Grant => "Granted",
            Self::Voucher => "Voucher",
            Self::Purchase => "Bought",
            Self::Spend => "Spent in the store",
            Self::Hold => "Reserved",
            Self::Capture => "Spent",
            Self::Release => "Released",
            Self::Refund => "Refund",
            Self::Reversal => "Taken back",
            Self::Migration => "Moved from an app",
        }
    }

    fn check_flow(self, from: AccountKind, to: AccountKind) -> Result<(), LedgerError> {
        // A migrated debit (an app's spend, moved with its ledger) goes member → revenue.
        let migrated_debit =
            self == Self::Migration && (from, to) == (AccountKind::Member, AccountKind::Revenue);
        if self.flow() == (from, to) || migrated_debit {
            Ok(())
        } else {
            Err(LedgerError::WrongAccounts {
                transfer: self,
                from,
                to,
            })
        }
    }
}

impl fmt::Display for TransferKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Checks a requested amount: `1..=max` coins.
pub fn check_amount(amount: i64, max: i64) -> Result<(), LedgerError> {
    if amount < 1 {
        Err(LedgerError::NonPositiveAmount)
    } else if amount > max {
        Err(LedgerError::AmountTooLarge { max })
    } else {
        Ok(())
    }
}

/// The balance of a `kind` account after adding `delta`: members stay in `0..=member_max`, system
/// accounts only representable.
pub fn apply(
    kind: AccountKind,
    balance: i64,
    delta: i64,
    member_max: i64,
) -> Result<i64, LedgerError> {
    let next = balance.checked_add(delta).ok_or(LedgerError::Overflow)?;
    if kind == AccountKind::Member {
        if next < 0 {
            return Err(LedgerError::InsufficientFunds {
                balance,
                needed: next.checked_neg().ok_or(LedgerError::Overflow)?,
            });
        }
        if next > member_max {
            return Err(LedgerError::BalanceCap { max: member_max });
        }
    }
    Ok(next)
}

/// The canonical text of a transfer request; two requests under one key are "the same" iff equal.
pub fn fingerprint(
    kind: TransferKind,
    from: Uuid,
    to: Uuid,
    amount: i64,
    memo: Option<&str>,
) -> String {
    let mut parts = [
        format!("{from}:{}", -i128::from(amount)),
        format!("{to}:{amount}"),
    ];
    parts.sort();
    let memo = memo.unwrap_or_default();
    // Length-prefix the memo so no memo can imitate the separator.
    format!("{kind}|{}|{}:{memo}", parts.join(","), memo.len())
}

/// A transfer between two accounts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferRequest<'a> {
    pub kind: TransferKind,
    pub idempotency_key: String,
    pub created_by: Option<Uuid>,
    pub memo: Option<&'a str>,
    pub from: Uuid,
    pub to: Uuid,
    pub amount: i64,
    /// Kept with the transfer (an imported transfer's original kind, time and id).
    pub metadata: Option<&'a serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transfer {
    pub id: Uuid,
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Written now.
    Posted(Transfer),
    /// The same request was already applied under this key; nothing was written.
    Replayed(Transfer),
}

impl Outcome {
    pub fn transfer(&self) -> &Transfer {
        match self {
            Self::Posted(t) | Self::Replayed(t) => t,
        }
    }

    pub fn replayed(&self) -> bool {
        matches!(self, Self::Replayed(_))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TransferError {
    #[error(transparent)]
    Rule(#[from] LedgerError),
    #[error("the idempotency key was already used for a different request")]
    IdempotencyConflict,
    #[error("unknown account {0}")]
    UnknownAccount(Uuid),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

fn request_hash(req: &TransferRequest<'_>) -> Vec<u8> {
    Sha256::digest(fingerprint(req.kind, req.from, req.to, req.amount, req.memo).as_bytes())
        .to_vec()
}

async fn replay(
    conn: &mut PgConnection,
    key: &str,
    hash: &[u8],
) -> Result<Option<Outcome>, TransferError> {
    let row = sqlx::query!(
        "SELECT id, request_hash, created_at FROM wallet_transfers WHERE idempotency_key = $1",
        key
    )
    .fetch_optional(&mut *conn)
    .await?;
    match row {
        Some(t) if t.request_hash == hash => Ok(Some(Outcome::Replayed(Transfer {
            id: t.id,
            created_at: t.created_at,
        }))),
        Some(_) => Err(TransferError::IdempotencyConflict),
        None => Ok(None),
    }
}

/// The member's account id, creating the (empty) account on first use.
pub async fn ensure_member_account(
    conn: &mut PgConnection,
    user: Uuid,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query!(
        "INSERT INTO wallet_accounts (id, user_id, kind) VALUES ($1, $2, 'member')
         ON CONFLICT (user_id) DO NOTHING",
        Uuid::now_v7(),
        user
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query_scalar!("SELECT id FROM wallet_accounts WHERE user_id = $1", user)
        .fetch_one(&mut *conn)
        .await
}

/// The member's balance (0 without an account).
pub async fn balance_of(db: impl PgExecutor<'_>, user: Uuid) -> Result<i64, sqlx::Error> {
    Ok(sqlx::query_scalar!(
        "SELECT balance FROM wallet_accounts WHERE user_id = $1",
        user
    )
    .fetch_optional(db)
    .await?
    .unwrap_or(0))
}

/// Moves `req.amount` coins from `req.from` to `req.to` (see the module docs). `member_max` is
/// `limits.wallet.balance_max`.
pub async fn transfer(
    conn: &mut PgConnection,
    req: &TransferRequest<'_>,
    member_max: i64,
) -> Result<Outcome, TransferError> {
    let hash = request_hash(req);
    if let Some(done) = replay(conn, &req.idempotency_key, &hash).await? {
        return Ok(done);
    }
    check_amount(req.amount, i64::MAX)?;
    let locked = sqlx::query!(
        "SELECT id, kind, balance FROM wallet_accounts WHERE id = ANY($1) ORDER BY id FOR UPDATE",
        &[req.from, req.to][..]
    )
    .fetch_all(&mut *conn)
    .await?;
    let find = |id: Uuid| -> Result<(AccountKind, i64), TransferError> {
        locked
            .iter()
            .find(|a| a.id == id)
            .and_then(|a| AccountKind::parse(&a.kind).map(|k| (k, a.balance)))
            .ok_or(TransferError::UnknownAccount(id))
    };
    let (from_kind, from_balance) = find(req.from)?;
    let (to_kind, to_balance) = find(req.to)?;
    req.kind.check_flow(from_kind, to_kind)?;
    apply(from_kind, from_balance, -req.amount, member_max)?;
    apply(to_kind, to_balance, req.amount, member_max)?;

    let id = Uuid::now_v7();
    let inserted = sqlx::query_scalar!(
        "INSERT INTO wallet_transfers (id, kind, idempotency_key, request_hash, created_by, memo, metadata)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (idempotency_key) DO NOTHING
         RETURNING created_at",
        id,
        req.kind.as_str(),
        req.idempotency_key,
        hash,
        req.created_by,
        req.memo,
        req.metadata
    )
    .fetch_optional(&mut *conn)
    .await?;
    let Some(created_at) = inserted else {
        // A concurrent request with this key committed first.
        return replay(conn, &req.idempotency_key, &hash)
            .await?
            .ok_or(TransferError::IdempotencyConflict);
    };
    let posted = sqlx::query!(
        "INSERT INTO wallet_postings (transfer_id, account_id, amount)
         SELECT $1, a, n FROM UNNEST($2::uuid[], $3::bigint[]) AS t (a, n)",
        id,
        &[req.from, req.to][..],
        &[-req.amount, req.amount][..]
    )
    .execute(&mut *conn)
    .await;
    match posted {
        Ok(_) => Ok(Outcome::Posted(Transfer { id, created_at })),
        Err(e)
            if e.as_database_error()
                .and_then(|d| d.code())
                .is_some_and(|c| c == CHECK_VIOLATION) =>
        {
            // Unreachable while the accounts are locked and checked; the constraint has the last word.
            Err(LedgerError::InsufficientFunds {
                balance: from_balance,
                needed: req.amount.saturating_sub(from_balance),
            }
            .into())
        }
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flows_cover_every_kind_and_parse_back() {
        for k in TransferKind::ALL {
            assert_eq!(TransferKind::parse(k.as_str()), Some(k));
            let (from, to) = k.flow();
            assert_ne!(from, to);
            assert!(k.check_flow(from, to).is_ok());
            assert!(k.check_flow(to, from).is_err());
        }
        assert_eq!(
            TransferKind::Hold.flow(),
            (AccountKind::Member, AccountKind::Holds)
        );
    }

    #[test]
    fn member_balances_stay_in_bounds() {
        assert_eq!(apply(AccountKind::Member, 10, -10, 100), Ok(0));
        assert_eq!(
            apply(AccountKind::Member, 10, -11, 100),
            Err(LedgerError::InsufficientFunds {
                balance: 10,
                needed: 1
            })
        );
        assert_eq!(
            apply(AccountKind::Member, 90, 11, 100),
            Err(LedgerError::BalanceCap { max: 100 })
        );
        assert_eq!(apply(AccountKind::Mint, 0, -500, 100), Ok(-500));
        assert_eq!(
            apply(AccountKind::Revenue, i64::MAX, 1, 100),
            Err(LedgerError::Overflow)
        );
        assert_eq!(check_amount(0, 5), Err(LedgerError::NonPositiveAmount));
        assert_eq!(
            check_amount(6, 5),
            Err(LedgerError::AmountTooLarge { max: 5 })
        );
    }

    #[test]
    fn fingerprints_differ_with_any_part() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let base = fingerprint(TransferKind::Grant, a, b, 5, Some("x"));
        assert_ne!(base, fingerprint(TransferKind::Voucher, a, b, 5, Some("x")));
        assert_ne!(base, fingerprint(TransferKind::Grant, a, b, 6, Some("x")));
        assert_ne!(base, fingerprint(TransferKind::Grant, a, b, 5, None));
        assert_eq!(base, fingerprint(TransferKind::Grant, a, b, 5, Some("x")));
    }
}
