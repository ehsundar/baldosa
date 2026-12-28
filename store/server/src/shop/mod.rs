//! Buying (store/docs/store.md §4): orders, their lines (one per grant, the line's id is the `grant_id`),
//! money checkouts through a [`provider::PaymentProvider`] and coin purchases. Payment results and
//! fulfilment run on the bus ([`flow`]); paid money orders get an invoice ([`invoices`]).
//!
//! Order states (§4.3): `pending → paid | failed | expired`, then `fulfilled` when every line is applied
//! or `attention` when a line is rejected or dead; refunds (phase 2) lead to `refunded` /
//! `partly_refunded`. The state after payment is derived from the lines by [`recompute`].

pub mod flow;
pub mod invoices;
pub mod provider;
pub mod receipts;
pub mod refunds;
pub mod stripe;

use serde_json::json;
use sqlx::{PgConnection, PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    catalogue::repo::{self as catalogue, Product},
    config::Config,
    currency::{self, COIN},
    subscribers::{Display, Registry},
    wallet::{
        WalletError,
        ledger::{self, LedgerError, REVENUE, TransferKind, TransferRequest},
    },
};

/// Topics (store/docs/store.md §5.3), on the one bus (ADR-0034).
pub mod topics {
    pub const STRIPE_EVENT: &str = "store.stripe.event";
    pub const PAYMENT_RESULT: &str = "store.payment.result";
    /// A paid Stripe charge's settled amount, fee and hosted invoice, fetched after the order is paid.
    pub const PAYMENT_SETTLE: &str = "store.payment.settle";
    pub const ORDER_PAID: &str = "store.order.paid";
    /// For the app owning the grant type (store/docs/store-contract.md): it subscribes to `store.grant.*`.
    pub const GRANT_ISSUED: &str = "store.grant.issued";
    pub const GRANT_REVOKE_REQUESTED: &str = "store.grant.revoke_requested";
    /// Both grant events.
    pub const GRANT_EVENTS: &str = "store.grant.*";
    /// The store's own answer for its grant types (`wallet.coins`).
    pub const GRANT_RESULT: &str = "store.grant.result";
    /// Every app's answer: `<app>.grant.result`.
    pub const GRANT_RESULTS: &str = "*.grant.result";
    pub const ORDER_REFUNDED: &str = "store.order.refunded";
}

/// Why a purchase cannot start.
#[derive(Debug, thiserror::Error)]
pub enum BuyError {
    #[error("no such product")]
    NotFound,
    #[error("this product is not on sale right now")]
    NotOnSale(String),
    #[error("this product has no {0} price")]
    NoPrice(String),
    #[error("you can buy this at most {0} times")]
    CapReached(i32),
    #[error("you have {0} unfinished checkouts; finish or abandon one first")]
    TooManyPending(i64),
    #[error("not enough coins: the price is {price}, your balance is {balance}")]
    InsufficientFunds { price: i64, balance: i64 },
    #[error("please confirm immediate supply")]
    Consent,
    #[error("that return path is not one of ours")]
    ReturnPath,
    #[error(transparent)]
    Wallet(#[from] WalletError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Bus(#[from] bus::Error),
}

/// A same-origin app path (`/tiles/wallet`), or `None` when empty.
pub fn check_return_path(p: Option<&str>, max_chars: usize) -> Result<Option<String>, BuyError> {
    let Some(p) = p.map(str::trim).filter(|p| !p.is_empty()) else {
        return Ok(None);
    };
    let ok = p.starts_with('/')
        && !p.starts_with("//")
        && p.chars().count() <= max_chars
        && !p.contains('\\')
        && p.chars().all(|c| c.is_ascii_graphic());
    if ok {
        Ok(Some(p.to_owned()))
    } else {
        Err(BuyError::ReturnPath)
    }
}

/// An order as screens show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub id: Uuid,
    pub user_id: Uuid,
    pub product_id: Uuid,
    pub revision_id: Uuid,
    pub sku: String,
    pub product_name: String,
    pub currency: String,
    pub amount: i64,
    pub provider: Option<String>,
    pub status: String,
    pub attention: Option<String>,
    pub return_path: Option<String>,
    pub consented_at: Option<OffsetDateTime>,
    pub paid_at: Option<OffsetDateTime>,
    pub fulfilled_at: Option<OffsetDateTime>,
    pub created_at: OffsetDateTime,
    pub email: String,
}

