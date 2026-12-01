//! Spotify linking. The UI opens the authorize URL with the opener plugin and
//! then polls `GET /spotify/status`; there is no reliable deep link on
//! AppImage, so polling is the supported path.

use serde::Serialize;
use sonzeer_core::error::ApiError;
use tauri::State;

use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct SpotifyAuthorize {
    pub authorize_url: String,
    pub expires_in: u64,
}

#[tauri::command]
pub async fn spotify_open_authorize(
    state: State<'_, AppState>,
) -> Result<SpotifyAuthorize, ApiError> {
    let session = state.require_session().await?;
    let response = session
        .client
        .request("GET", "/api/v1/spotify/connect", None, None)
        .await?;
    let authorize_url = response
        .body
        .get("authorize_url")
        .and_then(|value| value.as_str())
        .ok_or_else(|| {
            ApiError::new(
                502,
                "invalid_response",
                "Unexpected response",
                "no authorize_url",
            )
        })?
        .to_string();
    let expires_in = response
        .body
        .get("expires_in")
        .and_then(|value| value.as_u64())
        .unwrap_or(600);
    Ok(SpotifyAuthorize {
        authorize_url,
        expires_in,
    })
}
