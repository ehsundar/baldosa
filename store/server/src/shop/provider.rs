//! Payment providers (store/docs/store.md §4.1). A provider turns a pending money order into what the buyer's
//! client does next ([`PaymentProvider::start`]), later reports the outcome as a `store.payment.result` message,
//! and refunds ([`PaymentProvider::refund`]).
//!
//! - `dev`: a local page with Pay and Fail (`/checkout/dev/{order}`, refused in production by the
//!   configuration check); its refunds are pretend.
//! - `stripe` ([`super::stripe`]): a Checkout Session, then `open_url` to its page at Stripe;
//!   results come from the webhook and the reconciler; refunds are Stripe refunds.

use std::{future::Future, pin::Pin, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{
    order,
    stripe::{SessionRequest, Stripe, StripeError},
    topics,
};
use crate::config::{Config, ProviderKind};

/// A pending order as a provider sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    pub order_id: Uuid,
    pub currency: String,
    pub amount: i64,
    pub title: String,
    pub email: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProviderError {
    #[error("the payment provider is not available: {0}")]
    Unavailable(String),
    #[error("the payment provider refused: {0}")]
    Refused(String),
}

impl From<StripeError> for ProviderError {
    fn from(e: StripeError) -> Self {
        match e {
            StripeError::Unavailable(m) => Self::Unavailable(m),
            StripeError::Refused { message, .. } => Self::Refused(message),
        }
    }
}

impl From<sqlx::Error> for ProviderError {
    fn from(e: sqlx::Error) -> Self {
        Self::Unavailable(e.to_string())
    }
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A refund to ask the provider for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefundAsk<'a> {
    pub order_id: Uuid,
    /// The charge's provider reference (Stripe: the PaymentIntent).
    pub payment_ref: Option<&'a str>,
    pub amount: i64,
    /// Stable per request, so a retried refund is not made twice.
    pub idempotency_key: &'a str,
}

/// A way to take money.
pub trait PaymentProvider: Send + Sync {
    fn kind(&self) -> ProviderKind;

    /// What the buyer's client does next for `checkout` (navigate to a page, open a URL).
    fn start<'a>(
        &'a self,
        db: &'a PgPool,
        checkout: &'a Checkout,
    ) -> BoxFuture<'a, Result<bui::Action, ProviderError>>;

    /// Refunds `ask.amount`; returns the provider's refund reference.
    fn refund<'a>(&'a self, ask: &'a RefundAsk<'a>)
    -> BoxFuture<'a, Result<String, ProviderError>>;
}

/// The provider `[payments] provider` names.
pub fn from_config(config: &Config) -> Arc<dyn PaymentProvider> {
    if let Some(why) = config.payments_problem() {
        return Arc::new(Off(why.to_owned()));
    }
    match config.payments.provider {
        ProviderKind::Dev => Arc::new(Dev),
        ProviderKind::Stripe => Arc::new(StripeProvider {
            stripe: Stripe::new(config),
            expires_secs: config.limits.stripe.session_expires_secs,
        }),
    }
}

/// No provider: the configuration of payments has a problem; every call fails with it.
pub struct Off(String);

impl PaymentProvider for Off {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Dev
    }

    fn start<'a>(
        &'a self,
        _: &'a PgPool,
        _: &'a Checkout,
    ) -> BoxFuture<'a, Result<bui::Action, ProviderError>> {
        Box::pin(async move { Err(ProviderError::Unavailable(self.0.clone())) })
    }

    fn refund<'a>(&'a self, _: &'a RefundAsk<'a>) -> BoxFuture<'a, Result<String, ProviderError>> {
        Box::pin(async move { Err(ProviderError::Unavailable(self.0.clone())) })
    }
}

/// The dev provider: the buyer goes to `/checkout/dev/{order}` and presses Pay or Fail.
pub struct Dev;

/// The dev page's route for an order.
pub fn dev_route(order: Uuid) -> String {
    format!("/checkout/dev/{order}")
}

impl PaymentProvider for Dev {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Dev
    }

    fn start<'a>(
        &'a self,
        _: &'a PgPool,
        checkout: &'a Checkout,
    ) -> BoxFuture<'a, Result<bui::Action, ProviderError>> {
        Box::pin(async move { Ok(bui::Action::navigate(dev_route(checkout.order_id))) })
    }

    fn refund<'a>(
        &'a self,
        ask: &'a RefundAsk<'a>,
    ) -> BoxFuture<'a, Result<String, ProviderError>> {
        Box::pin(async move { Ok(format!("dev_refund_{}", ask.idempotency_key)) })
    }
}

/// Stripe Checkout.
pub struct StripeProvider {
    stripe: Stripe,
    expires_secs: i64,
}

