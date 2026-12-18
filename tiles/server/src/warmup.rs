//! One-off start-up tasks for a deploy that changes what is already in the buckets. Each runs once:
//! `serve` calls [`run`] before the bus and the publisher start, and a task that finished is recorded
//! in `warmups` and never runs again. A failed task is logged and tried again at the next start;
//! Baldosa serves meanwhile.
//!
//! To retire a task once every environment has run it, delete its entry from [`TASKS`] (and this
//! module with its call in `serve` when the list is empty). The `warmups` table can stay.

use sqlx::PgPool;

use crate::{
    publisher,
    storage::{ObjectStore, S3Bucket},
};

/// The tasks, in order.
const TASKS: &[&str] = &[ADS_FROM_THE_CMS];

/// ADR-0029 (migration 0026): listings and their pictures were dropped; ads now come from the CMS.
/// Rebuilds every chunk and `world.json` without them, then deletes the old listing documents
/// (`l/`) and tile pictures (`i/`) from the public bucket and the old uploads (`incoming/`,
/// `originals/`) from the private one. The CMS keeps its own objects under `cms/`.
const ADS_FROM_THE_CMS: &str = "2026-12-ads-from-the-cms";

/// Runs every task not yet recorded as done.
pub async fn run(pool: &PgPool, public: &S3Bucket, private: &S3Bucket) {
    for name in TASKS {
        match done(pool, name).await {
            Ok(true) => continue,
            Ok(false) => {}
            Err(err) => {
                tracing::warn!(task = name, %err, "cannot read the warm-up record: skipping");
                continue;
            }
        }
        let result = match *name {
            ADS_FROM_THE_CMS => ads_from_the_cms(pool, public, private).await,
            _ => Ok(()),
        };
        match result {
            Ok(()) => match record(pool, name).await {
                Ok(()) => tracing::info!(task = name, "warm-up done"),
                Err(err) => tracing::warn!(task = name, %err, "warm-up done but not recorded"),
            },
            Err(err) => {
                tracing::error!(task = name, error = %err, "warm-up failed; retried at the next start")
            }
        }
    }
}

async fn done(pool: &PgPool, name: &str) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM warmups WHERE name = $1) AS "e!""#,
        name
    )
    .fetch_one(pool)
    .await
}

async fn record(pool: &PgPool, name: &str) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO warmups (name) VALUES ($1) ON CONFLICT (name) DO NOTHING",
        name
    )
    .execute(pool)
    .await?;
    Ok(())
}

async fn ads_from_the_cms(
    pool: &PgPool,
    public: &S3Bucket,
    private: &S3Bucket,
) -> anyhow::Result<()> {
    let queued = publisher::enqueue_full_rebuild(pool, public).await?;
    tracing::info!(queued, "warm-up: queued a full rebuild of the wall");
    for prefix in ["l/", "i/"] {
        public.delete_prefix(prefix).await?;
    }
    for prefix in ["incoming/", "originals/"] {
        private.delete_prefix(prefix).await?;
    }
    Ok(())
}
