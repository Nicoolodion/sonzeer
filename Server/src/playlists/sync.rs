//! Playlist ordering helpers shared by imports and sync.

use sqlx::PgPool;
use uuid::Uuid;

use crate::error::AppError;

pub async fn next_position(db: &PgPool, playlist_id: Uuid) -> Result<i64, AppError> {
    Ok(sqlx::query_scalar(
        "SELECT COALESCE(max(position), 0) + 1000 FROM playlist_tracks WHERE playlist_id = $1",
    )
    .bind(playlist_id)
    .fetch_one(db)
    .await?)
}
