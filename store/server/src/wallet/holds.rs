//! Holds (store/docs/store.md §7, store/docs/store-contract.md): an app reserves coins (member → holds), then
//! captures them (holds → revenue) or releases them (holds → member). Every step is idempotent: a retried
//! place returns the same hold, a second capture or release of a settled hold answers like the first.
//! A hold not settled within `limits.wallet.hold_ttl_secs` is released by the delayed message
//! [`EXPIRE_TOPIC`], published with the hold.

use std::time::Duration;

use serde_json::json;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{
    WalletError, check_memo,
    ledger::{self, HOLDS, LedgerError, REVENUE, TransferKind, TransferRequest},
};
use crate::config::WalletLimits;

/// The delayed message that releases an unsettled hold.
pub const EXPIRE_TOPIC: &str = "store.wallet.hold.expire";

#[derive(Debug, thiserror::Error)]
pub enum HoldError {
    #[error("insufficient funds")]
    InsufficientFunds { balance: i64 },
    #[error("{0}")]
    Invalid(String),
    #[error("the idempotency key was already used for a different hold")]
    KeyConflict,
    #[error("no such hold")]
    NotFound,
    #[error("the hold was released")]
    Released,
    #[error("the hold was captured")]
    Captured,
    #[error(transparent)]
    Wallet(#[from] WalletError),
    #[error(transparent)]
    Bus(#[from] bus::Error),
}

impl From<sqlx::Error> for HoldError {
    fn from(e: sqlx::Error) -> Self {
        Self::Wallet(e.into())
    }
}

impl From<ledger::TransferError> for HoldError {
    fn from(e: ledger::TransferError) -> Self {
        match e {
            ledger::TransferError::Rule(LedgerError::InsufficientFunds { balance, .. }) => {
                Self::InsufficientFunds { balance }
            }
            other => Self::Wallet(other.into()),
        }
    }
}

/// A placed hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub hold_id: Uuid,
    pub expires_at: OffsetDateTime,
    pub balance_after: i64,
}

/// What an app asks to hold.
#[derive(Debug, Clone)]
pub struct HoldRequest<'a> {
    pub subscriber: &'a str,
    pub user_id: Uuid,
    pub amount: i64,
    pub idempotency_key: &'a str,
    pub memo: Option<&'a str>,
}

/// Places a hold (see the module docs), in its own transaction.
pub async fn place(
    pool: &PgPool,
    publisher: &bus::Publisher,
    limits: &WalletLimits,
    req: &HoldRequest<'_>,
) -> Result<Placed, HoldError> {
    let key = req.idempotency_key;
    if key.is_empty() || key.chars().count() > limits.idempotency_key_chars {
        return Err(HoldError::Invalid(format!(
            "idempotency_key must be 1 to {} characters",
            limits.idempotency_key_chars
        )));
    }
    ledger::check_amount(req.amount, limits.hold_max)
        .map_err(|e| HoldError::Invalid(e.to_string()))?;
    let memo = check_memo(req.memo.unwrap_or(""), limits.memo_chars, false)
        .map_err(|e| HoldError::Invalid(e.to_string()))?;
    let mut tx = pool.begin().await?;
    if let Some(p) = existing(&mut tx, req).await? {
        return Ok(p);
    }
    let account = ledger::ensure_member_account(&mut tx, req.user_id).await?;
    let outcome = ledger::transfer(
        &mut tx,
        &TransferRequest {
            kind: TransferKind::Hold,
            idempotency_key: format!("hold:{}:{key}", req.subscriber),
            created_by: None,
            memo: memo.as_deref(),
            from: account,
            to: HOLDS,
            amount: req.amount,
            metadata: None,
        },
        limits.balance_max,
    )
    .await;
    let outcome = match outcome {
        Ok(o) => o,
        Err(ledger::TransferError::IdempotencyConflict) => return Err(HoldError::KeyConflict),
        Err(e) => return Err(e.into()),
    };
    if outcome.replayed() {
        // A concurrent request with the same key won; answer with its hold.
        tx.rollback().await?;
        let mut tx = pool.begin().await?;
        return existing(&mut tx, req).await?.ok_or(HoldError::KeyConflict);
    }
    let id = Uuid::now_v7();
    let ttl = Duration::from_secs(limits.hold_ttl_secs);
    let expires_at = OffsetDateTime::now_utc() + ttl;
    sqlx::query!(
        "INSERT INTO wallet_holds (id, user_id, subscriber, amount, idempotency_key, memo,
                                   hold_transfer_id, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        id,
        req.user_id,
        req.subscriber,
        req.amount,
        key,
        memo,
        outcome.transfer().id,
        expires_at
    )
    .execute(&mut *tx)
    .await?;
    publisher
        .publish(
            &mut tx,
            bus::Message::new(EXPIRE_TOPIC, json!({ "hold_id": id }))
                .dedup(format!("{EXPIRE_TOPIC}:{id}"))
                .correlation(id)
                .at(expires_at),
        )
        .await?;
    let balance_after = ledger::balance_of(&mut *tx, req.user_id).await?;
    tx.commit().await?;
    Ok(Placed {
        hold_id: id,
        expires_at,
        balance_after,
    })
}

