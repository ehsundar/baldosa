//! The store's subscriptions and schedules on the one bus (ADR-0027, ADR-0034, bus/docs/bus.md). Names
//! are `store.<name>`; what runs, retries or died is in the Bus admin.
//!
//! | Subscription | Pattern | Handler |
//! |---|---|---|
//! | `orders` | `store.payment.result` | [`flow::on_payment_result`] |
//! | `fulfil` | `store.order.paid` | [`flow::on_order_paid`] |
//! | `receipt` | `store.order.paid` | [`receipts::on_order_paid`]: `store.messaging.request` for `store.receipt` to the buyer |
//! | `wallet` | `store.grant.*` | [`flow::on_wallet_grant`]: the store's own grant type |
//! | `lines` | `*.grant.result` | [`flow::on_grant_result`]: from the app owning the line's grant type |
//! | `holds` | `store.wallet.hold.expire` (delayed, one per hold) | [`expire_hold`] |
//! | `payments` (retries from `[limits.stripe]`) | `store.stripe.event` | [`stripe::on_stripe_event`] |
//! | `settlement` (retries from `[limits.stripe]`) | `store.payment.settle` | [`stripe::on_payment_settle`] |
//! | `stripe-reconcile` | `store.stripe.reconcile` | [`stripe::reconcile`] (a no-op unless the provider is Stripe) |
//!
//! An app owning grant types subscribes to `store.grant.*` itself (`<app>.grants`, store/docs/store-contract.md).
//!
//! | Schedule | Topic | Handler |
//! |---|---|---|
//! | `subscribers-refresh` (every `limits.events.grant_types_refresh_secs`) | `store.subscribers.refresh` | [`refresh_subscribers`] |
//! | `dead-scan` (every `limits.events.dead_scan_secs`) | `store.lines.dead_scan` | [`scan_dead`] |
//! | `idempotency-sweep` (every `limits.api.idempotency_sweep_secs`) | `store.idempotency.sweep` | [`sweep_idempotency`] |
//! | `stripe-reconcile` (every `limits.stripe.reconcile_secs`) | `store.stripe.reconcile` | [`stripe::reconcile`] |

use std::{sync::Arc, time::Duration};

use bus::{Bus, Ctx, Delivered, Every, HandlerError, HandlerResult, Outcome};
use serde::Deserialize;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    config::Config,
    shop::{
        flow, receipts,
        stripe::{self, Stripe},
        topics,
    },
    subscribers,
    wallet::holds::{self, EXPIRE_TOPIC, Settle},
};

pub const SUBSCRIBERS_REFRESH: &str = "store.subscribers.refresh";
pub const DEAD_SCAN: &str = "store.lines.dead_scan";
pub const IDEMPOTENCY_SWEEP: &str = "store.idempotency.sweep";
pub const STRIPE_RECONCILE: &str = "store.stripe.reconcile";

/// What handlers share: the configuration and an HTTP client for apps.
pub struct Services {
    pub config: Arc<Config>,
    pub http: reqwest::Client,
    /// Stripe's API (used only with the Stripe provider).
    pub stripe: Stripe,
    /// For helpers that publish on a connection (refunds, revokes).
    pub publisher: bus::Publisher,
}

/// The services registered with the bus.
pub fn services(ctx: &Ctx) -> Result<&Services, HandlerError> {
    ctx.state::<Arc<Services>>()
        .map(AsRef::as_ref)
        .ok_or_else(|| HandlerError::fatal("the bus was built without the store's services"))
}