impl Order {
    pub fn price(&self) -> String {
        currency::format(&self.currency, self.amount)
    }

    pub fn is_coins(&self) -> bool {
        self.currency == COIN
    }
}

/// One grant of an order.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub id: Uuid,
    pub n: i16,
    pub grant_type: String,
    pub quantity: i64,
    pub params: serde_json::Value,
    pub display: Display,
    pub status: String,
    pub summary: Option<String>,
    pub reason: Option<String>,
    pub used: Option<i64>,
}

pub async fn order(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<Order>, sqlx::Error> {
    sqlx::query_as!(
        Order,
        r#"SELECT o.id, o.user_id, o.product_id, o.revision_id, p.sku, r.name AS product_name,
                  o.currency, o.amount, o.provider, o.status, o.attention, o.return_path,
                  o.consented_at, o.paid_at, o.fulfilled_at, o.created_at,
                  coalesce(u.email, o.user_id::text) AS "email!"
             FROM orders o
             JOIN products p ON p.id = o.product_id
             JOIN product_revisions r ON r.id = o.revision_id
             LEFT JOIN people u ON u.id = o.user_id
            WHERE o.id = $1"#,
        id
    )
    .fetch_optional(db)
    .await
}

/// A member's orders, newest first.
pub async fn orders_of(db: &PgPool, user: Uuid, limit: i64) -> Result<Vec<Order>, sqlx::Error> {
    sqlx::query_as!(
        Order,
        r#"SELECT o.id, o.user_id, o.product_id, o.revision_id, p.sku, r.name AS product_name,
                  o.currency, o.amount, o.provider, o.status, o.attention, o.return_path,
                  o.consented_at, o.paid_at, o.fulfilled_at, o.created_at,
                  coalesce(u.email, o.user_id::text) AS "email!"
             FROM orders o
             JOIN products p ON p.id = o.product_id
             JOIN product_revisions r ON r.id = o.revision_id
             LEFT JOIN people u ON u.id = o.user_id
            WHERE o.user_id = $1
            ORDER BY o.created_at DESC
            LIMIT $2"#,
        user,
        limit
    )
    .fetch_all(db)
    .await
}

/// Orders for the admin: by status and/or a search (an order id, or part of an email), newest first.
pub async fn search(
    db: &PgPool,
    status: Option<&str>,
    q: Option<&str>,
    limit: i64,
) -> Result<Vec<Order>, sqlx::Error> {
    let id = q.and_then(|q| q.trim().parse::<Uuid>().ok());
    let like = q
        .filter(|_| id.is_none())
        .map(|q| format!("%{}%", q.trim().replace('%', "")));
    sqlx::query_as!(
        Order,
        r#"SELECT o.id, o.user_id, o.product_id, o.revision_id, p.sku, r.name AS product_name,
                  o.currency, o.amount, o.provider, o.status, o.attention, o.return_path,
                  o.consented_at, o.paid_at, o.fulfilled_at, o.created_at,
                  coalesce(u.email, o.user_id::text) AS "email!"
             FROM orders o
             JOIN products p ON p.id = o.product_id
             JOIN product_revisions r ON r.id = o.revision_id
             LEFT JOIN people u ON u.id = o.user_id
            WHERE ($1::text IS NULL OR o.status = $1)
              AND ($2::uuid IS NULL OR o.id = $2)
              AND ($3::text IS NULL OR u.email ILIKE $3)
            ORDER BY o.created_at DESC
            LIMIT $4"#,
        status,
        id,
        like,
        limit
    )
    .fetch_all(db)
    .await
}

pub async fn lines(db: impl PgExecutor<'_>, order: Uuid) -> Result<Vec<Line>, sqlx::Error> {
    let rows = sqlx::query!(
        "SELECT id, n, grant_type, quantity, params, display, status, summary, reason, used
           FROM order_lines WHERE order_id = $1 ORDER BY n",
        order
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| Line {
            id: r.id,
            n: r.n,
            grant_type: r.grant_type,
            quantity: r.quantity,
            params: r.params,
            display: serde_json::from_value(r.display).unwrap_or(Display {
                title: "Grant".into(),
                lines: Vec::new(),
                icon: None,
            }),
            status: r.status,
            summary: r.summary,
            reason: r.reason,
            used: r.used,
        })
        .collect())
}

