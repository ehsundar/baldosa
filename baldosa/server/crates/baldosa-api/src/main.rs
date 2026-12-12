//! `baldosa`: the API server and its operational subcommands.
//!
//! ```text
//! baldosa [--config FILE] [serve]        run the API (default)
//! baldosa migrate                        apply pending migrations and exit
//! baldosa gen-contracts [--check]        write (or verify) contracts/
//! baldosa seed [--reset]                 demo world for local development
//! baldosa admin publish [--all|--restore-missing|--status]  publisher queue and rebuilds
//! baldosa admin world [show|grow …]       world bounds
//! baldosa admin grant --email E --amount N --memo M   coins from the mint
//! baldosa admin voucher create|list|disable           vouchers
//! baldosa admin user show|suspend|reactivate USER     users (email or id)
//! baldosa admin media cleanup|process          media upkeep
//! baldosa admin check-ledger             verify the balance invariant (exit 1 on violation)
//! baldosa admin listing hide|unhide ID   listing moderation
//! baldosa admin sweep                    one rental sweeper pass
//! ```

mod cli_admin;

use std::{path::PathBuf, process::ExitCode};

use anyhow::Context;
use baldosa_api::{
    app, auth,
    coins::Actor,
    config::Config,
    contracts, db,
    media::{cleanup::Cleanup, worker::Worker},
    publisher::{self, Publisher},
    rentals,
    repo::{publish_jobs, world},
    seed::{self, SeedOptions},
    storage::Storage,
    telemetry,
};
use baldosa_core::grid::Edge;
use clap::{Args, Parser, Subcommand};
use tokio::{net::TcpListener, sync::watch};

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
    /// Admin operations for scripting and emergencies (docs/06-api.md §4).
    Admin {
        #[command(subcommand)]
        command: AdminCommand,
    },
}

