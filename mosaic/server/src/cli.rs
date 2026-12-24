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
    firmware, jobs,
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
    /// Versions of the device's own system.
    #[command(subcommand)]
    Firmware(Firmware),
}

#[derive(Debug, Subcommand)]
pub enum Firmware {
    /// Offer an image to every device: `os/build-release/mosaic.bin` of `./dev build os release`.
    Publish {
        image: PathBuf,
        /// What is new.
        #[arg(long, default_value = "")]
        notes: String,
        /// Succeed without doing anything if this version, or a higher one, was published before (releases).
        #[arg(long)]
        if_newer: bool,
    },
    /// Stop offering a version. Devices that have it wait for a higher one.
    Withdraw {
        // Not by its own name, which is that of `--version`
        #[arg(id = "number", value_name = "VERSION")]
        version: i32,
    },
    /// Every version, the newest first.
    List,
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
        Command::Firmware(command) => run_firmware(config, command).await?,
    }
    Ok(ExitCode::SUCCESS)
}

async fn run_firmware(config: Config, command: Firmware) -> anyhow::Result<()> {
    match command {
        Firmware::Publish {
            image,
            notes,
            if_newer,
        } => {
            let bytes = std::fs::read(&image).with_context(|| image.display().to_string())?;
            let checked = firmware::check(bytes, &config.limits.firmware)?;
            let version = checked.version;
            let db = crate::connect(&config).await?;
            let state = AppState::new(config, db)?;
            // Makes sure the subscription is there, also if this version of the server has never run: a message
            // without one reaches nobody
            jobs::build(&state).await?;
            match firmware::publish(&state, checked, &notes).await? {
                firmware::Published::Yes => println!("firmware {version} is published"),
                firmware::Published::Unchanged => println!("firmware {version} is there already"),
                firmware::Published::Refused { newest } if if_newer => {
                    println!(
                        "firmware {version} is left out: version {newest} was published before"
                    )
                }
                firmware::Published::Refused { newest } => anyhow::bail!(
                    "version {newest} was published before: only a higher version reaches devices"
                ),
            }
        }
        Firmware::Withdraw { version } => {
            let db = crate::connect(&config).await?;
            anyhow::ensure!(
                firmware::withdraw(&AppState::new(config, db)?, version).await?,
                "firmware {version} is not offered"
            );
            println!("firmware {version} is withdrawn");
        }
        Firmware::List => {
            let db = crate::connect(&config).await?;
            for r in firmware::releases(&db).await? {
                println!(
                    "{:>6}  {}  {} KB{}  {}",
                    r.version,
                    r.published_at.date(),
                    r.size / 1024,
                    if r.withdrawn { "  withdrawn" } else { "" },
                    r.notes
                );
            }
        }
    }
    Ok(())
}
