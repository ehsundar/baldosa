//! The `publish_jobs` outbox (`tiles/docs/published-content.md` §5.1).

use std::{fmt, str::FromStr};

use sqlx::{PgConnection, PgExecutor};
use time::OffsetDateTime;

/// What a job publishes. Keys: `world` → `""`, `chunk` → `"cx,cy"`, listings → the listing uuid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum JobKind {
    World,
    Chunk,
    Listing,
    UnpublishListing,
    /// Delete `i/{image}/` from the public bucket (moderation, user deletion).
    PurgeImage,
}

impl JobKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::World => "world",
            Self::Chunk => "chunk",
            Self::Listing => "listing",
            Self::UnpublishListing => "unpublish_listing",
            Self::PurgeImage => "purge_image",
        }
    }
}

impl fmt::Display for JobKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for JobKind {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "world" => Ok(Self::World),
            "chunk" => Ok(Self::Chunk),
            "listing" => Ok(Self::Listing),
            "unpublish_listing" => Ok(Self::UnpublishListing),
            "purge_image" => Ok(Self::PurgeImage),
            other => Err(format!("unknown publish job kind {other:?}")),
        }
    }
}

/// A claimed job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub id: i64,
    pub kind: String,
    pub key: String,
    pub attempts: i32,
}

/// Queues one job. Call inside the transaction that made the change.
pub async fn enqueue(db: impl PgExecutor<'_>, kind: JobKind, key: &str) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO publish_jobs (kind, key) VALUES ($1, $2)",
        kind.as_str(),
        key
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Queues many jobs of one kind in a single statement.
pub async fn enqueue_many(
    db: impl PgExecutor<'_>,
    kind: JobKind,
    keys: &[String],
) -> Result<(), sqlx::Error> {
    if keys.is_empty() {
        return Ok(());
    }
    sqlx::query!(
        "INSERT INTO publish_jobs (kind, key) SELECT $1, k FROM UNNEST($2::text[]) AS k",
        kind.as_str(),
        keys
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Claims up to `limit` due jobs, oldest first, skipping rows another publisher holds. The rows stay
/// locked until the caller's transaction ends.
pub async fn claim(conn: &mut PgConnection, limit: i64) -> Result<Vec<Job>, sqlx::Error> {
    sqlx::query_as!(
        Job,
        "SELECT id, kind, key, attempts FROM publish_jobs
         WHERE run_after <= now()
         ORDER BY id
         LIMIT $1
         FOR UPDATE SKIP LOCKED",
        limit
    )
    .fetch_all(conn)
    .await
}

/// Removes finished jobs.
pub async fn complete(conn: &mut PgConnection, ids: &[i64]) -> Result<(), sqlx::Error> {
    if ids.is_empty() {
        return Ok(());
    }
    sqlx::query!("DELETE FROM publish_jobs WHERE id = ANY($1)", ids)
        .execute(conn)
        .await?;
    Ok(())
}

/// Records a failure: `attempts + 1`, `last_error`, and the next attempt after
/// `base × 2^(attempts − 1)` seconds, capped at `max` seconds.
pub async fn fail(
    conn: &mut PgConnection,
    ids: &[i64],
    error: &str,
    base_secs: u64,
    max_secs: u64,
) -> Result<(), sqlx::Error> {
    if ids.is_empty() {
        return Ok(());
    }
    // u64 → f64 is exact for any sensible back-off (< 2^53 s).
    #[allow(clippy::cast_precision_loss)]
    let (base, max) = (base_secs as f64, max_secs as f64);
    sqlx::query!(
        "UPDATE publish_jobs
         SET attempts = attempts + 1,
             last_error = $2,
             run_after = now() + make_interval(secs => LEAST($4::float8, $3::float8 * power(2, LEAST(attempts, 62))))
         WHERE id = ANY($1)",
        ids,
        error,
        base,
        max
    )
    .execute(conn)
    .await?;
    Ok(())
}

/// When the next pending job becomes due (`None` if the queue is empty).
pub async fn next_due(db: impl PgExecutor<'_>) -> Result<Option<OffsetDateTime>, sqlx::Error> {
    sqlx::query_scalar!("SELECT MIN(run_after) FROM publish_jobs")
        .fetch_one(db)
        .await
}

/// Queue health for `baldosa tiles admin publish --status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueStatus {
    pub pending: i64,
    pub failing: i64,
    pub max_attempts: i32,
    pub oldest: Option<OffsetDateTime>,
    pub last_error: Option<String>,
}

pub async fn status(db: impl PgExecutor<'_>) -> Result<QueueStatus, sqlx::Error> {
    let row = sqlx::query!(
        r#"SELECT
             COUNT(*) AS "pending!",
             COUNT(*) FILTER (WHERE attempts > 0) AS "failing!",
             COALESCE(MAX(attempts), 0) AS "max_attempts!",
             MIN(created_at) AS oldest,
             (SELECT last_error FROM publish_jobs WHERE last_error IS NOT NULL
              ORDER BY id DESC LIMIT 1) AS last_error
           FROM publish_jobs"#
    )
    .fetch_one(db)
    .await?;
    Ok(QueueStatus {
        pending: row.pending,
        failing: row.failing,
        max_attempts: row.max_attempts,
        oldest: row.oldest,
        last_error: row.last_error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_round_trip() {
        for k in [
            JobKind::World,
            JobKind::Chunk,
            JobKind::Listing,
            JobKind::UnpublishListing,
        ] {
            assert_eq!(k.as_str().parse::<JobKind>(), Ok(k));
        }
        assert!("nope".parse::<JobKind>().is_err());
    }
}
