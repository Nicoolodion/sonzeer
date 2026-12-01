-- Audio variants, user entitlements, previews and playback history.

CREATE TABLE audio_files (
    id                uuid PRIMARY KEY,
    track_id          uuid NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    storage_path      text NOT NULL UNIQUE,
    content_hash      text NOT NULL,
    codec             text NOT NULL,
    origin_container  text,
    bit_depth         integer,
    sample_rate       integer,
    channels          integer,
    bitrate_bps       integer,
    duration_ms       integer,
    size_bytes        bigint NOT NULL DEFAULT 0,
    is_lossless       boolean NOT NULL DEFAULT false,
    provenance        text NOT NULL DEFAULT 'unknown'
                      CHECK (provenance IN ('lossless', 'transcoded', 'unknown')),
    quality_tier      text NOT NULL DEFAULT 'lossy'
                      CHECK (quality_tier IN ('hires_lossless', 'cd_lossless', 'transcoded', 'lossy')),
    source            text NOT NULL DEFAULT 'unknown'
                      CHECK (source IN ('soulseek', 'ytdlp', 'archive', 'jamendo', 'local', 'spotify', 'unknown')),
    source_detail     jsonb NOT NULL DEFAULT '{}'::jsonb,
    match_score       numeric(4, 3),
    scope             text NOT NULL DEFAULT 'library' CHECK (scope IN ('library', 'preview')),
    status            text NOT NULL DEFAULT 'staging'
                      CHECK (status IN ('staging', 'ready', 'failed', 'deleted')),
    verified_at       timestamptz,
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now(),
    UNIQUE (track_id, content_hash)
);

CREATE INDEX audio_files_track_status_idx ON audio_files (track_id, status, scope);
CREATE INDEX audio_files_hash_idx ON audio_files (content_hash);
CREATE INDEX audio_files_quality_idx
    ON audio_files (track_id, is_lossless DESC, bit_depth DESC NULLS LAST,
                    sample_rate DESC NULLS LAST, bitrate_bps DESC NULLS LAST,
                    created_at ASC);

CREATE TABLE user_library (
    user_id            uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    track_id           uuid NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    added_via          text NOT NULL DEFAULT 'manual'
                       CHECK (added_via IN ('playlist', 'search', 'manual', 'preview', 'spotify_import')),
    source_playlist_id uuid,
    is_favorite        boolean NOT NULL DEFAULT false,
    added_at           timestamptz NOT NULL DEFAULT now(),
    updated_at         timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, track_id)
);

CREATE INDEX user_library_track_idx ON user_library (track_id);

-- `audio_file_id` stays nullable while a preview download is queued; it may
-- also reference an existing library variant, in which case promotion only
-- grants entitlement and no file is moved.
CREATE TABLE previews (
    id            uuid PRIMARY KEY,
    user_id       uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    track_id      uuid NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    audio_file_id uuid REFERENCES audio_files(id) ON DELETE SET NULL,
    expires_at    timestamptz NOT NULL,
    promoted_at   timestamptz,
    created_at    timestamptz NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX previews_active_idx
    ON previews (user_id, track_id) WHERE promoted_at IS NULL;
CREATE INDEX previews_expires_idx ON previews (expires_at);

CREATE TABLE play_history (
    id            bigserial PRIMARY KEY,
    user_id       uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    track_id      uuid NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    audio_file_id uuid REFERENCES audio_files(id) ON DELETE SET NULL,
    played_at     timestamptz NOT NULL DEFAULT now(),
    position_ms   integer,
    completed     boolean NOT NULL DEFAULT false
);

CREATE INDEX play_history_user_idx ON play_history (user_id, played_at DESC);
