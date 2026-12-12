//! `store`: serve, migrate, seed and admin tools.

use std::{path::PathBuf, sync::Arc, time::Duration};

use anyhow::Context;
use clap::{Parser, Subcommand};
use sqlx::postgres::PgPoolOptions;
use store::{
    app::{AppState, internal_router, router},
    config::{Config, LogFormat},
    jobs, migrate, seed, subscribers,
    wallet::check,
};
use tokio::sync::watch;
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(name = "store", about = "The store and wallet service")]
struct Cli {
    /// Optional TOML file layered over the compiled-in defaults.
    #[arg(long, env = "STORE_CONFIG", global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serve the public API on `server.bind` and the internal API on `server.internal_bind`, and run
    /// the bus.
    Serve,
    /// Apply pending migrations (the store's and the bus's) and exit.
    Migrate,
    /// Apply the repository's catalogue for local development (docs/20-store.md §13), like
    /// `catalogue apply`. Baldosa's products need Baldosa's internal listener.
    Seed,
    /// The catalogue as code (`store/catalogue.json`, compiled in).
    Catalogue {
        #[command(subcommand)]
        command: CatalogueCommand,
    },
    /// Tools for the operator.
    Admin {
        #[command(subcommand)]
        command: AdminCommand,
    },
}

#[derive(Subcommand)]
enum CatalogueCommand {
    /// Make plans and products match the catalogue: create or update what differs, hide plans and
    /// archive products that are not in it. Exits 1 when something could not be applied.
    Apply {
        /// Report what would change without writing anything or calling apps.
        #[arg(long)]
        dry_run: bool,
        /// Apply this file instead of the compiled-in catalogue (to try a change locally).
        #[arg(long)]
        file: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum AdminCommand {
    /// Verify the wallet's ledger (balances, balanced transfers, holds); exits 1 on a problem.
    CheckLedger,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let config = Config::load(cli.config.as_deref())?;
    let filter = EnvFilter::try_new(&config.log.filter).unwrap_or_else(|_| EnvFilter::new("info"));
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    match config.log.format {
        LogFormat::Json => builder.json().init(),
        LogFormat::Pretty => builder.init(),
    }
    // Problems of single parts were checked when loading; each part fails on its own when used.
    config.log_problems();
    let db = PgPoolOptions::new()
        .max_connections(config.database.max_connections)
        .acquire_timeout(Duration::from_secs(config.database.acquire_timeout_secs))
        .connect(&config.database.url)
        .await
        .context("connecting to the database")?;
    match cli.command {
        Command::Migrate => {
            migrate(&db).await?;
            tracing::info!("migrations applied");
        }
        Command::Seed => {
            migrate(&db).await?;
            let state = AppState::new(config, db);
            let report = seed::run(&state).await?;
            println!("{report}");
        }
        Command::Catalogue {
            command: CatalogueCommand::Apply { dry_run, file },
        } => {
            migrate(&db).await?;
            let json = match file {
                Some(f) => std::fs::read_to_string(&f)
                    .with_context(|| format!("reading {}", f.display()))?,
                None => store::catalogue::apply::CATALOGUE.to_owned(),
            };
            let state = AppState::new(config, db);
            let report = store::catalogue::apply::apply(&state, &json, dry_run).await?;
            println!("{}{report}", if dry_run { "dry run:\n" } else { "" });
            if report.failed {
                std::process::exit(1);
            }
        }
        Command::Admin {
            command: AdminCommand::CheckLedger,
        } => {
            let report = check::run(&db).await?;
            println!("{report}");
            if !report.ok() {
                std::process::exit(1);
            }
        }
        Command::Serve => serve(config, db).await?,
    }
    Ok(())
}

async fn serve(config: Config, db: sqlx::PgPool) -> anyhow::Result<()> {
    if config.database.migrate_on_start {
        migrate(&db).await.context("migrations")?;
    }
    let state = AppState::new(config, db.clone());
    // Grant types first, so products are on sale as soon as the store answers.
    let failed = subscribers::refresh(&db, &state.http, &state.config).await?;
    for (id, e) in failed {
        tracing::warn!(subscriber = %id, error = %e, "app not answering; its products are off sale until it does");
    }
    let bus = jobs::build(db.clone(), Arc::clone(&state.config), state.http.clone())
        .await
        .context("declaring the bus's subscriptions and schedules")?;
    let (stop, stopped) = watch::channel(false);
    let bus = tokio::spawn(bus.run(stopped));

    let bind = state.config.server.bind.clone();
    let internal_bind = state.config.server.internal_bind.clone();
    let public = tokio::net::TcpListener::bind(&bind)
        .await
        .with_context(|| format!("binding {bind}"))?;
    let internal = tokio::net::TcpListener::bind(&internal_bind)
        .await
        .with_context(|| format!("binding {internal_bind}"))?;
    tracing::info!(%bind, %internal_bind, "store listening");
    let mut public_stop = stop.subscribe();
    let mut internal_stop = stop.subscribe();
    let public = axum::serve(public, router(state.clone())).with_graceful_shutdown(async move {
        let _ = public_stop.wait_for(|s| *s).await;
    });
    let internal =
        axum::serve(internal, internal_router(state)).with_graceful_shutdown(async move {
            let _ = internal_stop.wait_for(|s| *s).await;
        });
    let servers =
        tokio::spawn(async move { tokio::try_join!(public.into_future(), internal.into_future()) });
    shutdown().await;
    let _ = stop.send(true);
    servers.await??;
    if let Err(e) = bus.await {
        tracing::error!(error = %e, "bus task failed");
    }
    Ok(())
}

async fn shutdown() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { () = ctrl_c => {}, () = term => {} }
}
