//! The content service (CMS): pages, posts and fragments in spaces, served as BUI on its own path and
//! mounted or embedded by other apps (docs/18-cms.md, ADR-0021). Admin screens and actions are BUI
//! too; every action needs a permission (ADR-0023).

pub mod admin;
pub mod app;
pub mod auth;
pub mod config;
pub mod content;
pub mod documents;
pub mod internal;
pub mod jobs;
pub mod media_routes;
pub mod error;
pub mod seed;
pub mod templates;
pub mod ui;

/// Embedded migrations (`migrations/`), run by `cms migrate` and at start-up.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Applies the CMS's migrations, then the bus's (schema `bus`).
pub async fn migrate(pool: &sqlx::PgPool) -> anyhow::Result<()> {
    MIGRATOR.run(pool).await?;
    bus::migrate(pool).await?;
    Ok(())
}
