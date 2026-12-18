//! The `bus` app (ADR-0034, bus/docs/bus.md §4): the one Bus section of the admin site, for every app's
//! part of the one bus, and the bus's upkeep (expired leases, pruning), run once here rather than in
//! every app. It owns no tables of its own: it connects as the bus's role, which owns schema `bus`,
//! and reads and repairs the bus through the bus crate.
//!
//! - `serve`: the section's API on `server.bind` (`/bus/api` through the gateway), [`web`].
//! - `consume`: [`bus::Upkeep`] until shutdown.

pub mod auth;
pub mod cli;
pub mod config;
pub mod error;
pub mod web;

use std::{process::ExitCode, sync::Arc, time::Duration};

use anyhow::Context;
use sqlx::postgres::PgPoolOptions;

use crate::{config::Config, web::AppState};

/// The schema the app works in: the bus's (ADR-0034); its role owns it.
pub const SCHEMA: &str = "bus";

/// The database pool (`[database]`), on [`SCHEMA`].
pub async fn connect(config: &Config) -> anyhow::Result<sqlx::PgPool> {
    PgPoolOptions::new()
        .max_connections(config.database.max_connections)
        .acquire_timeout(Duration::from_secs(config.database.acquire_timeout_secs))
        .connect_with(kit::db::connect_options(&config.database.url, SCHEMA)?)
        .await
        .context("connecting to the database")
}

/// The `bus` app, run by the `baldosa` binary (kit/docs/app-template.md).
pub struct App {
    state: AppState,
}

impl kit::App for App {
    const NAME: &'static str = "bus";
    const DEFAULTS: &'static str = config::DEFAULT_TOML;
    type Config = Config;
    type Command = cli::Command;

    fn config(figment: kit::Figment) -> anyhow::Result<Config> {
        Ok(Config::from_figment(figment)?)
    }

    async fn start(config: Config) -> anyhow::Result<Self> {
        let db = connect(&config).await?;
        if config.database.migrate_on_start {
            bus::migrate(&db).await.context("the bus's migrations")?;
        }
        Ok(Self {
            state: AppState {
                config: Arc::new(config),
                db,
            },
        })
    }

    /// The Bus section's API on `server.bind`.
    async fn serve(&self, shutdown: kit::Shutdown) -> anyhow::Result<()> {
        let bind = &self.state.config.server.bind;
        let listener = kit::bind(bind).await?;
        tracing::info!(%bind, "bus listening");
        axum::serve(listener, web::router(self.state.clone()))
            .with_graceful_shutdown(shutdown.wait())
            .await?;
        Ok(())
    }

    /// The bus's upkeep, for every app.
    async fn consume(&self, shutdown: kit::Shutdown) -> anyhow::Result<()> {
        let upkeep = bus::Upkeep::new(self.state.db.clone(), self.state.config.upkeep.clone())?;
        upkeep.run(shutdown.receiver()).await;
        Ok(())
    }

    async fn command(config: Config, command: cli::Command) -> anyhow::Result<ExitCode> {
        cli::run(config, command).await
    }
}