/// The hold an earlier request with this key placed, if the request is the same.
async fn existing(
    conn: &mut PgConnection,
    req: &HoldRequest<'_>,
) -> Result<Option<Placed>, HoldError> {
    let row = sqlx::query!(
        "SELECT id, user_id, amount, expires_at FROM wallet_holds
          WHERE subscriber = $1 AND idempotency_key = $2",
        req.subscriber,
        req.idempotency_key
    )
    .fetch_optional(&mut *conn)
    .await?;
    match row {
        None => Ok(None),
        Some(r) if r.user_id == req.user_id && r.amount == req.amount => Ok(Some(Placed {
            hold_id: r.id,
            expires_at: r.expires_at,
            balance_after: ledger::balance_of(&mut *conn, req.user_id).await?,
        })),
        Some(_) => Err(HoldError::KeyConflict),
    }
}

/// How a hold ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settle {
    Capture,
    /// Released by the app.
    Release,
    /// Released because it expired (only while still held; never an error).
    Expire,
}

/// Captures or releases hold `id` of `subscriber` (`None`: any, for expiry) in the caller's transaction.
/// Idempotent: settling it the same way again is `Ok`; the other way is [`HoldError::Released`] /
/// [`HoldError::Captured`].
pub async fn settle(
    conn: &mut PgConnection,
    subscriber: Option<&str>,
    id: Uuid,
    how: Settle,
    member_max: i64,
) -> Result<(), HoldError> {
    let hold = sqlx::query!(
        "SELECT h.user_id, h.subscriber, h.amount, h.status, a.id AS account
           FROM wallet_holds h JOIN wallet_accounts a ON a.user_id = h.user_id
          WHERE h.id = $1 FOR UPDATE OF h",
        id
    )
    .fetch_optional(&mut *conn)
    .await?
    .filter(|h| subscriber.is_none_or(|s| s == h.subscriber))
    .ok_or(HoldError::NotFound)?;
    match (hold.status.as_str(), how) {
        ("captured", Settle::Capture) | ("released", Settle::Release) => return Ok(()),
        (_, Settle::Expire) if hold.status != "held" => return Ok(()),
        ("captured", _) => return Err(HoldError::Captured),
        ("released", _) => return Err(HoldError::Released),
        _ => {}
    }
    let (kind, to, released_by, memo) = match how {
        Settle::Capture => (TransferKind::Capture, REVENUE, None, None),
        Settle::Release => (TransferKind::Release, hold.account, Some("app"), None),
        Settle::Expire => (
            TransferKind::Release,
            hold.account,
            Some("expired"),
            Some("Hold expired"),
        ),
    };
    let t = ledger::transfer(
        conn,
        &TransferRequest {
            kind,
            idempotency_key: format!("settle:{id}"),
            created_by: None,
            memo,
            from: HOLDS,
            to,
            amount: hold.amount,
            metadata: None,
        },
        member_max,
    )
    .await?;
    let status = if how == Settle::Capture {
        "captured"
    } else {
        "released"
    };
    sqlx::query!(
        "UPDATE wallet_holds SET status = $2, released_by = $3, settle_transfer_id = $4,
                                 settled_at = now()
          WHERE id = $1",
        id,
        status,
        released_by,
        t.transfer().id
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// [`settle`] in its own transaction.
pub async fn settle_now(
    pool: &PgPool,
    subscriber: &str,
    id: Uuid,
    how: Settle,
    member_max: i64,
) -> Result<(), HoldError> {
    let mut tx = pool.begin().await?;
    settle(&mut tx, Some(subscriber), id, how, member_max).await?;
    tx.commit().await?;
    Ok(())
}

/// A hold as the admin screens list it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoldRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub subscriber: String,
    pub amount: i64,
    pub status: String,
    pub memo: Option<String>,
    pub expires_at: OffsetDateTime,
    pub created_at: OffsetDateTime,
}

/// The newest holds, optionally only those in `status`.
pub async fn list(
    pool: &PgPool,
    status: Option<&str>,
    limit: i64,
) -> Result<Vec<HoldRow>, sqlx::Error> {
    sqlx::query_as!(
        HoldRow,
        "SELECT id, user_id, subscriber, amount, status, memo, expires_at, created_at
           FROM wallet_holds
          WHERE ($1::text IS NULL OR status = $1)
          ORDER BY created_at DESC LIMIT $2",
        status,
        limit
    )
    .fetch_all(pool)
    .await
}
