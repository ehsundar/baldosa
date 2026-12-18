//! The bus's upkeep (ADR-0034): what belongs to the whole bus rather than to one app, run once, by the
//! `bus` app (`baldosa serve bus`).
//!
//! - **Expired leases**, every `beat_ms`: a delivery whose worker died (still `running` after its lease)
//!   goes back to `failed` (or `dead`, out of attempts) with "lease expired" as the attempt's error.
//! - **Pruning**, every `prune_every_secs`: finished messages older than `retention_days` (with their
//!   deliveries and attempts) and old admin-log entries.
//!
//! Each run is one transaction holding `pg_try_advisory_xact_lock(hashtext('bus.upkeep'))`, so a second
//! `bus` process (a deploy's overlap) does nothing meanwhile. While no `bus` app runs, a crashed
//! worker's delivery stays `running` until it does, and nothing is pruned; everything else goes on.

use std::time::Duration;

use sqlx::PgPool;
use tokio::sync::watch;

use crate::{Error, UpkeepConfig};

/// The upkeep of the one bus.
#[derive(Debug, Clone)]
pub struct Upkeep {
    pool: PgPool,
    config: UpkeepConfig,
}

impl Upkeep {
    /// The upkeep on `pool` (migrated with [`crate::migrate`]); fails on a configuration that cannot work.
    pub fn new(pool: PgPool, config: UpkeepConfig) -> Result<Self, Error> {
        config.validate()?;
        Ok(Self { pool, config })
    }

    /// Releases expired leases and, with `prune`, prunes old rows; `false` when another process holds
    /// the upkeep. For tests and tools: [`Upkeep::run`] does this on its own.
    pub async fn once(&self, prune: bool) -> Result<bool, Error> {
        let mut tx = self.pool.begin().await?;
        let leader = sqlx::query_scalar!(
            r#"SELECT pg_try_advisory_xact_lock(hashtext('bus.upkeep')) AS "leader!""#
        )
        .fetch_one(&mut *tx)
        .await?;
        if !leader {
            return Ok(false);
        }
        release_leases(&mut tx).await?;
        if prune {
            prune_old(&self.config, &mut tx).await?;
        }
        tx.commit().await?;
        Ok(true)
    }

    /// Runs the upkeep until `shutdown` turns `true` (or its sender is dropped).
    pub async fn run(self, mut shutdown: watch::Receiver<bool>) {
        let mut tick = tokio::time::interval(Duration::from_millis(self.config.beat_ms));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let prune_every = Duration::from_secs(self.config.prune_every_secs);
        let mut last_prune: Option<tokio::time::Instant> = None;
        tracing::info!(
            retention_days = self.config.retention_days,
            "bus upkeep running"
        );
        loop {
            tokio::select! {
                _ = tick.tick() => {}
                r = shutdown.wait_for(|stop| *stop) => {
                    let _ = r;
                    break;
                }
            }
            let prune = last_prune.is_none_or(|t| t.elapsed() >= prune_every);
            match self.once(prune).await {
                Ok(true) if prune => last_prune = Some(tokio::time::Instant::now()),
                Ok(_) => {}
                Err(e) => tracing::warn!(error = %e, "bus upkeep failed"),
            }
        }
        tracing::info!("bus upkeep stopped");
    }
}

async fn release_leases(tx: &mut sqlx::PgConnection) -> Result<(), Error> {
    let released = sqlx::query!(
        r#"
        WITH expired AS (
            UPDATE bus.deliveries d SET
                status = CASE WHEN d.attempts >= s.max_attempts THEN 'dead' ELSE 'failed' END,
                next_attempt_at = now(),
                last_error = 'lease expired',
                locked_until = NULL, locked_by = NULL,
                finished_at = CASE WHEN d.attempts >= s.max_attempts THEN now() END
            FROM bus.subscriptions s
            WHERE s.name = d.subscription AND d.status = 'running' AND d.locked_until < now()
            RETURNING d.id, d.attempts
        )
        UPDATE bus.attempts a SET outcome = 'lease_expired', error = 'lease expired', finished_at = now()
        FROM expired e
        WHERE a.delivery_id = e.id AND a.n = e.attempts AND a.outcome IS NULL
        "#
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if released > 0 {
        tracing::warn!(released, "released deliveries whose lease expired");
    }
    Ok(())
}

async fn prune_old(config: &UpkeepConfig, tx: &mut sqlx::PgConnection) -> Result<(), Error> {
    let days = i32::try_from(config.retention_days).unwrap_or(i32::MAX);
    let batch = i64::from(config.batch_size);
    let messages = sqlx::query!(
        r#"
        DELETE FROM bus.messages WHERE id IN (
            SELECT m.id FROM bus.messages m
            WHERE m.published_at < now() - make_interval(days => $1)
              AND NOT EXISTS (
                  SELECT 1 FROM bus.deliveries d
                  WHERE d.message_id = m.id
                    AND (d.status NOT IN ('done', 'skipped')
                         OR d.finished_at >= now() - make_interval(days => $1)))
            LIMIT $2)
        "#,
        days,
        batch,
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    sqlx::query!(
        "DELETE FROM bus.admin_log WHERE at < now() - make_interval(days => $1)",
        days
    )
    .execute(&mut *tx)
    .await?;
    if messages > 0 {
        tracing::debug!(messages, "pruned old bus messages");
    }
    Ok(())
}
