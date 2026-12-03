//! Shared application state.

use std::collections::HashMap;
use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use std::time::Duration;

use sqlx::PgPool;
use tokio::sync::{Mutex, Semaphore};

use crate::acquisition::identity::DeezerOracle;
use crate::config::Config;
use crate::jobs::events::EventBus;
use crate::rate_limit::RateLimiter;
use crate::storage::Storage;

/// Counters exposed on `/metrics` so intermittent provider failures are
/// visible without replaying user requests.
#[derive(Default)]
pub struct SearchStats {
    pub local_total: AtomicU64,
    pub local_empty: AtomicU64,
    pub remote_total: AtomicU64,
    pub remote_empty: AtomicU64,
    pub remote_failed: AtomicU64,
}

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<Config>,
    pub db: PgPool,
    pub storage: Arc<dyn Storage>,
    pub events: EventBus,
    pub http: reqwest::Client,
    pub deezer: DeezerOracle,
    pub search_stats: Arc<SearchStats>,
    pub fetch_sem: Arc<Semaphore>,
    pub preview_sem: Arc<Semaphore>,
    pub ffmpeg_sem: Arc<Semaphore>,
    pub limiter: RateLimiter,
    user_fetch: Arc<Mutex<HashMap<uuid::Uuid, Arc<Semaphore>>>>,
}

impl AppState {
    pub fn new(cfg: Config, db: PgPool, storage: Arc<dyn Storage>) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .user_agent(format!("{} ({})", cfg.server_name, cfg.http_contact))
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(8))
            .redirect(reqwest::redirect::Policy::limited(5))
            .build()?;
        let deezer = DeezerOracle::with_ttl(
            &cfg.deezer_base,
            &cfg.http_contact,
            Duration::from_secs(cfg.deezer_cache_ttl_sec.max(1)),
        );
        Ok(Self {
            fetch_sem: Arc::new(Semaphore::new(cfg.fetch_concurrency.max(1))),
            preview_sem: Arc::new(Semaphore::new(cfg.preview_concurrency.max(1))),
            ffmpeg_sem: Arc::new(Semaphore::new(4)),
            limiter: RateLimiter::new(),
            user_fetch: Arc::new(Mutex::new(HashMap::new())),
            deezer,
            search_stats: Arc::new(SearchStats::default()),
            cfg: Arc::new(cfg),
            db,
            storage,
            events: EventBus::new(2048),
            http,
        })
    }

    /// Per-user fetch fairness: a small semaphore per user, separate from the
    /// global download semaphore.
    pub async fn user_fetch_sem(&self, user_id: uuid::Uuid) -> Arc<Semaphore> {
        let mut map = self.user_fetch.lock().await;
        map.entry(user_id)
            .or_insert_with(|| Arc::new(Semaphore::new(self.cfg.per_user_fetch_limit.max(1))))
            .clone()
    }
}
