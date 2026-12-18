//! Tiles: Baldosa, the wall of rented tiles (the product keeps its name; ADR-0033). HTTP routes,
//! configuration, database access, contracts and background work, run by the `baldosa` binary as the
//! app `tiles` (kit/docs/app-template.md).

pub mod admin;
pub mod ads;
pub mod app;
pub mod auth;
pub mod cli;
pub mod coins;
pub mod config;
pub mod contracts;
pub mod db;
pub mod error;
pub mod events;
pub mod jobs;
pub mod listings;
pub mod media;
pub mod outbox;
pub mod passes;
pub mod published;
pub mod publisher;
pub mod ratelimit;
pub mod rentals;
pub mod repo;
pub mod routes;
pub mod seed;
pub mod storage;
pub mod store;
pub mod ui;
pub mod wallet;
pub mod warmup;

use std::{future::IntoFuture, process::ExitCode};

use anyhow::Context;

use crate::{
    config::{Config, Environment},
    media::cleanup::Cleanup,
    publisher::Publisher,
    repo::world,
    storage::Storage,
};

/// Baldosa, run by the `baldosa` binary as `tiles` (kit/docs/app-template.md).
pub struct App {
    state: app::AppState,
}

impl kit::App for App {
    const NAME: &'static str = "tiles";
    const DEFAULTS: &'static str = config::DEFAULT_TOML;
    type Config = Config;
    type Command = cli::Command;

    fn config(figment: kit::Figment) -> anyhow::Result<Config> {
        Ok(Config::from_figment(figment)?)
    }

    async fn start(config: Config) -> anyhow::Result<Self> {
        let pool = db::connect(&config.database)
            .await
            .context("connecting to the database")?;
        if config.database.migrate_on_start {
            db::migrate(&pool).await.context("running migrations")?;
            tracing::info!(
                version = db::latest_embedded_migration(),
                "migrations applied"
            );
        }
        // Removing an email from auth.admin_emails demotes at once (sessions also re-check it).
        auth::sync_roles(&pool, &config)
            .await
            .context("syncing admin roles")?;
        if world::ensure_from_config(&pool, &config).await? {
            tracing::info!("created the initial world");
        }
        // One-off tasks of a deploy (removable: see warmup).
        {
            let storage = Storage::new(&config.storage);
            warmup::run(&pool, &storage.public(), &storage.private()).await;
        }
        if config.dev_auth {
            tracing::warn!(
                "dev_auth (local development tools) is enabled: never do this in production"
            );
        }
        // A misconfigured store link or wallet never stops Baldosa: it is logged here (and shown on
        // `/admin/wallet`), and only what needs it fails when called.
        if config.store.enabled() {
            for problem in config.store_problems().link {
                tracing::error!(%problem, "store link misconfigured: not listening for the store");
            }
        }
        for problem in config.wallet_problems() {
            tracing::error!(%problem, "store wallet misconfigured: coin payments, balances and grants will fail");
        }
        Ok(Self {
            state: app::AppState::new(pool, config)?,
        })
    }

    /// The API on `server.bind`, and on `store.internal_listen` the store's calls
    /// (store/docs/store-contract.md) and the CMS's events (ADR-0029) when either link is on.
    async fn serve(&self, shutdown: kit::Shutdown) -> anyhow::Result<()> {
        let state = self.state.clone();
        let config = &state.config;
        let store_enabled = config.store_listener_enabled();
        let cms_enabled = config
            .cms
            .enabled(config.environment == Environment::Production);
        let internal = if store_enabled || cms_enabled {
            let mut router = axum::Router::new();
            if store_enabled {
                router = router.merge(store::router(state.clone()));
            }
            if cms_enabled {
                router = router.merge(ads::router().with_state(state.clone()));
            }
            let listener = kit::bind(&config.store.internal_listen).await?;
            tracing::info!(addr = %listener.local_addr()?, store = store_enabled, cms = cms_enabled, "internal listener");
            Some(
                axum::serve(listener, router)
                    .with_graceful_shutdown(shutdown.clone().wait())
                    .into_future(),
            )
        } else {
            tracing::info!("store and CMS links off: no internal listener");
            None
        };
        let listener = kit::bind(&config.server.bind).await?;
        tracing::info!(addr = %listener.local_addr()?, "listening");
        // Connection info gives handlers the peer address (rate limits per client address).
        let public = axum::serve(
            listener,
            app::router(state.clone())?
                .into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown.wait())
        .into_future();
        match internal {
            Some(internal) => {
                tokio::try_join!(public, internal)?;
            }
            None => public.await?,
        }
        Ok(())
    }

    /// The bus (sweepers, reminders, ad projection, tile pictures…: `jobs`), the publisher and the
    /// media cleanup.
    async fn consume(&self, shutdown: kit::Shutdown) -> anyhow::Result<()> {
        let pool = self.state.db.clone();
        let config = &self.state.config;
        let storage = Storage::new(&config.storage);
        let mut tasks = tokio::task::JoinSet::new();
        if config.publisher.enabled {
            let publisher = Publisher::new(pool.clone(), storage.public(), config);
            tasks.spawn(publisher.run(shutdown.receiver()));
        }
        if config.media.cleanup_enabled {
            let cleanup = Cleanup::new(pool.clone(), storage.public(), config);
            tasks.spawn(cleanup.run(shutdown.receiver()));
        }
        let bus = jobs::build(pool, config)
            .await
            .context("declaring the bus's subscriptions and schedules")?;
        tasks.spawn(bus.run(shutdown.receiver()));
        while let Some(done) = tasks.join_next().await {
            done.context("a background task failed")?;
        }
        Ok(())
    }

    async fn command(config: Config, command: cli::Command) -> anyhow::Result<ExitCode> {
        cli::run(config, command).await
    }
}
