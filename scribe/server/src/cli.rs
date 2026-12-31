//! `baldosa scribe …`: scribe's commands (kit/docs/app-template.md §3).

use std::process::ExitCode;

use clap::Subcommand;

use crate::config::Config;

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Apply pending migrations (scribe's and the bus's) and exit.
    Migrate,
    /// Fetch the speech models into `[scribe.models] dir`, about 41 MB. What is there already stays.
    Models,
}

pub async fn run(config: Config, command: Command) -> anyhow::Result<ExitCode> {
    match command {
        Command::Migrate => {
            let db = crate::connect(&config).await?;
            crate::migrate(&db).await?;
            tracing::info!("migrations applied");
        }
        Command::Models => crate::models::fetch(&config).await?,
    }
    Ok(ExitCode::SUCCESS)
}
