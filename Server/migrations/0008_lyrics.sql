-- Cached lyrics per track. A row is the durable result of one or more
-- provider lookups; a missing/instrumental row intentionally suppresses
-- automatic re-queueing until a manual refresh forces a new fetch.

CREATE TABLE track_lyrics (
  track_id uuid PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
  status text NOT NULL CHECK (status IN ('available','missing','instrumental')),
  synced boolean NOT NULL DEFAULT false,
  provider text NOT NULL,
  lrc text,
  plain text,
  score real,
  matched_artist text,
  matched_title text,
  matched_album text,
  matched_duration_ms integer,
  fetched_at timestamptz NOT NULL DEFAULT now(),
  updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX track_lyrics_status_idx ON track_lyrics (status, fetched_at);
