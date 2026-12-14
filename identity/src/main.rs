//! `identity`: serve, migrate, keygen and user administration.

use std::{path::PathBuf, sync::Arc, time::Duration};

use anyhow::Context;
use clap::{Parser, Subcommand};
use identity::{
    app::{AppState, internal_router, public_router},
    config::{Config, LogFormat},
    events::{CreatedBy, Origin},
    google::HttpGoogle,
    people, repo,
    signing::{self, Signer},
};
use sqlx::postgres::PgPoolOptions;
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(
    name = "identity",
    about = "Platform single sign-on and identity service"
)]
struct Cli {
    /// Optional TOML file layered over the compiled-in defaults.
    #[arg(long, env = "IDENTITY_CONFIG", global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serve the public (/auth) and internal (/verify, /internal) listeners.
    Serve,
    /// Apply pending migrations and exit.
    Migrate,
    /// Print a new Ed25519 signing key (IDENTITY_SIGNING__PRIVATE_KEY) and its public key.
    Keygen,
    /// Suspend a user by email (ends every session).
    Suspend { email: String },
    /// Restore a suspended user by email.
    Restore { email: String },
    /// Create a person by email before they sign in (ADR-0031), as `invited`; their first sign-in with
    /// that verified email claims the row. Prints their id. Sends nothing by itself: messaging reacts
    /// to `user.created`.
    Invite {
        email: String,
        #[arg(long)]
        name: Option<String>,
        /// `imported` instead of `invited` (from a list whose consent is recorded elsewhere).
        #[arg(long)]
        imported: bool,
    },
    /// Erase a person who never signed in (refuses anyone who did); subscribers are told `user.erased`.
    Erase { email: String },
    /// Grant a role defined under [roles] (`member`, `admin`, `cms.editor`…) to a user by email
    /// (ADR-0023). Running services see it within limits.verify_cache_secs.
    Grant { email: String, role: String },
    /// Revoke a role from a user by email.
    Revoke { email: String, role: String },
    /// Without an email: every role and its permissions. With one: that user's roles and what they
    /// grant in each app.
    Roles { email: Option<String> },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    if let Command::Keygen = cli.command {
        let private = signing::generate_private_key()?;
        println!("IDENTITY_SIGNING__PRIVATE_KEY={private}");
        println!("# public key (for signing.previous_public_keys after the next rotation):");
        println!("# {}", signing::public_key_of(&private)?);
        return Ok(());
    }
    let config = Config::load(cli.config.as_deref())?;
    init_tracing(&config);
    let db = PgPoolOptions::new()
        .max_connections(config.database.max_connections)
        .acquire_timeout(Duration::from_secs(config.database.acquire_timeout_secs))
        .connect(&config.database.url)
        .await
        .context("connecting to the database")?;
    let publisher = bus::Publisher::new(config.limits.bus.clone());
    match cli.command {
        Command::Migrate => {
            identity::migrate(&db).await?;
            tracing::info!("migrations applied");
        }
        Command::Suspend { email } => report(
            repo::set_status_by_email(&db, &publisher, &email, "suspended").await?,
            "suspended",
        ),
        Command::Restore { email } => report(
            repo::set_status_by_email(&db, &publisher, &email, "active").await?,
            "restored",
        ),
        Command::Invite {
            email,
            name,
            imported,
        } => {
            let origin = if imported {
                Origin::Imported
            } else {
                Origin::Invited
            };
            let c = people::create(
                &db,
                &publisher,
                &config,
                &email,
                name.as_deref(),
                origin,
                CreatedBy {
                    app: identity::admin::APP,
                    user: None,
                },
            )
            .await?;
            match (c.created, c.user.first_sign_in_at) {
                (true, _) => println!("created {} ({})", c.user.id, origin.as_str()),
                (false, Some(_)) => println!("already a member: {}", c.user.id),
                (false, None) => println!("already created, not signed in yet: {}", c.user.id),
            }
        }
        Command::Erase { email } => {
            let mut conn = db.acquire().await?;
            match repo::user_by_email(&mut conn, &email).await? {
                None => println!("no user with that email"),
                Some(u) if u.first_sign_in_at.is_some() => {
                    anyhow::bail!(
                        "{} has signed in; only people who never did can be erased",
                        u.id
                    )
                }
                Some(u) => {
                    if people::erase(&db, &publisher, u.id).await? {
                        println!("erased {}", u.id);
                    } else {
                        println!("{} could not be erased (signed in meanwhile?)", u.id);
                    }
                }
            }
        }
        Command::Grant { email, role } => {
            anyhow::ensure!(
                config.roles.contains_key(&role),
                "no role {role:?} in the configuration; `identity roles` lists them"
            );
            report(
                repo::grant_role(&db, &email, &role, "cli").await?,
                &format!("granted {role} to"),
            );
        }
        Command::Revoke { email, role } => {
            if repo::revoke_role(&db, &email, &role).await? {
                println!("revoked {role}");
            } else {
                println!("no user with that email has {role}");
            }
        }
        Command::Roles { email: None } => {
            for (name, role) in &config.roles {
                let default = if config.default_roles.contains(name) {
                    " (default)"
                } else {
                    ""
                };
                println!("{name}{default}: {}", role.description);
                println!("    {}", role.permissions.join(", "));
            }
        }
        Command::Roles { email: Some(email) } => match repo::roles_by_email(&db, &email).await? {
            Some((id, roles)) if roles.is_empty() => println!("user {id} has no roles"),
            Some((id, roles)) => {
                println!("user {id}: {}", roles.join(", "));
                for app in config.apps.keys() {
                    let p = config.permissions_for(&roles, app);
                    if !p.is_empty() {
                        println!("    {app}: {}", p.join(", "));
                    }
                }
            }
            None => println!("no user with that email"),
        },
        Command::Serve => serve(config, db).await?,
        Command::Keygen => {}
    }
    Ok(())
}

