//! Saved server profiles: list, switch, rename and remove.

use serde::Serialize;
use sonzeer_core::error::ApiError;
use sonzeer_core::profiles::{normalize_base_url, Profile};
use tauri::{AppHandle, Emitter, State};

use super::auth::{forget_secrets, restore_active, SessionView};
use crate::api::sse;
use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct ProfilesView {
    pub items: Vec<Profile>,
    pub active: Option<String>,
}

#[tauri::command]
pub async fn profile_list(state: State<'_, AppState>) -> Result<ProfilesView, ApiError> {
    let store = state.profiles.lock().await;
    Ok(ProfilesView {
        items: store.profiles().to_vec(),
        active: store.active_id().map(str::to_string),
    })
}

#[tauri::command]
pub async fn profile_active(state: State<'_, AppState>) -> Result<Option<Profile>, ApiError> {
    let store = state.profiles.lock().await;
    Ok(store.active().cloned())
}

#[tauri::command]
pub async fn profile_switch(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: String,
) -> Result<SessionView, ApiError> {
    {
        let mut store = state.profiles.lock().await;
        store
            .set_active(&profile_id)
            .map_err(|e| ApiError::new(0, "profile_store_error", "Profiles", e.to_string()))?;
    }
    // Stop playback and the old stream before swapping credentials.
    sse::stop(&state).await;
    state.player.detach();
    state.set_session(None).await;
    let view = restore_active(&app, &state).await;
    let _ = app.emit(
        "profile:changed",
        serde_json::json!({ "profile_id": profile_id }),
    );
    Ok(view)
}

#[tauri::command]
pub async fn profile_rename(
    state: State<'_, AppState>,
    profile_id: String,
    server_name: String,
) -> Result<Profile, ApiError> {
    let name = server_name.trim();
    if name.is_empty() {
        return Err(ApiError::validation("server name is required"));
    }
    let mut store = state.profiles.lock().await;
    let mut profile = store
        .find(&profile_id)
        .cloned()
        .ok_or_else(|| ApiError::new(404, "profile_not_found", "Not found", "Unknown profile"))?;
    profile.server_name = name.to_string();
    store
        .upsert(profile.clone())
        .map_err(|e| ApiError::new(0, "profile_store_error", "Profiles", e.to_string()))?;
    Ok(profile)
}

#[tauri::command]
pub async fn profile_update_url(
    state: State<'_, AppState>,
    profile_id: String,
    base_url: String,
) -> Result<Profile, ApiError> {
    let url = normalize_base_url(&base_url).map_err(ApiError::validation)?;
    let mut store = state.profiles.lock().await;
    let mut profile = store
        .find(&profile_id)
        .cloned()
        .ok_or_else(|| ApiError::new(404, "profile_not_found", "Not found", "Unknown profile"))?;
    profile.base_url = url;
    store
        .upsert(profile.clone())
        .map_err(|e| ApiError::new(0, "profile_store_error", "Profiles", e.to_string()))?;
    Ok(profile)
}

#[tauri::command]
pub async fn profile_remove(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: String,
) -> Result<(), ApiError> {
    let was_active = {
        let store = state.profiles.lock().await;
        store.active_id() == Some(profile_id.as_str())
    };
    if was_active {
        sse::stop(&state).await;
        state.player.detach();
        state.set_session(None).await;
    }
    {
        let mut store = state.profiles.lock().await;
        store
            .remove(&profile_id)
            .map_err(|e| ApiError::new(0, "profile_store_error", "Profiles", e.to_string()))?;
    }
    forget_secrets(&state, &profile_id).await;
    // Remove cached player state and SSE cursor for the profile.
    let player_path = state.dirs.player_state_path(&profile_id);
    let cursor_path = state.dirs.sse_cursor_path(&profile_id);
    let _ = std::fs::remove_file(player_path);
    let _ = std::fs::remove_file(cursor_path);
    let _ = app.emit("profile:changed", serde_json::json!({ "profile_id": null }));
    Ok(())
}
