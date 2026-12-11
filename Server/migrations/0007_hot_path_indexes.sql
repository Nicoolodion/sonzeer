-- Indexes for hot paths that currently scan JSON payloads or group history.

-- Fetch deduplication and playlist attachment look up jobs by payload key.
CREATE INDEX IF NOT EXISTS jobs_fetch_track_idx
    ON jobs ((payload->>'track_id'))
    WHERE kind = 'fetch_audio' AND status IN ('queued', 'running');

CREATE INDEX IF NOT EXISTS jobs_playlist_payload_idx
    ON jobs ((payload->>'playlist_id'))
    WHERE status IN ('queued', 'running');

-- "Most played" and per-track history aggregates.
CREATE INDEX IF NOT EXISTS play_history_track_idx
    ON play_history (user_id, track_id);

-- Playlist SSE replay filters job events by payload playlist id.
CREATE INDEX IF NOT EXISTS job_events_playlist_idx
    ON job_events ((data->>'playlist_id'))
    WHERE data ? 'playlist_id';
