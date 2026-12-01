//! Admin statistics.

use serde_json::{json, Value};
use uuid::Uuid;

use crate::error::AppError;
use crate::state::AppState;

pub async fn overview(state: &AppState, user_id: Uuid) -> Result<Value, AppError> {
    let users: (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*),
                count(*) FILTER (WHERE is_active AND deleted_at IS NULL),
                count(*) FILTER (WHERE role = 'admin') FROM users",
    )
    .fetch_one(&state.db)
    .await?;
    let catalog: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM artists),
                (SELECT count(*) FROM albums),
                (SELECT count(*) FROM tracks)",
    )
    .fetch_one(&state.db)
    .await?;
    let audio: (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE status = 'ready'),
                count(*) FILTER (WHERE status = 'ready' AND provenance = 'lossless'),
                count(*) FILTER (WHERE status = 'ready' AND provenance = 'transcoded')
         FROM audio_files",
    )
    .fetch_one(&state.db)
    .await?;
    let bytes: Option<i64> = sqlx::query_scalar(
        "SELECT sum(size_bytes)::bigint FROM audio_files WHERE status = 'ready' AND scope = 'library'",
    )
    .fetch_one(&state.db)
    .await?;
    let queue = crate::jobs::queue::queue_depth(&state.db).await?;
    let previews: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM previews WHERE promoted_at IS NULL AND expires_at > now()",
    )
    .fetch_one(&state.db)
    .await?;
    let _ = user_id;
    Ok(json!({
        "users": {"total": users.0, "active": users.1, "admins": users.2},
        "catalog": {"artists": catalog.0, "albums": catalog.1, "tracks": catalog.2},
        "audio": {
            "ready": audio.0,
            "lossless": audio.1,
            "transcoded": audio.2,
            "bytes": bytes.unwrap_or(0),
        },
        "previews_active": previews,
        "queue": queue.into_iter().collect::<std::collections::BTreeMap<_, _>>(),
    }))
}

pub async fn storage(state: &AppState) -> Result<Value, AppError> {
    let rows: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT scope, count(*)::bigint, COALESCE(sum(size_bytes), 0)::bigint
         FROM audio_files WHERE status = 'ready' GROUP BY scope",
    )
    .fetch_all(&state.db)
    .await?;
    let free = state.storage.free_space_gb().await.unwrap_or(0.0);
    let covers: (i64, i64) =
        sqlx::query_as("SELECT count(*)::bigint, COALESCE(sum(0), 0)::bigint FROM covers")
            .fetch_one(&state.db)
            .await?;
    Ok(json!({
        "root": state.cfg.data_dir,
        "free_gb": (free * 100.0).round() / 100.0,
        "minimum_free_gb": state.cfg.storage_min_free_gb,
        "by_scope": rows.into_iter().map(|(scope, count, bytes)| {
            json!({"scope": scope, "files": count, "bytes": bytes})
        }).collect::<Vec<_>>(),
        "covers": {"count": covers.0},
    }))
}
