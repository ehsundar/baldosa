//! `[bus]` and `[limits.bus]`: every number the bus uses comes from the app's configuration
//! (`tiles/docs/limits.md`) and the upkeep's from the `bus` app's; the crate has no defaults of its own.

use std::time::Duration;

use serde::Deserialize;

use crate::{Error, Retry};

/// How the bus runs (`[bus]` in the app's configuration).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Deliveries handled at once by this process.
    pub workers: u32,
    /// The beat: schedules, expired leases and wake-ups, in milliseconds.
    pub beat_ms: u64,
    /// A claimed delivery is not claimed again before this; a crashed worker's delivery is retried after.
    pub lease_secs: u64,
    /// A handler running longer is stopped and retried. Must be shorter than the lease.
    pub handler_timeout_secs: u64,
    /// Schedules fired per beat.
    pub batch_size: u32,
    /// Default retry policy of a subscription: `min(max, base × 2^(attempt − 1))` ± 20 %.
    pub retry_base_ms: u64,
    pub retry_max_ms: u64,
    pub max_attempts: u32,
}

/// The bus's upkeep, run once for the whole bus by the `bus` app (ADR-0034): expired leases and old
/// rows (`[bus.upkeep]` in the `bus` app's configuration).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpkeepConfig {
    /// How often expired leases are released, in milliseconds.
    pub beat_ms: u64,
    /// Finished messages, deliveries and attempts are kept this long (dead ones until handled), and
    /// the admin log too.
    pub retention_days: u32,
    /// How often old rows are pruned.
    pub prune_every_secs: u64,
    /// Messages pruned per run.
    pub batch_size: u32,
}

impl UpkeepConfig {
    /// Whether the configuration can work.
    pub fn validate(&self) -> Result<(), Error> {
        if self.beat_ms == 0
            || self.retention_days == 0
            || self.prune_every_secs == 0
            || self.batch_size == 0
        {
            return Err(Error::Config(
                "beat_ms, retention_days, prune_every_secs and batch_size must be positive".into(),
            ));
        }
        Ok(())
    }
}

/// Caps on what may be published (`[limits.bus]`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    /// Largest payload, in bytes of JSON.
    pub payload_bytes: usize,
    /// Largest headers object, in bytes of JSON.
    pub headers_bytes: usize,
    /// Longest topic, subscription or schedule name, in bytes.
    pub name_bytes: usize,
    /// Longest ordering key or dedup key, in bytes.
    pub key_bytes: usize,
    /// Longest error or skip reason kept on a delivery, in bytes (longer ones are cut).
    pub error_bytes: usize,
}

impl Config {
    /// Whether the configuration can work.
    pub fn validate(&self) -> Result<(), Error> {
        let bad = |m: &str| Err(Error::Config(m.to_owned()));
        if self.workers == 0 {
            return bad("workers must be positive");
        }
        if self.beat_ms == 0 {
            return bad("beat_ms must be positive");
        }
        if self.handler_timeout_secs == 0 || self.handler_timeout_secs >= self.lease_secs {
            return bad("handler_timeout_secs must be positive and shorter than lease_secs");
        }
        if self.batch_size == 0 {
            return bad("batch_size must be positive");
        }
        self.default_retry().validate()
    }

    /// The retry policy of subscriptions declared without one.
    pub fn default_retry(&self) -> Retry {
        Retry::exponential(
            Duration::from_millis(self.retry_base_ms),
            Duration::from_millis(self.retry_max_ms),
        )
        .max_attempts(self.max_attempts)
    }
}

impl Limits {
    pub fn validate(&self) -> Result<(), Error> {
        if self.payload_bytes == 0
            || self.headers_bytes == 0
            || self.name_bytes == 0
            || self.key_bytes == 0
            || self.error_bytes == 0
        {
            return Err(Error::Config(
                "every [limits.bus] cap must be positive".into(),
            ));
        }
        Ok(())
    }
}
