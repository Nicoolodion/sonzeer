-- Global catalog. Metadata is shared; stream permission lives in user_library
-- (migration 0004).

CREATE TABLE covers (
    id            uuid PRIMARY KEY,
    content_hash  text NOT NULL UNIQUE,
    storage_path  text NOT NULL UNIQUE,
    mime          text NOT NULL,
    width         integer,
    height        integer,
    source_url    text,
    created_at    timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE artists (
    id               uuid PRIMARY KEY,
    name             text NOT NULL,
    normalized_name  text NOT NULL UNIQUE,
    sort_name        text,
    deezer_id        bigint UNIQUE,
    spotify_id       text UNIQUE,
    musicbrainz_id   text UNIQUE,
    image_cover_id   uuid REFERENCES covers(id) ON DELETE SET NULL,
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX artists_name_trgm_idx ON artists USING gin (normalized_name gin_trgm_ops);

CREATE TABLE albums (
    id                uuid PRIMARY KEY,
    title             text NOT NULL,
    normalized_title  text NOT NULL,
    primary_artist_id uuid REFERENCES artists(id) ON DELETE SET NULL,
    release_date      date,
    release_year      integer,
    album_type        text NOT NULL DEFAULT 'album',
    deezer_id         bigint UNIQUE,
    spotify_id        text UNIQUE,
    upc               text,
    cover_id          uuid REFERENCES covers(id) ON DELETE SET NULL,
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX albums_identity_idx
    ON albums (normalized_title, primary_artist_id, coalesce(release_year, 0));
CREATE INDEX albums_artist_idx ON albums (primary_artist_id);
CREATE INDEX albums_title_trgm_idx ON albums USING gin (normalized_title gin_trgm_ops);

CREATE TABLE tracks (
    id                uuid PRIMARY KEY,
    title             text NOT NULL,
    normalized_title  text NOT NULL,
    album_id          uuid REFERENCES albums(id) ON DELETE SET NULL,
    primary_artist_id uuid REFERENCES artists(id) ON DELETE SET NULL,
    duration_ms       integer,
    isrc              text,
    spotify_id        text UNIQUE,
    deezer_id         bigint UNIQUE,
    musicbrainz_id    text,
    track_number      integer,
    disc_number       integer,
    explicit          boolean NOT NULL DEFAULT false,
    release_year      integer,
    cover_id          uuid REFERENCES covers(id) ON DELETE SET NULL,
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX tracks_isrc_idx ON tracks (isrc) WHERE isrc IS NOT NULL;
CREATE INDEX tracks_artist_idx ON tracks (primary_artist_id);
CREATE INDEX tracks_album_idx ON tracks (album_id);
CREATE INDEX tracks_identity_idx ON tracks (normalized_title, duration_ms);
CREATE INDEX tracks_title_trgm_idx ON tracks USING gin (normalized_title gin_trgm_ops);

CREATE TABLE track_artists (
    track_id  uuid NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    artist_id uuid NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    role      text NOT NULL DEFAULT 'primary' CHECK (role IN ('primary', 'featured')),
    position  integer NOT NULL DEFAULT 0,
    PRIMARY KEY (track_id, artist_id, role)
);

CREATE TABLE album_artists (
    album_id  uuid NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
    artist_id uuid NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    role      text NOT NULL DEFAULT 'primary' CHECK (role IN ('primary', 'featured')),
    position  integer NOT NULL DEFAULT 0,
    PRIMARY KEY (album_id, artist_id, role)
);
