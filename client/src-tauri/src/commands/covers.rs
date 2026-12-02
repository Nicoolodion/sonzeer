//! Authenticated cover fetching, caching and palette extraction.

use serde::Deserialize;
use sonzeer_core::covers::CoverInfo;
use sonzeer_core::error::ApiError;
use tauri::State;
use url::Url;

use crate::state::AppState;

const ALLOWED_COVER_HOSTS: &[&str] = &[
    "dzcdn.net",
    "deezer.com",
    "mzstatic.com",
    "scdn.co",
    "spotifycdn.com",
    "images.spotify.com",
];

/// `kind` is `track`, `album`, `artist`, `playlist` or `remote`.
#[tauri::command]
pub async fn cover_cache(
    state: State<'_, AppState>,
    kind: String,
    id: Option<String>,
    url: Option<String>,
    size: Option<u32>,
) -> Result<CoverInfo, ApiError> {
    let size = match size.unwrap_or(512) {
        128 => 128,
        1024 => 1024,
        _ => 512,
    };
    let session = state.require_session().await?;
    let bytes = match kind.as_str() {
        "remote" => {
            let url = url.ok_or_else(|| ApiError::validation("url is required"))?;
            fetch_remote(&state, &url).await?
        }
        "track" | "album" | "artist" => {
            let id = id.ok_or_else(|| ApiError::validation("id is required"))?;
            let path = match kind.as_str() {
                "track" => format!("/api/v1/tracks/{id}/cover"),
                "album" => format!("/api/v1/albums/{id}/cover"),
                _ => format!("/api/v1/artists/{id}/image"),
            };
            session.client.get_bytes(&path).await?
        }
        "playlist" => {
            let id = id.ok_or_else(|| ApiError::validation("id is required"))?;
            playlist_cover(&session, &id).await?
        }
        other => return Err(ApiError::validation(format!("unknown cover kind: {other}"))),
    };
    state
        .covers
        .store(&bytes, size)
        .map_err(|e| ApiError::new(0, "cover_error", "Cover cache", e.to_string()))
}

async fn playlist_cover(
    session: &crate::state::Session,
    playlist_id: &str,
) -> Result<Vec<u8>, ApiError> {
    let response = session
        .client
        .request(
            "GET",
            &format!("/api/v1/playlists/{playlist_id}/tracks"),
            None,
            None,
        )
        .await?;
    let items = response
        .body
        .get("items")
        .and_then(|items| items.as_array())
        .ok_or_else(|| ApiError::new(404, "cover_not_found", "No cover", "Playlist is empty"))?;
    // The first track may not have artwork yet (for example right after an
    // import). Try a few entries before giving up so the playlist tile fills.
    for item in items.iter().take(12) {
        if let Some(path) = item.get("cover_url").and_then(|value| value.as_str()) {
            if let Ok(bytes) = session.client.get_bytes(path).await {
                return Ok(bytes);
            }
        }
        if let Some(track_id) = item.get("id").and_then(|id| id.as_str()) {
            if let Ok(bytes) = session
                .client
                .get_bytes(&format!("/api/v1/tracks/{track_id}/cover"))
                .await
            {
                return Ok(bytes);
            }
        }
    }
    Err(ApiError::new(
        404,
        "cover_not_found",
        "No cover",
        "No track in the playlist has cover art yet",
    ))
}

async fn fetch_remote(state: &AppState, raw_url: &str) -> Result<Vec<u8>, ApiError> {
    let url = Url::parse(raw_url).map_err(|_| ApiError::validation("invalid cover URL"))?;
    if url.scheme() != "https" {
        return Err(ApiError::validation("remote covers must use HTTPS"));
    }
    let host = url
        .host_str()
        .ok_or_else(|| ApiError::validation("cover URL has no host"))?
        .to_ascii_lowercase();
    if !ALLOWED_COVER_HOSTS
        .iter()
        .any(|allowed| host == *allowed || host.ends_with(&format!(".{allowed}")))
    {
        return Err(ApiError::validation("cover host is not allowlisted"));
    }
    let response = state
        .http
        .get(url)
        .send()
        .await
        .map_err(|e| ApiError::network(format!("cover fetch failed: {e}")))?;
    if !response.status().is_success() {
        return Err(ApiError::new(
            response.status().as_u16(),
            "cover_fetch_failed",
            "Cover fetch failed",
            String::new(),
        ));
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|e| ApiError::network(format!("cover body failed: {e}")))?;
    if bytes.len() > 12 * 1024 * 1024 {
        return Err(ApiError::validation("cover is too large"));
    }
    Ok(bytes.to_vec())
}

#[derive(Debug, Deserialize)]
pub struct CoverRequest {
    pub kind: String,
    pub id: String,
}

/// Warm the cache for a batch of covers at the smallest useful size.
#[tauri::command]
pub async fn cover_prefetch(
    state: State<'_, AppState>,
    items: Vec<CoverRequest>,
) -> Result<usize, ApiError> {
    let session = state.require_session().await?;
    let mut stored = 0;
    for item in items.into_iter().take(64) {
        let path = match item.kind.as_str() {
            "album" => format!("/api/v1/albums/{}/cover", item.id),
            "artist" => format!("/api/v1/artists/{}/image", item.id),
            "track" => format!("/api/v1/tracks/{}/cover", item.id),
            _ => continue,
        };
        if let Ok(bytes) = session.client.get_bytes(&path).await {
            if state.covers.store(&bytes, 128).is_ok() {
                stored += 1;
            }
        }
    }
    Ok(stored)
}
