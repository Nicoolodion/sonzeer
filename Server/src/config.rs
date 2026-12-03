//! Environment-first configuration.
//!
//! Every setting is read once at startup and validated. Secrets accept a
//! `<NAME>_FILE` companion so Docker secrets work without exporting values.

use std::env;
use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use rand::RngCore;

const SECRET_SUFFIX: &str = "_FILE";

#[derive(Clone)]
pub struct Config {
    // Server
    pub bind: String,
    pub public_url: String,
    pub server_name: String,
    pub log_format: String,
    pub trust_proxy: bool,

    // Database
    pub database_url: String,
    pub auto_migrate: bool,

    // Auth
    pub server_password: Option<String>,
    pub server_password_hash: Option<String>,
    pub registration_enabled: bool,
    pub admin_username: Option<String>,
    pub admin_password_hash: Option<String>,
    pub admin_password: Option<String>,
    pub admin_sync_password: bool,
    pub jwt_secret: Vec<u8>,
    pub access_token_ttl_min: i64,
    pub refresh_token_ttl_days: i64,
    pub encryption_key: Option<[u8; 32]>,

    // Storage
    pub data_dir: PathBuf,
    pub music_dir: PathBuf,
    pub preview_dir: PathBuf,
    pub staging_dir: PathBuf,
    pub cover_dir: PathBuf,
    pub slskd_downloads_dir: Option<PathBuf>,
    pub preview_ttl_hours: i64,
    pub preview_max_active_per_user: i64,
    pub storage_min_free_gb: u64,

    // Acquisition
    pub slskd_urls: Vec<String>,
    pub slskd_user: String,
    pub slskd_password: String,
    pub search_timeout_ms: u64,
    pub search_timeout_ms_retry: u64,
    pub search_concurrency: usize,
    pub max_search_attempts: usize,
    pub max_peers: usize,
    pub accept_score: f64,
    pub max_duration_drift_sec: f64,
    pub allow_lossy: bool,
    pub allow_youtube: bool,
    pub allow_soundcloud: bool,
    pub allow_archive: bool,
    pub jamendo_client_id: String,
    pub ytdlp_cookies: Option<PathBuf>,
    pub ytdlp_proxy: Option<String>,
    pub ffmpeg: String,
    pub ffprobe: String,
    pub worker_concurrency: usize,
    pub fetch_concurrency: usize,
    pub preview_concurrency: usize,
    pub per_user_fetch_limit: usize,
    pub peer_timeout: u64,
    pub peer_stall_timeout: u64,
    pub peer_queue_timeout: u64,
    pub peer_min_speed: u64,
    pub race_timeout: u64,
    pub track_timeout: u64,
    pub deezer_base: String,
    pub http_contact: String,
    pub deezer_cache_ttl_sec: u64,

    // Spotify
    pub spotify_client_id: String,
    pub spotify_client_secret: String,
    pub spotify_redirect_uri: String,
    pub spotify_success_redirect: String,
    pub spotify_sync_interval_hours: i64,

    // HTTP policy
    pub cors_allowed_origins: Vec<String>,
    pub metrics_enabled: bool,
    pub openapi_public: bool,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never allow a secret to reach a log line through `{:?}`.
        f.debug_struct("Config")
            .field("bind", &self.bind)
            .field("public_url", &self.public_url)
            .field("database_url", &"<redacted>")
            .field("data_dir", &self.data_dir)
            .field("slskd_urls", &self.slskd_urls)
            .field("spotify_enabled", &self.spotify_enabled())
            .field("registration_enabled", &self.registration_enabled)
            .finish_non_exhaustive()
    }
}

fn raw(name: &str) -> Option<String> {
    if let Ok(v) = env::var(name) {
        if !v.is_empty() {
            return Some(v);
        }
    }
    let file_var = format!("{name}{SECRET_SUFFIX}");
    if let Ok(path) = env::var(&file_var) {
        if !path.is_empty() {
            match std::fs::read_to_string(&path) {
                Ok(v) => return Some(v.trim_end_matches(['\n', '\r']).to_string()),
                Err(e) => {
                    tracing::error!(%file_var, %path, error = %e, "cannot read secret file");
                }
            }
        }
    }
    None
}

fn string(name: &str, default: &str) -> String {
    raw(name).unwrap_or_else(|| default.to_string())
}

fn opt(name: &str) -> Option<String> {
    raw(name).filter(|v| !v.is_empty())
}

fn parse_bool(name: &str, default: bool) -> bool {
    match raw(name) {
        None => default,
        Some(v) => matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
    }
}

fn parse_num<T>(name: &str, default: T) -> Result<T>
where
    T: std::str::FromStr,
    T::Err: fmt::Display,
{
    match raw(name) {
        None => Ok(default),
        Some(v) => v
            .trim()
            .parse::<T>()
            .map_err(|e| anyhow!("{name} is not a valid number: {e}")),
    }
}

