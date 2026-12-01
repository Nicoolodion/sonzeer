//! Global catalog: metadata is shared, streaming is private.

pub mod covers;
pub mod routes;
pub mod search;

use serde::Serialize;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::acquisition::identity::{fold, Track as CanonicalTrack};
use crate::error::AppError;

#[derive(Debug, Clone, Serialize)]
pub struct TrackDto {
    pub id: Uuid,
    pub title: String,
    pub artist_id: Option<Uuid>,
    pub artist: Option<String>,
    pub album_id: Option<Uuid>,
    pub album: Option<String>,
    pub duration_ms: Option<i32>,
    pub isrc: Option<String>,
    pub track_number: Option<i32>,
    pub release_year: Option<i32>,
    pub cover_url: Option<String>,
    pub entitled: bool,
    pub available: bool,
    pub best_quality: Option<String>,
    pub stream_url: Option<String>,
    pub added_at: Option<chrono::DateTime<chrono::Utc>>,
    pub is_favorite: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AlbumDto {
    pub id: Uuid,
    pub title: String,
    pub artist_id: Option<Uuid>,
    pub artist: Option<String>,
    pub release_year: Option<i32>,
    pub release_date: Option<chrono::NaiveDate>,
    pub album_type: String,
    pub cover_url: Option<String>,
    pub track_count: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ArtistDto {
    pub id: Uuid,
    pub name: String,
    pub image_url: Option<String>,
    pub album_count: i64,
    pub track_count: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct AudioVariantDto {
    pub id: Uuid,
    pub quality_tier: String,
    pub codec: String,
    pub bit_depth: Option<i32>,
    pub sample_rate: Option<i32>,
    pub bitrate_bps: Option<i64>,
    pub duration_ms: Option<i32>,
    pub size_bytes: i64,
    pub provenance: String,
    pub source: String,
    pub scope: String,
    pub status: String,
    pub is_lossless: bool,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// Find or create the global track described by `track`.
///
/// Serialized on an advisory lock derived from the identity key so two
/// concurrent imports cannot create the same track twice.
pub async fn match_or_create(db: &PgPool, track: &CanonicalTrack) -> Result<Uuid, AppError> {
    let normalized_title = fold(&track.title);
    if normalized_title.is_empty() {
        return Err(AppError::validation(
            "track title is empty after normalization",
        ));
    }
    let lock_key = if !track.isrc.is_empty() {
        format!("isrc:{}", track.isrc.to_uppercase())
    } else {
        format!("id:{}|{}", normalized_title, fold(&track.artist))
    };

    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(&lock_key)
        .execute(&mut *tx)
        .await?;

    let artist_id = if fold(&track.artist).is_empty() {
        None
    } else {
        Some(upsert_artist(&mut tx, &track.artist).await?)
    };

    let album_id = if fold(&track.album).is_empty() {
        None
    } else {
        // Album identity needs its own lock: the unique expression index
        // cannot be targeted by ON CONFLICT, and two tracks from the same
        // album can be imported concurrently.
        let album_key = format!("album:{}|{}", fold(&track.album), fold(&track.artist));
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(&album_key)
            .execute(&mut *tx)
            .await?;
        let year = track.year.parse::<i32>().ok();
        Some(upsert_album(&mut tx, &track.album, artist_id, year).await?)
    };

    // 1. ISRC first: the only genuinely global identifier.
    if !track.isrc.is_empty() {
        let isrc = track.isrc.to_uppercase();
        if let Some(id) =
            sqlx::query_scalar::<_, Uuid>("SELECT id FROM tracks WHERE isrc = $1 LIMIT 1")
                .bind(&isrc)
                .fetch_optional(&mut *tx)
                .await?
        {
            backfill_track(&mut tx, id, track, album_id).await?;
            tx.commit().await?;
            return Ok(id);
        }
    }

    let duration_ms = if track.duration > 0.0 {
        Some((track.duration * 1000.0).round() as i32)
    } else {
        None
    };

    // 2. Normalized title + primary artist + duration gate.
    let existing = if let Some(duration) = duration_ms {
        sqlx::query_scalar::<_, Uuid>(
            r#"
            SELECT id FROM tracks
            WHERE normalized_title = $1
              AND primary_artist_id IS NOT DISTINCT FROM $2
              AND duration_ms IS NOT NULL
              AND abs(duration_ms - $3) <= 6000
            ORDER BY abs(duration_ms - $3)
            LIMIT 1
            "#,
        )
        .bind(&normalized_title)
        .bind(artist_id)
        .bind(duration)
        .fetch_optional(&mut *tx)
        .await?
    } else {
        sqlx::query_scalar::<_, Uuid>(
            r#"
            SELECT id FROM tracks
            WHERE normalized_title = $1
              AND primary_artist_id IS NOT DISTINCT FROM $2
              AND album_id IS NOT DISTINCT FROM $3
            LIMIT 1
            "#,
        )
        .bind(&normalized_title)
        .bind(artist_id)
        .bind(album_id)
        .fetch_optional(&mut *tx)
        .await?
    };

    if let Some(id) = existing {
        backfill_track(&mut tx, id, track, album_id).await?;
        tx.commit().await?;
        return Ok(id);
    }

    // 3. Insert.
    let id = Uuid::now_v7();
    let cover_id: Option<Uuid> = if track.cover.is_empty() {
        None
    } else {
        sqlx::query_scalar("SELECT id FROM covers WHERE source_url = $1 LIMIT 1")
            .bind(&track.cover)
            .fetch_optional(&mut *tx)
            .await?
    };
    let isrc = (!track.isrc.is_empty()).then(|| track.isrc.to_uppercase());
    let year = track.year.parse::<i32>().ok();
    sqlx::query(
        r#"
        INSERT INTO tracks
          (id, title, normalized_title, album_id, primary_artist_id, duration_ms, isrc,
           deezer_id, track_number, release_year, cover_id)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
        "#,
    )
    .bind(id)
    .bind(&track.title)
    .bind(&normalized_title)
    .bind(album_id)
    .bind(artist_id)
    .bind(duration_ms)
    .bind(&isrc)
    .bind(track.deezer_id)
    .bind(track.track_no)
    .bind(year)
    .bind(cover_id)
    .execute(&mut *tx)
    .await?;

    if let Some(artist_id) = artist_id {
        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role, position)
             VALUES ($1, $2, 'primary', 0) ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(artist_id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(id)
}

async fn upsert_artist(tx: &mut Transaction<'_, Postgres>, name: &str) -> Result<Uuid, AppError> {
    let normalized = fold(name);
    if let Some(id) =
        sqlx::query_scalar::<_, Uuid>("SELECT id FROM artists WHERE normalized_name = $1 LIMIT 1")
            .bind(&normalized)
            .fetch_optional(&mut **tx)
            .await?
    {
        return Ok(id);
    }
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO artists (id, name, normalized_name, sort_name)
         VALUES ($1, $2, $3, $2)
         ON CONFLICT (normalized_name) DO NOTHING",
    )
    .bind(id)
    .bind(name)
    .bind(&normalized)
    .execute(&mut **tx)
    .await?;
    Ok(
        sqlx::query_scalar::<_, Uuid>("SELECT id FROM artists WHERE normalized_name = $1")
            .bind(&normalized)
            .fetch_one(&mut **tx)
            .await?,
    )
}

async fn upsert_album(
    tx: &mut Transaction<'_, Postgres>,
    title: &str,
    artist_id: Option<Uuid>,
    year: Option<i32>,
) -> Result<Uuid, AppError> {
    let normalized = fold(title);
    if let Some(id) = sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT id FROM albums
        WHERE normalized_title = $1
          AND primary_artist_id IS NOT DISTINCT FROM $2
          AND coalesce(release_year, 0) = coalesce($3, 0)
        LIMIT 1
        "#,
    )
    .bind(&normalized)
    .bind(artist_id)
    .bind(year)
    .fetch_optional(&mut **tx)
    .await?
    {
        return Ok(id);
    }
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO albums (id, title, normalized_title, primary_artist_id, release_year)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(id)
    .bind(title)
    .bind(&normalized)
    .bind(artist_id)
    .bind(year)
    .execute(&mut **tx)
    .await?;
    if let Some(artist_id) = artist_id {
        sqlx::query(
            "INSERT INTO album_artists (album_id, artist_id, role, position)
             VALUES ($1, $2, 'primary', 0) ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(artist_id)
        .execute(&mut **tx)
        .await?;
    }
    Ok(id)
}

async fn backfill_track(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    track: &CanonicalTrack,
    album_id: Option<Uuid>,
) -> Result<(), AppError> {
    let isrc = (!track.isrc.is_empty()).then(|| track.isrc.to_uppercase());
    let duration_ms = (track.duration > 0.0).then(|| (track.duration * 1000.0).round() as i32);
    sqlx::query(
        r#"
        UPDATE tracks SET
            isrc = COALESCE(isrc, $2),
            deezer_id = COALESCE(deezer_id, $3),
            album_id = COALESCE(album_id, $4),
            duration_ms = COALESCE(duration_ms, $5),
            track_number = COALESCE(track_number, $6),
            release_year = COALESCE(release_year, $7),
            updated_at = now()
        WHERE id = $1
        "#,
    )
    .bind(id)
    .bind(&isrc)
    .bind(track.deezer_id)
    .bind(album_id)
    .bind(duration_ms)
    .bind(track.track_no)
    .bind(track.year.parse::<i32>().ok())
    .execute(&mut **tx)
    .await?;
    Ok(())
}
