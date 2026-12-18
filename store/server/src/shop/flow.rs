//! The payment and fulfilment flow on the bus (store/docs/store.md §5.3). Every step is a message with
//! deliveries and attempts, correlated by the order id.
//!
//! | Subscription | Topic | Does |
//! |---|---|---|
//! | `store.orders` | `store.payment.result` | order paid (payment row, invoice, `store.order.paid`), failed or expired |
//! | `store.fulfil` | `store.order.paid` | one `store.grant.issued` per line (`key` = user id) |
//! | `store.wallet` | `store.grant.*` | `wallet.coins`: coins into the wallet (or back out on revoke) → `store.grant.result` |
//! | `<app>.grants` (the app's own) | `store.grant.*` | the app applies its grant types → `<app>.grant.result` |
//! | `store.lines` | `*.grant.result` | the line's state, then the order's (only from the app owning the grant type) |
//!
//! Handlers write in the delivery's transaction, so a coin credit or an order turning paid happens
//! exactly once. A delivery that runs out of attempts is dead; [`mark_dead_lines`] (a schedule) copies
//! that onto its line (`dead`, order `attention`), and [`replay_line`] runs it again.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use bus::{Ctx, Delivered, HandlerError, HandlerResult, Outcome};

use super::{invoices, provider::PaymentResult, recompute, topics};
use crate::{
    jobs::services,
    subscribers::{WALLET_COINS, owner},
    wallet::{
        self,
        ledger::{self, LedgerError, MINT, TransferKind, TransferRequest},
    },
};

/// The payload of `store.grant.issued` and `store.grant.revoke_requested` (store/docs/store-contract.md).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GrantEvent {
    pub grant_id: Uuid,
    pub order_id: Uuid,
    pub user_id: Uuid,
    pub grant_type: String,
    pub quantity: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The payload of `<app>.grant.result`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantResult {
    pub grant_id: Uuid,
    /// `applied`, `rejected`, `revoked` or `not_revocable`.
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used: Option<i64>,
}

fn result_message(r: &GrantResult) -> bus::Message {
    bus::Message::new(topics::GRANT_RESULT, json!(r))
}

/// `orders`: a payment result for a pending order.
pub async fn on_payment_result(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let r: PaymentResult = msg.payload_as()?;
    let config = services(ctx)?.config.clone();
    let order = sqlx::query!(
        "SELECT user_id, currency, amount, status, provider FROM orders WHERE id = $1 FOR UPDATE",
        r.order_id
    )
    .fetch_optional(ctx.tx())
    .await?
    .ok_or_else(|| HandlerError::fatal(format!("no order {}", r.order_id)))?;
    if order.status != "pending" {
        return match (&r.outcome[..], &r.charged) {
            ("paid", Some(charged)) => paid_too_late(ctx, &r, charged, &order.status).await,
            _ => Ok(Outcome::Skip(format!(
                "the order is already {}",
                order.status
            ))),
        };
    }
    match r.outcome.as_str() {
        "paid" => {
            let Some(charged) = &r.charged else {
                return Err(HandlerError::fatal(
                    "a paid result without the amount charged",
                ));
            };
            let provider = order.provider.clone().unwrap_or_else(|| r.provider.clone());
            let payment_id = insert_charge(ctx, &r, &provider, charged).await?;
            if charged.currency != order.currency || charged.amount != order.amount {
                // Not payment for this order: nothing is granted (§4.1).
                let why = format!(
                    "charged {} for an order of {}",
                    crate::currency::format(&charged.currency, charged.amount),
                    crate::currency::format(&order.currency, order.amount)
                );
                payment_attention(ctx, r.order_id, &why).await?;
                return Ok(Outcome::done_with(json!({ "attention": why })));
            }
            if r.settled.is_none() && provider == "stripe" {
                // What settled and Stripe's own invoice are filled in by a later step.
                ctx.publish(
                    bus::Message::new(
                        topics::PAYMENT_SETTLE,
                        json!({ "payment_id": payment_id, "payment_intent": r.provider_ref,
                                "invoice": r.invoice_ref }),
                    )
                    .dedup(format!("{}:{payment_id}", topics::PAYMENT_SETTLE)),
                )
                .await?;
            }
            sqlx::query!(
                "UPDATE orders SET status = 'paid', paid_at = now(), provider_ref = coalesce(provider_ref, $2),
                                   updated_at = now()
                  WHERE id = $1",
                r.order_id,
                r.provider_ref
            )
            .execute(ctx.tx())
            .await?;
            let invoice = invoices::issue(
                ctx.tx(),
                &config,
                r.order_id,
                r.hosted_invoice_url.as_deref(),
            )
            .await?;
            ctx.publish(super::order_paid(r.order_id, order.user_id))
                .await?;
            Ok(Outcome::done_with(
                json!({ "status": "paid", "invoice_id": invoice }),
            ))
        }
        outcome @ ("failed" | "expired") => {
            sqlx::query!(
                "UPDATE orders SET status = $2, updated_at = now() WHERE id = $1",
                r.order_id,
                outcome
            )
            .execute(ctx.tx())
            .await?;
            Ok(Outcome::done_with(json!({ "status": outcome })))
        }
        other => Err(HandlerError::fatal(format!(
            "unknown payment outcome {other:?}"
        ))),
    }
}

