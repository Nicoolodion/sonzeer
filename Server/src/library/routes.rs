//! Personal library, favorites and play history.

use axum::extract::{Path, Query, State};
use axum::routing::{delete, get, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::auth::extractors::AuthUser;
use crate::catalog::routes::ListResponse;
use crate::catalog::search::{self, Pagination, TrackOrder};
use crate::catalog::TrackDto;
use crate::error::{ApiResult, AppError};
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct LibraryQuery {
    pub q: Option<String>,
    pub favorites: Option<bool>,
    pub limit: Option<i64>,
    pub cursor: Option<String>,
    /// `added_at` (default) | `title` | `artist`
    pub sort: Option<String>,
}

pub async fn list_library(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<LibraryQuery>,
) -> ApiResult<Json<ListResponse<TrackDto>>> {
    let page = Pagination::parse(query.limit, query.cursor.as_deref());
    let order = TrackOrder::parse(query.sort.as_deref(), TrackOrder::AddedAt);
    let items = search::list_tracks(
        &state,
        user.id,
        query.q.as_deref(),
        None,
        None,
        None,
        true,
        query.favorites.unwrap_or(false),
        order,
        page,
    )
    .await?;
    let next_cursor = page.next_cursor(items.len());
    Ok(Json(ListResponse { items, next_cursor }))
}

pub async fn remove_from_library(
    State(state): State<AppState>,
    user: AuthUser,
    Path(track_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    sqlx::query("DELETE FROM user_library WHERE user_id = $1 AND track_id = $2")
        .bind(user.id)
        .bind(track_id)
        .execute(&state.db)
        .await?;
    Ok(Json(serde_json::json!({"removed": true})))
}

pub async fn favorite(
    State(state): State<AppState>,
    user: AuthUser,
    Path(track_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    sqlx::query(
        "INSERT INTO user_library (user_id, track_id, added_via, is_favorite)
         VALUES ($1, $2, 'manual', true)
         ON CONFLICT (user_id, track_id)
         DO UPDATE SET is_favorite = true, updated_at = now()",
    )
    .bind(user.id)
    .bind(track_id)
    .execute(&state.db)
    .await?;
    Ok(Json(serde_json::json!({"favorite": true})))
}

pub async fn unfavorite(
    State(state): State<AppState>,
    user: AuthUser,
    Path(track_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    sqlx::query(
        "UPDATE user_library SET is_favorite = false, updated_at = now()
         WHERE user_id = $1 AND track_id = $2",
    )
    .bind(user.id)
    .bind(track_id)
    .execute(&state.db)
    .await?;
    Ok(Json(serde_json::json!({"favorite": false})))
}

#[derive(Debug, Deserialize)]
pub struct HistoryPost {
    pub track_id: Uuid,
    pub audio_file_id: Option<Uuid>,
    pub position_ms: Option<i32>,
    #[serde(default)]
    pub completed: bool,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct HistoryEntry {
    pub id: i64,
    pub track_id: Uuid,
    pub title: String,
    pub artist: Option<String>,
    pub played_at: DateTime<Utc>,
    pub position_ms: Option<i32>,
    pub completed: bool,
}

pub async fn list_history(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<LibraryQuery>,
) -> ApiResult<Json<ListResponse<HistoryEntry>>> {
    let page = Pagination::parse(query.limit, query.cursor.as_deref());
    let rows = sqlx::query_as::<_, HistoryEntry>(
        r#"
        SELECT ph.id, ph.track_id, t.title, ar.name AS artist, ph.played_at,
               ph.position_ms, ph.completed
        FROM play_history ph
        JOIN tracks t ON t.id = ph.track_id
        LEFT JOIN artists ar ON ar.id = t.primary_artist_id
        WHERE ph.user_id = $1
        ORDER BY ph.played_at DESC
        LIMIT $2 OFFSET $3
        "#,
    )
    .bind(user.id)
    .bind(page.limit)
    .bind(page.offset)
    .fetch_all(&state.db)
    .await?;
    let next_cursor = page.next_cursor(rows.len());
    Ok(Json(ListResponse {
        items: rows,
        next_cursor,
    }))
}

pub async fn record_history(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<HistoryPost>,
) -> ApiResult<Json<serde_json::Value>> {
    let entitled: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM user_library WHERE user_id = $1 AND track_id = $2)",
    )
    .bind(user.id)
    .bind(body.track_id)
    .fetch_one(&state.db)
    .await?;
    if !entitled && !user.is_admin() {
        return Err(AppError::not_entitled());
    }
    sqlx::query(
        "INSERT INTO play_history (user_id, track_id, audio_file_id, position_ms, completed)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(user.id)
    .bind(body.track_id)
    .bind(body.audio_file_id)
    .bind(body.position_ms)
    .bind(body.completed)
    .execute(&state.db)
    .await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

pub async fn clear_history(
    State(state): State<AppState>,
    user: AuthUser,
) -> ApiResult<Json<serde_json::Value>> {
    let affected = sqlx::query("DELETE FROM play_history WHERE user_id = $1")
        .bind(user.id)
        .execute(&state.db)
        .await?
        .rows_affected();
    Ok(Json(serde_json::json!({"deleted": affected})))
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/me/library", get(list_library))
        .route("/me/library/{track_id}", delete(remove_from_library))
        .route("/me/favorites/{track_id}", put(favorite).delete(unfavorite))
        .route(
            "/me/history",
            get(list_history).post(record_history).delete(clear_history),
        )
}
