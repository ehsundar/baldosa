//! Handlers: plain async functions `async fn(&mut Ctx, &Delivered) -> HandlerResult`.

use std::{
    any::{Any, TypeId},
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::Arc,
};

use serde::de::DeserializeOwned;
use serde_json::Value;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{Error, Message, Published, Publisher};

/// A delivery as a handler sees it: the message and which run this is.
#[derive(Debug, Clone, PartialEq)]
pub struct Delivered {
    pub delivery_id: i64,
    pub subscription: String,
    /// 1 for the first run.
    pub attempt: i32,
    pub message_id: Uuid,
    pub topic: String,
    pub key: Option<String>,
    pub payload: Value,
    pub headers: Value,
    pub correlation_id: Uuid,
    pub causation_id: Option<Uuid>,
    pub published_at: OffsetDateTime,
}

impl Delivered {
    /// The payload as `T`; a payload that does not fit is [`HandlerError::Fatal`] (retrying will not help).
    pub fn payload_as<T: DeserializeOwned>(&self) -> Result<T, HandlerError> {
        serde_json::from_value(self.payload.clone())
            .map_err(|e| HandlerError::Fatal(format!("payload of {}: {e}", self.topic)))
    }
}

/// What a handler did.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Done; the value (if any) is kept on the delivery and shown in the admin screens.
    Done(Option<Value>),
    /// Not for this handler (e.g. a grant of another app).
    Skip(String),
}

impl Outcome {
    pub fn done() -> Self {
        Self::Done(None)
    }

    pub fn done_with(v: impl Into<Value>) -> Self {
        Self::Done(Some(v.into()))
    }
}

/// Why a handler did not finish.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HandlerError {
    /// Try again after the back-off (until the attempts run out).
    #[error("{0}")]
    Retry(String),
    /// Dead at once: no more attempts.
    #[error("{0}")]
    Fatal(String),
}

impl HandlerError {
    pub fn retry(e: impl std::fmt::Display) -> Self {
        Self::Retry(e.to_string())
    }

    pub fn fatal(e: impl std::fmt::Display) -> Self {
        Self::Fatal(e.to_string())
    }
}

impl From<sqlx::Error> for HandlerError {
    fn from(e: sqlx::Error) -> Self {
        Self::Retry(e.to_string())
    }
}

impl From<Error> for HandlerError {
    fn from(e: Error) -> Self {
        match e {
            Error::Database(_) | Error::Migrate(_) => Self::Retry(e.to_string()),
            _ => Self::Fatal(e.to_string()),
        }
    }
}

pub type HandlerResult = Result<Outcome, HandlerError>;

pub(crate) type State = Arc<HashMap<TypeId, Arc<dyn Any + Send + Sync>>>;

/// What a handler works with: an open transaction (committed together with the delivery's `done`),
/// a publisher whose messages join that transaction, and the app's state.
pub struct Ctx {
    pub(crate) tx: Transaction<'static, Postgres>,
    pub(crate) pool: PgPool,
    pub(crate) publisher: Publisher,
    pub(crate) state: State,
    pub(crate) message_id: Uuid,
    pub(crate) correlation_id: Uuid,
}

impl Ctx {
    /// The handler's transaction. What is written here commits if and only if the delivery is marked
    /// done; on any error it is rolled back.
    pub fn tx(&mut self) -> &mut PgConnection {
        &mut self.tx
    }

    /// The pool, for work that manages its own transactions (and is idempotent: it is not rolled back
    /// with the delivery).
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Publishes within the handler's transaction, caused by (and correlated with) the message being
    /// handled.
    pub async fn publish(&mut self, mut msg: Message) -> Result<Published, Error> {
        msg.causation_id.get_or_insert(self.message_id);
        msg.correlation_id.get_or_insert(self.correlation_id);
        self.publisher.publish(&mut self.tx, msg).await
    }

    /// State the app registered with [`crate::Builder::state`].
    pub fn state<T: Send + Sync + 'static>(&self) -> Option<&T> {
        self.state
            .get(&TypeId::of::<T>())
            .and_then(|s| s.downcast_ref::<T>())
    }
}

/// Implemented by every `async fn(&mut Ctx, &Delivered) -> HandlerResult` (you never implement it).
pub trait HandlerFn<'a>: Send + Sync + 'static {
    type Fut: Future<Output = HandlerResult> + Send + 'a;
    fn invoke(&self, ctx: &'a mut Ctx, msg: &'a Delivered) -> Self::Fut;
}

impl<'a, F, Fut> HandlerFn<'a> for F
where
    F: Fn(&'a mut Ctx, &'a Delivered) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = HandlerResult> + Send + 'a,
{
    type Fut = Fut;
    fn invoke(&self, ctx: &'a mut Ctx, msg: &'a Delivered) -> Fut {
        self(ctx, msg)
    }
}

type BoxFuture<'a> = Pin<Box<dyn Future<Output = HandlerResult> + Send + 'a>>;

/// A handler as the bus stores it.
pub trait Handler: Send + Sync + 'static {
    fn call<'a>(&'a self, ctx: &'a mut Ctx, msg: &'a Delivered) -> BoxFuture<'a>;
}

impl<H> Handler for H
where
    H: for<'a> HandlerFn<'a>,
{
    fn call<'a>(&'a self, ctx: &'a mut Ctx, msg: &'a Delivered) -> BoxFuture<'a> {
        Box::pin(self.invoke(ctx, msg))
    }
}