/// What a purchase is for, checked: the product, the price in the chosen currency.
struct Prepared {
    product: Product,
    amount: i64,
}

async fn prepare(
    pool: &PgPool,
    config: &Config,
    sku: &str,
    currency: &str,
) -> Result<Prepared, BuyError> {
    let product = catalogue::product(pool, sku)
        .await?
        .filter(|p| !p.archived && p.plan_visible)
        .ok_or(BuyError::NotFound)?;
    let rev = &product.revision;
    if !rev.on_sale_at(OffsetDateTime::now_utc()) {
        return Err(BuyError::NotOnSale("outside its sale window".into()));
    }
    let registry = Registry::load(pool).await?;
    registry
        .all_sellable(rev.grants.iter().map(|g| g.kind.as_str()))
        .map_err(|e| BuyError::NotOnSale(e.to_string()))?;
    let offered = currency == COIN || config.payments.currencies.iter().any(|c| c == currency);
    let amount = rev
        .price(currency)
        .filter(|_| offered)
        .ok_or_else(|| BuyError::NoPrice(currency.to_uppercase()))?;
    Ok(Prepared { product, amount })
}

/// The per-person caps, checked inside the transaction that writes the order, under a transaction-level
/// advisory lock on the buyer (no users table, ADR-0037): two purchases by one person run one after the
/// other, so neither can slip past a cap.
async fn check_caps(
    conn: &mut PgConnection,
    config: &Config,
    user: Uuid,
    p: &Prepared,
    money: bool,
) -> Result<(), BuyError> {
    sqlx::query!(
        "SELECT pg_advisory_xact_lock(hashtextextended('store.buyer:' || $1::text, 0))",
        user.to_string()
    )
    .execute(&mut *conn)
    .await?;
    if let Some(max) = p.product.revision.max_per_user {
        let bought = sqlx::query_scalar!(
            r#"SELECT count(*) AS "n!" FROM orders
                WHERE product_id = $1 AND user_id = $2
                  AND status NOT IN ('failed', 'expired', 'refunded')"#,
            p.product.id,
            user
        )
        .fetch_one(&mut *conn)
        .await?;
        if bought >= i64::from(max) {
            return Err(BuyError::CapReached(max));
        }
    }
    if money {
        let pending = sqlx::query_scalar!(
            r#"SELECT count(*) AS "n!" FROM orders WHERE user_id = $1 AND status = 'pending'"#,
            user
        )
        .fetch_one(&mut *conn)
        .await?;
        if pending >= config.limits.shop.pending_orders_per_user {
            return Err(BuyError::TooManyPending(pending));
        }
    }
    Ok(())
}

/// The order created earlier for this request key, if any.
async fn order_for_key(
    db: impl PgExecutor<'_>,
    user: Uuid,
    key: Option<&str>,
) -> Result<Option<Uuid>, sqlx::Error> {
    let Some(key) = key else { return Ok(None) };
    sqlx::query_scalar!(
        "SELECT id FROM orders WHERE user_id = $1 AND request_key = $2",
        user,
        key
    )
    .fetch_optional(db)
    .await
}

