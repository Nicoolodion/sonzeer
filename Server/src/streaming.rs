//! Range streaming, quality selection and signed stream URLs.

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::extractors::{bearer_token, load_user, AuthUser};
use crate::auth::tokens;
use crate::error::{ApiResult, AppError};
use crate::state::AppState;
use crate::storage::stream::{self, StreamMeta};

#[derive(Debug, Deserialize)]
pub struct StreamQuery {
    pub quality: Option<String>,
    pub token: Option<String>,
}

#[derive(Debug, sqlx::FromRow)]
struct AudioRow {
    id: Uuid,
    track_id: Uuid,
    storage_path: String,
    content_hash: String,
    size_bytes: i64,
    scope: String,
}

async fn load_audio(state: &AppState, audio_id: Uuid) -> Result<AudioRow, AppError> {
    sqlx::query_as::<_, AudioRow>(
        "SELECT id, track_id, storage_path, content_hash, size_bytes, scope
         FROM audio_files WHERE id = $1 AND status = 'ready'",
    )
    .bind(audio_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::not_found("audio_not_ready", "Audio is not ready"))
}

async fn entitled(state: &AppState, user: &AuthUser, track_id: Uuid) -> Result<bool, AppError> {
    if user.is_admin() {
        return Ok(true);
    }
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM user_library WHERE user_id = $1 AND track_id = $2)",
    )
    .bind(user.id)
    .bind(track_id)
    .fetch_one(&state.db)
    .await?)
}

async fn can_stream_preview(
    state: &AppState,
    user: &AuthUser,
    audio: &AudioRow,
) -> Result<bool, AppError> {
    if audio.scope != "preview" {
        return Ok(false);
    }
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM previews
          WHERE audio_file_id = $1 AND user_id = $2 AND expires_at > now())",
    )
    .bind(audio.id)
    .bind(user.id)
    .fetch_one(&state.db)
    .await?)
}

async fn check_access(state: &AppState, user: &AuthUser, audio: &AudioRow) -> Result<(), AppError> {
    if entitled(state, user, audio.track_id).await? {
        return Ok(());
    }
    if can_stream_preview(state, user, audio).await? {
        return Ok(());
    }
    Err(AppError::not_entitled())
}

async fn meta_for(state: &AppState, audio: &AudioRow, size: u64) -> StreamMeta {
    let modified = tokio::fs::metadata(state.storage.absolute(&audio.storage_path))
        .await
        .and_then(|m| m.modified())
        .ok();
    StreamMeta {
        content_type: "audio/flac".into(),
        etag: format!("\"{}\"", audio.content_hash),
        last_modified: modified,
        size,
        disposition: None,
    }
}

async fn stream_audio(
    state: &AppState,
    headers: &HeaderMap,
    audio: AudioRow,
    head_only: bool,
    disposition: Option<String>,
) -> Result<Response, AppError> {
    let path = state.storage.absolute(&audio.storage_path);
    let size = tokio::fs::metadata(&path)
        .await
        .map(|m| m.len())
        .unwrap_or(audio.size_bytes.max(0) as u64);
    let mut meta = meta_for(state, &audio, size).await;
    meta.disposition = disposition;
    stream::serve(
        state.storage.as_ref(),
        headers,
        &audio.storage_path,
        meta,
        head_only,
    )
    .await
}

/// Resolve the caller for stream requests: either an Authorization header or
/// a signed `?token=` URL.
async fn caller(
    state: &AppState,
    headers: &HeaderMap,
    query: &StreamQuery,
) -> Result<(AuthUser, Option<Uuid>), AppError> {
    if let Some(token) = query.token.as_deref() {
        let (audio_id, user) =
            crate::auth::extractors::user_from_stream_token(state, token).await?;
        return Ok((user, Some(audio_id)));
    }
    if let Some(token) = bearer_token(headers) {
        let claims = tokens::verify_access_token(&state.cfg, token).map_err(|_| {
            AppError::unauthorized("invalid_credentials", "Access token is invalid or expired")
        })?;
        let user = load_user(state, claims.sub).await?;
        if user.token_version != claims.token_version {
            return Err(AppError::unauthorized(
                "invalid_credentials",
                "Access token has been revoked",
            ));
        }
        return Ok((user, None));
    }
    Err(AppError::unauthorized(
        "invalid_credentials",
        "Authentication required",
    ))
}

pub async fn audio_stream(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(audio_id): Path<Uuid>,
    Query(query): Query<StreamQuery>,
) -> ApiResult<Response> {
    let (user, token_audio) = caller(&state, &headers, &query).await?;
    if let Some(token_audio) = token_audio {
        if token_audio != audio_id {
            return Err(AppError::forbidden(
                "forbidden",
                "Stream token is for another audio file",
            ));
        }
    }
    let audio = load_audio(&state, audio_id).await?;
    check_access(&state, &user, &audio).await?;
    stream_audio(&state, &headers, audio, false, None).await
}