impl PaymentProvider for StripeProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Stripe
    }

    /// Creates the order's Checkout Session (once: a retry reuses an open one) and sends the buyer to its
    /// page at Stripe. The address goes only into answers to the buyer.
    fn start<'a>(
        &'a self,
        db: &'a PgPool,
        c: &'a Checkout,
    ) -> BoxFuture<'a, Result<bui::Action, ProviderError>> {
        Box::pin(async move {
            let open = sqlx::query_scalar!(
                r#"SELECT checkout_url AS "url!" FROM orders
                    WHERE id = $1 AND checkout_url IS NOT NULL AND checkout_expires_at > now()"#,
                c.order_id
            )
            .fetch_optional(db)
            .await?;
            let url = if let Some(url) = open {
                url
            } else {
                // The session's parameters must be the same on every attempt (Stripe's Idempotency-Key
                // is per order), so its expiry is fixed by the order's creation time.
                let created =
                    sqlx::query_scalar!("SELECT created_at FROM orders WHERE id = $1", c.order_id)
                        .fetch_one(db)
                        .await?;
                let expires_at = created.unix_timestamp() + self.expires_secs;
                // Stripe wants at least 30 minutes ahead.
                if expires_at < OffsetDateTime::now_utc().unix_timestamp() + 1_800 {
                    return Err(ProviderError::Refused(
                        "This checkout has run out of time. Please start again from the product."
                            .into(),
                    ));
                }
                let session = self
                    .stripe
                    .create_session(&SessionRequest {
                        order_id: c.order_id,
                        currency: c.currency.clone(),
                        amount: c.amount,
                        title: c.title.clone(),
                        email: c.email.clone(),
                        expires_at,
                    })
                    .await?;
                sqlx::query!(
                    "UPDATE orders SET provider_ref = $2, checkout_url = $3, checkout_expires_at = $4, updated_at = now()
                      WHERE id = $1 AND status = 'pending'",
                    c.order_id,
                    session.id,
                    session.url,
                    session.expires_at
                )
                .execute(db)
                .await?;
                session.url
            };
            Ok(bui::Action::open_url_trusted(url))
        })
    }

    fn refund<'a>(
        &'a self,
        ask: &'a RefundAsk<'a>,
    ) -> BoxFuture<'a, Result<String, ProviderError>> {
        Box::pin(async move {
            let pi = ask
                .payment_ref
                .ok_or_else(|| ProviderError::Refused("the order has no Stripe payment".into()))?;
            Ok(self
                .stripe
                .refund(pi, ask.amount, ask.idempotency_key)
                .await?)
        })
    }
}

/// An amount in a currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Money {
    pub currency: String,
    pub amount: i64,
}

/// What reached the account: currency, amount and fee (filled in when the provider reports it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settled {
    pub currency: String,
    pub amount: i64,
    pub fee: i64,
}

/// The payload of `store.payment.result`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaymentResult {
    pub order_id: Uuid,
    /// `paid`, `failed` or `expired`.
    pub outcome: String,
    pub provider: String,
    #[serde(default)]
    pub provider_ref: Option<String>,
    #[serde(default)]
    pub charged: Option<Money>,
    #[serde(default)]
    pub settled: Option<Settled>,
    /// The provider's own copy of the invoice (Stripe's hosted invoice).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hosted_invoice_url: Option<String>,
    /// The provider's invoice id (Stripe), for the settle step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invoice_ref: Option<String>,
}

/// Why the dev page refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DevError {
    #[error("no such order")]
    NotFound,
    #[error("the dev provider is switched off")]
    Disabled,
    #[error("this order is {0}")]
    NotPending(String),
}

/// The dev page's Pay (`paid = true`) or Fail: publishes `store.payment.result` for `user`'s pending dev
/// order. Only the first result counts (dedup per order).
pub async fn dev_result(
    pool: &PgPool,
    publisher: &bus::Publisher,
    config: &Config,
    user: Uuid,
    order_id: Uuid,
    paid: bool,
) -> Result<(), anyhow::Error> {
    let o = order(pool, order_id)
        .await?
        .filter(|o| o.user_id == user && o.provider.as_deref() == Some("dev"))
        .ok_or(DevError::NotFound)?;
    if config.production()
        || config.payments.provider != ProviderKind::Dev
        || !config.payments_available()
    {
        return Err(DevError::Disabled.into());
    }
    if o.status != "pending" {
        return Err(DevError::NotPending(o.status).into());
    }
    let result = PaymentResult {
        order_id,
        outcome: if paid { "paid" } else { "failed" }.to_owned(),
        provider: "dev".to_owned(),
        provider_ref: Some(format!("dev_{}", order_id.simple())),
        charged: paid.then(|| Money {
            currency: o.currency.clone(),
            amount: o.amount,
        }),
        settled: paid.then(|| Settled {
            currency: o.currency.clone(),
            amount: o.amount,
            fee: 0,
        }),
        hosted_invoice_url: None,
        invoice_ref: None,
    };
    let mut tx = pool.begin().await?;
    publisher
        .publish(
            &mut tx,
            bus::Message::new(topics::PAYMENT_RESULT, json!(result))
                .key(user.to_string())
                .dedup(format!("{}:dev:{order_id}", topics::PAYMENT_RESULT))
                .correlation(order_id),
        )
        .await?;
    tx.commit().await?;
    Ok(())
}
