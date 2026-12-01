-- Playlists, Spotify accounts and sync bookkeeping.

CREATE TABLE spotify_accounts (
    id               uuid PRIMARY KEY,
    user_id          uuid NOT NULL UNIQUE REFERENCES users(id) ON DELETE CASCADE,
    spotify_user_id  text NOT NULL UNIQUE,
    display_name     text NOT NULL DEFAULT '',
    email            text,
    access_token_enc bytea NOT NULL,
    refresh_token_enc bytea NOT NULL,
    token_expires_at timestamptz NOT NULL,
    scopes           text[] NOT NULL DEFAULT '{}',
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE playlists (
    id                    uuid PRIMARY KEY,
    owner_user_id         uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name                  text NOT NULL,
    description           text NOT NULL DEFAULT '',
    is_public             boolean NOT NULL DEFAULT false,
    source                text NOT NULL DEFAULT 'local' CHECK (source IN ('local', 'spotify')),
    spotify_playlist_id   text,
    spotify_owner_id      text,
    spotify_snapshot_id   text,
    sync_enabled          boolean NOT NULL DEFAULT true,
    last_synced_at        timestamptz,
    created_at            timestamptz NOT NULL DEFAULT now(),
    updated_at            timestamptz NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX playlists_spotify_idx
    ON playlists (owner_user_id, spotify_playlist_id)
    WHERE spotify_playlist_id IS NOT NULL;
CREATE INDEX playlists_owner_idx ON playlists (owner_user_id, created_at DESC);

CREATE TABLE playlist_tracks (
    id                     uuid PRIMARY KEY,
    playlist_id            uuid NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    track_id               uuid NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    position               bigint NOT NULL,
    added_by_user_id       uuid REFERENCES users(id) ON DELETE SET NULL,
    added_at               timestamptz NOT NULL DEFAULT now(),
    spotify_uri            text,
    spotify_added_at       timestamptz,
    removed_on_spotify_at  timestamptz,
    UNIQUE (playlist_id, track_id)
);

CREATE INDEX playlist_tracks_order_idx ON playlist_tracks (playlist_id, position);

CREATE TABLE spotify_sync_issues (
    id           uuid PRIMARY KEY,
    playlist_id  uuid NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    track_id     uuid REFERENCES tracks(id) ON DELETE SET NULL,
    kind         text NOT NULL CHECK (kind IN (
                    'track_not_found', 'local_file', 'episode', 'unavailable',
                    'rate_limited', 'api_error')),
    message      text NOT NULL DEFAULT '',
    payload      jsonb NOT NULL DEFAULT '{}'::jsonb,
    resolved_at  timestamptz,
    created_at   timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX spotify_sync_issues_playlist_idx
    ON spotify_sync_issues (playlist_id, resolved_at);
