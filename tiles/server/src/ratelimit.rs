//! A small in-process sliding-window rate limiter keyed by user id or client address
//! (`tiles/docs/limits.md` §7). One API process runs in production, so in-process state is the whole
//! picture.

use std::{
    collections::{HashMap, VecDeque},
    hash::Hash,
    net::{IpAddr, SocketAddr},
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::http::HeaderMap;
use uuid::Uuid;

use crate::config::RateLimit;

pub struct RateLimiter<K = Uuid> {
    requests: usize,
    window: Duration,
    hits: Mutex<HashMap<K, VecDeque<Instant>>>,
}

/// Bits of an IPv6 address that name one customer's network (`/64`).
const IPV6_NETWORK_BITS: u32 = 64;

/// The rate-limit key of a client address: IPv4 as is, IPv6 by its `/64` network (one customer's
/// allocation, so rotating addresses inside it does not reset the limit). IPv4-mapped IPv6 addresses
/// count as IPv4.
pub fn ip_key(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => {
                let host_bits = 128 - IPV6_NETWORK_BITS;
                IpAddr::V6(((u128::from(v6) >> host_bits) << host_bits).into())
            }
        },
    }
}

/// Cloudflare's header with the visitor's address.
pub const CF_CONNECTING_IP: &str = "cf-connecting-ip";

/// The client's address: `CF-Connecting-IP` when `server.trust_cf_connecting_ip` is set and the
/// header parses, else the peer address (`None` when the server was not started with connection
/// info, as in router tests).
pub fn client_ip(headers: &HeaderMap, peer: Option<SocketAddr>, trust_cf: bool) -> Option<IpAddr> {
    let forwarded = trust_cf
        .then(|| headers.get(CF_CONNECTING_IP))
        .flatten()
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<IpAddr>().ok());
    forwarded.or(peer.map(|p| p.ip()))
}

impl<K: Hash + Eq> RateLimiter<K> {
    pub fn new(limit: RateLimit) -> Self {
        Self {
            requests: usize::try_from(limit.requests).unwrap_or(usize::MAX),
            window: Duration::from_secs(limit.per_secs),
            hits: Mutex::new(HashMap::new()),
        }
    }

    /// Records an attempt by `key` at `now`; `Err(retry_after)` when over the limit (the attempt is
    /// not recorded then).
    pub fn check_at(&self, key: K, now: Instant) -> Result<(), Duration> {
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

    pub fn check(&self, key: K) -> Result<(), Duration> {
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

    #[test]
    fn addresses_are_keyed_by_ipv4_or_ipv6_network() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert_eq!(ip_key(ip("203.0.113.7")), ip("203.0.113.7"));
        assert_eq!(ip_key(ip("::ffff:203.0.113.7")), ip("203.0.113.7"));
        assert_eq!(
            ip_key(ip("2001:db8:1:2:aaaa:bbbb:cccc:dddd")),
            ip("2001:db8:1:2::")
        );
        assert_ne!(ip_key(ip("2001:db8:1:2::1")), ip_key(ip("2001:db8:1:3::1")));
        let l = RateLimiter::new(RateLimit {
            requests: 1,
            per_secs: 60,
        });
        let t0 = Instant::now();
        assert!(l.check_at(ip_key(ip("2001:db8::1")), t0).is_ok());
        assert!(
            l.check_at(ip_key(ip("2001:db8::2")), t0).is_err(),
            "same /64"
        );
        assert!(l.check_at(ip_key(ip("203.0.113.7")), t0).is_ok());
    }

    #[test]
    fn the_cloudflare_header_is_used_only_when_trusted() {
        let peer: SocketAddr = "172.18.0.5:41000".parse().unwrap();
        let mut h = HeaderMap::new();
        assert_eq!(client_ip(&h, Some(peer), true), Some(peer.ip()));
        assert_eq!(client_ip(&h, None, true), None);
        h.insert(CF_CONNECTING_IP, " 203.0.113.7 ".parse().unwrap());
        assert_eq!(
            client_ip(&h, Some(peer), true),
            Some("203.0.113.7".parse().unwrap())
        );
        assert_eq!(client_ip(&h, Some(peer), false), Some(peer.ip()));
        assert_eq!(client_ip(&h, None, false), None);
        h.insert(CF_CONNECTING_IP, "not an address".parse().unwrap());
        assert_eq!(client_ip(&h, Some(peer), true), Some(peer.ip()));
    }
}
