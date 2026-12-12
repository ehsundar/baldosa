//! The store and wallet service (docs/20-store.md, ADR-0025, ADR-0026): the catalogue, orders, payments,
//! invoices and grant events for every app, and the platform's coin wallet. Payments and fulfilment run
//! on the bus (ADR-0027) in the store's own database.

pub mod app;
pub mod audit;
pub mod auth;
pub mod catalogue;
pub mod config;
pub mod currency;
pub mod error;
pub mod internal;
pub mod jobs;
pub mod ratelimit;
pub mod seed;
pub mod shop;
pub mod signing;
pub mod subscribers;
pub mod ui;
pub mod wallet;

/// Embedded migrations (`migrations/`), run by `store migrate` and at start-up.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Applies the store's migrations, then the bus's (schema `bus`).
pub async fn migrate(pool: &sqlx::PgPool) -> anyhow::Result<()> {
    MIGRATOR.run(pool).await?;
    bus::migrate(pool).await?;
    Ok(())
}
