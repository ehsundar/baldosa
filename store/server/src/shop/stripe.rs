//! Stripe (store/docs/store.md §4.1, §6): a small client for the few REST calls the store makes, the
//! webhook, and the `payments` handler that turns Stripe's events into the store's own messages.
//!
//! - **Client.** Form-encoded calls with `reqwest` (no SDK): Checkout Sessions (create, read, expire),
//!   the PaymentIntent with its charge's balance transaction (what settled, and the fee), an invoice's
//!   hosted URL, refunds. Network errors, `429` and `5xx` are [`StripeError::Unavailable`] (retried by the
//!   caller); other `4xx` are [`StripeError::Refused`]. The base URL is `[stripe] api_base` (a fake in tests).
//! - **Webhook** (`POST /webhooks/stripe`, no sign-in): checks `Stripe-Signature` (`crate::signing`, tolerance
//!   `limits.stripe.webhook_tolerance_secs`), publishes the events the store handles as `store.stripe.event` with
//!   the event id as the dedup key (a redelivery is a no-op) and answers 200. Nothing else happens there.
//! - **`payments`** (local, on `store.stripe.event`): a paid session → `store.payment.result` (charged from the
//!   session, settled from the balance transaction, Stripe's hosted invoice); a failed or expired one →
//!   `store.payment.result` failed / expired; `charge.refunded` → the refund path for what Stripe refunded beyond
//!   what the store recorded; `charge.dispute.created` → the order needs attention.
//! - **Reconciler** ([`reconcile`], the `store.stripe.reconcile` schedule): asks Stripe about orders still pending
//!   after `limits.stripe.reconcile_after_secs` (missed webhooks) and expires abandoned ones.
//!
//! Every `store.payment.result` for a Stripe order has the dedup key `payment.result:stripe:<order>`, so the
//! webhook and the reconciler can never both settle an order.

use std::time::Duration;