/// Records a charge; returns its id.
async fn insert_charge(
    ctx: &mut Ctx,
    r: &PaymentResult,
    provider: &str,
    charged: &super::provider::Money,
) -> Result<Uuid, HandlerError> {
    let id = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO payments (id, order_id, provider, kind, provider_ref, charged_currency,
                               charged_amount, settled_currency, settled_amount, settled_fee, hosted_invoice_url)
         VALUES ($1, $2, $3, 'charge', $4, $5, $6, $7, $8, $9, $10)",
        id,
        r.order_id,
        provider,
        r.provider_ref,
        charged.currency,
        charged.amount,
        r.settled.as_ref().map(|s| s.currency.clone()),
        r.settled.as_ref().map(|s| s.amount),
        r.settled.as_ref().map(|s| s.fee),
        r.hosted_invoice_url
    )
    .execute(ctx.tx())
    .await?;
    Ok(id)
}

/// Puts the order in `attention` for a reason about its payment, which line results never clear.
async fn payment_attention(ctx: &mut Ctx, order: Uuid, why: &str) -> Result<(), HandlerError> {
    sqlx::query!(
        "UPDATE orders SET status = 'attention', payment_attention = $2, attention = $2, updated_at = now()
          WHERE id = $1",
        order,
        why
    )
    .execute(ctx.tx())
    .await?;
    Ok(())
}

/// Money arrived for an order that is no longer pending (expired, failed, or already paid another way):
/// the charge is recorded and the order needs a person (usually a refund). The same charge twice is a
/// no-op.
async fn paid_too_late(
    ctx: &mut Ctx,
    r: &PaymentResult,
    charged: &super::provider::Money,
    status: &str,
) -> HandlerResult {
    let seen = sqlx::query_scalar!(
        r#"SELECT 1 AS "one!" FROM payments WHERE order_id = $1 AND kind = 'charge' AND provider = $2
             AND provider_ref IS NOT DISTINCT FROM $3"#,
        r.order_id,
        r.provider,
        r.provider_ref
    )
    .fetch_optional(ctx.tx())
    .await?;
    if seen.is_some() {
        return Ok(Outcome::Skip("this charge is already recorded".into()));
    }
    insert_charge(ctx, r, &r.provider, charged).await?;
    let why = format!(
        "{} was paid after the order was {status}; refund it",
        crate::currency::format(&charged.currency, charged.amount)
    );
    payment_attention(ctx, r.order_id, &why).await?;
    Ok(Outcome::done_with(json!({ "attention": why })))
}

/// Publishes a grant event and records it in `grant_events` (for the pull endpoint and dead letters).
async fn publish_grant(
    ctx: &mut Ctx,
    topic: &str,
    e: &GrantEvent,
    dedup: String,
) -> Result<bool, HandlerError> {
    let msg = bus::Message::new(topic, json!(e))
        .key(e.user_id.to_string())
        .dedup(dedup)
        .correlation(e.order_id);
    let published = ctx.publish(msg).await?;
    if !published.duplicate {
        let subscriber = owner(&e.grant_type).unwrap_or_default().to_owned();
        sqlx::query!(
            "INSERT INTO grant_events (message_id, grant_id, topic, subscriber, payload)
             VALUES ($1, $2, $3, $4, $5)",
            published.id,
            e.grant_id,
            topic,
            subscriber,
            json!(e)
        )
        .execute(ctx.tx())
        .await?;
    }
    Ok(!published.duplicate)
}

