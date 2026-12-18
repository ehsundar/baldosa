//! `baldosa cms …`: the CMS's commands (kit/docs/app-template.md §3).

use std::process::ExitCode;

use anyhow::Context;
use clap::Subcommand;
use uuid::Uuid;

use crate::{app::AppState, config::Config, jobs, migrate, seed};

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Apply pending migrations (the CMS's and the bus's) and exit.
    Migrate,
    /// Load the showcase content (cms/server/seed/) and publish it, and the first wording of every
    /// message (messaging/server/copy/). What already exists is left alone unless --overwrite.
    Seed {
        #[arg(long)]
        overwrite: bool,
    },
    /// Publishes `document.saved` again for documents (recovery: an app lost events or was rebuilt).
    /// The running CMS delivers them.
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

pub async fn run(config: Config, command: Command) -> anyhow::Result<ExitCode> {
    let db = crate::connect(&config).await?;
    match command {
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
    }
    Ok(ExitCode::SUCCESS)
}