use axum::{
    Json,
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use bus::{Ctx, Delivered, HandlerError, HandlerResult, Outcome};

use super::{
    flow,
    provider::{Money, PaymentResult, Settled},
    refunds::{self, RefundError, RefundRequest, Revoke},
    topics,
};
use crate::{
    app::AppState,
    auth::MaybeViewer,
    config::{Config, ProviderKind},
    error::ApiError,
    jobs::services,
    signing,
};

/// The webhook's signature header.
pub const SIGNATURE_HEADER: &str = "stripe-signature";

/// Events the store handles; others are acknowledged and dropped.
pub const HANDLED: [&str; 6] = [
    "checkout.session.completed",
    "checkout.session.async_payment_succeeded",
    "checkout.session.async_payment_failed",
    "checkout.session.expired",
    "charge.refunded",
    "charge.dispute.created",
];

/// The `store.payment.result` dedup key of a Stripe order: one paid result and one "over" (failed or expired)
/// at most. A payment arriving after the order is over is still recorded (and needs a person).
pub fn result_dedup(order: Uuid, outcome: &str) -> String {
    let class = if outcome == "paid" { "paid" } else { "over" };
    format!("{}:stripe:{order}:{class}", topics::PAYMENT_RESULT)
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StripeError {
    /// Try again later: a network error, a timeout, `429` or `5xx`.
    #[error("Stripe is not available: {0}")]
    Unavailable(String),
    /// Stripe said no (`4xx`); retrying the same request will not help.
    #[error("Stripe refused ({status}): {message}")]
    Refused { status: u16, message: String },
}

impl From<StripeError> for HandlerError {
    fn from(e: StripeError) -> Self {
        match e {
            StripeError::Unavailable(m) => Self::Retry(m),
            StripeError::Refused { .. } => Self::fatal(e.to_string()),
        }
    }
}

/// Percent-encodes a form value (`application/x-www-form-urlencoded`).
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                char::from(b).to_string()
            }
            b' ' => "+".to_owned(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn form(pairs: &[(&str, String)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// What the store asks Stripe for when a buyer pays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRequest {
    pub order_id: Uuid,
    pub currency: String,
    pub amount: i64,
    pub title: String,
    pub email: Option<String>,
    pub expires_at: i64,
}

/// A created Checkout Session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub url: String,
    pub expires_at: OffsetDateTime,
}

/// The few REST calls the store makes.
#[derive(Clone)]
pub struct Stripe {
    http: reqwest::Client,
    base: String,
    key: String,
    public_url: String,
    invoice_creation: bool,
}

impl Stripe {
    pub fn new(config: &Config) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(config.limits.stripe.timeout_secs))
            .build()
            .unwrap_or_default();
        Self {
            http,
            base: config.stripe.api_base.trim_end_matches('/').to_owned(),
            key: config.stripe.secret_key.clone(),
            public_url: config.public_url.trim_end_matches('/').to_owned(),
            invoice_creation: config.stripe.invoice_creation,
        }
    }

    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<String>,
        idempotency_key: Option<&str>,
    ) -> Result<Value, StripeError> {
        let mut req = self
            .http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(&self.key);
        if let Some(k) = idempotency_key {
            req = req.header("Idempotency-Key", k);
        }
        if let Some(b) = body {
            req = req
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(b);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| StripeError::Unavailable(e.to_string()))?;
        let status = resp.status();
        let value: Value = resp.json().await.unwrap_or(Value::Null);
        if status.is_success() {
            return Ok(value);
        }
        let message = value["error"]["message"]
            .as_str()
            .unwrap_or("no message")
            .to_owned();
        if status.as_u16() == 429 || status.is_server_error() {
            Err(StripeError::Unavailable(format!("{status}: {message}")))
        } else {
            Err(StripeError::Refused {
                status: status.as_u16(),
                message,
            })
        }
    }

    /// The page the buyer comes back to (the order).
    pub fn order_url(&self, order: Uuid) -> String {
        format!("{}/orders/{order}", self.public_url)
    }

    /// Where the store sends the buyer to pay: our own address, which redirects to the session.
    pub fn go_url(&self, order: Uuid) -> String {
        format!("{}/api/checkout/{order}/go", self.public_url)
    }

    /// `POST /v1/checkout/sessions` (idempotent per order).
    pub async fn create_session(&self, r: &SessionRequest) -> Result<Session, StripeError> {
        let order = r.order_id.to_string();
        let mut pairs = vec![
            ("mode", "payment".to_owned()),
            ("client_reference_id", order.clone()),
            ("line_items[0][quantity]", "1".to_owned()),
            ("line_items[0][price_data][currency]", r.currency.clone()),
            (
                "line_items[0][price_data][unit_amount]",
                r.amount.to_string(),
            ),
            (
                "line_items[0][price_data][product_data][name]",
                r.title.clone(),
            ),
            ("success_url", self.order_url(r.order_id)),
            ("cancel_url", self.order_url(r.order_id)),
            ("expires_at", r.expires_at.to_string()),
            ("metadata[order_id]", order.clone()),
            ("payment_intent_data[metadata][order_id]", order.clone()),
        ];
        if let Some(e) = &r.email {
            pairs.push(("customer_email", e.clone()));
        }
        if self.invoice_creation {
            pairs.push(("invoice_creation[enabled]", "true".to_owned()));
        }
        let v = self
            .call(
                reqwest::Method::POST,
                "/v1/checkout/sessions",
                Some(form(&pairs)),
                Some(&format!("checkout:{order}")),
            )
            .await?;
        let missing = || StripeError::Unavailable(format!("unexpected session: {v}"));
        Ok(Session {
            id: v["id"].as_str().ok_or_else(missing)?.to_owned(),
            url: v["url"].as_str().ok_or_else(missing)?.to_owned(),
            expires_at: v["expires_at"]
                .as_i64()
                .and_then(|t| OffsetDateTime::from_unix_timestamp(t).ok())
                .ok_or_else(missing)?,
        })
    }

    /// `GET /v1/checkout/sessions/{id}`.
    pub async fn session(&self, id: &str) -> Result<Value, StripeError> {
        self.call(
            reqwest::Method::GET,
            &format!("/v1/checkout/sessions/{}", encode(id)),
            None,
            None,
        )
        .await
    }

    /// `POST /v1/checkout/sessions/{id}/expire`.
    pub async fn expire_session(&self, id: &str) -> Result<Value, StripeError> {
        self.call(
            reqwest::Method::POST,
            &format!("/v1/checkout/sessions/{}/expire", encode(id)),
            Some(String::new()),
            None,
        )
        .await
    }

    /// What reached the account for PaymentIntent `pi`: the latest charge's balance transaction. Not there
    /// yet is [`StripeError::Unavailable`] (asked again later).
    pub async fn settlement(&self, pi: &str) -> Result<Settled, StripeError> {
        let v = self
            .call(
                reqwest::Method::GET,
                &format!(
                    "/v1/payment_intents/{}?expand[]=latest_charge.balance_transaction",
                    encode(pi)
                ),
                None,
                None,
            )
            .await?;
        let bt = &v["latest_charge"]["balance_transaction"];
        match (
            bt["currency"].as_str(),
            bt["amount"].as_i64(),
            bt["fee"].as_i64(),
        ) {
            (Some(c), Some(amount), Some(fee)) => Ok(Settled {
                currency: c.to_owned(),
                amount,
                fee,
            }),
            _ => Err(StripeError::Unavailable(format!(
                "the balance transaction of {pi} is not available yet"
            ))),
        }
    }

    /// The hosted URL of invoice `id`, if Stripe has one.
    pub async fn invoice_url(&self, id: &str) -> Result<Option<String>, StripeError> {
        let v = self
            .call(
                reqwest::Method::GET,
                &format!("/v1/invoices/{}", encode(id)),
                None,
                None,
            )
            .await?;
        Ok(v["hosted_invoice_url"].as_str().map(str::to_owned))
    }

    /// The refunds of PaymentIntent `pi` (`GET /v1/refunds`), as Stripe lists them.
    pub async fn refunds_of(&self, pi: &str) -> Result<Vec<Value>, StripeError> {
        let v = self
            .call(
                reqwest::Method::GET,
                &format!("/v1/refunds?payment_intent={}&limit=100", encode(pi)),
                None,
                None,
            )
            .await?;
        Ok(v["data"].as_array().cloned().unwrap_or_default())
    }

    /// `POST /v1/refunds` for `amount` of PaymentIntent `pi`; returns the refund's id.
    pub async fn refund(
        &self,
        pi: &str,
        amount: i64,
        idempotency_key: &str,
    ) -> Result<String, StripeError> {
        let v = self
            .call(
                reqwest::Method::POST,
                "/v1/refunds",
                Some(form(&[
                    ("payment_intent", pi.to_owned()),
                    ("amount", amount.to_string()),
                    ("reason", "requested_by_customer".to_owned()),
                ])),
                Some(idempotency_key),
            )
            .await?;
        v["id"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| StripeError::Unavailable(format!("unexpected refund: {v}")))
    }
}

