//! Read queries for catalog browsing and search.

use base64::Engine;
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::acquisition::identity::fold;
use crate::catalog::{AlbumDto, ArtistDto, TrackDto};
use crate::error::AppError;
use crate::state::AppState;

#[derive(Debug, Clone, Copy)]
pub struct Pagination {
    pub limit: i64,
    pub offset: i64,
}

/// Sort order for track listings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrackOrder {
    /// Search relevance when a query is present, newest catalog rows first.
    #[default]
    Relevance,
    /// Most recently added to the caller's library first.
    AddedAt,
    /// Alphabetical by normalized title.
    Title,
    /// Alphabetical by artist, then title.
    Artist,
    /// Album running order: disc, then track number, then title.
    Album,
}

impl TrackOrder {
    /// Parse the `sort` query parameter. Unknown values fall back to
    /// `default`, so an old client can never get a 400 from a typo.
    pub fn parse(value: Option<&str>, default: Self) -> Self {
        match value.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("added_at") | Some("recent") | Some("recently_added") => Self::AddedAt,
            Some("title") => Self::Title,
            Some("artist") => Self::Artist,
            Some("album") => Self::Album,
            Some("relevance") => Self::Relevance,
            _ => default,
        }
    }

    fn order_clause(self) -> &'static str {
        match self {
            Self::Relevance => {
                "ORDER BY CASE WHEN $2::text IS NULL THEN 0 ELSE GREATEST( \
                     similarity(t.normalized_title, $2), \
                     similarity(COALESCE(ar.normalized_name, ''), $2), \
                     word_similarity($2, COALESCE(t.normalized_title, '') || ' ' || \
                         COALESCE(ar.normalized_name, '')), \
                     word_similarity(COALESCE(t.normalized_title, ''), $2) \
                 ) END DESC, t.created_at DESC"
            }
            Self::AddedAt => {
                "ORDER BY ul.added_at DESC NULLS LAST, t.created_at DESC"
            }
            Self::Title => "ORDER BY t.normalized_title ASC NULLS LAST, t.created_at DESC",
            Self::Artist => {
                "ORDER BY ar.name ASC NULLS LAST, t.normalized_title ASC NULLS LAST, t.created_at DESC"
            }
            Self::Album => {
                "ORDER BY t.disc_number ASC NULLS LAST, t.track_number ASC NULLS LAST, \
                 t.normalized_title ASC NULLS LAST, t.created_at ASC"
            }
        }
    }
}

impl Pagination {
    pub fn parse(limit: Option<i64>, cursor: Option<&str>) -> Self {
        let limit = limit.unwrap_or(50).clamp(1, 100);
        let offset = cursor
            .and_then(|c| {
                base64::engine::general_purpose::URL_SAFE_NO_PAD
                    .decode(c)
                    .ok()
            })
            .and_then(|b| String::from_utf8(b).ok())
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0)
            .max(0);
        Self { limit, offset }
    }

    pub fn next_cursor(&self, returned: usize) -> Option<String> {
        if returned as i64 >= self.limit {
            Some(
                base64::engine::general_purpose::URL_SAFE_NO_PAD
                    .encode((self.offset + self.limit).to_string()),
            )
        } else {
            None
        }
    }
}

#[derive(sqlx::FromRow)]
struct TrackRow {
    id: Uuid,
    title: String,
    artist_id: Option<Uuid>,
    artist: Option<String>,
    album_id: Option<Uuid>,
    album: Option<String>,
    duration_ms: Option<i32>,
    isrc: Option<String>,
    track_number: Option<i32>,
    release_year: Option<i32>,
    cover_id: Option<Uuid>,
    entitled: bool,
    best_quality: Option<String>,
    added_at: Option<DateTime<Utc>>,
    is_favorite: bool,
}

impl TrackRow {
    fn dto(&self) -> TrackDto {
        let available = self.best_quality.is_some();
        let stream_url =
            (self.entitled && available).then(|| format!("/api/v1/tracks/{}/stream", self.id));
        TrackDto {
            id: self.id,
            title: self.title.clone(),
            artist_id: self.artist_id,
            artist: self.artist.clone(),
            album_id: self.album_id,
            album: self.album.clone(),
            duration_ms: self.duration_ms,
            isrc: self.isrc.clone(),
            track_number: self.track_number,
            release_year: self.release_year,
            cover_url: self
                .cover_id
                .map(|_| format!("/api/v1/tracks/{}/cover", self.id)),
            entitled: self.entitled,
            available,
            best_quality: self.best_quality.clone(),
            stream_url,
            added_at: self.added_at,
            is_favorite: self.is_favorite,
        }
    }
}

