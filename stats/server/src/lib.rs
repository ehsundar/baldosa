//! Stats (stats/docs/stats.md, ADR-0064): what happened in the apps, counted. The web apps send events
//! ([`ingest`]), each goes on the bus under the topic of its type, stats' own subscriptions count them and
//! what other apps say on the bus ([`jobs`]), and BUI screens show the numbers ([`ui`]).

pub mod admin;
pub mod app;
pub mod auth;
pub mod cli;
pub mod config;
pub mod error;
pub mod events;
pub mod ingest;
pub mod jobs;
pub mod numbers;
pub mod tile;
pub mod ui;

use std::{process::ExitCode, time::Duration};

use anyhow::Context;
use sqlx::postgres::PgPoolOptions;

use crate::{app::AppState, config::Config};

/// Embedded migrations (`migrations/`), run by `baldosa stats migrate` and at start-up.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Stats' migrations, then the bus's (schema `bus`).
pub async fn migrate(pool: &sqlx::PgPool) -> anyhow::Result<()> {
    MIGRATOR.run(pool).await?;
    bus::migrate(pool).await?;
    Ok(())
}

/// The app's schema in the one database (ADR-0034): its tables, its `_sqlx_migrations`.
pub const SCHEMA: &str = "stats";

/// The database pool (`[database]`), on [`SCHEMA`].
pub async fn connect(config: &Config) -> anyhow::Result<sqlx::PgPool> {
    PgPoolOptions::new()
        .max_connections(config.database.max_connections)
        .acquire_timeout(Duration::from_secs(config.database.acquire_timeout_secs))
        .connect_with(kit::db::connect_options(&config.database.url, SCHEMA)?)
        .await
        .context("connecting to the database")
}

/// Stats, run by the `baldosa` binary (kit/docs/app-template.md).
pub struct App {
    state: AppState,
}

impl kit::App for App {
    const NAME: &'static str = "stats";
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
            state: AppState::new(config, db),
        })
    }

    /// The API on `server.bind`: events in, screens out.
    async fn serve(&self, shutdown: kit::Shutdown) -> anyhow::Result<()> {
        let state = self.state.clone();
        let public = kit::bind(&state.config.server.bind).await?;
        tracing::info!(bind = %state.config.server.bind, "stats listening");
        axum::serve(public, app::router(state))
            .with_graceful_shutdown(shutdown.wait())
            .await?;
        Ok(())
    }

    /// The bus: counting.
    async fn consume(&self, shutdown: kit::Shutdown) -> anyhow::Result<()> {
        let bus = jobs::build(self.state.db.clone(), &self.state.config)
            .await
            .context("declaring the bus's subscriptions")?;
        bus.run(shutdown.receiver()).await;
        Ok(())
    }

    async fn command(config: Config, command: cli::Command) -> anyhow::Result<ExitCode> {
        cli::run(config, command).await
    }
}