/// Writes the order and its lines (snapshot of the revision's grants and displays).
#[allow(clippy::too_many_arguments)]
async fn insert_order(
    conn: &mut PgConnection,
    user: Uuid,
    p: &Prepared,
    currency: &str,
    provider: Option<&str>,
    status: &str,
    consented: bool,
    return_path: Option<&str>,
    request_key: Option<&str>,
) -> Result<Option<Uuid>, sqlx::Error> {
    let id = Uuid::now_v7();
    let inserted = sqlx::query_scalar!(
        "INSERT INTO orders (id, user_id, product_id, revision_id, currency, amount, provider, status,
                             consented_at, return_path, request_key, paid_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, CASE WHEN $9 THEN now() END, $10, $11,
                 CASE WHEN $8 = 'paid' THEN now() END)
         ON CONFLICT (user_id, request_key) DO NOTHING
         RETURNING id",
        id,
        user,
        p.product.id,
        p.product.revision.id,
        currency,
        p.amount,
        provider,
        status,
        consented,
        return_path,
        request_key
    )
    .fetch_optional(&mut *conn)
    .await?;
    if inserted.is_none() {
        return Ok(None);
    }
    let rev = &p.product.revision;
    for (n, g) in rev.grants.iter().enumerate() {
        let display = rev
            .displays
            .get(n)
            .map(|d| json!(d))
            .unwrap_or_else(|| json!({}));
        sqlx::query!(
            "INSERT INTO order_lines (id, order_id, n, grant_type, quantity, params, display)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
            Uuid::now_v7(),
            id,
            i16::try_from(n).unwrap_or(i16::MAX),
            g.kind,
            g.quantity,
            g.params,
            display
        )
        .execute(&mut *conn)
        .await?;
    }
    Ok(Some(id))
}

/// `shop.buy_with_coins` (§4.2), in one transaction: the order (paid), the `spend` transfer (member →
/// revenue, idempotent per order) and `store.order.paid`. A retried request (same `request_key`) returns the
/// first order and spends nothing.
pub async fn buy_with_coins(
    pool: &PgPool,
    publisher: &bus::Publisher,
    config: &Config,
    user: Uuid,
    sku: &str,
    request_key: Option<&str>,
    return_path: Option<&str>,
) -> Result<Uuid, BuyError> {
    if let Some(id) = order_for_key(pool, user, request_key).await? {
        return Ok(id);
    }
    let return_path = check_return_path(return_path, config.limits.shop.return_path_chars)?;
    let p = prepare(pool, config, sku, COIN).await?;
    let mut tx = pool.begin().await?;
    check_caps(&mut tx, config, user, &p, false).await?;
    let Some(id) = insert_order(
        &mut tx,
        user,
        &p,
        COIN,
        None,
        "paid",
        true,
        return_path.as_deref(),
        request_key,
    )
    .await?
    else {
        // The same request, concurrently: answer with its order.
        drop(tx);
        return order_for_key(pool, user, request_key)
            .await?
            .ok_or(BuyError::NotFound);
    };
    let account = ledger::ensure_member_account(&mut tx, user).await?;
    let memo = format!("{} (order {})", p.product.revision.name, short(id));
    let spent = ledger::transfer(
        &mut tx,
        &TransferRequest {
            kind: TransferKind::Spend,
            idempotency_key: format!("order:{id}"),
            created_by: Some(user),
            memo: Some(&memo),
            from: account,
            to: REVENUE,
            amount: p.amount,
            metadata: None,
        },
        config.limits.wallet.balance_max,
    )
    .await;
    match spent {
        Ok(_) => {}
        Err(ledger::TransferError::Rule(LedgerError::InsufficientFunds { balance, .. })) => {
            return Err(BuyError::InsufficientFunds {
                price: p.amount,
                balance,
            });
        }
        Err(e) => return Err(WalletError::from(e).into()),
    }
    publisher.publish(&mut tx, order_paid(id, user)).await?;
    tx.commit().await?;
    Ok(id)
}

/// `store.order.paid` for order `id`.
pub fn order_paid(id: Uuid, user: Uuid) -> bus::Message {
    bus::Message::new(
        topics::ORDER_PAID,
        json!({ "order_id": id, "user_id": user }),
    )
    .key(user.to_string())
    .dedup(format!("{}:{id}", topics::ORDER_PAID))
    .correlation(id)
}

