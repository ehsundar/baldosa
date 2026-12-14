//! The platform identity service (docs/16-identity.md): single sign-on for every app on the platform
//! origin, the gateway's credential check, native-app tokens and the user directory.

pub mod admin;
pub mod app;
pub mod config;
pub mod events;
pub mod gateway;
pub mod google;
pub mod internal;
pub mod jobs;
pub mod oauth;
pub mod people;
pub mod repo;
pub mod signing;
pub mod tokens;
pub mod web;

/// Migrations compiled into the binary.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Applies identity's migrations, then the bus's (schema `bus`, ADR-0027).
pub async fn migrate(pool: &sqlx::PgPool) -> anyhow::Result<()> {
    MIGRATOR.run(pool).await?;
    bus::migrate(pool).await?;
    Ok(())
}

#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod people_tests;