fn path(name: &str, default: PathBuf) -> PathBuf {
    raw(name).map(PathBuf::from).unwrap_or(default)
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let data_dir = path("SONZEER_DATA_DIR", PathBuf::from("/data"));

        let jwt_secret = match opt("SONZEER_JWT_SECRET") {
            Some(v) => v.into_bytes(),
            None => {
                tracing::warn!(
                    "SONZEER_JWT_SECRET is not set; generating an ephemeral key (tokens \
                     will not survive a restart)"
                );
                let mut buf = vec![0u8; 48];
                rand::thread_rng().fill_bytes(&mut buf);
                buf
            }
        };
        if jwt_secret.len() < 32 {
            bail!("SONZEER_JWT_SECRET must be at least 32 bytes");
        }

        let encryption_key = match opt("SONZEER_ENCRYPTION_KEY") {
            None => None,
            Some(v) => {
                let v = v.strip_prefix("base64:").unwrap_or(&v);
                let decoded = base64::engine::general_purpose::STANDARD
                    .decode(v.trim())
                    .context("SONZEER_ENCRYPTION_KEY is not valid base64")?;
                let key: [u8; 32] = decoded.try_into().map_err(|_| {
                    anyhow!("SONZEER_ENCRYPTION_KEY must decode to exactly 32 bytes")
                })?;
                Some(key)
            }
        };

        let slskd_urls_raw = raw("SONZEER_SLSKD_URLS")
            .or_else(|| raw("SONZEER_SLSKD_URL"))
            .unwrap_or_else(|| "http://slskd:5030/api/v0".to_string());
        let slskd_urls: Vec<String> = slskd_urls_raw
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if slskd_urls.is_empty() {
            bail!("SONZEER_SLSKD_URL must contain at least one URL");
        }

        let cors_allowed_origins = raw("SONZEER_CORS_ALLOWED_ORIGINS")
            .map(|v| {
                v.split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        let cfg = Config {
            bind: string("SONZEER_BIND", "0.0.0.0:8080"),
            public_url: string("SONZEER_PUBLIC_URL", "http://localhost:8080")
                .trim_end_matches('/')
                .to_string(),
            server_name: string("SONZEER_SERVER_NAME", "Sonzeer"),
            log_format: string("SONZEER_LOG_FORMAT", "pretty"),
            trust_proxy: parse_bool("SONZEER_TRUST_PROXY", false),

            database_url: string(
                "SONZEER_DATABASE_URL",
                "postgres://sonzeer:change-me@localhost:5432/sonzeer",
            ),
            auto_migrate: parse_bool("SONZEER_AUTO_MIGRATE", true),

            server_password: opt("SONZEER_SERVER_PASSWORD"),
            server_password_hash: opt("SONZEER_SERVER_PASSWORD_HASH"),
            registration_enabled: parse_bool("SONZEER_REGISTRATION_ENABLED", true),
            admin_username: opt("SONZEER_ADMIN_USERNAME"),
            admin_password_hash: opt("SONZEER_ADMIN_PASSWORD_HASH"),
            admin_password: opt("SONZEER_ADMIN_PASSWORD"),
            admin_sync_password: parse_bool("SONZEER_ADMIN_SYNC_PASSWORD", false),
            jwt_secret,
            access_token_ttl_min: parse_num("SONZEER_ACCESS_TOKEN_TTL_MIN", 15)?,
            refresh_token_ttl_days: parse_num("SONZEER_REFRESH_TOKEN_TTL_DAYS", 60)?,
            encryption_key,

            music_dir: path("SONZEER_MUSIC_DIR", data_dir.join("music")),
            preview_dir: path("SONZEER_PREVIEW_DIR", data_dir.join("previews")),
            staging_dir: path("SONZEER_STAGING_DIR", data_dir.join("staging")),
            cover_dir: path("SONZEER_COVER_DIR", data_dir.join("covers")),
            slskd_downloads_dir: opt("SONZEER_SLSKD_DOWNLOADS_DIR").map(PathBuf::from),
            preview_ttl_hours: parse_num("SONZEER_PREVIEW_TTL_HOURS", 24)?,
            preview_max_active_per_user: parse_num("SONZEER_PREVIEW_MAX_ACTIVE_PER_USER", 20)?,
            storage_min_free_gb: parse_num("SONZEER_STORAGE_MIN_FREE_GB", 5)?,
            data_dir,

            slskd_urls,
            slskd_user: string("SONZEER_SLSKD_USER", ""),
            slskd_password: string("SONZEER_SLSKD_PASSWORD", ""),
            search_timeout_ms: parse_num("SONZEER_SEARCH_TIMEOUT_MS", 12_000)?,
            search_timeout_ms_retry: parse_num("SONZEER_SEARCH_TIMEOUT_MS_RETRY", 30_000)?,
            search_concurrency: parse_num("SONZEER_SEARCH_CONCURRENCY", 1)?,
            max_search_attempts: parse_num("SONZEER_MAX_SEARCH_ATTEMPTS", 3)?,
            max_peers: parse_num("SONZEER_MAX_PEERS", 100)?,
            accept_score: parse_num("SONZEER_ACCEPT_SCORE", 0.72)?,
            max_duration_drift_sec: parse_num("SONZEER_MAX_DURATION_DRIFT_SEC", 6.0)?,
            allow_lossy: parse_bool("SONZEER_ALLOW_LOSSY", true),
            allow_youtube: parse_bool("SONZEER_ALLOW_YOUTUBE", true),
            allow_soundcloud: parse_bool("SONZEER_ALLOW_SOUNDCLOUD", true),
            allow_archive: parse_bool("SONZEER_ALLOW_ARCHIVE", true),
            jamendo_client_id: string("SONZEER_JAMENDO_CLIENT_ID", ""),
            ytdlp_cookies: opt("SONZEER_YTDLP_COOKIES").map(PathBuf::from),
            ytdlp_proxy: opt("SONZEER_YTDLP_PROXY"),
            ffmpeg: string("SONZEER_FFMPEG", "ffmpeg"),
            ffprobe: string("SONZEER_FFPROBE", "ffprobe"),
            worker_concurrency: parse_num("SONZEER_WORKER_CONCURRENCY", 8)?,
            fetch_concurrency: parse_num("SONZEER_FETCH_CONCURRENCY", 4)?,
            preview_concurrency: parse_num("SONZEER_PREVIEW_CONCURRENCY", 2)?,
            per_user_fetch_limit: parse_num("SONZEER_PER_USER_FETCH_LIMIT", 2)?,
            peer_timeout: parse_num("SONZEER_PEER_TIMEOUT", 300)?,
            peer_stall_timeout: parse_num("SONZEER_PEER_STALL_TIMEOUT", 45)?,
            peer_queue_timeout: parse_num("SONZEER_PEER_QUEUE_TIMEOUT", 15)?,
            peer_min_speed: parse_num("SONZEER_PEER_MIN_SPEED", 20_000)?,
            race_timeout: parse_num("SONZEER_RACE_TIMEOUT", 90)?,
            track_timeout: parse_num("SONZEER_TRACK_TIMEOUT", 600)?,
            deezer_base: string("SONZEER_DEEZER_BASE", "https://api.deezer.com"),
            http_contact: string(
                "SONZEER_HTTP_CONTACT",
                "sonzeer/0.1 (self-hosted music server)",
            ),
            deezer_cache_ttl_sec: parse_num("SONZEER_DEEZER_CACHE_TTL_SEC", 300)?,

            spotify_client_id: string("SONZEER_SPOTIFY_CLIENT_ID", ""),
            spotify_client_secret: string("SONZEER_SPOTIFY_CLIENT_SECRET", ""),
            spotify_redirect_uri: string(
                "SONZEER_SPOTIFY_REDIRECT_URI",
                "http://localhost:8080/api/v1/spotify/callback",
            ),
            spotify_success_redirect: string(
                "SONZEER_SPOTIFY_SUCCESS_REDIRECT",
                "sonzeer://spotify/connected",
            ),
            spotify_sync_interval_hours: parse_num("SONZEER_SPOTIFY_SYNC_INTERVAL_HOURS", 1)?,

            cors_allowed_origins,
            metrics_enabled: parse_bool("SONZEER_METRICS_ENABLED", false),
            openapi_public: parse_bool("SONZEER_OPENAPI_PUBLIC", true),
        };

        if cfg.access_token_ttl_min <= 0 {
            bail!("SONZEER_ACCESS_TOKEN_TTL_MIN must be positive");
        }
        if cfg.refresh_token_ttl_days <= 0 {
            bail!("SONZEER_REFRESH_TOKEN_TTL_DAYS must be positive");
        }
        if !(0.0..=1.0).contains(&cfg.accept_score) {
            bail!("SONZEER_ACCEPT_SCORE must be between 0 and 1");
        }
        if cfg.worker_concurrency == 0 || cfg.fetch_concurrency == 0 {
            bail!("worker and fetch concurrency must be positive");
        }
        if cfg.server_password.is_none() && cfg.server_password_hash.is_none() {
            tracing::warn!(
                "instance password is disabled; anyone who can reach this server can \
                 register/login. Set SONZEER_SERVER_PASSWORD or SONZEER_SERVER_PASSWORD_HASH."
            );
        }
        if cfg.spotify_enabled() && cfg.encryption_key.is_none() {
            bail!(
                "SONZEER_ENCRYPTION_KEY is required when Spotify is configured \
                 (32 bytes, base64)"
            );
        }
        Ok(cfg)
    }

    pub fn spotify_enabled(&self) -> bool {
        !self.spotify_client_id.is_empty() && !self.spotify_client_secret.is_empty()
    }

    pub fn instance_gate_enabled(&self) -> bool {
        self.server_password.is_some() || self.server_password_hash.is_some()
    }

    /// Create every directory the process writes to. Read-only slskd download
    /// directories are acceptable: the pipeline copies out of them.
    pub fn ensure_dirs(&self) -> Result<()> {
        for dir in [
            &self.data_dir,
            &self.music_dir,
            &self.preview_dir,
            &self.staging_dir,
            &self.cover_dir,
        ] {
            std::fs::create_dir_all(dir)
                .with_context(|| format!("cannot create {}", dir.display()))?;
        }
        Ok(())
    }

    pub fn paths(&self) -> &Path {
        &self.data_dir
    }
}
