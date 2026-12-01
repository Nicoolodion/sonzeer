//! Preferences and cache management.

use serde::Serialize;
use serde_json::Value;
use sonzeer_core::error::ApiError;
use sonzeer_core::prefs::Preferences;
use tauri::State;

use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct CacheStats {
    pub covers_bytes: u64,
    pub covers_path: String,
    pub covers_limit_bytes: u64,
}

#[tauri::command]
pub async fn prefs_get(state: State<'_, AppState>) -> Result<Preferences, ApiError> {
    Ok(state.prefs.lock().await.clone())
}

#[tauri::command]
pub async fn prefs_set(state: State<'_, AppState>, patch: Value) -> Result<Preferences, ApiError> {
    let updated = {
        let mut prefs = state.prefs.lock().await;
        prefs.apply_patch(&patch);
        prefs
            .save(&state.dirs.config)
            .map_err(crate::error::store_error)?;
        prefs.clone()
    };
    state.covers.set_max_bytes(updated.cover_cache_bytes);
    let _ = state.covers.enforce_limit();
    Ok(updated)
}

#[tauri::command]
pub async fn cache_stats(state: State<'_, AppState>) -> Result<CacheStats, ApiError> {
    Ok(CacheStats {
        covers_bytes: state.covers.size_bytes(),
        covers_path: state.covers.dir().to_string_lossy().to_string(),
        covers_limit_bytes: state.covers.max_bytes(),
    })
}

#[tauri::command]
pub async fn cache_clear_covers(state: State<'_, AppState>) -> Result<(), ApiError> {
    state.covers.clear().map_err(crate::error::store_error)
}
