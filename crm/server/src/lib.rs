//! The content service (CRM): pages, posts and fragments in spaces, served as BUI on its own path and
//! mounted or embedded by other apps (docs/18-crm.md, ADR-0021). Admin screens and actions are BUI
//! too; every action needs a permission (ADR-0023).

pub mod admin;
pub mod app;
pub mod auth;
pub mod config;
pub mod content;
pub mod error;
pub mod seed;
pub mod ui;

/// Embedded migrations (`migrations/`), run by `crm migrate` and at start-up.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");
