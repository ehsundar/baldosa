//! The messaging service (messaging/docs/messaging.md, ADR-0030): templated messages to identity user ids,
//! kept in the person's inbox and sent over external channels through connectors. Every step runs on
//! messaging's bus (ADR-0027) in its own database; admin screens and the inbox are BUI.

pub mod admin;
pub mod app;
pub mod auth;
pub mod campaigns;
pub mod cli;
pub mod cms;
pub mod config;
pub mod connectors;
pub mod copy;
pub mod error;
pub mod hooks;
pub mod identity;
pub mod inbox;
pub mod internal;
pub mod jobs;
pub mod people;
pub mod plan;
pub mod render;
pub mod requests;
pub mod suppressions;
pub mod templates;
pub mod ui;
pub mod unsubscribe;

use std::{future::IntoFuture, process::ExitCode, sync::Arc, time::Duration};

use anyhow::Context;
use sqlx::postgres::PgPoolOptions;

use crate::{app::AppState, config::Config};

/// Embedded migrations (`migrations/`), run by `baldosa messaging migrate` and at start-up.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Applies messaging's migrations, then the bus's (schema `bus`).
pub async fn migrate(pool: &sqlx::PgPool) -> anyhow::Result<()> {
    MIGRATOR.run(pool).await?;
    bus::migrate(pool).await?;
    Ok(())
}

/// The app's schema in the one database (ADR-0034): its tables, its `_sqlx_migrations`.
pub const SCHEMA: &str = "messaging";

/// The database pool (`[database]`), on [`SCHEMA`].
pub async fn connect(config: &Config) -> anyhow::Result<sqlx::PgPool> {
    PgPoolOptions::new()
        .max_connections(config.database.max_connections)
        .acquire_timeout(Duration::from_secs(config.database.acquire_timeout_secs))
        .connect_with(kit::db::connect_options(&config.database.url, SCHEMA)?)
        .await
        .context("connecting to the database")
}

/// Messaging, run by the `baldosa` binary (kit/docs/app-template.md).
pub struct App {
    state: AppState,
}

impl kit::App for App {
    const NAME: &'static str = "messaging";
    const DEFAULTS: &'static str = config::DEFAULT_TOML;
    type Config = Config;
    type Command = cli::Command;

    fn config(figment: kit::Figment) -> anyhow::Result<Config> {
        Ok(Config::from_figment(figment)?)
    }

    async fn start(config: Config) -> anyhow::Result<Self> {
        config.log_problems();
        let db = connect(&config).await?;
        if config.database.migrate_on_start {
            migrate(&db).await.context("migrations")?;
        }
        let state = AppState::new(config, db).context("message templates")?;
        Ok(Self { state })
    }

    /// The public API on `server.bind` and the internal one (apps' requests, identity's and the CMS's
    /// events) on `server.internal_bind`.
    async fn serve(&self, shutdown: kit::Shutdown) -> anyhow::Result<()> {
        let state = self.state.clone();
        let (bind, internal_bind) = (
            &state.config.server.bind,
            &state.config.server.internal_bind,
        );
        let public = axum::serve(kit::bind(bind).await?, app::router(state.clone()))
            .with_graceful_shutdown(shutdown.clone().wait());
        let internal = axum::serve(
            kit::bind(internal_bind).await?,
            app::internal_router(state.clone()),
        )
        .with_graceful_shutdown(shutdown.wait());
        tracing::info!(%bind, %internal_bind, "messaging listening");
        tokio::try_join!(public.into_future(), internal.into_future())?;
        Ok(())
    }

    /// The bus: requests, plans, dispatches, people and copy (`jobs`).
    async fn consume(&self, shutdown: kit::Shutdown) -> anyhow::Result<()> {
        let s = &self.state;
        let services = jobs::Services::new(Arc::clone(&s.config), Arc::clone(&s.templates))
            .context("identity's client")?;
        let bus = jobs::build(s.db.clone(), services)
            .await
            .context("declaring the bus's subscriptions and schedules")?;
        bus.run(shutdown.receiver()).await;
        Ok(())
    }

    async fn command(config: Config, command: cli::Command) -> anyhow::Result<ExitCode> {
        cli::run(config, command).await
    }
}