/// The `store.payment.result` for a Checkout Session object (from a webhook or read back by the reconciler);
/// `None` when it is not settled yet (open, or complete but an async payment still pending). Paid
/// results do not wait for Stripe's settlement data: `store.payment.settle` fills it in afterwards.
pub fn result_for_session(s: &Value) -> Result<Option<PaymentResult>, HandlerError> {
    let order_id = s["client_reference_id"]
        .as_str()
        .and_then(|o| o.parse::<Uuid>().ok())
        .ok_or_else(|| HandlerError::fatal("a session without the store's order id"))?;
    let base = |outcome: &str| PaymentResult {
        order_id,
        outcome: outcome.to_owned(),
        provider: "stripe".to_owned(),
        provider_ref: None,
        charged: None,
        settled: None,
        hosted_invoice_url: None,
        invoice_ref: None,
    };
    match (s["status"].as_str(), s["payment_status"].as_str()) {
        (_, Some("paid")) => {
            let pi = s["payment_intent"]
                .as_str()
                .ok_or_else(|| HandlerError::fatal("a paid session without a PaymentIntent"))?;
            Ok(Some(PaymentResult {
                provider_ref: Some(pi.to_owned()),
                charged: Some(Money {
                    currency: s["currency"].as_str().unwrap_or_default().to_owned(),
                    amount: s["amount_total"].as_i64().unwrap_or_default(),
                }),
                invoice_ref: s["invoice"].as_str().map(str::to_owned),
                ..base("paid")
            }))
        }
        (Some("expired"), _) => Ok(Some(base("expired"))),
        _ => Ok(None),
    }
}

fn payment_result(r: &PaymentResult) -> bus::Message {
    bus::Message::new(topics::PAYMENT_RESULT, json!(r))
        .dedup(result_dedup(r.order_id, &r.outcome))
        .correlation(r.order_id)
}

// --- Webhook -------------------------------------------------------------------------------------------

