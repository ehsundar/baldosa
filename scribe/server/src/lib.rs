//! Scribe (scribe/docs/scribe.md, ADR-0073): a paired device sends what it hears ([`listening`]), a thread turns it
//! into words ([`recogniser`]), and those are kept by session ([`sessions`]) and shown ([`screens`]). The sound is only in
//! the memory of this process, unless the person chose to keep it for this session ([`recordings`], ADR-0074). Neither is
//! ever on the bus or in the log.

pub mod actions;
pub mod app;
pub mod auth;
pub mod cli;
pub mod config;
pub mod error;
pub mod events;
pub mod jobs;
pub mod listening;
pub mod models;
pub mod recogniser;
pub mod recordings;
pub mod repo;
pub mod screens;
pub mod sessions;
pub mod sound;
pub mod ui;

use std::{process::ExitCode, time::Duration};

use anyhow::Context;
use sqlx::postgres::PgPoolOptions;

use crate::{app::AppState, config::Config};

/// Embedded migrations (`migrations/`), run by `baldosa scribe migrate` and at start-up.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Scribe's migrations, then the bus's (schema `bus`).
pub async fn migrate(pool: &sqlx::PgPool) -> anyhow::Result<()> {
    MIGRATOR.run(pool).await?;
    bus::migrate(pool).await?;
    Ok(())
}

/// The app's schema in the one database (ADR-0034): its tables, its `_sqlx_migrations`.
pub const SCHEMA: &str = "scribe";

/// The database pool (`[database]`), on [`SCHEMA`].
pub async fn connect(config: &Config) -> anyhow::Result<sqlx::PgPool> {
    PgPoolOptions::new()
        .max_connections(config.database.max_connections)
        .acquire_timeout(Duration::from_secs(config.database.acquire_timeout_secs))
        .connect_with(kit::db::connect_options(&config.database.url, SCHEMA)?)
        .await
        .context("connecting to the database")
}

/// Scribe, run by the `baldosa` binary (kit/docs/app-template.md).
pub struct App {
    state: AppState,
}

impl kit::App for App {
    const NAME: &'static str = "scribe";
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

    /// The API on `server.bind`: sound in, screens out.
    async fn serve(&self, shutdown: kit::Shutdown) -> anyhow::Result<()> {
        let state = self.state.clone();
        let public = kit::bind(&state.config.server.bind).await?;
        tracing::info!(bind = %state.config.server.bind, "scribe listening");
        axum::serve(public, app::router(state))
            .with_graceful_shutdown(shutdown.wait())
            .await?;
        Ok(())
    }

    /// The bus: sessions that nobody stopped, recordings on their way to the bucket, forgetting people.
    async fn consume(&self, shutdown: kit::Shutdown) -> anyhow::Result<()> {
        let bus = jobs::build(&self.state)
            .await
            .context("declaring the bus's subscriptions")?;
        bus.run(shutdown.receiver()).await;
        Ok(())
    }

    async fn command(config: Config, command: cli::Command) -> anyhow::Result<ExitCode> {
        cli::run(config, command).await
    }
}