/// `fulfil`: one `store.grant.issued` per line of a paid order.
pub async fn on_order_paid(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    #[derive(Deserialize)]
    struct Paid {
        order_id: Uuid,
    }
    let p: Paid = msg.payload_as()?;
    let order = sqlx::query!(
        "SELECT user_id, status FROM orders WHERE id = $1 FOR UPDATE",
        p.order_id
    )
    .fetch_optional(ctx.tx())
    .await?
    .ok_or_else(|| HandlerError::fatal(format!("no order {}", p.order_id)))?;
    if order.status != "paid" {
        return Ok(Outcome::Skip(format!("the order is {}", order.status)));
    }
    let lines = sqlx::query!(
        "SELECT id, grant_type, quantity, params FROM order_lines WHERE order_id = $1 ORDER BY n",
        p.order_id
    )
    .fetch_all(ctx.tx())
    .await?;
    let mut issued = 0;
    for l in lines {
        let e = GrantEvent {
            grant_id: l.id,
            order_id: p.order_id,
            user_id: order.user_id,
            grant_type: l.grant_type,
            quantity: l.quantity,
            params: Some(l.params),
            reason: None,
        };
        if publish_grant(
            ctx,
            topics::GRANT_ISSUED,
            &e,
            format!("{}:{}", topics::GRANT_ISSUED, l.id),
        )
        .await?
        {
            issued += 1;
        }
    }
    Ok(Outcome::done_with(json!({ "issued": issued })))
}

/// `store.grant.revoke_requested` for every line of `order` that was or may yet be applied (`applied`,
/// `pending`, `dead`), in the caller's transaction; the lines turn `revoking`. A revoke of a grant the
/// app has not applied yet waits behind its issue (per-key order) or is answered `409` and retried.
pub async fn request_revokes(
    conn: &mut PgConnection,
    publisher: &bus::Publisher,
    order: Uuid,
    reason: &str,
) -> Result<usize, bus::Error> {
    let lines = sqlx::query!(
        "UPDATE order_lines l SET status = 'revoking', updated_at = now()
           FROM orders o
          WHERE l.order_id = $1 AND o.id = l.order_id AND l.status IN ('applied', 'pending', 'dead')
          RETURNING l.id, l.grant_type, l.quantity, o.user_id",
        order
    )
    .fetch_all(&mut *conn)
    .await?;
    let n = lines.len();
    for l in lines {
        let e = GrantEvent {
            grant_id: l.id,
            order_id: order,
            user_id: l.user_id,
            grant_type: l.grant_type.clone(),
            quantity: l.quantity,
            params: None,
            reason: Some(reason.to_owned()),
        };
        let published = publisher
            .publish(
                &mut *conn,
                bus::Message::new(topics::GRANT_REVOKE_REQUESTED, json!(e))
                    .key(l.user_id.to_string())
                    .dedup(format!("{}:{}", topics::GRANT_REVOKE_REQUESTED, l.id))
                    .correlation(order),
            )
            .await?;
        if !published.duplicate {
            sqlx::query!(
                "INSERT INTO grant_events (message_id, grant_id, topic, subscriber, payload)
                 VALUES ($1, $2, $3, $4, $5)",
                published.id,
                l.id,
                topics::GRANT_REVOKE_REQUESTED,
                owner(&l.grant_type).unwrap_or_default(),
                json!(e)
            )
            .execute(&mut *conn)
            .await?;
        }
    }
    Ok(n)
}

/// `wallet`: the store's own grant type, `wallet.coins`, applied in the delivery's transaction.
pub async fn on_wallet_grant(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    if msg.topic != topics::GRANT_ISSUED && msg.topic != topics::GRANT_REVOKE_REQUESTED {
        return Ok(Outcome::Skip("not a grant event".into()));
    }
    let e: GrantEvent = msg.payload_as()?;
    if e.grant_type != WALLET_COINS {
        return Ok(Outcome::Skip(format!(
            "{} is not the wallet's",
            e.grant_type
        )));
    }
    let limits = services(ctx)?.config.limits.wallet.clone();
    let result = if msg.topic == topics::GRANT_ISSUED {
        let memo = format!("Order {}", super::short(e.order_id));
        match wallet::credit(
            ctx.tx(),
            TransferKind::Purchase,
            e.user_id,
            e.quantity,
            format!("grant:{}", e.grant_id),
            Some(&memo),
            None,
            limits.balance_max,
        )
        .await
        {
            Ok(_) => GrantResult {
                grant_id: e.grant_id,
                status: "applied".into(),
                summary: Some(format!(
                    "{} added",
                    crate::currency::format("coin", e.quantity)
                )),
                reason: None,
                used: None,
            },
            Err(wallet::WalletError::Ledger(rule)) => GrantResult {
                grant_id: e.grant_id,
                status: "rejected".into(),
                summary: None,
                reason: Some(rule.to_string()),
                used: None,
            },
            Err(other) => return Err(HandlerError::retry(other)),
        }
    } else {
        revoke_coins(ctx.tx(), &e, limits.balance_max).await?
    };
    ctx.publish(result_message(&result)).await?;
    Ok(Outcome::done_with(json!(result)))
}