/// `POST /webhooks/stripe`.
pub async fn webhook(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    if state.config.stripe.webhook_secret.is_empty() {
        // Not configured (the dev provider): there is no webhook to receive.
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "not_found" }))).into_response();
    }
    let sig = headers.get(SIGNATURE_HEADER).and_then(|v| v.to_str().ok());
    if let Err(e) = signing::verify(
        &state.config.stripe.webhook_secret,
        sig,
        &body,
        OffsetDateTime::now_utc().unix_timestamp(),
        state.config.limits.stripe.webhook_tolerance_secs,
    ) {
        tracing::warn!(error = %e, "refused a Stripe webhook");
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "bad_signature" })),
        )
            .into_response();
    }
    #[derive(Deserialize)]
    struct Event {
        id: String,
        #[serde(rename = "type")]
        kind: String,
        data: Data,
    }
    #[derive(Deserialize)]
    struct Data {
        object: Value,
    }
    let Ok(e) = serde_json::from_slice::<Event>(&body) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "not_an_event" })),
        )
            .into_response();
    };
    if !HANDLED.contains(&e.kind.as_str()) {
        return Json(json!({ "received": true, "handled": false })).into_response();
    }
    let correlation = e.data.object["client_reference_id"]
        .as_str()
        .or_else(|| e.data.object["metadata"]["order_id"].as_str())
        .and_then(|o| o.parse::<Uuid>().ok());
    let mut msg = bus::Message::new(
        topics::STRIPE_EVENT,
        json!({ "id": e.id, "type": e.kind, "object": e.data.object }),
    )
    .dedup(format!("stripe:{}", e.id));
    if let Some(c) = correlation {
        msg = msg.correlation(c);
    }
    let published = async {
        let mut tx = state.db.begin().await?;
        let p = state.publisher.publish(&mut tx, msg).await?;
        tx.commit().await?;
        Ok::<_, ApiError>(p)
    }
    .await;
    match published {
        Ok(p) => Json(json!({ "received": true, "duplicate": p.duplicate })).into_response(),
        // Stripe retries anything but 2xx.
        Err(e) => e.into_response(),
    }
}

/// `GET /checkout/{order}/go`: the buyer's own Stripe order → its open Checkout Session (303), else the
/// order page.
pub async fn go(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(order): Path<String>,
) -> Result<Response, ApiError> {
    let viewer = viewer.ok_or(ApiError::Unauthenticated)?;
    let order: Uuid = order.parse().map_err(|_| ApiError::NotFound)?;
    let o = sqlx::query!(
        "SELECT user_id, status, checkout_url, checkout_expires_at FROM orders WHERE id = $1 AND provider = 'stripe'",
        order
    )
    .fetch_optional(&state.db)
    .await?
    .filter(|o| o.user_id == viewer.user_id)
    .ok_or(ApiError::NotFound)?;
    let open = o.status == "pending"
        && o.checkout_expires_at
            .is_some_and(|t| t > OffsetDateTime::now_utc());
    let target = match o.checkout_url {
        Some(url) if open => url,
        _ => Stripe::new(&state.config).order_url(order),
    };
    Ok(Redirect::to(&target).into_response())
}

// --- payments ------------------------------------------------------------------------------------------

