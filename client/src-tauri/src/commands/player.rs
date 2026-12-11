//! Transport and queue commands. Playback itself lives in the Rust core; the
//! UI only mirrors `player:*` events.

use serde_json::Value;
use sonzeer_core::error::ApiError;
use sonzeer_core::queue::{QueueItem, RepeatMode};
use tauri::{AppHandle, State};

use crate::audio::PlayerSnapshot;
use crate::state::AppState;

#[tauri::command]
pub async fn player_snapshot(state: State<'_, AppState>) -> Result<PlayerSnapshot, ApiError> {
    Ok(state.player.snapshot())
}

#[tauri::command]
pub async fn player_set_queue(
    app: AppHandle,
    state: State<'_, AppState>,
    items: Vec<QueueItem>,
    start: Option<usize>,
    autoplay: Option<bool>,
) -> Result<(), ApiError> {
    state
        .player
        .set_queue(&app, items, start.unwrap_or(0), autoplay.unwrap_or(true))
}

#[tauri::command]
pub async fn player_enqueue(
    app: AppHandle,
    state: State<'_, AppState>,
    item: QueueItem,
) -> Result<(), ApiError> {
    state.player.enqueue(&app, item);
    Ok(())
}

#[tauri::command]
pub async fn player_play_next(
    app: AppHandle,
    state: State<'_, AppState>,
    item: QueueItem,
) -> Result<(), ApiError> {
    state.player.play_next(&app, item);
    Ok(())
}

#[tauri::command]
pub async fn player_next(app: AppHandle, state: State<'_, AppState>) -> Result<(), ApiError> {
    state.player.next(&app)
}

#[tauri::command]
pub async fn player_previous(app: AppHandle, state: State<'_, AppState>) -> Result<(), ApiError> {
    state.player.previous(&app)
}

#[tauri::command]
pub async fn player_jump(
    app: AppHandle,
    state: State<'_, AppState>,
    index: usize,
) -> Result<(), ApiError> {
    state.player.jump(&app, index)
}

#[tauri::command]
pub async fn player_toggle_shuffle(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), ApiError> {
    state.player.toggle_shuffle(&app);
    Ok(())
}

#[tauri::command]
pub async fn player_set_repeat(
    app: AppHandle,
    state: State<'_, AppState>,
    repeat: RepeatMode,
) -> Result<(), ApiError> {
    state.player.set_repeat(&app, repeat);
    Ok(())
}

#[tauri::command]
pub async fn player_remove(
    app: AppHandle,
    state: State<'_, AppState>,
    index: usize,
) -> Result<(), ApiError> {
    state.player.remove(&app, index);
    Ok(())
}

#[tauri::command]
pub async fn player_move(
    app: AppHandle,
    state: State<'_, AppState>,
    from: usize,
    to: usize,
) -> Result<(), ApiError> {
    state.player.move_item(&app, from, to);
    Ok(())
}

#[tauri::command]
pub async fn player_clear(app: AppHandle, state: State<'_, AppState>) -> Result<(), ApiError> {
    state.player.clear(&app);
    Ok(())
}

#[tauri::command]
pub async fn player_play(app: AppHandle, state: State<'_, AppState>) -> Result<(), ApiError> {
    state.player.play(&app);
    Ok(())
}

#[tauri::command]
pub async fn player_pause(app: AppHandle, state: State<'_, AppState>) -> Result<(), ApiError> {
    state.player.pause(&app);
    Ok(())
}

#[tauri::command]
pub async fn player_toggle(app: AppHandle, state: State<'_, AppState>) -> Result<(), ApiError> {
    state.player.toggle(&app);
    Ok(())
}

#[tauri::command]
pub async fn player_seek(
    app: AppHandle,
    state: State<'_, AppState>,
    position_ms: u64,
) -> Result<(), ApiError> {
    state.player.seek(&app, position_ms);
    Ok(())
}

#[tauri::command]
pub async fn player_set_volume(
    app: AppHandle,
    state: State<'_, AppState>,
    volume: f32,
) -> Result<(), ApiError> {
    state.player.set_volume(&app, volume);
    Ok(())
}

#[tauri::command]
pub async fn player_stop(app: AppHandle, state: State<'_, AppState>) -> Result<(), ApiError> {
    state.player.stop(&app);
    Ok(())
}

#[tauri::command]
pub async fn player_set_quality(
    state: State<'_, AppState>,
    quality: String,
) -> Result<(), ApiError> {
    let quality = match quality.as_str() {
        "best" | "lossless" | "hires" | "cd" => quality,
        _ => return Err(ApiError::validation("unknown quality")),
    };
    let mut prefs = state.prefs.lock().await;
    prefs.quality = match quality.as_str() {
        "lossless" => sonzeer_core::prefs::QualityPreference::Lossless,
        "hires" => sonzeer_core::prefs::QualityPreference::HiRes,
        "cd" => sonzeer_core::prefs::QualityPreference::Cd,
        _ => sonzeer_core::prefs::QualityPreference::Best,
    };
    prefs
        .save(&state.dirs.config)
        .map_err(crate::error::store_error)?;
    Ok(())
}

#[tauri::command]
pub async fn player_set_fade(state: State<'_, AppState>, fade_ms: u32) -> Result<(), ApiError> {
    let fade_ms = fade_ms.min(6000);
    state.player.set_fade(fade_ms);
    let mut prefs = state.prefs.lock().await;
    prefs.crossfade_ms = fade_ms;
    prefs
        .save(&state.dirs.config)
        .map_err(crate::error::store_error)?;
    Ok(())
}

/// Debug/test helper: report engine device capabilities without playing.
#[tauri::command]
pub async fn player_audio_devices() -> Result<Value, ApiError> {
    match sonzeer_core::audio::output::probe_default_device() {
        Ok((name, formats, default)) => Ok(serde_json::json!({
            "device": name,
            "default": {
                "sample_rate": default.sample_rate,
                "channels": default.channels,
                "sample_format": format!("{:?}", default.sample_format),
            },
            "formats": formats.iter().take(24).map(|f| serde_json::json!({
                "sample_rate": f.sample_rate,
                "channels": f.channels,
                "sample_format": format!("{:?}", f.sample_format),
            })).collect::<Vec<_>>(),
        })),
        Err(error) => Err(ApiError::new(
            0,
            "audio_device_unavailable",
            "No audio device",
            error.to_string(),
        )),
    }
}
