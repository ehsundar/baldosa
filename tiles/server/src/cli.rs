//! `baldosa tiles …`: Baldosa's commands (kit/docs/app-template.md §3, `tiles/docs/api.md` §4).
//!
//! ```text
//! baldosa tiles migrate                        apply pending migrations and exit
//! baldosa tiles gen-contracts [--check]        write (or verify) contracts/
//! baldosa tiles seed [--reset]                 demo world for local development
//! baldosa tiles admin publish (--all|--restore-missing)          rebuilds the public bucket directly
//! baldosa tiles admin world [show|grow …]      world bounds
//! baldosa tiles admin grant --email E --amount N --memo M   coins into a member's platform wallet
//! baldosa tiles admin user show|suspend|reactivate USER     users (email or id)
//! baldosa tiles admin samples put|remove       sample tiles for a new wall
//! baldosa tiles admin media cleanup            media upkeep
//! baldosa tiles admin listing hide|unhide ID   listing moderation
//! baldosa tiles admin sweep                    one rental sweeper pass
//! ```

mod admin;

use std::{path::PathBuf, process::ExitCode};

use anyhow::Context;
use clap::{Args, Subcommand};
use tiles_core::grid::Edge;

use crate::{
    coins::Actor,
    config::Config,
    contracts, db,
    media::cleanup::Cleanup,
    publisher::Publisher,
    rentals,
    repo::world,
    samples,
    seed::{self, SeedOptions},
    storage::Storage,
};

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Apply pending database migrations and exit.
    Migrate,
    /// Regenerate contracts/ (OpenAPI, BUI schema and fixtures, grid vectors, public schemas).
    GenContracts {
        /// Output directory (defaults to the repository's contracts/).
        #[arg(long, value_name = "DIR")]
        out_dir: Option<PathBuf>,
        /// Do not write; fail if the committed files differ from the generated ones.
        #[arg(long)]
        check: bool,
    },
    /// Seed a demo world for local development (refuses to run in production).
    Seed(SeedArgs),
    /// Admin operations for scripting and emergencies (tiles/docs/api.md §4).
    Admin {
        #[command(subcommand)]
        command: AdminCommand,
    },
}

#[derive(Debug, Args)]
pub struct SeedArgs {
    /// Remove existing seed users (and everything they own) first.
    #[arg(long)]
    reset: bool,
    /// World width in tiles (docs/development.md §6).
    #[arg(long, default_value_t = 64)]
    width: u32,
    /// World height in tiles.
    #[arg(long, default_value_t = 64)]
    height: u32,
    /// Members besides the admin.
    #[arg(long, default_value_t = 8)]
    members: u32,
    /// Listings to place on the wall.
    #[arg(long, default_value_t = 300)]
    listings: u32,
    /// Seed of the deterministic generator (titles, colours, placements).
    #[arg(long, default_value_t = 1)]
    rng_seed: u64,
}