/// `payments`: one Stripe event.
pub async fn on_stripe_event(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    #[derive(Deserialize)]
    struct Event {
        id: String,
        #[serde(rename = "type")]
        kind: String,
        object: Value,
    }
    let e: Event = msg.payload_as()?;
    let s = services(ctx)?;
    let (stripe, config, publisher) = (s.stripe.clone(), s.config.clone(), s.publisher.clone());
    let o = &e.object;
    let has_order = o["client_reference_id"]
        .as_str()
        .is_some_and(|x| x.parse::<Uuid>().is_ok());
    if e.kind.starts_with("checkout.session.") && !has_order {
        // Not a store checkout (another integration, or `stripe trigger`).
        return Ok(Outcome::Skip("a session without a store order".into()));
    }
    match e.kind.as_str() {
        "checkout.session.completed"
        | "checkout.session.async_payment_succeeded"
        | "checkout.session.expired" => match result_for_session(o)? {
            Some(r) => {
                let p = ctx.publish(payment_result(&r)).await?;
                Ok(Outcome::done_with(
                    json!({ "result": r.outcome, "duplicate": p.duplicate }),
                ))
            }
            None => Ok(Outcome::Skip("awaiting an asynchronous payment".into())),
        },
        "checkout.session.async_payment_failed" => {
            let order_id = o["client_reference_id"]
                .as_str()
                .and_then(|x| x.parse::<Uuid>().ok())
                .ok_or_else(|| HandlerError::fatal("a session without the store's order id"))?;
            let r = PaymentResult {
                order_id,
                outcome: "failed".into(),
                provider: "stripe".into(),
                provider_ref: o["payment_intent"].as_str().map(str::to_owned),
                charged: None,
                settled: None,
                hosted_invoice_url: None,
                invoice_ref: None,
            };
            ctx.publish(payment_result(&r)).await?;
            Ok(Outcome::done_with(json!({ "result": "failed" })))
        }
        "charge.refunded" => {
            let pi = o["payment_intent"].as_str().unwrap_or_default();
            let Some((order, charge)) = charge_of_payment(ctx, pi).await? else {
                return Ok(Outcome::Skip(format!("no order paid by {pi}")));
            };
            // Each Stripe refund is recorded once, by its id (`re_…`); an admin refund the store made
            // itself carries the same id, so neither path counts it twice. Never by totals.
            let listed = match o["refunds"]["data"].as_array() {
                Some(list) if o["refunds"]["has_more"] != json!(true) => list.clone(),
                _ => stripe.refunds_of(pi).await?,
            };
            let mut recorded = 0;
            for r in listed {
                let (Some(id), Some(amount)) = (r["id"].as_str(), r["amount"].as_i64()) else {
                    continue;
                };
                if matches!(r["status"].as_str(), Some("failed" | "canceled")) {
                    continue;
                }
                let req = RefundRequest {
                    order,
                    charge: Some(charge),
                    amount: Some(amount),
                    provider_ref: id.to_owned(),
                    reason: "Refunded in Stripe".into(),
                    actor: None,
                    revoke: Revoke::IfFull,
                };
                match refunds::record(ctx.tx(), &publisher, &config, &req).await {
                    Ok(r) if !r.replayed => recorded += 1,
                    Ok(_) => {}
                    Err(RefundError::Database(e)) => return Err(e.into()),
                    Err(RefundError::Bus(e)) => return Err(e.into()),
                    Err(other) => return Err(HandlerError::fatal(format!("{id}: {other}"))),
                }
            }
            if recorded == 0 {
                return Ok(Outcome::Skip("already recorded".into()));
            }
            // Best effort, outside this transaction: unblock the revokes behind dead issues.
            let pool = ctx.pool().clone();
            flow::skip_dead_issues(&pool, "stripe", order).await?;
            Ok(Outcome::done_with(json!({ "recorded": recorded })))
        }
        "charge.dispute.created" => {
            let pi = o["payment_intent"].as_str().unwrap_or_default();
            let Some(order) = order_of_payment(ctx, pi).await? else {
                return Ok(Outcome::Skip(format!("no order paid by {pi}")));
            };
            let why = format!(
                "Disputed in Stripe ({}): {}",
                o["reason"].as_str().unwrap_or("no reason"),
                e.id
            );
            sqlx::query!(
                "UPDATE orders SET status = 'attention', payment_attention = $2, attention = $2, updated_at = now()
                  WHERE id = $1 AND status IN ('paid', 'fulfilled', 'attention', 'partly_refunded', 'refunded')",
                order,
                why
            )
            .execute(ctx.tx())
            .await?;
            Ok(Outcome::done_with(json!({ "attention": why })))
        }
        other => Ok(Outcome::Skip(format!("{other} is not handled"))),
    }
}

/// The order and charge paid by PaymentIntent `pi`.
async fn charge_of_payment(ctx: &mut Ctx, pi: &str) -> Result<Option<(Uuid, Uuid)>, HandlerError> {
    Ok(sqlx::query!(
        "SELECT order_id, id FROM payments WHERE provider = 'stripe' AND kind = 'charge' AND provider_ref = $1",
        pi
    )
    .fetch_optional(ctx.tx())
    .await?
    .map(|r| (r.order_id, r.id)))
}

async fn order_of_payment(ctx: &mut Ctx, pi: &str) -> Result<Option<Uuid>, HandlerError> {
    Ok(sqlx::query_scalar!(
        "SELECT order_id FROM payments WHERE provider = 'stripe' AND kind = 'charge' AND provider_ref = $1",
        pi
    )
    .fetch_optional(ctx.tx())
    .await?)
}