fn report(id: Option<uuid::Uuid>, what: &str) {
    match id {
        Some(id) => println!("{what} user {id}"),
        None => println!("no user with that email"),
    }
}

fn init_tracing(config: &Config) {
    let filter = EnvFilter::try_new(&config.log.filter).unwrap_or_else(|_| EnvFilter::new("info"));
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    match config.log.format {
        LogFormat::Json => builder.json().init(),
        LogFormat::Pretty => builder.init(),
    }
}

async fn serve(config: Config, db: sqlx::PgPool) -> anyhow::Result<()> {
    if config.database.migrate_on_start {
        identity::migrate(&db).await.context("migrations")?;
    }
    let signer = Signer::from_config(&config.signing)?;
    let google = Arc::new(HttpGoogle::new(&config.google)?);
    let bind = config.server.bind.clone();
    let internal_bind = config.server.internal_bind.clone();
    if !config.google.is_configured() {
        tracing::warn!("google.client_id / client_secret unset: Google sign-in is not offered");
    }
    let state = AppState::new(config, db.clone(), signer, google);
    let bus = identity::jobs::build(db, state.config.clone())
        .await
        .context("building the bus")?;
    let (stop, _) = tokio::sync::watch::channel(false);
    let bus_task = tokio::spawn(bus.run(stop.subscribe()));
    let public = tokio::net::TcpListener::bind(&bind)
        .await
        .with_context(|| format!("binding {bind}"))?;
    let internal = tokio::net::TcpListener::bind(&internal_bind)
        .await
        .with_context(|| format!("binding {internal_bind}"))?;
    tracing::info!(%bind, %internal_bind, "identity listening");
    let a = axum::serve(public, public_router(state.clone())).with_graceful_shutdown(shutdown());
    let b = axum::serve(internal, internal_router(state)).with_graceful_shutdown(shutdown());
    let served = tokio::try_join!(async { a.await }, async { b.await });
    let _ = stop.send(true);
    let _ = bus_task.await;
    served?;
    Ok(())
}

async fn shutdown() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { () = ctrl_c => {}, () = term => {} }
}