pub async fn audio_head(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(audio_id): Path<Uuid>,
    Query(query): Query<StreamQuery>,
) -> ApiResult<Response> {
    let (user, _) = caller(&state, &headers, &query).await?;
    let audio = load_audio(&state, audio_id).await?;
    check_access(&state, &user, &audio).await?;
    stream_audio(&state, &headers, audio, true, None).await
}

async fn select_quality(
    state: &AppState,
    track_id: Uuid,
    quality: &str,
) -> Result<AudioRow, AppError> {
    let base = r#"
        SELECT id, track_id, storage_path, content_hash, size_bytes, scope
        FROM audio_files
        WHERE track_id = $1 AND status = 'ready' AND scope = 'library'
    "#;
    let order = " ORDER BY is_lossless DESC, bit_depth DESC NULLS LAST,
                   sample_rate DESC NULLS LAST, bitrate_bps DESC NULLS LAST, created_at ASC LIMIT 1";
    let row = match quality {
        "lossless" => {
            sqlx::query_as::<_, AudioRow>(&format!("{base} AND is_lossless = true{order}"))
                .bind(track_id)
                .fetch_optional(&state.db)
                .await?
        }
        "hires" => {
            sqlx::query_as::<_, AudioRow>(&format!(
                "{base} AND is_lossless = true AND bit_depth > 16{order}"
            ))
            .bind(track_id)
            .fetch_optional(&state.db)
            .await?
        }
        "cd" => {
            sqlx::query_as::<_, AudioRow>(&format!(
                "{base} AND is_lossless = true AND (bit_depth IS NULL OR bit_depth <= 16){order}"
            ))
            .bind(track_id)
            .fetch_optional(&state.db)
            .await?
        }
        other => {
            if let Ok(audio_id) = Uuid::parse_str(other) {
                sqlx::query_as::<_, AudioRow>(
                    "SELECT id, track_id, storage_path, content_hash, size_bytes, scope
                     FROM audio_files WHERE id = $1 AND track_id = $2 AND status = 'ready'",
                )
                .bind(audio_id)
                .bind(track_id)
                .fetch_optional(&state.db)
                .await?
            } else {
                sqlx::query_as::<_, AudioRow>(&format!("{base}{order}"))
                    .bind(track_id)
                    .fetch_optional(&state.db)
                    .await?
            }
        }
    };
    row.ok_or_else(|| {
        AppError::new(
            StatusCode::NOT_FOUND,
            "audio_not_ready",
            "No matching audio",
            "No audio variant matches that quality.",
        )
    })
}

pub async fn track_stream(
    State(state): State<AppState>,
    user: AuthUser,
    headers: HeaderMap,
    Path(track_id): Path<Uuid>,
    Query(query): Query<StreamQuery>,
) -> ApiResult<Response> {
    if !entitled(&state, &user, track_id).await? {
        return Err(AppError::not_entitled());
    }
    let quality = query.quality.as_deref().unwrap_or("best");
    let audio = select_quality(&state, track_id, quality).await?;
    stream_audio(&state, &headers, audio, false, None).await
}

#[derive(Debug, serde::Serialize)]
pub struct StreamTokenResponse {
    pub url: String,
    pub expires_at: chrono::DateTime<chrono::Utc>,
}

pub async fn create_stream_token(
    State(state): State<AppState>,
    user: AuthUser,
    Path(track_id): Path<Uuid>,
) -> ApiResult<Json<StreamTokenResponse>> {
    if !entitled(&state, &user, track_id).await? {
        return Err(AppError::not_entitled());
    }
    let audio = select_quality(&state, track_id, "best").await?;
    let token = tokens::issue_stream_token(&state.cfg, audio.id, user.id, 900)
        .map_err(|e| AppError::internal(format!("stream token: {e}")))?;
    Ok(Json(StreamTokenResponse {
        url: format!("/api/v1/audio/{}/stream?token={}", audio.id, token.token),
        expires_at: token.expires_at,
    }))
}

pub async fn download_audio(
    State(state): State<AppState>,
    user: AuthUser,
    headers: HeaderMap,
    Path(audio_id): Path<Uuid>,
) -> ApiResult<Response> {
    let audio = load_audio(&state, audio_id).await?;
    check_access(&state, &user, &audio).await?;
    stream_audio(
        &state,
        &headers,
        audio,
        false,
        Some("attachment; filename=\"track.flac\"".into()),
    )
    .await
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/audio/{audio_file_id}/stream",
            get(audio_stream).head(audio_head),
        )
        .route("/audio/{audio_file_id}/download", get(download_audio))
        .route(
            "/tracks/{track_id}/stream",
            get(track_stream).head(track_stream),
        )
        .route("/tracks/{track_id}/stream-token", post(create_stream_token))
}
