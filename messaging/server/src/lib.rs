//! The messaging service (docs/23-messaging.md, ADR-0030): templated messages to identity user ids,
//! kept in the person's inbox and sent over external channels through connectors. Every step runs on
//! messaging's bus (ADR-0027) in its own database; admin screens and the inbox are BUI.

pub mod admin;
pub mod app;
pub mod auth;
pub mod cms;
pub mod config;
pub mod connectors;
pub mod copy;
pub mod error;
pub mod hooks;
pub mod identity;
pub mod inbox;
pub mod internal;
pub mod jobs;
pub mod people;
pub mod plan;
pub mod render;
pub mod requests;
pub mod suppressions;
pub mod templates;
pub mod ui;
pub mod unsubscribe;

/// Embedded migrations (`migrations/`), run by `messaging migrate` and at start-up.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Applies messaging's migrations, then the bus's (schema `bus`).
pub async fn migrate(pool: &sqlx::PgPool) -> anyhow::Result<()> {
    MIGRATOR.run(pool).await?;
    bus::migrate(pool).await?;
    Ok(())
}