/// Declares the store's subscriptions and schedules on `pool` (migrated) and returns the bus to run.
pub async fn build(
    pool: PgPool,
    config: Arc<Config>,
    http: reqwest::Client,
) -> Result<Bus, bus::Error> {
    let events = &config.limits.events;
    Bus::builder(
        pool,
        crate::SCHEMA,
        config.bus.clone(),
        config.limits.bus.clone(),
    )
    .state(Arc::new(Services {
        config: config.clone(),
        http,
        stripe: Stripe::new(&config),
        publisher: bus::Publisher::new(crate::SCHEMA, config.limits.bus.clone()),
    }))
    .subscribe_with(
        "payments",
        topics::STRIPE_EVENT,
        config.limits.stripe.retry(),
        stripe::on_stripe_event,
    )
    .subscribe_with(
        "settlement",
        topics::PAYMENT_SETTLE,
        config.limits.stripe.retry(),
        stripe::on_payment_settle,
    )
    .subscribe("people", kit::people::TOPICS, crate::people::on_identity)
    .subscribe("stripe-reconcile", STRIPE_RECONCILE, stripe::reconcile)
    .schedule(
        "stripe-reconcile",
        STRIPE_RECONCILE,
        Every(Duration::from_secs(config.limits.stripe.reconcile_secs)),
    )
    .subscribe("orders", topics::PAYMENT_RESULT, flow::on_payment_result)
    .subscribe("fulfil", topics::ORDER_PAID, flow::on_order_paid)
    .subscribe("wallet", topics::GRANT_EVENTS, flow::on_wallet_grant)
    .subscribe("lines", topics::GRANT_RESULTS, flow::on_grant_result)
    .subscribe("holds", EXPIRE_TOPIC, expire_hold)
    .subscribe(
        "subscribers-refresh",
        SUBSCRIBERS_REFRESH,
        refresh_subscribers,
    )
    .subscribe("dead-scan", DEAD_SCAN, scan_dead)
    .subscribe("idempotency-sweep", IDEMPOTENCY_SWEEP, sweep_idempotency)
    .schedule(
        "subscribers-refresh",
        SUBSCRIBERS_REFRESH,
        Every(Duration::from_secs(events.grant_types_refresh_secs)),
    )
    .schedule(
        "dead-scan",
        DEAD_SCAN,
        Every(Duration::from_secs(events.dead_scan_secs)),
    )
    .schedule(
        "idempotency-sweep",
        IDEMPOTENCY_SWEEP,
        Every(Duration::from_secs(
            config.limits.api.idempotency_sweep_secs,
        )),
    )
    .subscribe("receipt", topics::ORDER_PAID, receipts::on_order_paid)
    .build()
    .await
}

/// `store.wallet.hold.expire`: releases the hold if it is still held, in the delivery's transaction.
pub async fn expire_hold(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    #[derive(Deserialize)]
    struct Expire {
        hold_id: Uuid,
    }
    let e: Expire = msg.payload_as()?;
    let max = services(ctx)?.config.limits.wallet.balance_max;
    match holds::settle(ctx.tx(), None, e.hold_id, Settle::Expire, max).await {
        Ok(()) => Ok(Outcome::done()),
        Err(holds::HoldError::NotFound) => Ok(Outcome::Skip("no such hold".into())),
        Err(e) => Err(HandlerError::retry(e)),
    }
}

/// `store.subscribers.refresh`: every app's grant types again.
pub async fn refresh_subscribers(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let s = services(ctx)?;
    let (config, http) = (s.config.clone(), s.http.clone());
    let failed = subscribers::refresh(ctx.pool(), &http, &config).await?;
    Ok(Outcome::done_with(
        json!({ "unreachable": failed.into_iter().map(|(id, _)| id).collect::<Vec<_>>() }),
    ))
}

/// `store.lines.dead_scan`: dead deliveries onto their lines.
pub async fn scan_dead(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let batch = services(ctx)?.config.limits.events.dead_scan_batch;
    let n = flow::mark_dead_lines(ctx.pool(), batch).await?;
    Ok(Outcome::done_with(json!({ "lines": n })))
}

/// `store.idempotency.sweep`: deletes expired action results.
pub async fn sweep_idempotency(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let ttl = services(ctx)?.config.limits.api.idempotency_ttl_secs;
    let n = sqlx::query!(
        "DELETE FROM action_idempotency WHERE created_at < now() - make_interval(secs => $1::bigint)",
        ttl
    )
    .execute(ctx.tx())
    .await?
    .rows_affected();
    Ok(Outcome::done_with(json!({ "deleted": n })))
}
