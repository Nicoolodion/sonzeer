//! Playlists: local-first, optionally mirrored to Spotify.

pub mod routes;
pub mod sync;

use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
pub struct PlaylistDto {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub is_public: bool,
    pub source: String,
    pub spotify_playlist_id: Option<String>,
    pub sync_enabled: bool,
    pub track_count: i64,
    pub ready_count: i64,
    pub last_synced_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlaylistTrackDto {
    pub id: Uuid,
    pub position: i64,
    pub added_at: DateTime<Utc>,
    pub spotify_uri: Option<String>,
    pub removed_on_spotify_at: Option<DateTime<Utc>>,
    #[serde(flatten)]
    pub track: crate::catalog::TrackDto,
}

#[derive(Debug, Serialize)]
pub struct PlaylistDetail {
    #[serde(flatten)]
    pub playlist: PlaylistDto,
    pub etag: String,
}
