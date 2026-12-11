//! OS media controls abstraction.
//!
//! Desktop uses `souvlaki` (MPRIS on Linux, SMTC on Windows) and Android uses a
//! Kotlin MediaSession. Both live behind this trait so the engine does not care
//! which one is active, and tests use [`NullMediaControls`].

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackStatus {
    Stopped,
    Paused,
    Playing,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaMetadata {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: Option<u64>,
    #[serde(skip)]
    pub cover: Option<Vec<u8>>,
    /// Local `file://` URL used by MPRIS/SMTC artwork.
    #[serde(skip)]
    pub cover_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type", content = "value")]
pub enum MediaCommand {
    Play,
    Pause,
    Next,
    Previous,
    Stop,
    Seek(u64),
    SetVolume(f32),
}

pub trait MediaControls: Send + Sync {
    /// Update metadata. `cover` bytes are for the OS notification artwork.
    fn set_metadata(&self, metadata: &MediaMetadata);
    fn set_playback(&self, status: PlaybackStatus);
    fn set_position(&self, position_ms: u64);
    /// Commands queued by the OS since the last call.
    fn drain_commands(&self) -> Vec<MediaCommand>;
}

/// No-op implementation used on platforms without a bridge yet and in tests.
#[derive(Default)]
pub struct NullMediaControls;

impl MediaControls for NullMediaControls {
    fn set_metadata(&self, _metadata: &MediaMetadata) {}
    fn set_playback(&self, _status: PlaybackStatus) {}
    fn set_position(&self, _position_ms: u64) {}
    fn drain_commands(&self) -> Vec<MediaCommand> {
        Vec::new()
    }
}
