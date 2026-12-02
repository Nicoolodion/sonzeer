//! Preview endpoints: create, list, inspect, delete and stream.

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::auth::extractors::AuthUser;
use crate::error::{ApiResult, AppError};
use crate::state::AppState;
use crate::storage::stream::{self, StreamMeta};

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct PreviewDto {
    pub id: Uuid,
    pub track_id: Uuid,
    pub title: String,
    pub artist: Option<String>,
    pub audio_file_id: Option<Uuid>,
    pub status: String,
    pub expires_at: DateTime<Utc>,
    pub promoted_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct PreviewRow {
    id: Uuid,
    track_id: Uuid,
    title: String,
    artist: Option<String>,
    audio_file_id: Option<Uuid>,
    audio_status: Option<String>,
    expires_at: DateTime<Utc>,
    promoted_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

impl From<PreviewRow> for PreviewDto {
    fn from(r: PreviewRow) -> Self {
        let status = if r.expires_at < Utc::now() && r.promoted_at.is_none() {
            "expired"
        } else if r.audio_file_id.is_none() {
            "queued"
        } else if matches!(r.audio_status.as_deref(), Some("failed") | Some("deleted")) {
            "failed"
        } else if r.promoted_at.is_some() {
            "promoted"
        } else {
            "ready"
        };
        PreviewDto {
            id: r.id,
            track_id: r.track_id,
            title: r.title,
            artist: r.artist,
            audio_file_id: r.audio_file_id,
            status: status.to_string(),
            expires_at: r.expires_at,
            promoted_at: r.promoted_at,
            created_at: r.created_at,
        }
    }
}

const PREVIEW_SELECT: &str = r#"
SELECT p.id, p.track_id, t.title, ar.name AS artist, p.audio_file_id,
       af.status AS audio_status, p.expires_at, p.promoted_at, p.created_at
FROM previews p
JOIN tracks t ON t.id = p.track_id
LEFT JOIN artists ar ON ar.id = t.primary_artist_id
LEFT JOIN audio_files af ON af.id = p.audio_file_id
"#;

/// Load one preview as the same DTO `GET /previews/{id}` returns. Creation
/// uses it too, so both endpoints always expose `id` (not `preview_id`).
pub async fn preview_dto(
    state: &AppState,
    user_id: Uuid,
    preview_id: Uuid,
) -> Result<PreviewDto, AppError> {
    let row = sqlx::query_as::<_, PreviewRow>(&format!(
        "{PREVIEW_SELECT} WHERE p.id = $1 AND p.user_id = $2"
    ))
    .bind(preview_id)
    .bind(user_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::not_found("not_found", "Preview not found"))?;
    Ok(row.into())
}

pub async fn list(
    State(state): State<AppState>,
    user: AuthUser,
) -> ApiResult<Json<Vec<PreviewDto>>> {
    let rows = sqlx::query_as::<_, PreviewRow>(&format!(
        "{PREVIEW_SELECT}
             WHERE p.user_id = $1 AND p.promoted_at IS NULL AND p.expires_at > now()
             ORDER BY p.created_at DESC"
    ))
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

pub async fn get_one(
    State(state): State<AppState>,
    user: AuthUser,
    Path(preview_id): Path<Uuid>,
) -> ApiResult<Json<PreviewDto>> {
    Ok(Json(preview_dto(&state, user.id, preview_id).await?))
}

pub async fn delete_one(
    State(state): State<AppState>,
    user: AuthUser,
    Path(preview_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = state.db.begin().await?;
    let audio_id: Option<Uuid> =
        sqlx::query_scalar("SELECT audio_file_id FROM previews WHERE id = $1 AND user_id = $2")
            .bind(preview_id)
            .bind(user.id)
            .fetch_optional(&mut *tx)
            .await?
            .flatten();
    let affected = sqlx::query("DELETE FROM previews WHERE id = $1 AND user_id = $2")
        .bind(preview_id)
        .bind(user.id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if affected == 0 {
        return Err(AppError::not_found("not_found", "Preview not found"));
    }
    // Do not let a queued download file private audio for a deleted preview.
    sqlx::query(
        "UPDATE jobs SET cancel_requested = true,
                status = CASE WHEN status = 'queued' THEN 'cancelled' ELSE status END,
                finished_at = CASE WHEN status = 'queued' THEN now() ELSE finished_at END,
                updated_at = now()
         WHERE kind = 'fetch_preview' AND status IN ('queued', 'running')
           AND payload->>'preview_id' = $1",
    )
    .bind(preview_id.to_string())
    .execute(&mut *tx)
    .await?;
    if let Some(audio_id) = audio_id {
        let referenced: i64 =
            sqlx::query_scalar("SELECT count(*) FROM previews WHERE audio_file_id = $1")
                .bind(audio_id)
                .fetch_one(&mut *tx)
                .await?;
        if referenced == 0 {
            let audio: Option<(String, String)> =
                sqlx::query_as("SELECT scope, storage_path FROM audio_files WHERE id = $1")
                    .bind(audio_id)
                    .fetch_optional(&mut *tx)
                    .await?;
            if let Some((scope, storage_path)) = audio {
                if scope == "preview" {
                    sqlx::query("DELETE FROM audio_files WHERE id = $1")
                        .bind(audio_id)
                        .execute(&mut *tx)
                        .await?;
                    tx.commit().await?;
                    state.storage.delete(&storage_path).await.ok();
                    return Ok(Json(serde_json::json!({"deleted": true})));
                }
            }
        }
    }
    tx.commit().await?;
    Ok(Json(serde_json::json!({"deleted": true})))
}

pub async fn create(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<serde_json::Value>,
) -> ApiResult<Json<PreviewDto>> {
    let track_id = body
        .get("track_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| AppError::validation("track_id is required"))?;
    Ok(Json(super::create_preview(&state, &user, track_id).await?))
}

pub async fn stream_preview(
    State(state): State<AppState>,
    user: AuthUser,
    headers: HeaderMap,
    Path(preview_id): Path<Uuid>,
) -> ApiResult<axum::response::Response> {
    #[derive(sqlx::FromRow)]
    struct Row {
        expires_at: DateTime<Utc>,
        promoted_at: Option<DateTime<Utc>>,
        audio_file_id: Option<Uuid>,
    }
    let preview = sqlx::query_as::<_, Row>(
        "SELECT expires_at, promoted_at, audio_file_id FROM previews
         WHERE id = $1 AND user_id = $2",
    )
    .bind(preview_id)
    .bind(user.id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::not_found("not_found", "Preview not found"))?;

    if preview.expires_at < Utc::now() && preview.promoted_at.is_none() {
        return Err(AppError::new(
            axum::http::StatusCode::GONE,
            "preview_expired",
            "Preview expired",
            "This preview has expired.",
        ));
    }
    let Some(audio_id) = preview.audio_file_id else {
        return Err(AppError::new(
            axum::http::StatusCode::CONFLICT,
            "audio_not_ready",
            "Preview is still downloading",
            "The preview is queued; retry shortly.",
        ));
    };

    #[derive(sqlx::FromRow)]
    struct Audio {
        storage_path: String,
        content_hash: String,
        size_bytes: i64,
    }
    let audio = sqlx::query_as::<_, Audio>(
        "SELECT storage_path, content_hash, size_bytes FROM audio_files
         WHERE id = $1 AND status = 'ready'",
    )
    .bind(audio_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::not_found("audio_not_ready", "Preview audio is not ready"))?;

    let size = tokio::fs::metadata(state.storage.absolute(&audio.storage_path))
        .await
        .map(|m| m.len())
        .unwrap_or(audio.size_bytes.max(0) as u64);

    let meta = StreamMeta {
        content_type: "audio/flac".into(),
        etag: format!("\"{}\"", audio.content_hash),
        last_modified: None,
        size,
        disposition: None,
    };
    stream::serve(
        state.storage.as_ref(),
        &headers,
        &audio.storage_path,
        meta,
        false,
    )
    .await
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/previews", get(list).post(create))
        .route("/previews/{preview_id}", get(get_one).delete(delete_one))
        .route("/previews/{preview_id}/stream", get(stream_preview))
}
