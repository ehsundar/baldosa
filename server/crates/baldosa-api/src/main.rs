//! `baldosa`: the API server and its operational subcommands.
//!
//! ```text
//! baldosa [--config FILE] [serve]        run the API (default)
//! baldosa migrate                        apply pending migrations and exit
//! baldosa gen-contracts [--check]        write (or verify) contracts/
//! baldosa admin …                        admin operations (from M1/M3)
//! ```

use std::{path::PathBuf, process::ExitCode};

use anyhow::Context;
use baldosa_api::{app, config::Config, contracts, db, telemetry};
use clap::{Parser, Subcommand};
use tokio::net::TcpListener;

#[derive(Debug, Parser)]
#[command(
    name = "baldosa",
    version,
    about = "Baldosa API server and admin tools"
)]
struct Cli {
    /// Extra TOML config layered over the built-in defaults (env vars still win).
    #[arg(long, global = true, env = "BALDOSA_CONFIG", value_name = "FILE")]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the HTTP API (the default). Applies pending migrations first unless disabled in config.
    Serve,
    /// Apply pending database migrations and exit.
    Migrate,
    /// Regenerate contracts/openapi.json, contracts/bui.schema.json and contracts/grid_vectors.json.
    GenContracts {
        /// Output directory (defaults to the repository's contracts/).
        #[arg(long, value_name = "DIR")]
        out_dir: Option<PathBuf>,
        /// Do not write; fail if the committed files differ from the generated ones.
        #[arg(long)]
        check: bool,
    },
    /// Admin operations for scripting and emergencies (docs/06-api.md §4).
    Admin {
        #[command(subcommand)]
        command: AdminCommand,
    },
}

#[derive(Debug, Subcommand)]
enum AdminCommand {
    /// Grant coins to a member (M3).
    Grant,
    /// Voucher management (M3).
    Voucher,
    /// Grow the world (M4).
    World,
    /// Hide or unhide a listing (M4).
    Listing,
    /// Rebuild bucket objects from the database (M1).
    Publish,
    /// Recompute balances from postings and report mismatches (M3).
    CheckLedger,
}

impl AdminCommand {
    fn name(&self) -> &'static str {
        match self {
            Self::Grant => "grant",
            Self::Voucher => "voucher",
            Self::World => "world",
            Self::Listing => "listing",
            Self::Publish => "publish",
            Self::CheckLedger => "check-ledger",
        }
    }

    fn milestone(&self) -> &'static str {
        match self {
            Self::Publish => "M1",
            Self::Grant | Self::Voucher | Self::CheckLedger => "M3",
            Self::World | Self::Listing => "M4",
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Cli::parse()).await {
        Ok(code) => code,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    match cli.command.unwrap_or(Command::Serve) {
        Command::Serve => {
            let config = load_config(cli.config)?;
            serve(config).await?;
        }
        Command::Migrate => {
            let config = load_config(cli.config)?;
            let pool = db::connect(&config.database)
                .await
                .context("connecting to the database")?;
            db::migrate(&pool).await.context("running migrations")?;
            tracing::info!(
                version = db::latest_embedded_migration(),
                "migrations applied"
            );
        }
        Command::GenContracts { out_dir, check } => {
            let dir = out_dir.unwrap_or_else(contracts::default_dir);
            if check {
                let stale = contracts::stale(&dir)?;
                if !stale.is_empty() {
                    eprintln!(
                        "contracts out of date in {}: {} (run `just gen`)",
                        dir.display(),
                        stale.join(", ")
                    );
                    return Ok(ExitCode::FAILURE);
                }
                println!("contracts up to date");
            } else {
                contracts::write(&dir)?;
                println!("contracts written to {}", dir.display());
            }
        }
        Command::Admin { command } => {
            eprintln!(
                "`baldosa admin {}` is not yet implemented ({})",
                command.name(),
                command.milestone()
            );
            return Ok(ExitCode::from(2));
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn load_config(file: Option<PathBuf>) -> anyhow::Result<Config> {
    let config = Config::load(file.as_deref()).context("loading configuration")?;
    telemetry::init(&config.log).context("initialising logging")?;
    Ok(config)
}

async fn serve(config: Config) -> anyhow::Result<()> {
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
    let bind = config.server.bind.clone();
    if config.dev_auth {
        tracing::warn!("dev_auth is enabled: never do this in production");
    }
    let router = app::router(app::AppState::new(pool, config))?;
    let listener = TcpListener::bind(&bind)
        .await
        .with_context(|| format!("binding {bind}"))?;
    tracing::info!(addr = %listener.local_addr()?, "listening");
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    tracing::info!("shut down");
    Ok(())
}

/// Resolves on Ctrl-C or SIGTERM (`docker stop`).
async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            tracing::error!(%err, "cannot listen for Ctrl-C");
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(err) => {
                tracing::error!(%err, "cannot listen for SIGTERM");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
    tracing::info!("shutdown signal received");
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn serve_is_the_default() {
        let cli = Cli::try_parse_from(["baldosa"]).unwrap();
        assert!(cli.command.is_none());
    }
}