const TRACK_SELECT: &str = r#"
SELECT t.id, t.title,
       t.primary_artist_id AS artist_id, ar.name AS artist,
       t.album_id, al.title AS album,
       t.duration_ms, t.isrc, t.track_number,
       COALESCE(t.release_year, al.release_year) AS release_year,
       COALESCE(t.cover_id, al.cover_id) AS cover_id,
       EXISTS (
           SELECT 1 FROM user_library ul WHERE ul.user_id = $1 AND ul.track_id = t.id
       ) AS entitled,
       best.quality_tier AS best_quality,
       ul.added_at AS added_at,
       COALESCE(ul.is_favorite, false) AS is_favorite
FROM tracks t
LEFT JOIN artists ar ON ar.id = t.primary_artist_id
LEFT JOIN albums al ON al.id = t.album_id
LEFT JOIN user_library ul ON ul.user_id = $1 AND ul.track_id = t.id
LEFT JOIN LATERAL (
    SELECT af.quality_tier
    FROM audio_files af
    WHERE af.track_id = t.id AND af.status = 'ready' AND af.scope = 'library'
    ORDER BY af.is_lossless DESC, af.bit_depth DESC NULLS LAST,
             af.sample_rate DESC NULLS LAST, af.bitrate_bps DESC NULLS LAST,
             af.created_at ASC
    LIMIT 1
) best ON true
"#;

#[allow(clippy::too_many_arguments)]
pub async fn list_tracks(
    state: &AppState,
    user_id: Uuid,
    q: Option<&str>,
    artist_id: Option<Uuid>,
    album_id: Option<Uuid>,
    has_audio: Option<bool>,
    entitled_only: bool,
    favorites_only: bool,
    order: TrackOrder,
    page: Pagination,
) -> Result<Vec<TrackDto>, AppError> {
    let folded = q.map(fold).filter(|s| !s.is_empty());
    let sql = format!(
        "{TRACK_SELECT}
         WHERE ($2::text IS NULL
                OR t.normalized_title ILIKE '%' || $2 || '%'
                OR ar.normalized_name ILIKE '%' || $2 || '%'
                OR (COALESCE(t.normalized_title, '') || ' ' ||
                    COALESCE(ar.normalized_name, '')) ILIKE '%' || $2 || '%'
                OR similarity(t.normalized_title, $2) > 0.2
                OR similarity(COALESCE(ar.normalized_name, ''), $2) > 0.2
                OR word_similarity($2, COALESCE(t.normalized_title, '') || ' ' ||
                    COALESCE(ar.normalized_name, '')) > 0.4)
           AND ($3::uuid IS NULL OR t.primary_artist_id = $3)
           AND ($4::uuid IS NULL OR t.album_id = $4)
           AND ($5::bool IS NULL OR ($5 AND best.quality_tier IS NOT NULL)
                OR (NOT $5 AND best.quality_tier IS NULL))
           AND (NOT $6::bool OR ul.track_id IS NOT NULL)
           AND (NOT $9::bool OR COALESCE(ul.is_favorite, false))
         {}
         LIMIT $7 OFFSET $8",
        order.order_clause()
    );
    let rows = sqlx::query_as::<_, TrackRow>(&sql)
        .bind(user_id)
        .bind(folded)
        .bind(artist_id)
        .bind(album_id)
        .bind(has_audio)
        .bind(entitled_only)
        .bind(page.limit)
        .bind(page.offset)
        .bind(favorites_only)
        .fetch_all(&state.db)
        .await?;
    Ok(rows.iter().map(TrackRow::dto).collect())
}

