//! App metadata and diagnostics. Everything here is safe to show and export:
//! no token, password or Authorization header is ever included.

use serde::Serialize;
use sonzeer_core::error::ApiError;
use tauri::State;

use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct AppInfo {
    pub version: String,
    pub identifier: String,
    pub platform: String,
    pub arch: String,
    pub tauri_version: String,
    pub data_dir: String,
    pub config_dir: String,
    pub cache_dir: String,
    pub logs_dir: String,
}

#[derive(Debug, Serialize)]
pub struct Diagnostics {
    pub info: AppInfo,
    pub profile_id: Option<String>,
    pub server_url: Option<String>,
    pub server_version: Option<String>,
    pub role: Option<String>,
    pub covers_bytes: u64,
    pub covers_limit_bytes: u64,
    pub media_backend: String,
    pub last_event_id: Option<String>,
}

fn info(state: &AppState) -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        identifier: "app.sonzeer.client".to_string(),
        platform: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        tauri_version: tauri::VERSION.to_string(),
        data_dir: state.dirs.data.to_string_lossy().to_string(),
        config_dir: state.dirs.config.to_string_lossy().to_string(),
        cache_dir: state.dirs.cache.to_string_lossy().to_string(),
        logs_dir: state.dirs.logs.to_string_lossy().to_string(),
    }
}

#[tauri::command]
pub async fn app_info(state: State<'_, AppState>) -> Result<AppInfo, ApiError> {
    Ok(info(&state))
}

#[tauri::command]
pub async fn app_diagnostics(state: State<'_, AppState>) -> Result<Diagnostics, ApiError> {
    let session = state.session().await;
    let last_event_id = session
        .as_ref()
        .and_then(|session| {
            std::fs::read_to_string(state.dirs.sse_cursor_path(&session.profile.id)).ok()
        })
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let server_version = match session.as_ref() {
        Some(current) => match crate::commands::auth::probe_server(&current.client).await {
            Some((_, version)) => Some(version),
            None => current.profile.server_version.clone(),
        },
        None => None,
    };
    Ok(Diagnostics {
        info: info(&state),
        profile_id: session.as_ref().map(|s| s.profile.id.clone()),
        server_url: session.as_ref().map(|s| s.profile.base_url.clone()),
        server_version,
        role: session.as_ref().map(|s| s.profile.role.clone()),
        covers_bytes: state.covers.size_bytes(),
        covers_limit_bytes: state.covers.max_bytes(),
        media_backend: crate::audio::media::backend_name().to_string(),
        last_event_id,
    })
}
