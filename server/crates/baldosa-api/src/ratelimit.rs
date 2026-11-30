//! A small in-process sliding-window rate limiter keyed by user id (`docs/14-limits.md` §7). One API
//! process runs in production, so in-process state is the whole picture.

use std::{
    collections::{HashMap, VecDeque},
    sync::Mutex,
    time::{Duration, Instant},
};

use uuid::Uuid;

use crate::config::RateLimit;

pub struct RateLimiter {
    requests: usize,
    window: Duration,
    hits: Mutex<HashMap<Uuid, VecDeque<Instant>>>,
}

impl RateLimiter {
    pub fn new(limit: RateLimit) -> Self {
        Self {
            requests: usize::try_from(limit.requests).unwrap_or(usize::MAX),
            window: Duration::from_secs(limit.per_secs),
            hits: Mutex::new(HashMap::new()),
        }
    }

    /// Records an attempt by `key` at `now`; `Err(retry_after)` when over the limit (the attempt is
    /// not recorded then).
    pub fn check_at(&self, key: Uuid, now: Instant) -> Result<(), Duration> {
        let mut hits = self
            .hits
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Forget everyone whose window has passed, so the map stays small.
        hits.retain(|_, q| {
            while q
                .front()
                .is_some_and(|t| now.saturating_duration_since(*t) >= self.window)
            {
                q.pop_front();
            }
            !q.is_empty()
        });
        let q = hits.entry(key).or_default();
        if q.len() >= self.requests {
            let oldest = q.front().copied().unwrap_or(now);
            return Err(self
                .window
                .saturating_sub(now.saturating_duration_since(oldest)));
        }
        q.push_back(now);
        Ok(())
    }

    pub fn check(&self, key: Uuid) -> Result<(), Duration> {
        self.check_at(key, Instant::now())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn allows_up_to_the_limit_per_window() {
        let l = RateLimiter::new(RateLimit {
            requests: 2,
            per_secs: 60,
        });
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let t0 = Instant::now();
        assert!(l.check_at(a, t0).is_ok());
        assert!(l.check_at(a, t0 + Duration::from_secs(10)).is_ok());
        assert_eq!(
            l.check_at(a, t0 + Duration::from_secs(20)),
            Err(Duration::from_secs(40))
        );
        assert!(
            l.check_at(b, t0 + Duration::from_secs(20)).is_ok(),
            "per user"
        );
        assert!(
            l.check_at(a, t0 + Duration::from_secs(60)).is_ok(),
            "slides"
        );
        assert!(l.check_at(a, t0 + Duration::from_secs(61)).is_err());
    }
}
