//! Per-installation directories, resolved through Tauri's path API so the same
//! code works on Linux, Windows and Android.

use std::path::PathBuf;

use sonzeer_core::error::ApiError;
use tauri::{AppHandle, Manager};

#[derive(Debug, Clone)]
pub struct AppDirs {
    pub config: PathBuf,
    pub cache: PathBuf,
    pub data: PathBuf,
    pub logs: PathBuf,
}

impl AppDirs {
    pub fn resolve(app: &AppHandle) -> Result<Self, ApiError> {
        let path = app.path();
        let config = path.app_config_dir().map_err(|e| dirs_error("config", e))?;
        let cache = path.app_cache_dir().map_err(|e| dirs_error("cache", e))?;
        let data = path.app_data_dir().map_err(|e| dirs_error("data", e))?;
        // Some mobile builds do not expose a log directory; keep startup
        // working by falling back to the data directory.
        let logs = path
            .app_log_dir()
            .or_else(|_| path.app_data_dir().map(|dir| dir.join("logs")))
            .map_err(|e| dirs_error("log", e))?;
        for dir in [&config, &cache, &data, &logs] {
            std::fs::create_dir_all(dir).map_err(|e| {
                ApiError::new(0, "dir_error", "Cannot create app directory", e.to_string())
            })?;
        }
        Ok(Self {
            config,
            cache,
            data,
            logs,
        })
    }

    pub fn covers_dir(&self) -> PathBuf {
        self.cache.join("covers")
    }

    pub fn player_state_path(&self, profile_id: &str) -> PathBuf {
        self.config.join(format!("player-{profile_id}.json"))
    }

    pub fn sse_cursor_path(&self, profile_id: &str) -> PathBuf {
        self.config.join(format!("sse-{profile_id}.id"))
    }
}

fn dirs_error(kind: &str, error: tauri::Error) -> ApiError {
    ApiError::new(
        0,
        "dir_error",
        "Cannot resolve app directories",
        format!("{kind}: {error}"),
    )
}
