//! 24-hour previews and promotion into the permanent library.

pub mod routes;

use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::extractors::AuthUser;
use crate::error::AppError;
use crate::jobs::kinds::JobKind;
use crate::jobs::queue;
use crate::state::AppState;

pub async fn ttl_hours(state: &AppState) -> i64 {
    crate::admin::settings::get_i64(
        &state.db,
        crate::admin::settings::PREVIEW_TTL_HOURS,
        state.cfg.preview_ttl_hours,
    )
    .await
    .clamp(1, 24 * 30)
}

/// Create or reuse a preview for `track_id`.
pub async fn create_preview(
    state: &AppState,
    user: &AuthUser,
    track_id: Uuid,
) -> Result<Value, AppError> {
    let track_exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tracks WHERE id = $1)")
            .bind(track_id)
            .fetch_one(&state.db)
            .await?;
    if !track_exists {
        return Err(AppError::not_found("track_not_found", "Track not found"));
    }

    // Reuse an active preview for the same track.
    #[derive(sqlx::FromRow)]
    struct Existing {
        id: Uuid,
        audio_file_id: Option<Uuid>,
        expires_at: DateTime<Utc>,
    }
    if let Some(existing) = sqlx::query_as::<_, Existing>(
        "SELECT id, audio_file_id, expires_at FROM previews
         WHERE user_id = $1 AND track_id = $2 AND promoted_at IS NULL
           AND expires_at > now()
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(user.id)
    .bind(track_id)
    .fetch_optional(&state.db)
    .await?
    {
        return Ok(json!({
            "preview_id": existing.id,
            "track_id": track_id,
            "status": if existing.audio_file_id.is_some() { "ready" } else { "queued" },
            "expires_at": existing.expires_at,
        }));
    }

    let limit_key = format!("previews:{}", user.id);
    if !state
        .limiter
        .check(&limit_key, 10, std::time::Duration::from_secs(3600))
        .await
    {
        return Err(AppError::RateLimited {
            retry_after_secs: 600,
        });
    }

    let active: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM previews WHERE user_id = $1 AND promoted_at IS NULL AND expires_at > now()",
    )
    .bind(user.id)
    .fetch_one(&state.db)
    .await?;
    if active >= state.cfg.preview_max_active_per_user {
        return Err(AppError::quota(format!(
            "At most {} active previews are allowed",
            state.cfg.preview_max_active_per_user
        )));
    }

    if state.cfg.storage_min_free_gb > 0 {
        if let Ok(free) = state.storage.free_space_gb().await {
            // Only enforce when the measurement is real; an unavailable
            // filesystem must not block previews.
            if free > 0.0 && free < state.cfg.storage_min_free_gb as f64 {
                return Err(AppError::quota("The server is low on disk space"));
            }
        }
    }

    let preview_id = Uuid::now_v7();
    let expires_at = Utc::now() + Duration::hours(ttl_hours(state).await);

    // A library variant already on disk: preview it without downloading.
    let existing_audio: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM audio_files
         WHERE track_id = $1 AND scope = 'library' AND status = 'ready'
         ORDER BY is_lossless DESC, bit_depth DESC NULLS LAST, created_at ASC LIMIT 1",
    )
    .bind(track_id)
    .fetch_optional(&state.db)
    .await?;

    sqlx::query(
        "INSERT INTO previews (id, user_id, track_id, audio_file_id, expires_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(preview_id)
    .bind(user.id)
    .bind(track_id)
    .bind(existing_audio)
    .bind(expires_at)
    .execute(&state.db)
    .await?;

    let mut job_id = None;
    if existing_audio.is_none() {
        let job = queue::enqueue(
            &state.db,
            JobKind::FetchPreview,
            Some(user.id),
            json!({"track_id": track_id, "preview_id": preview_id}),
            None,
        )
        .await?;
        job_id = Some(job.id);
    }

    Ok(json!({
        "preview_id": preview_id,
        "track_id": track_id,
        "status": if existing_audio.is_some() { "ready" } else { "queued" },
        "expires_at": expires_at,
        "job_id": job_id,
    }))
}
