//! `baldosa mosaic …`: mosaic's commands (kit/docs/app-template.md §3).

use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::Context;
use clap::{Args, Subcommand};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

use crate::{
    activity,
    app::AppState,
    apps::{self, Build, Uploaded},
    builtin,
    config::Config,
    devices, firmware, jobs, module,
    notifications::{self, Audience, Notification, Sound},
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
    /// Keep new versions of apps, which an admin can then publish (mosaic/docs/apps.md §8).
    Upload {
        /// Folders with `app.json` and `icon.png`, `<id>.app` files with `<id>.png` next to them, or folders of these.
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// The commit they were built from.
        #[arg(long, default_value = "")]
        source: String,
        /// Only warn about a version that is there with other contents (releases).
        #[arg(long)]
        if_new: bool,
        /// Put them into the store at once.
        #[arg(long)]
        publish: bool,
    },
    /// Offer a version in the store.
    Publish {
        app: String,
        // Not by its own name, which is that of `--version`
        #[arg(id = "number", value_name = "VERSION")]
        version: i32,
    },
    /// Every app, the version in the store, and all others.
    Apps,
    /// Take an app out of the store and off every device.
    Withdraw { app: String },
    /// Send a notification to devices, now or later (mosaic/docs/notifications.md).
    Notify(Notify),
    /// The devices seen last, whether they are on, and how their last start came about.
    Devices {
        #[arg(long, default_value_t = 50)]
        limit: i64,
    },
    /// Versions of the device's own system.
    #[command(subcommand)]
    Firmware(Firmware),
}

#[derive(Debug, Args)]
pub struct Notify {
    #[arg(long)]
    title: String,
    #[arg(long, default_value = "")]
    text: String,
    /// The app a tap opens; `home` is the launcher.
    #[arg(long, default_value = "home")]
    app: String,
    /// The screen of that app.
    #[arg(long, default_value = "/")]
    route: String,
    #[arg(long, value_enum, default_value = "notice")]
    sound: Sound,
    #[command(flatten)]
    to: To,
    /// When, as in 2027-01-31T09:00:00Z. The devices are looked up then, not now.
    #[arg(long, value_parser = rfc3339)]
    at: Option<OffsetDateTime>,
}

/// Exactly one of these.
#[derive(Debug, Args)]
#[group(required = true, multiple = false)]
pub struct To {
    /// Devices by the code they show, whoever owns them.
    #[arg(long, value_name = "CODE", num_args = 1..)]
    device: Vec<String>,
    /// The devices of these people.
    #[arg(long, value_name = "UUID", num_args = 1..)]
    user: Vec<Uuid>,
    /// Devices with this app.
    #[arg(long, value_name = "ID")]
    with_app: Option<String>,
    /// Every device.
    #[arg(long)]
    everyone: bool,
}

