//! Refunds and reversals (store/docs/store.md §6).
//!
//! - **Money orders** ([`record`]): always in the currency charged, never more than was charged less
//!   earlier refunds. In one transaction: a `refund` payment → a credit note (own gapless series,
//!   referencing the invoice) → the order `refunded` or `partly_refunded` → `store.grant.revoke_requested` per
//!   applied line (when the order is now fully refunded, or the admin asked) → `store.order.refunded`. The
//!   provider's refund (Stripe, or the dev provider's pretend one) happens first, outside; a refund Stripe
//!   reports by itself (`charge.refunded`) comes through here too, for what the store had not recorded.
//! - **Coin orders** ([`reverse_coins`]): the coins go back (revenue → member, `refund`), every applied grant
//!   is revoked, the order is `refunded`; no credit note.
//!
//! What revoking could not take back is on each line (`not_revocable`, `used`); `wallet.coins` is taken
//! back as far as the balance allows, never forced negative.

use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

use super::{flow, invoices, topics};
use crate::{
    config::Config,
    currency::COIN,
    wallet::ledger::{self, REVENUE, TransferKind, TransferRequest},
};

#[derive(Debug, thiserror::Error)]
pub enum RefundError {
    #[error("no such order")]
    NotFound,
    #[error("an order that is {0} cannot be refunded")]
    NotRefundable(String),
    #[error("at most {max} can be refunded")]
    TooMuch { max: String },
    #[error("there is nothing left to refund")]
    Nothing,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Bus(#[from] bus::Error),
}

/// Which lines to revoke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Revoke {
    /// Every line that was or may yet be applied.
    All,
    /// Only when this refund makes the order fully refunded.
    IfFull,
}

/// A refund to record.
#[derive(Debug, Clone)]
pub struct RefundRequest {
    pub order: Uuid,
    /// The charge refunded; `None` = the order's first charge with something left.
    pub charge: Option<Uuid>,
    /// Minor units of the charge's currency; `None` = everything left of it.
    pub amount: Option<i64>,
    /// The provider's refund id (Stripe `re_…`, unique per provider): recording it twice is a no-op.
    pub provider_ref: String,
    pub reason: String,
    pub actor: Option<Uuid>,
    pub revoke: Revoke,
}

/// What [`record`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded {
    pub payment_id: Uuid,
    pub credit_note_id: Option<Uuid>,
    pub amount: i64,
    /// Already recorded under this provider reference: nothing was written.
    pub replayed: bool,
    pub status: String,
    pub revoked_lines: usize,
}

/// One charge and what is left of it to refund.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChargeLeft {
    pub id: Uuid,
    pub provider_ref: Option<String>,
    pub currency: String,
    pub charged: i64,
    pub refunded: i64,
}

impl ChargeLeft {
    pub fn left(&self) -> i64 {
        self.charged - self.refunded
    }
}

/// States an order with a charge can be refunded from (`attention` covers a mismatched or late payment).
pub const REFUNDABLE: [&str; 6] = [
    "paid",
    "fulfilled",
    "attention",
    "partly_refunded",
    "expired",
    "failed",
];

/// The order's charges with what is left of each, oldest first.
pub async fn charges(conn: &mut PgConnection, order: Uuid) -> Result<Vec<ChargeLeft>, sqlx::Error> {
    Ok(sqlx::query!(
        r#"SELECT c.id, c.provider_ref, c.charged_currency, c.charged_amount,
                  coalesce((SELECT sum(r.charged_amount) FROM payments r WHERE r.refund_of = c.id), 0)::bigint
                      AS "refunded!"
             FROM payments c WHERE c.order_id = $1 AND c.kind = 'charge' ORDER BY c.created_at, c.id"#,
        order
    )
    .fetch_all(conn)
    .await?
    .into_iter()
    .map(|r| ChargeLeft {
        id: r.id,
        provider_ref: r.provider_ref,
        currency: r.charged_currency,
        charged: r.charged_amount,
        refunded: r.refunded,
    })
    .collect())
}

/// The charges of `order` that can still be refunded, checking the order may be refunded at all.
pub async fn refundable(
    conn: &mut PgConnection,
    order: Uuid,
) -> Result<Vec<ChargeLeft>, RefundError> {
    let o = sqlx::query!(
        "SELECT currency, status, provider FROM orders WHERE id = $1",
        order
    )
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(RefundError::NotFound)?;
    if o.provider.is_none() || o.currency == COIN || !REFUNDABLE.contains(&o.status.as_str()) {
        return Err(RefundError::NotRefundable(o.status));
    }
    let left: Vec<ChargeLeft> = charges(conn, order)
        .await?
        .into_iter()
        .filter(|c| c.left() > 0)
        .collect();
    if left.is_empty() {
        return Err(RefundError::Nothing);
    }
    Ok(left)
}

/// `store.order.refunded`.
fn order_refunded(order: Uuid, user: Uuid, currency: &str, amount: i64, key: &str) -> bus::Message {
    bus::Message::new(
        topics::ORDER_REFUNDED,
        json!({ "order_id": order, "user_id": user, "currency": currency, "amount": amount }),
    )
    .key(user.to_string())
    .dedup(format!("{}:{key}", topics::ORDER_REFUNDED))
    .correlation(order)
}

