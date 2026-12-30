//! The store and wallet service (store/docs/store.md, ADR-0025, ADR-0026): the catalogue, orders, payments,
//! invoices and grant events for every app, and the platform's coin wallet. Payments and fulfilment run
//! on the bus (ADR-0027) in the store's own database.

pub mod app;
pub mod audit;
pub mod auth;
pub mod catalogue;
pub mod cli;
pub mod config;
pub mod currency;
pub mod error;
pub mod internal;
pub mod jobs;
pub mod people;
pub use bui_server::ratelimit;
pub mod seed;
pub mod shop;
pub mod signing;
pub mod subscribers;
pub mod ui;
pub mod wallet;

use std::{future::IntoFuture, process::ExitCode, sync::Arc, time::Duration};

use anyhow::Context;
use sqlx::postgres::PgPoolOptions;

use crate::{app::AppState, config::Config};

/// Embedded migrations (`migrations/`), run by `baldosa store migrate` and at start-up.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Applies the store's migrations, then the bus's (schema `bus`).
pub async fn migrate(pool: &sqlx::PgPool) -> anyhow::Result<()> {
    MIGRATOR.run(pool).await?;
    bus::migrate(pool).await?;
    Ok(())
}

/// The app's schema in the one database (ADR-0034): its tables, its `_sqlx_migrations`.
pub const SCHEMA: &str = "store";

/// The database pool (`[database]`), on [`SCHEMA`].
pub async fn connect(config: &Config) -> anyhow::Result<sqlx::PgPool> {
    PgPoolOptions::new()
        .max_connections(config.database.max_connections)
        .acquire_timeout(Duration::from_secs(config.database.acquire_timeout_secs))
        .connect_with(kit::db::connect_options(&config.database.url, SCHEMA)?)
        .await
        .context("connecting to the database")
}

/// The store, run by the `baldosa` binary (kit/docs/app-template.md).
pub struct App {
    state: AppState,
}

impl kit::App for App {
    const NAME: &'static str = "store";
    const DEFAULTS: &'static str = config::DEFAULT_TOML;
    type Config = Config;
    type Command = cli::Command;

    fn config(figment: kit::Figment) -> anyhow::Result<Config> {
        Ok(Config::from_figment(figment)?)
    }

    async fn start(config: Config) -> anyhow::Result<Self> {
        // Problems of single parts were checked when loading; each part fails on its own when used.
        config.log_problems();
        let db = connect(&config).await?;
        if config.database.migrate_on_start {
            migrate(&db).await.context("migrations")?;
        }
        let state = AppState::new(config, db.clone());
        // Grant types first, so products are on sale as soon as the store answers.
        let failed = subscribers::refresh(&db, &state.http, &state.config).await?;
        for (id, e) in failed {
            tracing::warn!(subscriber = %id, error = %e, "app not answering; its products are off sale until it does");
        }
        Ok(Self { state })
    }

    /// The public API on `server.bind` and the apps' internal API on `server.internal_bind`.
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
        tracing::info!(%bind, %internal_bind, "store listening");
        tokio::try_join!(public.into_future(), internal.into_future())?;
        Ok(())
    }

    /// The bus: payments, fulfilment, grant events, holds and upkeep (`jobs`).
    async fn consume(&self, shutdown: kit::Shutdown) -> anyhow::Result<()> {
        let s = &self.state;
        let bus = jobs::build(s.db.clone(), Arc::clone(&s.config), s.http.clone())
            .await
            .context("declaring the bus's subscriptions and schedules")?;
        bus.run(shutdown.receiver()).await;
        Ok(())
    }

    async fn command(config: Config, command: cli::Command) -> anyhow::Result<ExitCode> {
        cli::run(config, command).await
    }
}