#[derive(Debug, Args)]
struct SeedArgs {
    /// Remove existing seed users (and everything they own) first.
    #[arg(long)]
    reset: bool,
    /// World width in tiles (docs/10-development.md §6).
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
enum AdminCommand {
    /// Grant coins from the mint to a member, with a memo shown in their wallet.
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
    /// Voucher management.
    Voucher {
        #[command(subcommand)]
        command: VoucherCommand,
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
    /// Media upkeep: run the cleanup now, or process queued images (`docs/08-media-pipeline.md`).
    Media {
        #[command(subcommand)]
        command: MediaCommand,
    },
    /// Drain the publisher queue; `--all` rebuilds every bucket object from the database.
    Publish {
        /// Republish everything under new chunk versions and listing revisions (after a document
        /// schema change or a new BUI major version).
        #[arg(long, conflicts_with_all = ["status", "restore_missing"])]
        all: bool,
        /// After a bucket accident: write the current documents whose keys are missing (HEAD before
        /// PUT), then world.json. Existing keys are never rewritten.
        #[arg(long, conflicts_with = "status")]
        restore_missing: bool,
        /// Show the queue (pending, failing, oldest job, last error) and exit.
        #[arg(long)]
        status: bool,
    },
    /// Verify the ledger: postings sum to zero, balances equal their postings, no negative member
    /// balance, voucher counts match. Exits 1 on any violation.
    CheckLedger,
    /// Move Baldosa's coins into the platform wallet (ADR-0026): import every member transfer and
    /// voucher into the store, then compare every balance and the wallet's own check. Exits 1 on any
    /// difference. Safe to re-run. Switch `store.wallet` to `store` only after it succeeds.
    MigrateLedger {
        /// Check Baldosa's ledger and report what would be sent, without calling the store.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Debug, Subcommand)]
enum MediaCommand {
    /// Run the daily cleanup once (expired uploads, unused images, orphans, superseded documents).
    Cleanup,
    /// Process every queued image now (the worker inside `serve` normally does this).
    Process,
}

#[derive(Debug, Subcommand)]
enum VoucherCommand {
    /// Create a voucher; prints its code.
    Create {
        #[arg(long)]
        amount: i64,
        /// Maximum redemptions (one per member).
        #[arg(long, default_value_t = 1)]
        max: i32,
        /// Last valid day, YYYY-MM-DD (UTC); no expiry when omitted.
        #[arg(long, value_name = "YYYY-MM-DD")]
        expires: Option<String>,
        /// Use this code instead of a generated WORD-WORD-NNNN.
        #[arg(long)]
        code: Option<String>,
        /// Admin-only note ("family", "work").
        #[arg(long)]
        note: Option<String>,
    },
    /// List vouchers, newest first.
    List,
    /// Disable a voucher (by code or id).
    Disable { voucher: String },
}

#[derive(Debug, Subcommand)]
enum UserCommand {
    /// Show role, status and balance.
    Show { user: String },
    /// Suspend: sign out everywhere, block sign-in, take their tiles off the wall.
    Suspend { user: String },
    /// Reactivate a suspended user.
    #[command(alias = "reinstate")]
    Reactivate { user: String },
}

#[derive(Debug, Subcommand)]
enum ListingCommand {
    /// Hide a listing: it leaves the wall and its open reports are resolved.
    Hide { listing: uuid::Uuid },
    /// Unhide a listing: it returns under a new revision.
    Unhide { listing: uuid::Uuid },
}

#[derive(Debug, Subcommand)]
enum WorldCommand {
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
        Command::Seed(args) => {
            let config = load_config(cli.config)?;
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
                "published {} objects from {} jobs: {}/{}",
                report.publish.objects,
                report.publish.claimed,
                config.public.cdn_base_url.trim_end_matches('/'),
                baldosa_api::published::WORLD_KEY
            );
        }
        Command::Admin {
            command:
                AdminCommand::Publish {
                    all,
                    restore_missing,
                    status,
                },
        } => {
            let config = load_config(cli.config)?;
            let pool = db::connect(&config.database)
                .await
                .context("connecting to the database")?;
            if status {
                print_queue_status(&pool).await?;
                return Ok(ExitCode::SUCCESS);
            }
            world::ensure_from_config(&pool, &config).await?;
            let store = Storage::new(&config.storage).public();
            if all {
                let queued = publisher::enqueue_full_rebuild(&pool, &store).await?;
                println!("queued {queued} jobs for a full rebuild");
            }
            let publisher = Publisher::new(pool.clone(), store, &config);
            if restore_missing {
                let restored = publisher.restore_missing().await?;
                println!(
                    "restored {} missing objects (world.json included)",
                    restored.objects
                );
            }
            let report = publisher.drain().await?;
            println!(
                "published {} objects; {} jobs completed, {} failed",
                report.objects, report.completed, report.failed
            );
            if publish_jobs::status(&pool).await?.failing > 0 {
                print_queue_status(&pool).await?;
                return Ok(ExitCode::FAILURE);
            }
        }
        Command::Admin {
            command: AdminCommand::World { command },
        } => {
            let config = load_config(cli.config)?;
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
                    baldosa_api::admin::grow_world(&pool, &config, Actor::Cli, &growth).await?;
                println!(
                    "grew the world from {} to {}; world.json is republished by the running \
                     publisher (or `baldosa admin publish`)",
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
            command: AdminCommand::Media { command },
        } => {
            let config = load_config(cli.config)?;
            let pool = db::connect(&config.database)
                .await
                .context("connecting to the database")?;
            let storage = Storage::new(&config.storage);
            match command {
                MediaCommand::Cleanup => {
                    let report = Cleanup::new(pool, storage.private(), storage.public(), &config)
                        .run_once(time::OffsetDateTime::now_utc())
                        .await?;
                    println!("{report:?}");
                }
                MediaCommand::Process => {
                    let done = Worker::new(pool, storage.private(), storage.public(), &config)
                        .drain()
                        .await?;
                    for (id, outcome) in done {
                        println!("{id}: {outcome:?}");
                    }
                }
            }
        }
        Command::Admin {
            command: AdminCommand::Sweep,
        } => {
            let config = load_config(cli.config)?;
            let pool = db::connect(&config.database)
                .await
                .context("connecting to the database")?;
            let s = rentals::sweep(&pool, time::OffsetDateTime::now_utc()).await?;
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
            let config = load_config(cli.config)?;
            let pool = db::connect(&config.database)
                .await
                .context("connecting to the database")?;
            let (listing, m) = match command {
                ListingCommand::Hide { listing } => (
                    listing,
                    baldosa_api::admin::hide_listing(&pool, Actor::Cli, listing).await?,
                ),
                ListingCommand::Unhide { listing } => (
                    listing,
                    baldosa_api::admin::unhide_listing(&pool, Actor::Cli, listing).await?,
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
            let config = load_config(cli.config)?;
            let pool = db::connect(&config.database)
                .await
                .context("connecting to the database")?;
            return cli_admin::run(&pool, &config, command).await;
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

fn describe(b: baldosa_core::grid::WorldBounds) -> String {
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

async fn print_queue_status(pool: &sqlx::PgPool) -> anyhow::Result<()> {
    let s = publish_jobs::status(pool).await?;
    let oldest = s.oldest.map_or_else(|| "-".to_owned(), |t| t.to_string());
    println!(
        "publish queue: {} pending, {} failing (max attempts {}), oldest {oldest}",
        s.pending, s.failing, s.max_attempts
    );
    if let Some(err) = s.last_error {
        println!("last error: {err}");
    }
    Ok(())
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
    // Removing an email from auth.admin_emails demotes at once (sessions also re-check it).
    auth::sync_roles(&pool, &config)
        .await
        .context("syncing admin roles")?;
    if world::ensure_from_config(&pool, &config).await? {
        tracing::info!("created the initial world");
    }
    let (stop_publisher, shutdown) = watch::channel(false);
    let publisher = config.publisher.enabled.then(|| {
        let store = Storage::new(&config.storage).public();
        tokio::spawn(Publisher::new(pool.clone(), store, &config).run(shutdown))
    });
    // The bus runs the sweepers (and any other subscription) as schedules: baldosa_api::jobs.
    let bus = baldosa_api::jobs::build(pool.clone(), &config)
        .await
        .context("declaring the bus's subscriptions and schedules")?;
    let bus = tokio::spawn(bus.run(stop_publisher.subscribe()));
    let storage = Storage::new(&config.storage);
    let image_worker = config.media.worker_enabled.then(|| {
        tokio::spawn(
            Worker::new(pool.clone(), storage.private(), storage.public(), &config)
                .run(stop_publisher.subscribe()),
        )
    });
    let media_cleanup = config.media.cleanup_enabled.then(|| {
        tokio::spawn(
            Cleanup::new(pool.clone(), storage.private(), storage.public(), &config)
                .run(stop_publisher.subscribe()),
        )
    });
    let bind = config.server.bind.clone();
    if config.dev_auth {
        tracing::warn!(
            "dev_auth (local development tools) is enabled: never do this in production"
        );
    }
    let internal_bind = config.store.internal_listen.clone();
    // A misconfigured store link or wallet never stops Baldosa: it is logged here (and shown on
    // `/admin/wallet`), and only what needs it fails when called.
    let store_enabled = config.store_listener_enabled();
    if config.store.enabled() {
        for problem in config.store_problems().link {
            tracing::error!(%problem, "store link misconfigured: not listening for the store");
        }
    }
    for problem in config.wallet_problems() {
        tracing::error!(%problem, "store wallet misconfigured: coin payments, balances and grants will fail");
    }
    let state = app::AppState::new(pool, config)?;
    // The store's calls (docs/20-store-contract.md) arrive on a separate loopback listener that the
    // gateway never routes. With no `store.secret` the store link is off and nothing listens.
    let internal = if store_enabled {
        let internal_listener = TcpListener::bind(&internal_bind)
            .await
            .with_context(|| format!("binding the store listener {internal_bind}"))?;
        tracing::info!(addr = %internal_listener.local_addr()?, "store listener");
        let mut stop_internal = stop_publisher.subscribe();
        Some(tokio::spawn(
            axum::serve(internal_listener, baldosa_api::store::router(state.clone()))
                .with_graceful_shutdown(async move {
                    // Ends with `serve` (the sender is dropped or set at shutdown).
                    let _ = stop_internal.wait_for(|stop| *stop).await;
                })
                .into_future(),
        ))
    } else {
        tracing::info!("store link off: no store listener");
        None
    };
    let router = app::router(state)?;
    let listener = TcpListener::bind(&bind)
        .await
        .with_context(|| format!("binding {bind}"))?;
    tracing::info!(addr = %listener.local_addr()?, "listening");
    // Connection info gives handlers the peer address (rate limits per client address).
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    // The receiver may already be gone if the publisher task ended; nothing to stop then.
    let _ = stop_publisher.send(true);
    if let Some(internal) = internal {
        match internal.await {
            Ok(Err(err)) => tracing::error!(%err, "store listener failed"),
            Err(err) => tracing::error!(%err, "store listener task failed"),
            Ok(Ok(())) => {}
        }
    }
    if let Err(err) = bus.await {
        tracing::error!(%err, "bus task failed");
    }
    if let Some(task) = publisher
        && let Err(err) = task.await
    {
        tracing::error!(%err, "publisher task failed");
    }
    for task in [image_worker, media_cleanup].into_iter().flatten() {
        if let Err(err) = task.await {
            tracing::error!(%err, "media task failed");
        }
    }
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
    fn publish_modes_exclude_each_other() {
        for args in [
            ["baldosa", "admin", "publish", "--all", "--restore-missing"],
            ["baldosa", "admin", "publish", "--all", "--status"],
            [
                "baldosa",
                "admin",
                "publish",
                "--restore-missing",
                "--status",
            ],
        ] {
            assert!(Cli::try_parse_from(args).is_err(), "{args:?}");
        }
        assert!(Cli::try_parse_from(["baldosa", "admin", "publish", "--restore-missing"]).is_ok());
    }

    #[test]
    fn serve_is_the_default() {
        let cli = Cli::try_parse_from(["baldosa"]).unwrap();
        assert!(cli.command.is_none());
    }
}