/// Fetch several tracks at once, preserving the caller's ability to restore
/// its own order. Used by lists (playlists, queues) that would otherwise run
/// one query per track.
pub async fn get_tracks_by_ids(
    state: &AppState,
    user_id: Uuid,
    track_ids: &[Uuid],
) -> Result<std::collections::HashMap<Uuid, TrackDto>, AppError> {
    if track_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    let sql = format!("{TRACK_SELECT} WHERE t.id = ANY($2)");
    let rows = sqlx::query_as::<_, TrackRow>(&sql)
        .bind(user_id)
        .bind(track_ids)
        .fetch_all(&state.db)
        .await?;
    Ok(rows.into_iter().map(|row| (row.id, row.dto())).collect())
}

pub async fn get_track(
    state: &AppState,
    user_id: Uuid,
    track_id: Uuid,
) -> Result<Option<TrackDto>, AppError> {
    let sql = format!("{TRACK_SELECT} WHERE t.id = $2");
    Ok(sqlx::query_as::<_, TrackRow>(&sql)
        .bind(user_id)
        .bind(track_id)
        .fetch_optional(&state.db)
        .await?
        .map(|r| r.dto()))
}

#[derive(sqlx::FromRow)]
struct AlbumRow {
    id: Uuid,
    title: String,
    artist_id: Option<Uuid>,
    artist: Option<String>,
    release_year: Option<i32>,
    release_date: Option<chrono::NaiveDate>,
    album_type: String,
    cover_id: Option<Uuid>,
    track_count: i64,
}

impl AlbumRow {
    fn dto(&self) -> AlbumDto {
        AlbumDto {
            id: self.id,
            title: self.title.clone(),
            artist_id: self.artist_id,
            artist: self.artist.clone(),
            release_year: self.release_year,
            release_date: self.release_date,
            album_type: self.album_type.clone(),
            cover_url: self
                .cover_id
                .map(|_| format!("/api/v1/albums/{}/cover", self.id)),
            track_count: self.track_count,
        }
    }
}

pub async fn list_albums(
    state: &AppState,
    q: Option<&str>,
    artist_id: Option<Uuid>,
    page: Pagination,
) -> Result<Vec<AlbumDto>, AppError> {
    let folded = q.map(fold).filter(|s| !s.is_empty());
    let rows = sqlx::query_as::<_, AlbumRow>(
        r#"
        SELECT al.id, al.title, al.primary_artist_id AS artist_id, ar.name AS artist,
               al.release_year, al.release_date, al.album_type, al.cover_id,
               (SELECT count(*) FROM tracks t WHERE t.album_id = al.id) AS track_count
        FROM albums al
        LEFT JOIN artists ar ON ar.id = al.primary_artist_id
        WHERE ($1::text IS NULL
               OR al.normalized_title ILIKE '%' || $1 || '%'
               OR ar.normalized_name ILIKE '%' || $1 || '%'
               OR (COALESCE(al.normalized_title, '') || ' ' ||
                   COALESCE(ar.normalized_name, '')) ILIKE '%' || $1 || '%'
               OR similarity(al.normalized_title, $1) > 0.2
               OR similarity(COALESCE(ar.normalized_name, ''), $1) > 0.2
               OR word_similarity($1, COALESCE(al.normalized_title, '') || ' ' ||
                   COALESCE(ar.normalized_name, '')) > 0.4)
          AND ($2::uuid IS NULL OR al.primary_artist_id = $2)
        ORDER BY CASE WHEN $1::text IS NULL THEN 0 ELSE GREATEST(
                     similarity(al.normalized_title, $1),
                     similarity(COALESCE(ar.normalized_name, ''), $1),
                     word_similarity($1, COALESCE(al.normalized_title, '') || ' ' ||
                         COALESCE(ar.normalized_name, '')),
                     word_similarity(COALESCE(al.normalized_title, ''), $1)
                 ) END DESC,
                 al.release_year DESC NULLS LAST
        LIMIT $3 OFFSET $4
        "#,
    )
    .bind(folded)
    .bind(artist_id)
    .bind(page.limit)
    .bind(page.offset)
    .fetch_all(&state.db)
    .await?;
    Ok(rows.iter().map(AlbumRow::dto).collect())
}

