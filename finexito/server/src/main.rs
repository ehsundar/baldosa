//! `finexito`: serve and migrate.

use std::{future::IntoFuture, path::PathBuf, time::Duration};

use anyhow::Context;
use clap::{Parser, Subcommand};
use finexito::{
    app::{AppState, router},
    bodies,
    config::{Config, LogFormat},
    migrate,
};
use sqlx::postgres::PgPoolOptions;
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(name = "finexito", about = "Finexito's server")]
struct Cli {
    /// Optional TOML file layered over the compiled-in defaults.
    #[arg(long, env = "FINEXITO_CONFIG", global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serve the API on `server.bind`.
    Serve,
    /// Apply pending migrations and exit.
    Migrate,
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
        Command::Serve => {
            if config.database.migrate_on_start {
                migrate(&db).await.context("migrations")?;
            }
            let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
            // The bus: task descriptions to and from the CMS (finexito::bodies).
            let bus = bodies::build_bus(db.clone(), &config)
                .await
                .context("declaring the bus's subscriptions and schedules")?;
            let bus = tokio::spawn(bus.run(stop_rx.clone()));
            let state = AppState::new(config, db);
            // The CMS's events arrive on a loopback listener that the gateway never routes.
            let internal = if bodies::enabled(&state.config) {
                let bind = state.config.internal.bind.clone();
                let listener = tokio::net::TcpListener::bind(&bind)
                    .await
                    .with_context(|| format!("binding the internal listener {bind}"))?;
                tracing::info!(%bind, "internal listener (CMS events)");
                let mut stop = stop_rx.clone();
                Some(tokio::spawn(
                    axum::serve(listener, bodies::router(state.clone()))
                        .with_graceful_shutdown(async move {
                            let _ = stop.wait_for(|s| *s).await;
                        })
                        .into_future(),
                ))
            } else {
                None
            };
            let bind = state.config.server.bind.clone();
            let listener = tokio::net::TcpListener::bind(&bind)
                .await
                .with_context(|| format!("binding {bind}"))?;
            tracing::info!(%bind, "finexito listening");
            axum::serve(listener, router(state))
                .with_graceful_shutdown(shutdown())
                .await?;
            let _ = stop_tx.send(true);
            if let Some(internal) = internal {
                match internal.await {
                    Ok(Err(e)) => tracing::error!(error = %e, "internal listener failed"),
                    Err(e) => tracing::error!(error = %e, "internal listener task failed"),
                    Ok(Ok(())) => {}
                }
            }
            if let Err(e) = bus.await {
                tracing::error!(error = %e, "bus task failed");
            }
        }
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