fn rfc3339(s: &str) -> Result<OffsetDateTime, String> {
    OffsetDateTime::parse(s, &Rfc3339).map_err(|e| e.to_string())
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

fn find_builds(path: &Path, config: &Config, found: &mut Vec<Build>) -> anyhow::Result<()> {
    if path.join("app.json").exists() {
        let id = path.canonicalize()?;
        let system = id
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(builtin::is_system);
        let checked = read(path, system, config).with_context(|| path.display().to_string())?;
        found.push(checked.try_into()?);
    } else if path.is_dir() {
        let mut inside: Vec<_> = std::fs::read_dir(path)?
            .map(|entry| entry.map(|e| e.path()))
            .collect::<Result<_, _>>()?;
        inside.retain(|p| p.is_dir() || p.extension().is_some_and(|e| e == "app"));
        inside.sort();
        for path in inside {
            find_builds(&path, config, found)?;
        }
    } else {
        let read = |path: &Path| std::fs::read(path).with_context(|| path.display().to_string());
        let build = module::check(
            read(path)?,
            read(&path.with_extension("png"))?,
            module::OUR_KEY,
            &config.limits.apps,
        )
        .with_context(|| path.display().to_string())?;
        found.push(build);
    }
    Ok(())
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
        Command::Upload {
            paths,
            source,
            if_new,
            publish,
        } => {
            let mut builds = Vec::new();
            for path in &paths {
                find_builds(path, &config, &mut builds)?;
            }
            anyhow::ensure!(!builds.is_empty(), "there are no apps");
            let db = crate::connect(&config).await?;
            let state = AppState::new(config, db)?;
            // As for firmware: a message without the subscription reaches nobody
            jobs::build(&state).await?;
            let mut different = 0;
            for b in &builds {
                let what = match apps::upload(&state, b, &source).await? {
                    Uploaded::Yes => "is uploaded",
                    Uploaded::Unchanged => "is there already",
                    Uploaded::Different => {
                        different += 1;
                        "is left out: this version has other contents. Raise `version` in app.json"
                    }
                };
                println!("{} {} {what}", b.id, b.version);
                if publish && apps::publish(&state, &b.id, b.version, None).await? {
                    println!("{} {} is published", b.id, b.version);
                }
            }
            anyhow::ensure!(different == 0 || if_new, "{different} were left out");
        }
        Command::Publish { app, version } => {
            let db = crate::connect(&config).await?;
            let state = AppState::new(config, db)?;
            jobs::build(&state).await?;
            let new = apps::publish(&state, &app, version, None)
                .await
                .with_context(|| format!("{app} {version}"))?;
            let what = if new {
                "is published"
            } else {
                "is in the store already"
            };
            println!("{app} {version} {what}");
        }
        Command::Apps => {
            let db = crate::connect(&config).await?;
            let versions = apps::uploaded(&db).await?;
            for a in apps::overview(&db).await? {
                let offered = a.offered.map_or("-".to_owned(), |v| v.to_string());
                println!(
                    "{:<16} in the store: {offered:<4} all: {:?}",
                    a.id, versions[&a.id]
                );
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
        Command::Notify(command) => notify(config, command).await?,
        Command::Devices { limit } => {
            let db = crate::connect(&config).await?;
            for d in activity::recent(&db, config.activity.online_secs, limit).await? {
                let start = match (d.started_at, d.reason) {
                    (Some(at), Some(reason)) => {
                        format!("started {} ({reason})", at.format(&Rfc3339)?)
                    }
                    _ => "no start reported".to_owned(),
                };
                let seen = match d.online {
                    true => "on".to_owned(),
                    false => format!("last seen {}", d.last_seen_at.format(&Rfc3339)?),
                };
                let code = devices::show_code(&d.code);
                println!("{code}  {}  system {}  {seen}, {start}", d.name, d.firmware);
            }
        }
        Command::Firmware(command) => run_firmware(config, command).await?,
    }
    Ok(ExitCode::SUCCESS)
}

async fn notify(config: Config, command: Notify) -> anyhow::Result<()> {
    let Notify {
        title,
        text,
        app,
        route,
        sound,
        to,
        at,
    } = command;
    if let Some(at) = at {
        anyhow::ensure!(at > OffsetDateTime::now_utc(), "{at} has passed");
    }
    let db = crate::connect(&config).await?;
    let to = if let Some(app) = to.with_app {
        Audience::App(app)
    } else if !to.device.is_empty() {
        Audience::Devices(notifications::devices_with_codes(&db, &to.device).await?)
    } else if !to.user.is_empty() {
        Audience::Users(to.user)
    } else {
        Audience::Everyone(to.everyone)
    };
    let notification = Notification {
        app,
        route,
        title,
        text,
        sound,
    };
    let state = AppState::new(config, db)?;
    // As for firmware: a message without the subscription reaches nobody
    jobs::build(&state).await?;
    let id = notifications::request(&state, &notification, &to, at).await?;
    match at {
        Some(at) => println!("{id} is sent at {}", at.format(&Rfc3339)?),
        None => println!("{id} is on its way"),
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[derive(Debug, Parser)]
    struct Cli {
        #[command(subcommand)]
        command: Command,
    }

    fn notify(args: &str) -> Result<Notify, clap::Error> {
        let args = format!("mosaic notify --title Hello {args}");
        match Cli::try_parse_from(args.split_whitespace())?.command {
            Command::Notify(n) => Ok(n),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_notification_has_exactly_one_audience() {
        let n = notify("--device ABCD-EFGH JKMNPQRS --device TUVW-XYZ2").unwrap();
        assert_eq!(n.to.device.len(), 3);
        assert_eq!((n.app.as_str(), n.route.as_str()), ("home", "/"));
        assert_eq!(n.sound, Sound::Notice);
        assert!(notify("--everyone --sound none --at 2027-01-31T09:00:00+01:00").is_ok());
        for wrong in [
            "",
            "--everyone --with-app timer",
            "--user ana",
            "--everyone --at tomorrow",
            "--everyone --sound gong",
        ] {
            assert!(notify(wrong).is_err(), "{wrong}");
        }
    }
}
