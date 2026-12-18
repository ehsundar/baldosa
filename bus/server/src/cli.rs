//! `baldosa bus …`: the `bus` app's commands (kit/docs/app-template.md §3).

use std::process::ExitCode;

use clap::Subcommand;

use crate::config::Config;

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Apply the bus's pending migrations (schema `bus`) and exit.
    Migrate,
    /// Run the bus's upkeep once now: release expired leases and prune old rows.
    Upkeep,
}

pub async fn run(config: Config, command: Command) -> anyhow::Result<ExitCode> {
    let db = crate::connect(&config).await?;
    match command {
        Command::Migrate => {
            bus::migrate(&db).await?;
            tracing::info!("migrations applied");
        }
        Command::Upkeep => {
            let ran = bus::Upkeep::new(db, config.upkeep)?.once(true).await?;
            if ran {
                println!("upkeep done");
            } else {
                println!("another process is running the upkeep; nothing done");
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}
