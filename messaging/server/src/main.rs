//! `messaging`: serve and migrate.

use std::{path::PathBuf, sync::Arc, time::Duration};

use anyhow::Context;
use clap::{Parser, Subcommand};
use messaging::{
    app::{AppState, internal_router, router},
    config::{Config, LogFormat},
    jobs, migrate,
};
use sqlx::postgres::PgPoolOptions;
use tokio::sync::watch;
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(name = "messaging", about = "The messaging service")]
struct Cli {
    /// Optional TOML file layered over the compiled-in defaults.
    #[arg(long, env = "MESSAGING_CONFIG", global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serve the public API on `server.bind` and the internal API on `server.internal_bind`, and run
    /// the bus.
    Serve,
    /// Apply pending migrations (messaging's and the bus's) and exit.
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
        Command::Serve => serve(config, db).await?,
    }
    Ok(())
}

async fn serve(config: Config, db: sqlx::PgPool) -> anyhow::Result<()> {
    if config.database.migrate_on_start {
        migrate(&db).await.context("migrations")?;
    }
    let state = AppState::new(config, db.clone()).context("message templates")?;
    let services = jobs::Services::new(Arc::clone(&state.config), Arc::clone(&state.templates))
        .context("identity's client")?;
    let bus = jobs::build(db, services)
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
    tracing::info!(%bind, %internal_bind, "messaging listening");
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
