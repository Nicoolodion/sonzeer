//! Shared application state managed by Tauri.

use std::sync::Arc;

use sonzeer_core::api::{build_http_client, build_streaming_http_client, ApiClient};
use sonzeer_core::auth::AuthManager;
use sonzeer_core::covers::CoverCache;
use sonzeer_core::error::ApiError;
use sonzeer_core::prefs::Preferences;
use sonzeer_core::profiles::{Profile, ProfileStore, SecretStore};
use tauri::AppHandle;
use tokio::sync::{watch, Mutex, RwLock};

use crate::audio::PlayerManager;
use crate::config::AppDirs;
use crate::store::secure;

#[derive(Clone)]
pub struct Session {
    pub profile: Profile,
    pub client: Arc<ApiClient>,
    pub auth: Arc<AuthManager>,
}

pub struct AppState {
    pub dirs: AppDirs,
    pub http: reqwest::Client,
    /// Dedicated client for range streaming: no total timeout, short idle
    /// pool lifetime so stale proxy connections are not reused.
    pub streaming: reqwest::Client,
    pub secure: Arc<dyn SecretStore>,
    pub profiles: Mutex<ProfileStore>,
    pub prefs: Mutex<Preferences>,
    pub covers: Arc<CoverCache>,
    pub session: RwLock<Option<Arc<Session>>>,
    pub sse_stop: Mutex<Option<watch::Sender<bool>>>,
    pub player: Arc<PlayerManager>,
}

impl AppState {
    pub fn new(app: &AppHandle) -> Result<Self, ApiError> {
        let dirs = AppDirs::resolve(app)?;
        let http = build_http_client()?;
        let streaming = build_streaming_http_client()?;
        let profiles = ProfileStore::load(&dirs.config).map_err(|e| {
            ApiError::new(
                0,
                "profile_store_error",
                "Cannot read profiles",
                e.to_string(),
            )
        })?;
        let prefs = Preferences::load(&dirs.config).map_err(|e| {
            ApiError::new(0, "prefs_error", "Cannot read preferences", e.to_string())
        })?;
        let covers = Arc::new(CoverCache::new(dirs.covers_dir(), prefs.cover_cache_bytes));
        let secure = secure::build(&dirs.config);
        Ok(Self {
            dirs,
            http,
            streaming,
            secure,
            profiles: Mutex::new(profiles),
            prefs: Mutex::new(prefs),
            covers,
            session: RwLock::new(None),
            sse_stop: Mutex::new(None),
            player: Arc::new(PlayerManager::new(app)),
        })
    }

    pub async fn session(&self) -> Option<Arc<Session>> {
        self.session.read().await.clone()
    }

    pub async fn require_session(&self) -> Result<Arc<Session>, ApiError> {
        self.session
            .read()
            .await
            .clone()
            .ok_or_else(|| ApiError::not_authenticated("No active profile"))
    }

    pub async fn set_session(&self, session: Option<Arc<Session>>) {
        *self.session.write().await = session;
    }
}
