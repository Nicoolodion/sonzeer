//! Job inspection, cancellation, retry and event streams.

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::auth::extractors::AuthUser;
use crate::error::{ApiResult, AppError};
use crate::jobs::queue::{self, JobRow};
use crate::jobs::sse;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct JobsQuery {
    pub status: Option<String>,
    pub kind: Option<String>,
    pub limit: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct JobsResponse {
    pub items: Vec<JobRow>,
}

pub async fn list_jobs(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<JobsQuery>,
) -> ApiResult<Json<JobsResponse>> {
    let items = queue::list_for_user(
        &state.db,
        user.id,
        query.status.as_deref(),
        query.kind.as_deref(),
        query.limit.unwrap_or(50),
    )
    .await?;
    Ok(Json(JobsResponse { items }))
}

pub async fn get_job(
    State(state): State<AppState>,
    user: AuthUser,
    Path(job_id): Path<Uuid>,
) -> ApiResult<Json<JobRow>> {
    let job = queue::get(&state.db, job_id)
        .await?
        .ok_or_else(|| AppError::not_found("not_found", "Job not found"))?;
    if !user.is_admin() && job.user_id != Some(user.id) {
        return Err(AppError::not_found("not_found", "Job not found"));
    }
    Ok(Json(job))
}

fn last_event_id(headers: &HeaderMap) -> i64 {
    headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0)
}

pub async fn job_events(
    State(state): State<AppState>,
    user: AuthUser,
    Path(job_id): Path<Uuid>,
    headers: HeaderMap,
) -> ApiResult<axum::response::Response> {
    let job = queue::get(&state.db, job_id)
        .await?
        .ok_or_else(|| AppError::not_found("not_found", "Job not found"))?;
    if !user.is_admin() && job.user_id != Some(user.id) {
        return Err(AppError::not_found("not_found", "Job not found"));
    }
    Ok(sse::job_stream(state, job_id, last_event_id(&headers))
        .await?
        .into_response())
}

pub async fn my_events(
    State(state): State<AppState>,
    user: AuthUser,
    headers: HeaderMap,
) -> ApiResult<axum::response::Response> {
    Ok(sse::user_stream(state, user.id, last_event_id(&headers))
        .await?
        .into_response())
}

pub async fn cancel_job(
    State(state): State<AppState>,
    user: AuthUser,
    Path(job_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let job = queue::get(&state.db, job_id)
        .await?
        .ok_or_else(|| AppError::not_found("not_found", "Job not found"))?;
    if !user.is_admin() && job.user_id != Some(user.id) {
        return Err(AppError::not_found("not_found", "Job not found"));
    }
    queue::cancel(&state.db, job_id).await?;
    crate::jobs::events::emit(
        &state.db,
        job_id,
        job.user_id,
        &job.kind,
        "cancelled",
        Some("cancelled"),
        None,
        "cancelled by user",
        serde_json::json!({}),
    )
    .await
    .ok();
    Ok(Json(serde_json::json!({"cancel_requested": true})))
}

pub async fn retry_job(
    State(state): State<AppState>,
    user: AuthUser,
    Path(job_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let job = queue::get(&state.db, job_id)
        .await?
        .ok_or_else(|| AppError::not_found("not_found", "Job not found"))?;
    if !user.is_admin() && job.user_id != Some(user.id) {
        return Err(AppError::not_found("not_found", "Job not found"));
    }
    if !matches!(job.status.as_str(), "failed" | "cancelled") {
        return Err(AppError::conflict(
            "conflict",
            "Only failed or cancelled jobs can be retried",
        ));
    }
    sqlx::query(
        "UPDATE jobs SET status = 'queued', attempts = 0, cancel_requested = false,
                          run_after = now(), finished_at = NULL, last_error = NULL,
                          locked_by = NULL, lease_until = NULL, updated_at = now()
         WHERE id = $1",
    )
    .bind(job_id)
    .execute(&state.db)
    .await?;
    crate::jobs::events::emit(
        &state.db,
        job_id,
        job.user_id,
        &job.kind,
        "queued",
        Some("queued"),
        None,
        "retry requested",
        serde_json::json!({}),
    )
    .await
    .ok();
    Ok(Json(serde_json::json!({"requeued": true})))
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/jobs", get(list_jobs))
        .route("/jobs/{job_id}", get(get_job))
        .route("/jobs/{job_id}/events", get(job_events))
        .route("/jobs/{job_id}/cancel", post(cancel_job))
        .route("/jobs/{job_id}/retry", post(retry_job))
        .route("/events", get(my_events))
}
