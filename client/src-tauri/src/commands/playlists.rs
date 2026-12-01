//! Playlist commands that need more than the generic JSON command: reordering
//! requires the current `If-Match` ETag, which the UI must be able to hold but
//! never forge into a header.

use serde::Serialize;
use sonzeer_core::error::ApiError;
use tauri::State;

use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct ReorderResult {
    pub ok: bool,
    pub etag: Option<String>,
}

#[tauri::command]
pub async fn playlist_reorder(
    state: State<'_, AppState>,
    playlist_id: String,
    etag: String,
    track_ids: Vec<String>,
) -> Result<ReorderResult, ApiError> {
    if !playlist_id
        .chars()
        .all(|c| c.is_ascii_hexdigit() || c == '-')
    {
        return Err(ApiError::validation("invalid playlist id"));
    }
    if etag.is_empty() || etag.len() > 128 || etag.contains(['\r', '\n']) {
        return Err(ApiError::validation("invalid ETag"));
    }
    let session = state.require_session().await?;
    let response = session
        .client
        .request_with_headers(
            "POST",
            &format!("/api/v1/playlists/{playlist_id}/tracks/order"),
            None,
            Some(&serde_json::json!({ "track_ids": track_ids })),
            &[("If-Match".to_string(), format!("\"{etag}\""))],
        )
        .await?;
    Ok(ReorderResult {
        ok: true,
        etag: response
            .body
            .get("etag")
            .and_then(|value| value.as_str())
            .map(str::to_string),
    })
}
