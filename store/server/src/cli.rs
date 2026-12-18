//! `baldosa store …`: the store's commands (kit/docs/app-template.md §3).

use std::{path::PathBuf, process::ExitCode};

use anyhow::Context;
use clap::Subcommand;

use crate::{app::AppState, config::Config, migrate, seed, wallet::check};

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Apply pending migrations (the store's and the bus's) and exit.
    Migrate,
    /// Apply the repository's catalogue for local development (store/docs/store.md §13), like
    /// `catalogue apply`. Baldosa's products need its internal listener (tiles).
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

#[derive(Debug, Subcommand)]
pub enum CatalogueCommand {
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

#[derive(Debug, Subcommand)]
pub enum AdminCommand {
    /// Verify the wallet's ledger (balances, balanced transfers, holds); exits 1 on a problem.
    CheckLedger,
}

pub async fn run(config: Config, command: Command) -> anyhow::Result<ExitCode> {
    config.log_problems();
    let db = crate::connect(&config).await?;
    match command {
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
                None => crate::catalogue::apply::CATALOGUE.to_owned(),
            };
            let state = AppState::new(config, db);
            let report = crate::catalogue::apply::apply(&state, &json, dry_run).await?;
            println!("{}{report}", if dry_run { "dry run:\n" } else { "" });
            if report.failed {
                return Ok(ExitCode::FAILURE);
            }
        }
        Command::Admin {
            command: AdminCommand::CheckLedger,
        } => {
            let report = check::run(&db).await?;
            println!("{report}");
            if !report.ok() {
                return Ok(ExitCode::FAILURE);
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}
