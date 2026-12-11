//! Minimal in-process rate limiting (fixed window).
//!
//! v1 runs a single API instance, so a local limiter is sufficient. The keys
//! are IP addresses for pre-auth routes and user ids afterwards.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::HeaderMap;
use tokio::sync::Mutex;

/// Hard ceiling on tracked keys. Keeping the map small matters because login
/// keys are attacker-controlled (any username creates a key).
const MAX_KEYS: usize = 20_000;

tokio::task_local! {
    /// Peer address installed by the request-context middleware.
    pub static PEER_IP: Option<IpAddr>;
}

#[derive(Clone)]
pub struct RateLimiter {
    inner: Arc<Mutex<HashMap<String, (Instant, u32)>>>,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Returns true when the request is allowed.
    pub async fn check(&self, key: &str, limit: u32, window: Duration) -> bool {
        let mut map = self.inner.lock().await;
        if map.len() >= MAX_KEYS {
            let now = Instant::now();
            map.retain(|_, (start, _)| now.duration_since(*start) < window);
            // Still full after pruning: evict everything rather than grow
            // without bound. This briefly resets limits but keeps memory flat.
            if map.len() >= MAX_KEYS {
                tracing::warn!(
                    keys = map.len(),
                    "rate limiter saturated; resetting window map"
                );
                map.clear();
            }
        }
        let now = Instant::now();
        let entry = map.entry(key.to_string()).or_insert((now, 0));
        if now.duration_since(entry.0) >= window {
            *entry = (now, 1);
            return true;
        }
        if entry.1 >= limit {
            return false;
        }
        entry.1 += 1;
        true
    }

    pub async fn retry_after(&self, key: &str, window: Duration) -> u64 {
        let map = self.inner.lock().await;
        map.get(key)
            .map(|(start, _)| {
                window
                    .saturating_sub(Instant::now().duration_since(*start))
                    .as_secs()
                    .max(1)
            })
            .unwrap_or(1)
    }
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new()
    }
}

/// Best-effort client address. `SONZEER_TRUST_PROXY` controls whether
/// `X-Forwarded-For` is honored.
pub fn client_ip(headers: &HeaderMap, trust_proxy: bool) -> String {
    if trust_proxy {
        if let Some(v) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
            // The rightmost entry is the hop appended by our own proxy; the
            // leftmost entries are client-supplied and therefore spoofable.
            if let Some(last) = v.split(',').next_back() {
                if let Ok(ip) = last.trim().parse::<IpAddr>() {
                    return ip.to_string();
                }
            }
        }
        if let Some(real) = headers.get("x-real-ip").and_then(|v| v.to_str().ok()) {
            if let Ok(ip) = real.trim().parse::<IpAddr>() {
                return ip.to_string();
            }
        }
    }
    if let Ok(Some(ip)) = PEER_IP.try_with(|ip| *ip) {
        return ip.to_string();
    }
    // Without `ConnectInfo` there is no trustworthy peer address. A shared
    // "unknown" key is stricter than honouring spoofable headers.
    "unknown".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", value.parse().unwrap());
        headers
    }

    #[test]
    fn forwarded_for_uses_the_rightmost_hop() {
        // `next_back` is the hop our own proxy appended; earlier values are
        // client-supplied and must not be trusted.
        assert_eq!(
            client_ip(&headers("203.0.113.9, 10.0.0.5"), true),
            "10.0.0.5"
        );
    }

    #[test]
    fn invalid_forwarded_values_are_ignored() {
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", "not-an-ip".parse().unwrap());
        h.insert("x-real-ip", "198.51.100.7".parse().unwrap());
        assert_eq!(client_ip(&h, true), "198.51.100.7");
    }

    #[test]
    fn untrusted_proxy_headers_are_ignored() {
        assert_eq!(client_ip(&headers("203.0.113.9"), false), "unknown");
    }
}
