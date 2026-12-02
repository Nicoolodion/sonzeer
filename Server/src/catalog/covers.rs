//! Cover lookup and byte serving.

use axum::response::Response;
use sqlx::PgPool;
use uuid::Uuid;

use crate::error::AppError;
use crate::state::AppState;
use crate::storage::paths;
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

/// Download and attach a cover immediately after a remote track is resolved,
/// so the library list has artwork without waiting for the acquisition job.
/// Best effort: any network or validation failure leaves the track unchanged.
pub async fn ensure_track_cover(
    state: &AppState,
    track_id: Uuid,
    cover_url: Option<&str>,
) -> Result<(), AppError> {
    let Some(url) = cover_url.map(str::trim).filter(|u| !u.is_empty()) else {
        return Ok(());
    };
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Ok(());
    }
    if cover_id_for_track(&state.db, track_id).await?.is_some() {
        return Ok(());
    }
    let response = match state
        .http
        .get(url)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
    {
        Ok(response) if response.status().is_success() => response,
        _ => return Ok(()),
    };
    let mime = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("image/jpeg")
        .split(';')
        .next()
        .unwrap_or("image/jpeg")
        .trim()
        .to_lowercase();
    if !mime.starts_with("image/") {
        return Ok(());
    }
    let bytes = match response.bytes().await {
        Ok(bytes) if !bytes.is_empty() && bytes.len() < 8 * 1024 * 1024 => bytes,
        _ => return Ok(()),
    };
    let hash = blake3::hash(&bytes).to_hex().to_string();
    let key = paths::cover_key(&hash);
    if !state.storage.exists(&key).await {
        if let Some(parent) = state.storage.absolute(&key).parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }
        if tokio::fs::write(state.storage.absolute(&key), &bytes)
            .await
            .is_err()
        {
            return Ok(());
        }
    }
    let cover_id = store_cover(state, &hash, &key, &mime, Some(url)).await?;
    sqlx::query("UPDATE tracks SET cover_id = COALESCE(cover_id, $2) WHERE id = $1")
        .bind(track_id)
        .bind(cover_id)
        .execute(&state.db)
        .await?;
    Ok(())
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
