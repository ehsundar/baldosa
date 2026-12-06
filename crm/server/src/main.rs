//! `crm`: serve, migrate and seed.

use std::{path::PathBuf, time::Duration};

use anyhow::Context;
use clap::{Parser, Subcommand};
use crm::{
    MIGRATOR,
    app::{AppState, router},
    config::{Config, LogFormat},
    seed,
};
use sqlx::postgres::PgPoolOptions;
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(name = "crm", about = "The content service (CRM)")]
struct Cli {
    /// Optional TOML file layered over the compiled-in defaults.
    #[arg(long, env = "CRM_CONFIG", global = true)]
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
    /// Load the showcase content (crm/server/seed/) and publish it. Pages that already exist are
    /// left alone unless --overwrite.
    Seed {
        #[arg(long)]
        overwrite: bool,
    },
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
            MIGRATOR.run(&db).await?;
            tracing::info!("migrations applied");
        }
        Command::Seed { overwrite } => {
            MIGRATOR.run(&db).await?;
            let report = seed::run(&db, &config, overwrite).await?;
            println!("{report}");
        }
        Command::Serve => {
            if config.database.migrate_on_start {
                MIGRATOR.run(&db).await.context("migrations")?;
            }
            let bind = config.server.bind.clone();
            let listener = tokio::net::TcpListener::bind(&bind)
                .await
                .with_context(|| format!("binding {bind}"))?;
            tracing::info!(%bind, "crm listening");
            axum::serve(listener, router(AppState::new(config, db)))
                .with_graceful_shutdown(shutdown())
                .await?;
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