/// Records a money refund in the caller's transaction (see the module docs), in the refunded charge's
/// currency.
pub async fn record(
    conn: &mut PgConnection,
    publisher: &bus::Publisher,
    config: &Config,
    req: &RefundRequest,
) -> Result<Recorded, RefundError> {
    let o = sqlx::query!(
        "SELECT user_id, status, provider FROM orders WHERE id = $1 FOR UPDATE",
        req.order
    )
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(RefundError::NotFound)?;
    let provider = o
        .provider
        .clone()
        .ok_or_else(|| RefundError::NotRefundable("paid with coins".into()))?;
    if let Some(p) = sqlx::query!(
        "SELECT id, charged_amount FROM payments WHERE provider = $1 AND kind = 'refund' AND provider_ref = $2",
        provider,
        req.provider_ref
    )
    .fetch_optional(&mut *conn)
    .await?
    {
        let credit_note_id = sqlx::query_scalar!("SELECT id FROM invoices WHERE payment_id = $1", p.id)
            .fetch_optional(&mut *conn)
            .await?;
        return Ok(Recorded {
            payment_id: p.id,
            credit_note_id,
            amount: p.charged_amount,
            replayed: true,
            status: o.status,
            revoked_lines: 0,
        });
    }
    if !REFUNDABLE.contains(&o.status.as_str()) && o.status != "refunded" {
        return Err(RefundError::NotRefundable(o.status));
    }
    let all = charges(conn, req.order).await?;
    let charge = match req.charge {
        Some(id) => all
            .iter()
            .find(|c| c.id == id)
            .ok_or(RefundError::NotFound)?,
        None => all
            .iter()
            .find(|c| c.left() > 0)
            .ok_or(RefundError::Nothing)?,
    };
    let left = charge.left();
    if left <= 0 {
        return Err(RefundError::Nothing);
    }
    let amount = req.amount.unwrap_or(left);
    if amount < 1 || amount > left {
        return Err(RefundError::TooMuch {
            max: crate::currency::format(&charge.currency, left),
        });
    }
    let payment_id = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO payments (id, order_id, provider, kind, provider_ref, charged_currency, charged_amount,
                               reason, created_by, refund_of)
         VALUES ($1, $2, $3, 'refund', $4, $5, $6, $7, $8, $9)",
        payment_id,
        req.order,
        provider,
        req.provider_ref,
        charge.currency,
        amount,
        req.reason,
        req.actor,
        charge.id
    )
    .execute(&mut *conn)
    .await?;
    let credit_note_id = invoices::credit_note(
        conn,
        config,
        req.order,
        payment_id,
        &charge.currency,
        amount,
        &req.reason,
    )
    .await?;
    let full = all
        .iter()
        .all(|c| c.left() - if c.id == charge.id { amount } else { 0 } <= 0);
    let status = if full { "refunded" } else { "partly_refunded" };
    sqlx::query!(
        "UPDATE orders SET status = $2, updated_at = now() WHERE id = $1",
        req.order,
        status
    )
    .execute(&mut *conn)
    .await?;
    let revoked_lines = if full || req.revoke == Revoke::All {
        flow::request_revokes(conn, publisher, req.order, "refund").await?
    } else {
        0
    };
    publisher
        .publish(
            conn,
            order_refunded(
                req.order,
                o.user_id,
                &charge.currency,
                amount,
                &payment_id.to_string(),
            ),
        )
        .await?;
    Ok(Recorded {
        payment_id,
        credit_note_id,
        amount,
        replayed: false,
        status: status.to_owned(),
        revoked_lines,
    })
}

/// What [`reverse_coins`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reversed {
    pub coins: i64,
    pub revoked_lines: usize,
}

/// Reverses a coin order in the caller's transaction: the coins back to the buyer, every applied grant
/// revoked, the order `refunded`. Audited by the caller.
pub async fn reverse_coins(
    conn: &mut PgConnection,
    publisher: &bus::Publisher,
    config: &Config,
    order: Uuid,
    actor: Option<Uuid>,
) -> Result<Reversed, RefundError> {
    let o = sqlx::query!(
        "SELECT user_id, currency, amount, status FROM orders WHERE id = $1 FOR UPDATE",
        order
    )
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(RefundError::NotFound)?;
    if o.currency != COIN || !["paid", "fulfilled", "attention"].contains(&o.status.as_str()) {
        return Err(RefundError::NotRefundable(o.status));
    }
    let account = ledger::ensure_member_account(conn, o.user_id).await?;
    let memo = format!("Order {} reversed", super::short(order));
    ledger::transfer(
        conn,
        &TransferRequest {
            kind: TransferKind::Refund,
            idempotency_key: format!("refund:order:{order}"),
            created_by: actor,
            memo: Some(&memo),
            from: REVENUE,
            to: account,
            amount: o.amount,
            metadata: None,
        },
        config.limits.wallet.balance_max,
    )
    .await
    .map_err(|e| match e {
        ledger::TransferError::Database(d) => RefundError::Database(d),
        other => RefundError::NotRefundable(other.to_string()),
    })?;
    sqlx::query!(
        "UPDATE orders SET status = 'refunded', updated_at = now() WHERE id = $1",
        order
    )
    .execute(&mut *conn)
    .await?;
    let revoked_lines = flow::request_revokes(conn, publisher, order, "reversal").await?;
    publisher
        .publish(
            conn,
            order_refunded(
                order,
                o.user_id,
                COIN,
                o.amount,
                &format!("reversal:{order}"),
            ),
        )
        .await?;
    Ok(Reversed {
        coins: o.amount,
        revoked_lines,
    })
}
