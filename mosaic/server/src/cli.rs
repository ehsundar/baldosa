//! `baldosa mosaic …`: mosaic's commands (kit/docs/app-template.md §3).

use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::Context;
use clap::Subcommand;

use crate::{
    app::AppState,
    apps::{self, Published},
    config::Config,
    package::{self, Checked},
};

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Apply pending migrations and exit.
    Migrate,
    /// Check a package: a folder with `app.json` and `icon.png`.
    Check {
        folder: PathBuf,
        /// As one of the system's own apps, with their permissions.
        #[arg(long)]
        system: bool,
    },
    /// Check a package and put it into the store.
    Publish { folder: PathBuf },
    /// Take an app out of the store and off every device.
    Withdraw { app: String },
}

fn read(folder: &Path, system: bool, config: &Config) -> anyhow::Result<Checked> {
    let file = |name: &str| {
        let path = folder.join(name);
        std::fs::read(&path).with_context(|| path.display().to_string())
    };
    let json = String::from_utf8(file("app.json")?)?;
    Ok(package::check(
        &json,
        &file("icon.png")?,
        system,
        &config.limits.apps,
    )?)
}

pub async fn run(config: Config, command: Command) -> anyhow::Result<ExitCode> {
    match command {
        Command::Migrate => {
            let db = crate::connect(&config).await?;
            crate::migrate(&db).await?;
            tracing::info!("migrations applied");
        }
        Command::Check { folder, system } => {
            let app = read(&folder, system, &config)?;
            println!(
                "{} {}: {} bytes, fine",
                app.package.id,
                app.package.version,
                app.json.len()
            );
        }
        Command::Publish { folder } => {
            let app = read(&folder, false, &config)?;
            let db = crate::connect(&config).await?;
            match apps::publish(&AppState::new(config, db)?, &app, false).await? {
                Published::Yes => {
                    println!("{} {} is published", app.package.id, app.package.version)
                }
                Published::Unchanged => println!("{} is there already", app.package.id),
                Published::Refused { current } => {
                    anyhow::bail!("the store has version {current}: raise `version` in app.json");
                }
            }
        }
        Command::Withdraw { app } => {
            let db = crate::connect(&config).await?;
            anyhow::ensure!(
                apps::withdraw(&AppState::new(config, db)?, &app).await?,
                "there is no app {app:?} in the store that can be withdrawn"
            );
            println!("{app} is withdrawn");
        }
    }
    Ok(ExitCode::SUCCESS)
}
