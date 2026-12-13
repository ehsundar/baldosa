//! Finexito: a personal task manager whose screens are BUI documents (docs/17-finexito.md).

pub mod admin;
pub mod app;
pub mod auth;
pub mod bodies;
pub mod config;
pub mod error;
pub mod todos;
pub mod ui;

/// Embedded migrations (`migrations/`), run by `finexito migrate` and at start-up.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Finexito's migrations, then the bus's (schema `bus`).
pub async fn migrate(pool: &sqlx::PgPool) -> anyhow::Result<()> {
    MIGRATOR.run(pool).await?;
    bus::migrate(pool).await?;
    Ok(())
}
