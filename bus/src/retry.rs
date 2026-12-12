//! Retry policies: exponential back-off with jitter, and a cap on attempts.

use std::time::Duration;

use crate::Error;

/// How a subscription retries: `min(max, base × 2^(attempt − 1))` ± 20 % jitter, at most
/// `max_attempts` runs, then the delivery is dead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Retry {
    pub base: Duration,
    pub max: Duration,
    pub max_attempts: u32,
}

/// Jitter is ± this fraction of the back-off, in per cent.
const JITTER_PERCENT: u64 = 20;

impl Retry {
    /// Exponential back-off from `base` to `max`; set the attempts with [`Retry::max_attempts`].
    pub fn exponential(base: Duration, max: Duration) -> Self {
        Self {
            base,
            max,
            max_attempts: 1,
        }
    }

    #[must_use]
    pub fn max_attempts(mut self, n: u32) -> Self {
        self.max_attempts = n;
        self
    }

    pub fn validate(&self) -> Result<(), Error> {
        if self.base.is_zero() || self.max < self.base || self.max_attempts == 0 {
            return Err(Error::Config(
                "a retry policy needs base > 0, max ≥ base and max_attempts > 0".into(),
            ));
        }
        Ok(())
    }

    /// Wait before the next run after `attempt` (1-based) failed. The jitter is derived from `seed`
    /// (the delivery id), so it is spread across deliveries but reproducible.
    pub fn backoff(&self, attempt: u32, seed: i64) -> Duration {
        let base = u64::try_from(self.base.as_millis()).unwrap_or(u64::MAX);
        let max = u64::try_from(self.max.as_millis()).unwrap_or(u64::MAX);
        let shift = attempt.saturating_sub(1).min(62);
        let raw = base.saturating_mul(1u64 << shift).min(max);
        let spread = raw / 100 * JITTER_PERCENT;
        let r = splitmix64((seed as u64) ^ u64::from(attempt).rotate_left(32));
        let offset = if spread == 0 { 0 } else { r % (2 * spread + 1) };
        Duration::from_millis((raw - spread).saturating_add(offset))
    }
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_within_jitter_and_caps() {
        let r =
            Retry::exponential(Duration::from_secs(5), Duration::from_secs(60)).max_attempts(10);
        for seed in 0..200 {
            for (attempt, nominal) in [
                (1, 5_000u64),
                (2, 10_000),
                (3, 20_000),
                (4, 40_000),
                (5, 60_000),
                (30, 60_000),
            ] {
                let ms = r.backoff(attempt, seed).as_millis() as u64;
                assert!(
                    ms >= nominal * 80 / 100 && ms <= nominal * 120 / 100,
                    "{attempt}: {ms}"
                );
            }
        }
        // Spread, not all the same.
        let distinct: std::collections::BTreeSet<_> = (0..50).map(|s| r.backoff(3, s)).collect();
        assert!(distinct.len() > 10);
    }

    #[test]
    fn invalid_policies() {
        assert!(
            Retry::exponential(Duration::ZERO, Duration::from_secs(1))
                .max_attempts(1)
                .validate()
                .is_err()
        );
        assert!(
            Retry::exponential(Duration::from_secs(2), Duration::from_secs(1))
                .max_attempts(1)
                .validate()
                .is_err()
        );
        assert!(
            Retry::exponential(Duration::from_secs(1), Duration::from_secs(1))
                .max_attempts(0)
                .validate()
                .is_err()
        );
    }
}
