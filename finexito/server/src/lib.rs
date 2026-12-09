//! Finexito: a personal task manager whose screens are BUI documents (docs/17-finexito.md).

pub mod admin;
pub mod app;
pub mod auth;
pub mod config;
pub mod error;
pub mod todos;
pub mod ui;

/// Embedded migrations (`migrations/`), run by `finexito migrate` and at start-up.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");
