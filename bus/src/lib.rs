//! `bus`: pub/sub, retries, dead letters and one-second schedules inside an app's own PostgreSQL
//! (ADR-0027, `bus/docs/bus.md`).
//!
//! - [`Publisher::publish`] writes a message in the caller's transaction and fans it out to one delivery
//!   per matching subscription, so the message exists if and only if the change committed.
//! - [`Bus::builder`] declares subscriptions (a handler per topic pattern) and schedules in code;
//!   [`Bus::run`] runs the workers, the `LISTEN` wake-ups and the one-second beat until shutdown.
//! - A handler gets a [`Ctx`] holding an open transaction; the worker marks the delivery done in that
//!   same transaction, so a local handler's effect is exactly once.
//! - [`inspect`] and [`ops`] read and repair what happened (also from `psql`: schema `bus`); with the
//!   `admin` feature, [`admin`] offers ready-made BUI screens and actions.
//!
//! It knows nothing about what flows through it: topics are strings, payloads JSON.

mod config;
mod handler;
pub mod inspect;
mod message;
mod names;
pub mod ops;
mod publish;
mod retry;
mod runtime;
pub mod schedules;

#[cfg(feature = "admin")]
pub mod admin;

pub use config::{Config, Limits};
pub use handler::{Ctx, Delivered, Handler, HandlerError, HandlerFn, HandlerResult, Outcome};
pub use message::Message;
pub use names::{is_pattern, is_topic, matches as topic_matches};
pub use publish::{Published, Publisher};
pub use retry::Retry;
pub use runtime::{Builder, Bus};
pub use schedules::{Every, Once, When};

/// What the bus's own calls can fail with.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A topic, pattern, subscription or schedule name that does not follow the grammar.
    #[error("invalid name {0:?}")]
    InvalidName(String),
    /// A message over a `[limits.bus]` cap.
    #[error("{what} is {size} bytes; the limit is {max}")]
    TooLarge {
        what: &'static str,
        size: usize,
        max: usize,
    },
    /// A configuration that cannot work.
    #[error("bus configuration: {0}")]
    Config(String),
    /// A subscription or schedule declared twice.
    #[error("{0:?} is declared twice")]
    Duplicate(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Migrate(#[from] sqlx::migrate::MigrateError),
}

/// Applies the bus's migrations in schema `bus`, recording them in `bus.schema_version` (apart from the
/// app's own `_sqlx_migrations`). Call it at start-up, before [`Bus::builder`].
pub async fn migrate(pool: &sqlx::PgPool) -> Result<(), Error> {
    let mut migrator = sqlx::migrate!("./migrations");
    migrator.create_schema("bus");
    migrator.dangerous_set_table_name("bus.schema_version");
    migrator.run(pool).await?;
    Ok(())
}
