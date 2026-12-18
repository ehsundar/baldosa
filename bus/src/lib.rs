//! `bus`: pub/sub, retries, dead letters and one-second schedules in the platform's one PostgreSQL
//! database, schema `bus` (ADR-0027, ADR-0034, `bus/docs/bus.md`).
//!
//! - [`Publisher::publish`] writes a message in the caller's transaction and fans it out to one delivery
//!   per matching subscription, so the message exists if and only if the change committed.
//! - [`Bus::builder`] declares subscriptions (a handler per topic pattern) and schedules in code;
//!   [`Bus::run`] runs the workers, the `LISTEN` wake-ups and the one-second beat until shutdown.
//! - A handler gets a [`Ctx`] holding an open transaction; the worker marks the delivery done in that
//!   same transaction, so a local handler's effect is exactly once.
//! - [`Upkeep`] releases expired leases and prunes old rows, once for the whole bus (the `bus` app).
//! - [`inspect`] and [`ops`] read and repair what happened (also from `psql`: schema `bus`); with the
//!   `admin` feature, [`admin`] offers the BUI screens and actions the `bus` app serves.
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
mod upkeep;

#[cfg(feature = "admin")]
pub mod admin;

pub use config::{Config, Limits, UpkeepConfig};
pub use handler::{Ctx, Delivered, Handler, HandlerError, HandlerFn, HandlerResult, Outcome};
pub use message::Message;
pub use names::{is_pattern, is_topic, matches as topic_matches};
pub use publish::{Published, Publisher};
pub use retry::Retry;
pub use runtime::{Builder, Bus};
pub use schedules::{Every, Once, When};
pub use upkeep::Upkeep;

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
    /// A topic published (or scheduled) by an app that does not own it: topics are `<app>.<event>`.
    #[error("{app} may not publish {topic:?}: an app publishes only its own topics, `{app}.…`")]
    NotOwner { app: String, topic: String },
    /// A subscription or schedule declared twice.
    #[error("{0:?} is declared twice")]
    Duplicate(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Migrate(#[from] sqlx::migrate::MigrateError),
}

/// Applies the bus's migrations in schema `bus`, recording them in `bus.schema_version` (apart from each
/// app's own `_sqlx_migrations`). Every app calls it at start-up, before [`Bus::builder`]; the first to
/// see a new version applies it, the others find nothing to do.
///
/// In the one database (ADR-0034) schema `bus` belongs to the role `bus` (`bus_dev`…), of which every
/// app's role is a member: the migrations run as that role, so what they create belongs to it too. In a
/// database without the schema (a test's), the caller creates and owns it.
pub async fn migrate(pool: &sqlx::PgPool) -> Result<(), Error> {
    let mut migrator = sqlx::migrate!("./migrations");
    migrator.create_schema("bus");
    migrator.dangerous_set_table_name("bus.schema_version");
    let mut conn = pool.acquire().await?;
    let owner = sqlx::query_scalar!(
        r#"
        SELECT pg_get_userbyid(nspowner)::text AS "owner!" FROM pg_namespace
        WHERE nspname = 'bus' AND nspowner <> (SELECT oid FROM pg_roles WHERE rolname = current_user)
        "#
    )
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(owner) = &owner {
        sqlx::query_scalar!(r#"SELECT set_config('role', $1, false) AS "role!""#, owner)
            .fetch_one(&mut *conn)
            .await?;
    }
    let ran = migrator.run_direct(None, &mut *conn, false).await;
    if owner.is_some() {
        // Never hand a connection back to the pool as another role.
        let reset = sqlx::query!("RESET ROLE").execute(&mut *conn).await;
        if reset.is_err() {
            conn.detach();
        }
    }
    ran?;
    Ok(())
}
