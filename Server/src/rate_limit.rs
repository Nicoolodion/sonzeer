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
        if map.len() > 20_000 {
            let now = Instant::now();
            map.retain(|_, (start, _)| now.duration_since(*start) < window);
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
            if let Some(first) = v.split(',').next() {
                let trimmed = first.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_string();
                }
            }
        }
        if let Some(real) = headers.get("x-real-ip").and_then(|v| v.to_str().ok()) {
            if !real.is_empty() {
                return real.to_string();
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
