//! The platform identity service (docs/16-identity.md): single sign-on for every app on the platform
//! origin, the gateway's credential check, native-app tokens and the user directory.

pub mod admin;
pub mod app;
pub mod config;
pub mod gateway;
pub mod google;
pub mod internal;
pub mod oauth;
pub mod repo;
pub mod signing;
pub mod tokens;
pub mod web;

/// Migrations compiled into the binary.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

#[cfg(test)]
mod flow_tests;