pub async fn get_album(state: &AppState, album_id: Uuid) -> Result<Option<AlbumDto>, AppError> {
    let rows = sqlx::query_as::<_, AlbumRow>(
        r#"
        SELECT al.id, al.title, al.primary_artist_id AS artist_id, ar.name AS artist,
               al.release_year, al.release_date, al.album_type, al.cover_id,
               (SELECT count(*) FROM tracks t WHERE t.album_id = al.id) AS track_count
        FROM albums al LEFT JOIN artists ar ON ar.id = al.primary_artist_id
        WHERE al.id = $1
        "#,
    )
    .bind(album_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(rows.map(|r| r.dto()))
}

#[derive(sqlx::FromRow)]
struct ArtistRow {
    id: Uuid,
    name: String,
    image_cover_id: Option<Uuid>,
    album_count: i64,
    track_count: i64,
}

impl ArtistRow {
    fn dto(&self) -> ArtistDto {
        ArtistDto {
            id: self.id,
            name: self.name.clone(),
            image_url: self
                .image_cover_id
                .map(|_| format!("/api/v1/artists/{}/image", self.id)),
            album_count: self.album_count,
            track_count: self.track_count,
        }
    }
}

pub async fn list_artists(
    state: &AppState,
    q: Option<&str>,
    page: Pagination,
) -> Result<Vec<ArtistDto>, AppError> {
    let folded = q.map(fold).filter(|s| !s.is_empty());
    let rows = sqlx::query_as::<_, ArtistRow>(
        r#"
        SELECT ar.id, ar.name, ar.image_cover_id,
               (SELECT count(*) FROM albums al WHERE al.primary_artist_id = ar.id) AS album_count,
               (SELECT count(*) FROM tracks t WHERE t.primary_artist_id = ar.id) AS track_count
        FROM artists ar
        WHERE ($1::text IS NULL
               OR ar.normalized_name ILIKE '%' || $1 || '%'
               OR similarity(ar.normalized_name, $1) > 0.2
               OR word_similarity($1, ar.normalized_name) > 0.4)
        ORDER BY CASE WHEN $1::text IS NULL THEN 0 ELSE GREATEST(
                     similarity(ar.normalized_name, $1),
                     word_similarity($1, ar.normalized_name),
                     word_similarity(ar.normalized_name, $1)
                 ) END DESC,
                 ar.name ASC
        LIMIT $2 OFFSET $3
        "#,
    )
    .bind(folded)
    .bind(page.limit)
    .bind(page.offset)
    .fetch_all(&state.db)
    .await?;
    Ok(rows.iter().map(ArtistRow::dto).collect())
}

pub async fn get_artist(state: &AppState, artist_id: Uuid) -> Result<Option<ArtistDto>, AppError> {
    let row = sqlx::query_as::<_, ArtistRow>(
        r#"
        SELECT ar.id, ar.name, ar.image_cover_id,
               (SELECT count(*) FROM albums al WHERE al.primary_artist_id = ar.id) AS album_count,
               (SELECT count(*) FROM tracks t WHERE t.primary_artist_id = ar.id) AS track_count
        FROM artists ar WHERE ar.id = $1
        "#,
    )
    .bind(artist_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(row.map(|r| r.dto()))
}

#[derive(Serialize)]
pub struct SearchResults {
    pub tracks: Vec<TrackDto>,
    pub albums: Vec<AlbumDto>,
    pub artists: Vec<ArtistDto>,
}

pub async fn search_all(
    state: &AppState,
    user_id: Uuid,
    q: &str,
    types: &[String],
    limit: i64,
) -> Result<SearchResults, AppError> {
    let page = Pagination {
        limit: limit.clamp(1, 50),
        offset: 0,
    };
    let want = |name: &str| types.is_empty() || types.iter().any(|t| t == name);
    let tracks = if want("tracks") {
        list_tracks(
            state,
            user_id,
            Some(q),
            None,
            None,
            None,
            false,
            false,
            TrackOrder::Relevance,
            page,
        )
        .await?
    } else {
        Vec::new()
    };
    let albums = if want("albums") {
        list_albums(state, Some(q), None, page).await?
    } else {
        Vec::new()
    };
    let artists = if want("artists") {
        list_artists(state, Some(q), page).await?
    } else {
        Vec::new()
    };
    Ok(SearchResults {
        tracks,
        albums,
        artists,
    })
}
