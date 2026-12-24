//! mosaic's server: the devices, who each is paired with, and their sessions (mosaic/docs/pairing.md); the
//! app store and what is installed where (mosaic/docs/apps.md); the versions of the device's system
//! (mosaic/docs/firmware.md); the notifications devices ask for (mosaic/docs/notifications.md).
//! That system itself is in mosaic/device.

pub mod activity;
pub mod admin;
pub mod app;
pub mod apps;
pub mod builtin;
pub mod cli;
pub mod config;
pub mod device_api;
pub mod devices;
pub mod error;
pub mod events;
pub mod firmware;
pub mod identity;
pub mod jobs;
pub mod module;
pub mod notifications;
pub mod package;
pub mod store_ui;
pub mod template;
pub mod ui;

use std::{process::ExitCode, time::Duration};

use anyhow::Context;
use sqlx::postgres::PgPoolOptions;

use crate::{
    app::AppState,
    config::{Config, Environment},
};

/// Embedded migrations (`migrations/`), run by `baldosa mosaic migrate` and at start-up.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Applies mosaic's migrations, then the bus's.
pub async fn migrate(pool: &sqlx::PgPool) -> anyhow::Result<()> {
    MIGRATOR.run(pool).await?;
    bus::migrate(pool).await?;
    Ok(())
}

/// The app's schema in the one database (ADR-0034): its tables, its `_sqlx_migrations`.
pub const SCHEMA: &str = "mosaic";

/// The database pool (`[database]`), on [`SCHEMA`].
pub async fn connect(config: &Config) -> anyhow::Result<sqlx::PgPool> {
    PgPoolOptions::new()
        .max_connections(config.database.max_connections)
        .acquire_timeout(Duration::from_secs(config.database.acquire_timeout_secs))
        .connect_with(kit::db::connect_options(&config.database.url, SCHEMA)?)
        .await
        .context("connecting to the database")
}

/// mosaic, run by the `baldosa` binary (kit/docs/app-template.md).
pub struct App {
    state: AppState,
}

impl kit::App for App {
    const NAME: &'static str = "mosaic";
    const DEFAULTS: &'static str = config::DEFAULT_TOML;
    type Config = Config;
    type Command = cli::Command;

    fn config(figment: kit::Figment) -> anyhow::Result<Config> {
        Ok(Config::from_figment(figment)?)
    }

    async fn start(config: Config) -> anyhow::Result<Self> {
        let db = connect(&config).await?;
        if config.database.migrate_on_start {
            migrate(&db).await.context("migrations")?;
        }
        Ok(Self {
            state: AppState::new(config, db)?,
        })
    }

    /// The API on `server.bind`.
    async fn serve(&self, shutdown: kit::Shutdown) -> anyhow::Result<()> {
        let state = self.state.clone();
        let public = kit::bind(&state.config.server.bind).await?;
        tracing::info!(bind = %state.config.server.bind, "mosaic listening");
        axum::serve(public, app::router(state))
            .with_graceful_shutdown(shutdown.wait())
            .await?;
        Ok(())
    }

    /// mosaic's part of the bus (`jobs`), which writes packages into the bucket.
    async fn consume(&self, shutdown: kit::Shutdown) -> anyhow::Result<()> {
        let bus = jobs::build(&self.state).await.context("building the bus")?;
        // After the subscriptions exist, or the message would reach nobody
        if self.state.config.environment == Environment::Development
            && let Err(e) = apps::publish_builtin(&self.state).await
        {
            tracing::error!(error = %e, "our own apps were not published");
        }
        bus.run(shutdown.receiver()).await;
        Ok(())
    }

    async fn command(config: Config, command: cli::Command) -> anyhow::Result<ExitCode> {
        cli::run(config, command).await
    }
}
