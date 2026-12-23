//! `baldosa mosaic …`: mosaic's commands (kit/docs/app-template.md §3).

use std::process::ExitCode;

use clap::Subcommand;

use crate::config::Config;

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Apply pending migrations and exit.
    Migrate,
}

pub async fn run(config: Config, command: Command) -> anyhow::Result<ExitCode> {
    match command {
        Command::Migrate => {
            let db = crate::connect(&config).await?;
            crate::MIGRATOR.run(&db).await?;
            tracing::info!("migrations applied");
        }
    }
    Ok(ExitCode::SUCCESS)
}