/// Takes back the coins of a revoked `wallet.coins` grant as far as the balance allows (never forced
/// negative); a shortfall is reported as `used`.
async fn revoke_coins(
    conn: &mut PgConnection,
    e: &GrantEvent,
    member_max: i64,
) -> Result<GrantResult, HandlerError> {
    // A revoke of a grant that never credited anything (rejected, or revoked before it was issued:
    // issues run first, per user) has nothing to take back.
    let credited = sqlx::query_scalar!(
        "SELECT 1 AS \"one!\" FROM wallet_transfers WHERE idempotency_key = $1",
        format!("grant:{}", e.grant_id)
    )
    .fetch_optional(&mut *conn)
    .await?;
    if credited.is_none() {
        return Ok(GrantResult {
            grant_id: e.grant_id,
            status: "revoked".into(),
            summary: Some("Nothing had been added".into()),
            reason: None,
            used: None,
        });
    }
    let account = ledger::ensure_member_account(conn, e.user_id).await?;
    let balance = ledger::balance_of(&mut *conn, e.user_id).await?;
    let take = balance.min(e.quantity);
    if take > 0 {
        ledger::transfer(
            conn,
            &TransferRequest {
                kind: TransferKind::Reversal,
                idempotency_key: format!("revoke:{}", e.grant_id),
                created_by: None,
                memo: e.reason.as_deref(),
                from: account,
                to: MINT,
                amount: take,
                metadata: None,
            },
            member_max,
        )
        .await
        .map_err(|err| match err {
            ledger::TransferError::Rule(r @ LedgerError::InsufficientFunds { .. }) => {
                HandlerError::retry(r)
            }
            other => HandlerError::retry(other),
        })?;
    }
    let used = e.quantity - take;
    Ok(GrantResult {
        grant_id: e.grant_id,
        status: if used == 0 {
            "revoked"
        } else {
            "not_revocable"
        }
        .into(),
        summary: Some(format!(
            "{} taken back",
            crate::currency::format("coin", take)
        )),
        reason: None,
        used: (used > 0).then_some(used),
    })
}

/// Whether the app publishing `topic` (`<app>.grant.result`) may answer for `grant_type`: the store for
/// its own types, else the bus app of the subscriber owning the type (`[subscribers.<id>] app`).
fn answers_for(config: &crate::config::Config, topic: &str, grant_type: &str) -> bool {
    let Some(app) = topic.strip_suffix(".grant.result") else {
        return false;
    };
    match owner(grant_type) {
        Some(o) if o == crate::config::STORE_GRANT_PREFIX => app == crate::SCHEMA,
        Some(o) => config
            .subscribers
            .get(o)
            .is_some_and(|s| s.bus_app(o) == app),
        None => false,
    }
}

/// `lines`: a grant's result onto its line, then the order's state. A result from an app that does
/// not own the line's grant type is dead (a person sees it), never applied.
pub async fn on_grant_result(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let r: GrantResult = msg.payload_as()?;
    let grant_type = sqlx::query_scalar!(
        "SELECT grant_type FROM order_lines WHERE id = $1",
        r.grant_id
    )
    .fetch_optional(ctx.tx())
    .await?;
    let Some(grant_type) = grant_type else {
        return Ok(Outcome::Skip(format!("no line {}", r.grant_id)));
    };
    if !answers_for(&services(ctx)?.config, &msg.topic, &grant_type) {
        return Err(HandlerError::fatal(format!(
            "{} may not answer for {grant_type}",
            msg.topic
        )));
    }
    let allowed: &[&str] = match r.status.as_str() {
        // A dead line can still be applied (replayed), never a revoked one.
        "applied" | "rejected" => &["pending", "dead"],
        "revoked" | "not_revocable" => &["revoking"],
        other => {
            return Err(HandlerError::fatal(format!(
                "unknown grant status {other:?}"
            )));
        }
    };
    if r.status == "applied" && revoke_after_apply(ctx, &r, msg.message_id).await? {
        return Ok(Outcome::done_with(
            json!({ "line": "revoking", "revoke": "requested again" }),
        ));
    }
    let allowed: Vec<String> = allowed.iter().map(|s| (*s).to_owned()).collect();
    let order = sqlx::query_scalar!(
        "UPDATE order_lines SET status = $2, summary = coalesce($3, summary), reason = $4, used = $5,
                                updated_at = now()
          WHERE id = $1 AND status = ANY($6)
          RETURNING order_id",
        r.grant_id,
        r.status,
        r.summary,
        r.reason,
        r.used,
        &allowed
    )
    .fetch_optional(ctx.tx())
    .await?;
    let Some(order) = order else {
        return Ok(Outcome::Skip("the line is already settled".into()));
    };
    let status = recompute(ctx.tx(), order).await?;
    Ok(Outcome::done_with(
        json!({ "line": r.status, "order": status }),
    ))
}

