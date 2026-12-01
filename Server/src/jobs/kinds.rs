//! Job kind registry: priorities, retry budgets and string mapping.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    ImportSpotifyPlaylist,
    SyncSpotifyPlaylist,
    PushSpotifyPlaylist,
    FetchAudio,
    FetchPreview,
    PromotePreview,
    RecheckLossless,
    CleanupPreviews,
    CleanupJobEvents,
    SpotifyTokenRefresh,
    LibraryScan,
    Noop,
}

impl JobKind {
    pub fn as_str(self) -> &'static str {
        match self {
            JobKind::ImportSpotifyPlaylist => "import_spotify_playlist",
            JobKind::SyncSpotifyPlaylist => "sync_spotify_playlist",
            JobKind::PushSpotifyPlaylist => "push_spotify_playlist",
            JobKind::FetchAudio => "fetch_audio",
            JobKind::FetchPreview => "fetch_preview",
            JobKind::PromotePreview => "promote_preview",
            JobKind::RecheckLossless => "recheck_lossless",
            JobKind::CleanupPreviews => "cleanup_previews",
            JobKind::CleanupJobEvents => "cleanup_job_events",
            JobKind::SpotifyTokenRefresh => "spotify_token_refresh",
            JobKind::LibraryScan => "library_scan",
            JobKind::Noop => "noop",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "import_spotify_playlist" => JobKind::ImportSpotifyPlaylist,
            "sync_spotify_playlist" => JobKind::SyncSpotifyPlaylist,
            "push_spotify_playlist" => JobKind::PushSpotifyPlaylist,
            "fetch_audio" => JobKind::FetchAudio,
            "fetch_preview" => JobKind::FetchPreview,
            "promote_preview" => JobKind::PromotePreview,
            "recheck_lossless" => JobKind::RecheckLossless,
            "cleanup_previews" => JobKind::CleanupPreviews,
            "cleanup_job_events" => JobKind::CleanupJobEvents,
            "spotify_token_refresh" => JobKind::SpotifyTokenRefresh,
            "library_scan" => JobKind::LibraryScan,
            "noop" => JobKind::Noop,
            _ => return None,
        })
    }

    /// Lower number = picked first.
    pub fn default_priority(self) -> i16 {
        match self {
            JobKind::FetchPreview | JobKind::ImportSpotifyPlaylist => 10,
            JobKind::PromotePreview | JobKind::PushSpotifyPlaylist => 20,
            JobKind::FetchAudio | JobKind::SyncSpotifyPlaylist => 100,
            JobKind::RecheckLossless | JobKind::LibraryScan => 200,
            JobKind::SpotifyTokenRefresh => 150,
            JobKind::CleanupPreviews | JobKind::CleanupJobEvents => 300,
            JobKind::Noop => 500,
        }
    }

    pub fn default_max_attempts(self) -> i32 {
        match self {
            JobKind::FetchAudio | JobKind::FetchPreview => 3,
            JobKind::ImportSpotifyPlaylist | JobKind::SyncSpotifyPlaylist => 5,
            JobKind::PushSpotifyPlaylist => 5,
            JobKind::RecheckLossless => 2,
            JobKind::CleanupPreviews | JobKind::CleanupJobEvents => 1,
            JobKind::PromotePreview => 5,
            JobKind::SpotifyTokenRefresh => 3,
            JobKind::LibraryScan => 1,
            JobKind::Noop => 1,
        }
    }

    /// Permanent failures should not consume the retry budget.
    pub fn retryable(self) -> bool {
        !matches!(
            self,
            JobKind::Noop
                | JobKind::CleanupPreviews
                | JobKind::CleanupJobEvents
                | JobKind::LibraryScan
        )
    }
}

/// Backoff in seconds, exponential with jitter.
pub fn backoff_secs(attempts: i32) -> i64 {
    let base = 5i64.saturating_mul(2i64.saturating_pow(attempts.clamp(0, 8) as u32));
    let capped = base.min(900);
    let jitter = rand::random::<u64>() % (capped as u64 / 4 + 1);
    capped + jitter as i64
}