/// `shop.checkout` (§4.1): a pending money order in `currency`. The caller then hands it to the payment
/// provider. A retried request (same `request_key`) returns the first order.
#[allow(clippy::too_many_arguments)]
pub async fn checkout(
    pool: &PgPool,
    config: &Config,
    user: Uuid,
    sku: &str,
    currency: &str,
    consent: bool,
    request_key: Option<&str>,
    return_path: Option<&str>,
) -> Result<Uuid, BuyError> {
    if let Some(id) = order_for_key(pool, user, request_key).await? {
        return Ok(id);
    }
    if !consent {
        return Err(BuyError::Consent);
    }
    if !currency::is_money(currency) {
        return Err(BuyError::NoPrice(currency.to_uppercase()));
    }
    let return_path = check_return_path(return_path, config.limits.shop.return_path_chars)?;
    let p = prepare(pool, config, sku, currency).await?;
    let mut tx = pool.begin().await?;
    check_caps(&mut tx, config, user, &p, true).await?;
    let id = insert_order(
        &mut tx,
        user,
        &p,
        currency,
        Some(config.payments.provider.as_str()),
        "pending",
        true,
        return_path.as_deref(),
        request_key,
    )
    .await?;
    tx.commit().await?;
    match id {
        Some(id) => Ok(id),
        None => order_for_key(pool, user, request_key)
            .await?
            .ok_or(BuyError::NotFound),
    }
}

/// The first eight characters of an id, for people.
pub fn short(id: Uuid) -> String {
    id.simple().to_string()[..8].to_owned()
}

/// Sets a paid order's state from its lines: `attention` if the payment needs a person
/// (`payment_attention`) or any line is rejected or dead, `fulfilled`
/// when every line is applied (or revoked), else `paid`. Other states are left alone. Returns the state.
pub async fn recompute(conn: &mut PgConnection, order: Uuid) -> Result<String, sqlx::Error> {
    let o = sqlx::query!(
        "SELECT status, payment_attention FROM orders WHERE id = $1 FOR UPDATE",
        order
    )
    .fetch_one(&mut *conn)
    .await?;
    if !matches!(o.status.as_str(), "paid" | "fulfilled" | "attention") {
        return Ok(o.status);
    }
    let s = sqlx::query!(
        r#"SELECT count(*) FILTER (WHERE status IN ('rejected', 'dead')) AS "bad!",
                  count(*) FILTER (WHERE status NOT IN ('applied', 'revoked', 'not_revocable')) AS "open!",
                  string_agg(CASE WHEN status IN ('rejected', 'dead')
                                  THEN grant_type || ' ' || status || coalesce(': ' || reason, '') END,
                             '; ' ORDER BY n) AS why
             FROM order_lines WHERE order_id = $1"#,
        order
    )
    .fetch_one(&mut *conn)
    .await?;
    let (status, attention) = if let Some(p) = o.payment_attention {
        // A payment problem stays until a person clears it; line problems are added to it.
        let why = match s.why {
            Some(lines) => format!("{p}; {lines}"),
            None => p,
        };
        ("attention", Some(why))
    } else if s.bad > 0 {
        ("attention", s.why)
    } else if s.open == 0 {
        ("fulfilled", None)
    } else {
        ("paid", None)
    };
    sqlx::query!(
        "UPDATE orders SET status = $2, attention = $3, updated_at = now(),
                fulfilled_at = CASE WHEN $2 = 'fulfilled' THEN coalesce(fulfilled_at, now()) END
          WHERE id = $1",
        order,
        status,
        attention
    )
    .execute(&mut *conn)
    .await?;
    Ok(status.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn return_paths_stay_on_our_origin() {
        assert_eq!(
            check_return_path(Some("/tiles/wallet"), 50).unwrap(),
            Some("/tiles/wallet".into())
        );
        assert_eq!(check_return_path(Some(" "), 50).unwrap(), None);
        assert_eq!(check_return_path(None, 50).unwrap(), None);
        for bad in ["//evil.com", "https://evil.com", "/a b", "/a\\b", "tiles"] {
            assert!(check_return_path(Some(bad), 50).is_err(), "{bad}");
        }
        assert!(check_return_path(Some("/abcdef"), 3).is_err());
    }
}
