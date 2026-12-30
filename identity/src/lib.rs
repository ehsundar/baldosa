//! The platform identity service (identity/docs/identity.md): single sign-on for every app on the platform
//! origin, the gateway's credential check, native-app tokens and the user directory.

pub mod admin;
pub mod app;
pub mod cli;
pub mod config;
pub mod email;
pub mod events;
pub mod gateway;
pub mod google;
pub mod internal;
pub mod jobs;
pub mod oauth;
pub mod people;
pub mod repo;
pub mod signing;
pub mod tokens;
pub mod web;

use std::{future::IntoFuture, process::ExitCode, sync::Arc, time::Duration};

use anyhow::Context;
use sqlx::postgres::PgPoolOptions;

use crate::{app::AppState, config::Config, google::HttpGoogle, signing::Signer};

/// Migrations compiled into the binary.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Applies identity's migrations, then the bus's (schema `bus`, ADR-0027).
pub async fn migrate(pool: &sqlx::PgPool) -> anyhow::Result<()> {
    MIGRATOR.run(pool).await?;
    bus::migrate(pool).await?;
    Ok(())
}

/// The app's schema in the one database (ADR-0034): its tables, its `_sqlx_migrations`.
pub const SCHEMA: &str = "identity";

/// The database pool (`[database]`), on [`SCHEMA`].
pub async fn connect(config: &Config) -> anyhow::Result<sqlx::PgPool> {
    PgPoolOptions::new()
        .max_connections(config.database.max_connections)
        .acquire_timeout(Duration::from_secs(config.database.acquire_timeout_secs))
        .connect_with(kit::db::connect_options(&config.database.url, SCHEMA)?)
        .await
        .context("connecting to the database")
}

/// Identity, run by the `baldosa` binary (kit/docs/app-template.md).
pub struct App {
    state: AppState,
}

impl kit::App for App {
    const NAME: &'static str = "identity";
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
        let signer = Signer::from_config(&config.signing)?;
        let google = Arc::new(HttpGoogle::new(&config.google)?);
        if !config.google.is_configured() {
            tracing::warn!("google.client_id / client_secret unset: Google sign-in is not offered");
        }
        Ok(Self {
            state: AppState::new(config, db, signer, google),
        })
    }

    /// The public listener (/auth) on `server.bind` and the internal one (/verify, /internal) on
    /// `server.internal_bind`.
    async fn serve(&self, shutdown: kit::Shutdown) -> anyhow::Result<()> {
        let state = self.state.clone();
        let (bind, internal_bind) = (
            &state.config.server.bind,
            &state.config.server.internal_bind,
        );
        let public = axum::serve(kit::bind(bind).await?, app::public_router(state.clone()))
            .with_graceful_shutdown(shutdown.clone().wait());
        let internal = axum::serve(
            kit::bind(internal_bind).await?,
            app::internal_router(state.clone()),
        )
        .with_graceful_shutdown(shutdown.wait());
        tracing::info!(%bind, %internal_bind, "identity listening");
        tokio::try_join!(public.into_future(), internal.into_future())?;
        Ok(())
    }

    /// Identity's part of the bus (`jobs`).
    async fn consume(&self, shutdown: kit::Shutdown) -> anyhow::Result<()> {
        let bus = jobs::build(self.state.db.clone(), self.state.config.clone())
            .await
            .context("building the bus")?;
        bus.run(shutdown.receiver()).await;
        Ok(())
    }

    async fn command(config: Config, command: cli::Command) -> anyhow::Result<ExitCode> {
        cli::run(config, command).await
    }
}

#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod people_tests;