#[derive(Debug, Subcommand)]
pub enum AdminCommand {
    /// Grant coins to a member's platform wallet, with a memo shown in their wallet.
    Grant {
        /// The member: email (oldest account with it) or user id.
        #[arg(long, value_name = "EMAIL|ID")]
        email: String,
        #[arg(long)]
        amount: i64,
        #[arg(long)]
        memo: String,
        /// Makes a retried command a no-op (defaults to a fresh key, i.e. a new grant every run).
        #[arg(long)]
        idempotency_key: Option<String>,
    },
    /// Show, suspend or reactivate a user.
    User {
        #[command(subcommand)]
        command: UserCommand,
    },
    /// Show or grow the world.
    World {
        #[command(subcommand)]
        command: Option<WorldCommand>,
    },
    /// Hide or unhide a listing (moderation).
    Listing {
        #[command(subcommand)]
        command: ListingCommand,
    },
    /// Run one rental sweeper pass: ended rentals enter their grace window (their tiles leave the
    /// wall), rentals past it expire. `serve` runs it every `sweeper.interval_secs`.
    Sweep,
    /// Sample tiles, so that a new wall is not empty (`tiles/docs/samples.md`).
    Samples {
        #[command(subcommand)]
        command: SamplesCommand,
    },
    /// Media upkeep: run the cleanup now (`media/docs/media-pipeline.md`).
    Media {
        #[command(subcommand)]
        command: MediaCommand,
    },
    /// Write the public bucket directly from the database, without the bus (what is queued, failing
    /// or dead is in the Bus admin section, `tiles.publisher`).
    #[command(group(clap::ArgGroup::new("what").required(true).args(["all", "restore_missing"])))]
    Publish {
        /// Republish everything under new chunk versions and listing revisions (after a document
        /// schema change or a new BUI major version).
        #[arg(long)]
        all: bool,
        /// After a bucket accident: write the current documents whose keys are missing (HEAD before
        /// PUT), then world.json. Existing keys are never rewritten.
        #[arg(long)]
        restore_missing: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum SamplesCommand {
    /// Grow the world to the picture's size if it is smaller, hang the sample tiles where nobody rents a
    /// tile, and publish the wall. If they are there already, only publish.
    Put {
        /// How long they stay.
        #[arg(long, default_value_t = 3650, value_parser = clap::value_parser!(u32).range(1..=36500))]
        days: u32,
    },
    /// Take every sample tile off the wall and delete it. Nobody else's tile is touched.
    Remove,
}

#[derive(Debug, Subcommand)]
pub enum MediaCommand {
    /// Run the daily cleanup once (unused tile pictures, orphans, superseded documents).
    Cleanup,
}

#[derive(Debug, Subcommand)]
pub enum UserCommand {
    /// Show role, status and balance.
    Show { user: String },
    /// Suspend: sign out everywhere, block sign-in, take their tiles off the wall.
    Suspend { user: String },
    /// Reactivate a suspended user.
    #[command(alias = "reinstate")]
    Reactivate { user: String },
}

#[derive(Debug, Subcommand)]
pub enum ListingCommand {
    /// Hide a listing: it leaves the wall and its open reports are resolved.
    Hide {
        listing: uuid::Uuid,
        /// What its owner reads about why.
        #[arg(long)]
        reason: String,
    },
    /// Unhide a listing: it returns under a new revision.
    Unhide { listing: uuid::Uuid },
}

#[derive(Debug, Subcommand)]
pub enum WorldCommand {
    /// Print the bounds and version (the default).
    Show,
    /// Grow edges outwards by a number of tiles; the world never shrinks.
    Grow {
        #[arg(long, default_value_t = 0)]
        north: u32,
        #[arg(long, default_value_t = 0)]
        south: u32,
        #[arg(long, default_value_t = 0)]
        east: u32,
        #[arg(long, default_value_t = 0)]
        west: u32,
    },
}

pub async fn run(config: Config, command: Command) -> anyhow::Result<ExitCode> {
    match command {
        Command::Migrate => {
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
        Command::Seed(args) => {
            let pool = connect_and_migrate(&config).await?;
            let store = Storage::new(&config.storage).public();
            let options = SeedOptions {
                width: args.width,
                height: args.height,
                members: args.members,
                listings: args.listings,
                reset: args.reset,
                rng_seed: args.rng_seed,
            };
            let report = seed::run(&pool, store, &config, options).await?;
            if report.created {
                println!(
                    "seeded {} users, {} listings, {} images ({} image objects)",
                    report.users, report.listings, report.images, report.image_objects
                );
            } else {
                println!("seed already present (use --reset to recreate)");
            }
            println!(
                "published {} objects: {}/{}",
                report.publish.objects,
                config.public_base_url(),
                crate::published::WORLD_KEY
            );
        }
        Command::Admin {
            command:
                AdminCommand::Publish {
                    all,
                    restore_missing,
                },
        } => {
            let pool = db::connect(&config.database)
                .await
                .context("connecting to the database")?;
            world::ensure_from_config(&pool, &config).await?;
            let store = Storage::new(&config.storage).public();
            let publisher = Publisher::new(pool.clone(), store, &config);
            if all {
                let report = publisher.rebuild_all().await?;
                println!(
                    "rebuilt the wall: {} objects (world.json included)",
                    report.objects
                );
            }
            if restore_missing {
                let restored = publisher.restore_missing().await?;
                println!(
                    "restored {} missing objects (world.json included)",
                    restored.objects
                );
            }
        }
        Command::Admin {
            command: AdminCommand::World { command },
        } => {
            let pool = db::connect(&config.database)
                .await
                .context("connecting to the database")?;
            world::ensure_from_config(&pool, &config).await?;
            if let Some(WorldCommand::Grow {
                north,
                south,
                east,
                west,
            }) = command
            {
                let growth = [
                    (Edge::North, north),
                    (Edge::South, south),
                    (Edge::East, east),
                    (Edge::West, west),
                ];
                let (before, after) =
                    crate::admin::grow_world(&pool, &config, Actor::Cli, &growth).await?;
                println!(
                    "grew the world from {} to {}; world.json is republished by the running \
                     publisher (or `baldosa tiles admin publish`)",
                    describe(before),
                    describe(after)
                );
            } else {
                let w = world::get(&pool)
                    .await?
                    .context("the world does not exist")?;
                println!(
                    "world {} (version {}, updated {})",
                    describe(w.bounds),
                    w.version,
                    w.updated_at
                );
            }
        }
        Command::Admin {
            command: AdminCommand::Samples { command },
        } => {
            let pool = db::connect(&config.database)
                .await
                .context("connecting to the database")?;
            match command {
                SamplesCommand::Put { days } => {
                    let store = Storage::new(&config.storage).public();
                    let r = samples::put(&pool, store, &config, days).await?;
                    if r.created {
                        println!("hung {} sample tiles ({} pictures)", r.tiles, r.pictures);
                    } else {
                        println!(
                            "no sample tiles hung: they are there already, or no place is free"
                        );
                    }
                    println!(
                        "published {} objects: {}/{}",
                        r.objects,
                        config.public_base_url(),
                        crate::published::WORLD_KEY
                    );
                }
                SamplesCommand::Remove => {
                    let tiles = samples::remove(&pool, &config).await?;
                    println!("removed {tiles} sample tiles; the running app publishes the change");
                }
            }
        }
        Command::Admin {
            command: AdminCommand::Media { command },
        } => {
            let pool = db::connect(&config.database)
                .await
                .context("connecting to the database")?;
            let storage = Storage::new(&config.storage);
            match command {
                MediaCommand::Cleanup => {
                    let report = Cleanup::new(pool, storage.public(), &config)
                        .run_once(time::OffsetDateTime::now_utc())
                        .await?;
                    println!("{report:?}");
                }
            }
        }
        Command::Admin {
            command: AdminCommand::Sweep,
        } => {
            let pool = db::connect(&config.database)
                .await
                .context("connecting to the database")?;
            let s =
                rentals::sweep(&pool, &config.limits.bus, time::OffsetDateTime::now_utc()).await?;
            println!(
                "{} rental(s) entered their grace window, {} expired; {} chunk(s) queued",
                s.ended,
                s.expired,
                s.queued.chunks.len()
            );
        }
        Command::Admin {
            command: AdminCommand::Listing { command },
        } => {
            let pool = db::connect(&config.database)
                .await
                .context("connecting to the database")?;
            let (listing, m) = match command {
                ListingCommand::Hide { listing, reason } => {
                    // One line, as the form's: it stands in a paragraph of the owner's email.
                    let reason = crate::ui::screens::admin::hide::sentence("", &reason)
                        .context("say what the owner reads: --reason \"…\"")?;
                    let most = config.limits.text.hidden_reason_max;
                    anyhow::ensure!(
                        reason.chars().count() <= most as usize,
                        "the reason may be at most {most} characters"
                    );
                    (
                        listing,
                        crate::admin::hide_listing(&pool, &config, Actor::Cli, listing, &reason)
                            .await?,
                    )
                }
                ListingCommand::Unhide { listing } => (
                    listing,
                    crate::admin::unhide_listing(&pool, &config, Actor::Cli, listing).await?,
                ),
            };
            if m.changed {
                println!(
                    "listing {listing} updated; {} chunk(s) queued, {} report(s) resolved",
                    m.queued.chunks.len(),
                    m.resolved_reports
                );
            } else {
                println!("listing {listing} already had that visibility");
            }
        }
        Command::Admin { command } => {
            let pool = db::connect(&config.database)
                .await
                .context("connecting to the database")?;
            return admin::run(&pool, &config, command).await;
        }
    }
    Ok(ExitCode::SUCCESS)
}

async fn connect_and_migrate(config: &Config) -> anyhow::Result<sqlx::PgPool> {
    let pool = db::connect(&config.database)
        .await
        .context("connecting to the database")?;
    db::migrate(&pool).await.context("running migrations")?;
    Ok(pool)
}

fn describe(b: tiles_core::grid::WorldBounds) -> String {
    format!(
        "x {}..={}, y {}..={} ({} × {})",
        b.min_x(),
        b.max_x(),
        b.min_y(),
        b.max_y(),
        b.width(),
        b.height()
    )
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};

    use super::*;

    #[derive(Debug, Parser)]
    struct Cli {
        #[command(subcommand)]
        command: Command,
    }

    #[test]
    fn cli_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn publish_takes_exactly_one_mode() {
        for args in [
            ["tiles", "admin", "publish", "--all", "--restore-missing"].as_slice(),
            ["tiles", "admin", "publish"].as_slice(),
        ] {
            assert!(Cli::try_parse_from(args).is_err(), "{args:?}");
        }
        assert!(Cli::try_parse_from(["tiles", "admin", "publish", "--restore-missing"]).is_ok());
    }
}
