//! Cover lookup and byte serving.

use axum::response::Response;
use sqlx::PgPool;
use uuid::Uuid;

use crate::error::AppError;
use crate::state::AppState;
use crate::storage::stream::bytes_response;

#[derive(sqlx::FromRow)]
struct CoverRow {
    storage_path: String,
    mime: String,
    content_hash: String,
}

pub async fn cover_id_for_track(db: &PgPool, track_id: Uuid) -> Result<Option<Uuid>, AppError> {
    Ok(sqlx::query_scalar::<_, Option<Uuid>>(
        "SELECT COALESCE(t.cover_id, a.cover_id, ar.image_cover_id)
         FROM tracks t
         LEFT JOIN albums a ON a.id = t.album_id
         LEFT JOIN artists ar ON ar.id = t.primary_artist_id
         WHERE t.id = $1",
    )
    .bind(track_id)
    .fetch_optional(db)
    .await?
    .flatten())
}

pub async fn cover_id_for_album(db: &PgPool, album_id: Uuid) -> Result<Option<Uuid>, AppError> {
    Ok(sqlx::query_scalar::<_, Option<Uuid>>(
        "SELECT COALESCE(a.cover_id, ar.image_cover_id)
         FROM albums a LEFT JOIN artists ar ON ar.id = a.primary_artist_id
         WHERE a.id = $1",
    )
    .bind(album_id)
    .fetch_optional(db)
    .await?
    .flatten())
}

pub async fn cover_id_for_artist(db: &PgPool, artist_id: Uuid) -> Result<Option<Uuid>, AppError> {
    Ok(
        sqlx::query_scalar::<_, Option<Uuid>>("SELECT image_cover_id FROM artists WHERE id = $1")
            .bind(artist_id)
            .fetch_optional(db)
            .await?
            .flatten(),
    )
}

pub async fn serve_cover(state: &AppState, cover_id: Option<Uuid>) -> Result<Response, AppError> {
    let Some(cover_id) = cover_id else {
        return Err(AppError::not_found(
            "not_found",
            "No cover art is available",
        ));
    };
    let row = sqlx::query_as::<_, CoverRow>(
        "SELECT storage_path, mime, content_hash FROM covers WHERE id = $1",
    )
    .bind(cover_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::not_found("not_found", "No cover art is available"))?;
    let path = state.storage.absolute(&row.storage_path);
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|_| AppError::not_found("not_found", "Cover file is missing"))?;
    Ok(bytes_response(
        &row.mime,
        &format!("\"{}\"", row.content_hash),
        bytes,
    ))
}

/// Store a cover from a downloaded URL. Used by acquisition and backfill.
pub async fn store_cover(
    state: &AppState,
    content_hash: &str,
    storage_path: &str,
    mime: &str,
    source_url: Option<&str>,
) -> Result<Uuid, AppError> {
    if let Some(id) = sqlx::query_scalar::<_, Uuid>("SELECT id FROM covers WHERE content_hash = $1")
        .bind(content_hash)
        .fetch_optional(&state.db)
        .await?
    {
        return Ok(id);
    }
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO covers (id, content_hash, storage_path, mime, source_url)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (content_hash) DO NOTHING",
    )
    .bind(id)
    .bind(content_hash)
    .bind(storage_path)
    .bind(mime)
    .bind(source_url)
    .execute(&state.db)
    .await?;
    Ok(
        sqlx::query_scalar::<_, Uuid>("SELECT id FROM covers WHERE content_hash = $1")
            .bind(content_hash)
            .fetch_one(&state.db)
            .await?,
    )
}
