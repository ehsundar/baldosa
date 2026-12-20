//! The content service (CMS): pages, posts and fragments in spaces, served as BUI on its own path and
//! mounted or embedded by other apps (cms/docs/cms.md, ADR-0021). Admin screens and actions are BUI
//! too; every action needs a permission (ADR-0023).

pub mod admin;
pub mod app;
pub mod auth;
pub mod cli;
pub mod config;
pub mod content;
pub mod documents;
pub mod error;
pub mod identity;
pub mod internal;
pub mod jobs;
pub mod media_routes;
pub mod people;
pub mod seed;
pub mod templates;
pub mod ui;

use std::{future::IntoFuture, process::ExitCode, time::Duration};

use anyhow::Context;
use sqlx::postgres::PgPoolOptions;

use crate::{app::AppState, config::Config};

/// Embedded migrations (`migrations/`), run by `baldosa cms migrate` and at start-up.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Applies the CMS's migrations, then the bus's (schema `bus`).
pub async fn migrate(pool: &sqlx::PgPool) -> anyhow::Result<()> {
    MIGRATOR.run(pool).await?;
    bus::migrate(pool).await?;
    Ok(())
}

/// The app's schema in the one database (ADR-0034): its tables, its `_sqlx_migrations`.
pub const SCHEMA: &str = "cms";

/// The database pool (`[database]`), on [`SCHEMA`].
pub async fn connect(config: &Config) -> anyhow::Result<sqlx::PgPool> {
    PgPoolOptions::new()
        .max_connections(config.database.max_connections)
        .acquire_timeout(Duration::from_secs(config.database.acquire_timeout_secs))
        .connect_with(kit::db::connect_options(&config.database.url, SCHEMA)?)
        .await
        .context("connecting to the database")
}

/// The CMS, run by the `baldosa` binary (kit/docs/app-template.md).
pub struct App {
    state: AppState,
}

impl kit::App for App {
    const NAME: &'static str = "cms";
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
        for app in config.disconnected_apps() {
            tracing::warn!(%app, "app not connected (no secret, or a development one in production): no events, no internal calls");
        }
        if !config.identity_on() {
            tracing::warn!(
                "no identity secret (or a development one in production): sharing restricted pages is off"
            );
        }
        let state = AppState::new(config, db).context("templates")?;
        Ok(Self { state })
    }

    /// The API on `server.bind`, and the apps' calls on `internal.bind` (when set).
    async fn serve(&self, shutdown: kit::Shutdown) -> anyhow::Result<()> {
        let state = self.state.clone();
        let bind = &state.config.server.bind;
        let internal_bind = &state.config.internal.bind;
        let public = axum::serve(kit::bind(bind).await?, app::router(state.clone()))
            .with_graceful_shutdown(shutdown.clone().wait());
        tracing::info!(%bind, %internal_bind, "cms listening");
        if internal_bind.is_empty() {
            public.await?;
        } else {
            let internal = axum::serve(
                kit::bind(internal_bind).await?,
                internal::router(state.clone()),
            )
            .with_graceful_shutdown(shutdown.wait());
            tokio::try_join!(public.into_future(), internal.into_future())?;
        }
        Ok(())
    }

    /// The bus: events to apps, copy checks, media upkeep (`jobs`).
    async fn consume(&self, shutdown: kit::Shutdown) -> anyhow::Result<()> {
        let s = &self.state;
        let bus = jobs::build(
            s.db.clone(),
            s.config.clone(),
            s.templates.clone(),
            s.buckets.clone(),
        )
        .await
        .context("building the bus")?;
        bus.run(shutdown.receiver()).await;
        Ok(())
    }

    async fn command(config: Config, command: cli::Command) -> anyhow::Result<ExitCode> {
        cli::run(config, command).await
    }
}
