//! `baldosa finexito …`: Finexito's commands (kit/docs/app-template.md §3).

use std::process::ExitCode;

use clap::Subcommand;

use crate::config::Config;

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Apply pending migrations (Finexito's and the bus's) and exit.
    Migrate,
}

pub async fn run(config: Config, command: Command) -> anyhow::Result<ExitCode> {
    match command {
        Command::Migrate => {
            let db = crate::connect(&config).await?;
            crate::migrate(&db).await?;
            tracing::info!("migrations applied");
        }
    }
    Ok(ExitCode::SUCCESS)
}