/// `settlement` (on `store.payment.settle`): what reached the account for a paid Stripe charge (amount, fee,
/// currency, from the balance transaction) and Stripe's hosted invoice, filled in after the order is paid
/// so fulfilment never waits for them. Retried until Stripe has them.
pub async fn on_payment_settle(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    #[derive(Deserialize)]
    struct Settle {
        payment_id: Uuid,
        payment_intent: Option<String>,
        invoice: Option<String>,
    }
    let p: Settle = msg.payload_as()?;
    let Some(pi) = p.payment_intent else {
        return Ok(Outcome::Skip("no PaymentIntent".into()));
    };
    let stripe = services(ctx)?.stripe.clone();
    let settled = stripe.settlement(&pi).await?;
    let hosted = match &p.invoice {
        Some(inv) => stripe.invoice_url(inv).await?,
        None => None,
    };
    sqlx::query!(
        "UPDATE payments SET settled_currency = $2, settled_amount = $3, settled_fee = $4,
                             hosted_invoice_url = coalesce($5, hosted_invoice_url), updated_at = now()
          WHERE id = $1",
        p.payment_id,
        settled.currency,
        settled.amount,
        settled.fee,
        hosted
    )
    .execute(ctx.tx())
    .await?;
    Ok(Outcome::done_with(
        json!({ "settled": settled.amount, "fee": settled.fee }),
    ))
}

// --- Reconciler ----------------------------------------------------------------------------------------

/// What one reconciler run did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct Reconciled {
    pub checked: u32,
    pub paid: u32,
    pub expired: u32,
    pub failed_calls: u32,
}

/// `store.stripe.reconcile`: Stripe orders still pending after `reconcile_after_secs`.
pub async fn reconcile(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let s = services(ctx)?;
    if s.config.payments.provider != ProviderKind::Stripe || !s.config.payments_available() {
        return Ok(Outcome::Skip("the payment provider is not Stripe".into()));
    }
    let (stripe, limits) = (s.stripe.clone(), s.config.limits.stripe.clone());
    let pool: PgPool = ctx.pool().clone();
    let pending = sqlx::query!(
        "SELECT id, provider_ref, checkout_expires_at, created_at FROM orders
          WHERE status = 'pending' AND provider = 'stripe'
            AND created_at < now() - make_interval(secs => $1::bigint)
          ORDER BY created_at LIMIT $2",
        limits.reconcile_after_secs,
        limits.reconcile_batch
    )
    .fetch_all(&pool)
    .await?;
    let mut done = Reconciled::default();
    let now = OffsetDateTime::now_utc();
    for o in pending {
        done.checked += 1;
        let expired = |o: Uuid| PaymentResult {
            order_id: o,
            outcome: "expired".into(),
            provider: "stripe".into(),
            provider_ref: None,
            charged: None,
            settled: None,
            hosted_invoice_url: None,
            invoice_ref: None,
        };
        let Some(session_id) = o.provider_ref else {
            // The session was never created (Stripe down at checkout): over once it would have expired.
            if o.created_at + time::Duration::seconds(limits.session_expires_secs) < now {
                ctx.publish(payment_result(&expired(o.id))).await?;
                done.expired += 1;
            }
            continue;
        };
        let session = match stripe.session(&session_id).await {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(order = %o.id, error = %e, "reconcile: session not read");
                done.failed_calls += 1;
                continue;
            }
        };
        let open_past_expiry = session["status"].as_str() == Some("open")
            && o.checkout_expires_at.is_some_and(|t| t < now);
        if open_past_expiry {
            if let Err(e) = stripe.expire_session(&session_id).await {
                tracing::warn!(order = %o.id, error = %e, "reconcile: session not expired");
                done.failed_calls += 1;
                continue;
            }
            ctx.publish(payment_result(&expired(o.id))).await?;
            done.expired += 1;
            continue;
        }
        match result_for_session(&session) {
            Ok(Some(r)) => {
                if r.outcome == "paid" {
                    done.paid += 1;
                } else {
                    done.expired += 1;
                }
                ctx.publish(payment_result(&r)).await?;
            }
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(order = %o.id, error = %e, "reconcile: result not read");
                done.failed_calls += 1;
            }
        }
    }
    Ok(Outcome::done_with(json!(done)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forms_are_encoded() {
        assert_eq!(
            form(&[(
                "line_items[0][price_data][product_data][name]",
                "Starter pack & more".into()
            )]),
            "line_items%5B0%5D%5Bprice_data%5D%5Bproduct_data%5D%5Bname%5D=Starter+pack+%26+more"
        );
    }
}
