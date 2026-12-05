//! The one path every coin movement takes (`docs/05-coins-and-rentals.md` §3): [`transfer`].
//!
//! Inside the caller's transaction it
//! 1. returns the earlier transfer if the idempotency key is already used by the *same* request
//!    ([`Outcome::Replayed`]) and refuses it for a different one ([`TransferError::IdempotencyConflict`]);
//! 2. locks both accounts in id order (`FOR UPDATE`), so concurrent transfers on an account serialise
//!    and never deadlock;
//! 3. checks the flow and the new balances with `baldosa_core::ledger` (no overdraft, balance ceiling,
//!    no overflow);
//! 4. inserts the transfer (`ON CONFLICT (idempotency_key) DO NOTHING`, which also settles a race with a
//!    concurrent request under the same key) and its two postings; the database moves the balances and
//!    checks the transfer is balanced at commit.
//!
//! On [`Outcome::Replayed`] the caller must not write anything else for the request (roll back).

use baldosa_core::ledger::{self as rules, AccountKind, LedgerError, Leg, TransferKind};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::repo::ledger as repo;

pub use crate::repo::ledger::{MINT, REVENUE};

/// SQLSTATE of a `CHECK` violation (the balance constraint is the database's last word).
const CHECK_VIOLATION: &str = "23514";

/// A transfer between two accounts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferRequest<'a> {
    pub kind: TransferKind,
    /// Namespaced, e.g. `grant:{actor}:{client key}` or `voucher:{voucher}:{user}`.
    pub idempotency_key: String,
    pub created_by: Option<Uuid>,
    pub memo: Option<&'a str>,
    /// Debited account.
    pub from: Uuid,
    /// Credited account.
    pub to: Uuid,
    pub amount: i64,
}

/// A transfer as written.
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
    let text = rules::fingerprint(
        req.kind,
        &[(req.from, -req.amount), (req.to, req.amount)],
        req.memo,
    );
    Sha256::digest(text.as_bytes()).to_vec()
}

async fn replay(
    conn: &mut PgConnection,
    key: &str,
    hash: &[u8],
) -> Result<Option<Outcome>, TransferError> {
    match repo::find_transfer(conn, key).await? {
        Some(t) if t.request_hash == hash => Ok(Some(Outcome::Replayed(Transfer {
            id: t.id,
            created_at: t.created_at,
        }))),
        Some(_) => Err(TransferError::IdempotencyConflict),
        None => Ok(None),
    }
}

/// Moves `amount` coins from `req.from` to `req.to` (see the module docs). `member_max` is
/// `limits.coins.member_balance_max`.
pub async fn transfer(
    conn: &mut PgConnection,
    req: &TransferRequest<'_>,
    member_max: i64,
) -> Result<Outcome, TransferError> {
    let hash = request_hash(req);
    if let Some(done) = replay(conn, &req.idempotency_key, &hash).await? {
        return Ok(done);
    }
    rules::check_amount(req.amount, i64::MAX)?;
    let locked = repo::lock_accounts(conn, &[req.from, req.to]).await?;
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
    rules::plan(
        &[
            Leg {
                account: req.from,
                kind: from_kind,
                balance: from_balance,
                amount: -req.amount,
            },
            Leg {
                account: req.to,
                kind: to_kind,
                balance: to_balance,
                amount: req.amount,
            },
        ],
        member_max,
    )?;

    let id = Uuid::now_v7();
    let Some(created_at) = repo::insert_transfer(
        conn,
        id,
        req.kind.as_str(),
        &req.idempotency_key,
        &hash,
        req.created_by,
        req.memo,
    )
    .await?
    else {
        // A concurrent request with this key committed first.
        return replay(conn, &req.idempotency_key, &hash)
            .await?
            .ok_or(TransferError::IdempotencyConflict);
    };
    match repo::insert_postings(conn, id, &[req.from, req.to], &[-req.amount, req.amount]).await {
        Ok(()) => Ok(Outcome::Posted(Transfer { id, created_at })),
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
