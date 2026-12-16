//! `cms`: serve, migrate and seed.

use std::{path::PathBuf, time::Duration};

use anyhow::Context;
use clap::{Parser, Subcommand};
use cms::{
    app::{AppState, router},
    config::{Config, LogFormat},
    internal, jobs, migrate, seed,
};
use sqlx::postgres::PgPoolOptions;
use tracing_subscriber::EnvFilter;
use uuid::Uuid;

#[derive(Parser)]
#[command(name = "cms", about = "The content service (CMS)")]
struct Cli {
    /// Optional TOML file layered over the compiled-in defaults.
    #[arg(long, env = "CMS_CONFIG", global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serve the API on `server.bind`.
    Serve,
    /// Apply pending migrations and exit.
    Migrate,
    /// Load the showcase content (cms/server/seed/) and publish it, and the first wording of every
    /// message (messaging/server/copy/). What already exists is left alone unless --overwrite.
    Seed {
        #[arg(long)]
        overwrite: bool,
    },
    /// Publishes `document.saved` again for documents (recovery: an app lost events or was rebuilt).
    /// The running server delivers them.
    Resend {
        /// Only this document.
        #[arg(long)]
        document: Option<Uuid>,
        /// Only documents of this template (e.g. baldosa.ad).
        #[arg(long)]
        template: Option<String>,
        /// Only documents of the templates this app receives (`apps.<app>.templates`), e.g.
        /// messaging after its database was rebuilt.
        #[arg(long)]
        app: Option<String>,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let config = Config::load(cli.config.as_deref())?;
    let filter = EnvFilter::try_new(&config.log.filter).unwrap_or_else(|_| EnvFilter::new("info"));
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    match config.log.format {
        LogFormat::Json => builder.json().init(),
        LogFormat::Pretty => builder.init(),
    }
    let db = PgPoolOptions::new()
        .max_connections(config.database.max_connections)
        .acquire_timeout(Duration::from_secs(config.database.acquire_timeout_secs))
        .connect(&config.database.url)
        .await
        .context("connecting to the database")?;
    match cli.command {
        Command::Migrate => {
            migrate(&db).await?;
            tracing::info!("migrations applied");
        }
        Command::Seed { overwrite } => {
            migrate(&db).await?;
            let report = seed::run(&db, &config, overwrite).await?;
            println!("{report}");
            let state = AppState::new(config, db)?;
            let report = seed::copies(&state, overwrite).await?;
            println!("{report} (message wording)");
        }
        Command::Resend {
            document,
            template,
            app,
        } => {
            migrate(&db).await?;
            let of_app: Option<Vec<String>> = match &app {
                None => None,
                Some(a) => Some(
                    config
                        .apps
                        .get(a)
                        .with_context(|| format!("no [apps.{a}] in the configuration"))?
                        .templates
                        .clone(),
                ),
            };
            let state = AppState::new(config, db)?;
            let ids = sqlx::query_scalar!(
                "SELECT id FROM documents
                 WHERE ($1::uuid IS NULL OR id = $1) AND ($2::text IS NULL OR template = $2)
                   AND ($3::text[] IS NULL OR template = ANY($3))
                 ORDER BY id",
                document,
                template,
                of_app.as_deref()
            )
            .fetch_all(&state.db)
            .await?;
            let mut tx = state.db.begin().await?;
            for id in &ids {
                jobs::republish(
                    &mut tx,
                    &state.publisher,
                    &state.config,
                    &state.templates,
                    *id,
                )
                .await
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            }
            tx.commit().await?;
            println!("published document.saved for {} documents", ids.len());
        }
        Command::Serve => serve(config, db).await?,
    }
    Ok(())
}

async fn serve(config: Config, db: sqlx::PgPool) -> anyhow::Result<()> {
    if config.database.migrate_on_start {
        migrate(&db).await.context("migrations")?;
    }
    for app in config.disconnected_apps() {
        tracing::warn!(%app, "app not connected (no secret, or a development one in production): no events, no internal calls");
    }
    let state = AppState::new(config, db.clone()).context("templates")?;
    let bus = jobs::build(
        db,
        state.config.clone(),
        state.templates.clone(),
        state.buckets.clone(),
    )
    .await
    .context("building the bus")?;
    let bind = state.config.server.bind.clone();
    let internal_bind = state.config.internal.bind.clone();
    let public = tokio::net::TcpListener::bind(&bind)
        .await
        .with_context(|| format!("binding {bind}"))?;
    let (stop, _) = tokio::sync::watch::channel(false);
    let mut tasks = tokio::task::JoinSet::new();
    let bus_stop = stop.subscribe();
    tasks.spawn(async move {
        bus.run(bus_stop).await;
        Ok::<(), std::io::Error>(())
    });
    if !internal_bind.is_empty() {
        let listener = tokio::net::TcpListener::bind(&internal_bind)
            .await
            .with_context(|| format!("binding {internal_bind}"))?;
        let mut s = stop.subscribe();
        let app = internal::router(state.clone());
        tasks.spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = s.wait_for(|v| *v).await;
                })
                .await
        });
    }
    tracing::info!(%bind, %internal_bind, "cms listening");
    let mut s = stop.subscribe();
    tasks.spawn(async move {
        axum::serve(public, router(state))
            .with_graceful_shutdown(async move {
                let _ = s.wait_for(|v| *v).await;
            })
            .await
    });
    shutdown().await;
    let _ = stop.send(true);
    while let Some(r) = tasks.join_next().await {
        r??;
    }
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
