//! Finexito: a personal task manager whose screens are BUI documents (finexito/docs/finexito.md).

pub mod admin;
pub mod app;
pub mod auth;
pub mod bodies;
pub mod cli;
pub mod config;
pub mod error;
pub mod todos;
pub mod ui;

use std::{future::IntoFuture, process::ExitCode, time::Duration};

use anyhow::Context;
use sqlx::postgres::PgPoolOptions;

use crate::{app::AppState, config::Config};

/// Embedded migrations (`migrations/`), run by `baldosa finexito migrate` and at start-up.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Finexito's migrations, then the bus's (schema `bus`).
pub async fn migrate(pool: &sqlx::PgPool) -> anyhow::Result<()> {
    MIGRATOR.run(pool).await?;
    bus::migrate(pool).await?;
    Ok(())
}

/// The app's schema in the one database (ADR-0034): its tables, its `_sqlx_migrations`.
pub const SCHEMA: &str = "finexito";

/// The database pool (`[database]`), on [`SCHEMA`].
pub async fn connect(config: &Config) -> anyhow::Result<sqlx::PgPool> {
    PgPoolOptions::new()
        .max_connections(config.database.max_connections)
        .acquire_timeout(Duration::from_secs(config.database.acquire_timeout_secs))
        .connect_with(kit::db::connect_options(&config.database.url, SCHEMA)?)
        .await
        .context("connecting to the database")
}

/// Finexito, run by the `baldosa` binary (kit/docs/app-template.md).
pub struct App {
    state: AppState,
}

impl kit::App for App {
    const NAME: &'static str = "finexito";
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

    /// The API on `server.bind`, and the CMS's events on `internal.bind` when the CMS link is on.
    async fn serve(&self, shutdown: kit::Shutdown) -> anyhow::Result<()> {
        let state = self.state.clone();
        let public = kit::bind(&state.config.server.bind).await?;
        tracing::info!(bind = %state.config.server.bind, "finexito listening");
        let public = axum::serve(public, app::router(state.clone()))
            .with_graceful_shutdown(shutdown.clone().wait());
        if bodies::enabled(&state.config) {
            let internal = kit::bind(&state.config.internal.bind).await?;
            tracing::info!(bind = %state.config.internal.bind, "finexito internal listener (CMS events)");
            let internal = axum::serve(internal, bodies::router(state))
                .with_graceful_shutdown(shutdown.wait());
            tokio::try_join!(public.into_future(), internal.into_future())?;
        } else {
            public.await?;
        }
        Ok(())
    }

    /// The bus: task descriptions to and from the CMS (`bodies`).
    async fn consume(&self, shutdown: kit::Shutdown) -> anyhow::Result<()> {
        let bus = bodies::build_bus(self.state.db.clone(), &self.state.config)
            .await
            .context("declaring the bus's subscriptions and schedules")?;
        bus.run(shutdown.receiver()).await;
        Ok(())
    }

    async fn command(config: Config, command: cli::Command) -> anyhow::Result<ExitCode> {
        cli::run(config, command).await
    }
}