/// An issue applied after its order was refunded (the revoke overtook it, or the app answered the revoke
/// before the issue arrived): while the revoke is in flight nothing changes; once it has been answered, a
/// new revoke goes out at once and the line is `revoking` again. `true` when it handled `r`.
async fn revoke_after_apply(
    ctx: &mut Ctx,
    r: &GrantResult,
    message: Uuid,
) -> Result<bool, HandlerError> {
    let Some(l) = sqlx::query!(
        "SELECT l.status, l.order_id, l.grant_type, l.quantity, o.user_id
           FROM order_lines l JOIN orders o ON o.id = l.order_id WHERE l.id = $1 FOR UPDATE OF l",
        r.grant_id
    )
    .fetch_optional(ctx.tx())
    .await?
    else {
        return Ok(false);
    };
    match l.status.as_str() {
        "revoking" => Ok(true),
        "revoked" | "not_revocable" => {
            sqlx::query!(
                "UPDATE order_lines SET status = 'revoking', summary = coalesce($2, summary), used = NULL,
                                        updated_at = now()
                  WHERE id = $1",
                r.grant_id,
                r.summary
            )
            .execute(ctx.tx())
            .await?;
            let e = GrantEvent {
                grant_id: r.grant_id,
                order_id: l.order_id,
                user_id: l.user_id,
                grant_type: l.grant_type,
                quantity: l.quantity,
                params: None,
                reason: Some("refund".into()),
            };
            publish_grant(
                ctx,
                topics::GRANT_REVOKE_REQUESTED,
                &e,
                format!(
                    "{}:{}:{message}",
                    topics::GRANT_REVOKE_REQUESTED,
                    r.grant_id
                ),
            )
            .await?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// Copies dead grant deliveries onto their lines (`dead`, order `attention`): a dead `store.grant.issued` of a
/// `pending` line, or a dead `store.grant.revoke_requested` of a `revoking` one. Returns how many lines changed.
/// Reads the bus only through `bus::inspect`.
pub async fn mark_dead_lines(pool: &PgPool, batch: i64) -> Result<u64, bus::Error> {
    let dead = bus::inspect::deliveries(
        pool,
        &bus::inspect::DeliveryFilter {
            status: Some("dead".into()),
            topic: Some(topics::GRANT_EVENTS.into()),
            ..Default::default()
        },
        batch,
    )
    .await?;
    if dead.is_empty() {
        return Ok(0);
    }
    let ids: Vec<Uuid> = dead.iter().map(|d| d.message_id).collect();
    let errors: Vec<String> = dead
        .iter()
        .map(|d| {
            format!(
                "{}: {}",
                d.subscription,
                d.last_error.as_deref().unwrap_or("gave up")
            )
        })
        .collect();
    let mut tx = pool.begin().await?;
    let orders = sqlx::query_scalar!(
        "UPDATE order_lines l
            SET status = 'dead',
                reason = CASE WHEN e.topic = 'store.grant.revoke_requested' THEN 'revoke: ' ELSE '' END || d.error,
                updated_at = now()
           FROM grant_events e
           JOIN UNNEST($1::uuid[], $2::text[]) AS d (message_id, error) ON d.message_id = e.message_id
          WHERE l.id = e.grant_id
            AND ((e.topic = 'store.grant.issued' AND l.status = 'pending')
                 OR (e.topic = 'store.grant.revoke_requested' AND l.status = 'revoking'))
          RETURNING l.order_id",
        &ids,
        &errors
    )
    .fetch_all(&mut *tx)
    .await?;
    let n = orders.len() as u64;
    let mut seen = std::collections::BTreeSet::new();
    for o in orders {
        if seen.insert(o) {
            recompute(&mut tx, o).await?;
        }
    }
    tx.commit().await?;
    Ok(n)
}

/// After a refund: skips the dead `store.grant.issued` deliveries of `order`'s lines (they were never applied
/// and must not be later). A dead delivery blocks every later event for the same user and app (per-key
/// order), so without this the revokes the refund requested would wait forever. Returns how many.
pub async fn skip_dead_issues(
    pool: &PgPool,
    actor: &str,
    order: Uuid,
) -> Result<usize, bus::Error> {
    let messages = sqlx::query_scalar!(
        "SELECT e.message_id FROM grant_events e JOIN order_lines l ON l.id = e.grant_id
          WHERE l.order_id = $1 AND e.topic = 'store.grant.issued'",
        order
    )
    .fetch_all(pool)
    .await?;
    let mut n = 0;
    for m in messages {
        let Some(detail) = bus::inspect::message(pool, m).await? else {
            continue;
        };
        for d in detail.deliveries.iter().filter(|d| d.status == "dead") {
            if bus::ops::skip(pool, actor, d.id, Some("the order was refunded")).await? {
                n += 1;
            }
        }
    }
    Ok(n)
}

/// What [`replay_line`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Replayed {
    /// This many dead deliveries run again.
    Ran(usize),
    /// The order is refunded: its grants must not be delivered again (a stuck revoke still may be).
    Refunded,
}

/// The admin's "replay": runs the dead deliveries of line `grant_id` again (same `grant_id`, so applying
/// twice is impossible) and turns the line back to `pending` (or `revoking` when a revoke died). An
/// issue is not replayed on a refunded order.
pub async fn replay_line(
    pool: &PgPool,
    actor: &str,
    grant_id: Uuid,
) -> Result<Replayed, bus::Error> {
    let refunded = sqlx::query_scalar!(
        r#"SELECT o.status IN ('refunded', 'partly_refunded') AS "refunded!"
             FROM order_lines l JOIN orders o ON o.id = l.order_id WHERE l.id = $1"#,
        grant_id
    )
    .fetch_optional(pool)
    .await?
    .unwrap_or(false);
    let messages = sqlx::query!(
        "SELECT message_id, topic FROM grant_events WHERE grant_id = $1 ORDER BY message_id",
        grant_id
    )
    .fetch_all(pool)
    .await?;
    let mut n = 0;
    let mut revoke = false;
    for m in messages {
        let is_revoke = m.topic == topics::GRANT_REVOKE_REQUESTED;
        if refunded && !is_revoke {
            continue;
        }
        let Some(detail) = bus::inspect::message(pool, m.message_id).await? else {
            continue;
        };
        for d in detail.deliveries.iter().filter(|d| d.status == "dead") {
            if bus::ops::replay(pool, actor, d.id, Some("replayed from the order")).await? {
                n += 1;
                revoke |= is_revoke;
            }
        }
    }
    if n == 0 && refunded {
        return Ok(Replayed::Refunded);
    }
    if n > 0 {
        let next = if revoke { "revoking" } else { "pending" };
        let mut tx = pool.begin().await?;
        if let Some(order) = sqlx::query_scalar!(
            "UPDATE order_lines SET status = $2, reason = NULL, updated_at = now()
              WHERE id = $1 AND status = 'dead' RETURNING order_id",
            grant_id,
            next
        )
        .fetch_optional(&mut *tx)
        .await?
        {
            recompute(&mut tx, order).await?;
        }
        tx.commit().await?;
    }
    Ok(Replayed::Ran(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_owning_app_answers_for_a_grant_type() {
        let c = crate::config::Config::defaults().unwrap();
        // Baldosa's grant types are answered by its bus app, `tiles`.
        assert!(answers_for(&c, "tiles.grant.result", "baldosa.tile_pass"));
        assert!(!answers_for(
            &c,
            "baldosa.grant.result",
            "baldosa.tile_pass"
        ));
        assert!(!answers_for(&c, "cms.grant.result", "baldosa.tile_pass"));
        // The store's own, only by the store.
        assert!(answers_for(&c, "store.grant.result", WALLET_COINS));
        assert!(!answers_for(&c, "tiles.grant.result", WALLET_COINS));
        // Unknown subscribers and malformed names never.
        assert!(!answers_for(&c, "demo.grant.result", "demo.badge"));
        assert!(!answers_for(&c, "tiles.grant.results", "baldosa.tile_pass"));
        assert!(!answers_for(&c, "tiles.grant.result", "nodot"));
    }
}
