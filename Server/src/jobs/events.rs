//! Durable job events and the in-process broadcast bus.
//!
//! Workers insert a `job_events` row and `pg_notify` the serialized event.
//! The API process runs a `LISTEN` task that re-publishes each notification on
//! a `tokio::sync::broadcast` channel; SSE handlers subscribe to that channel.
//! The design survives splitting API and worker into separate processes.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::error::AppError;

pub const CHANNEL: &str = "sonzzer_events";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobEvent {
    pub id: i64,
    pub job_id: Uuid,
    #[serde(default)]
    pub user_id: Option<Uuid>,
    #[serde(default)]
    pub kind: String,
    pub state: String,
    #[serde(default)]
    pub phase: Option<String>,
    #[serde(default)]
    pub progress: Option<f32>,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub track_id: Option<Uuid>,
    #[serde(default)]
    pub playlist_id: Option<Uuid>,
    #[serde(default)]
    pub data: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<Arc<JobEvent>>,
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity);
        Self { tx }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<JobEvent>> {
        self.tx.subscribe()
    }

    pub fn publish(&self, event: Arc<JobEvent>) {
        // No subscribers is normal (no client connected); ignore the error.
        let _ = self.tx.send(event);
    }
}

/// Insert an event and notify the API processes.
#[allow(clippy::too_many_arguments)]
pub async fn emit(
    db: &PgPool,
    job_id: Uuid,
    user_id: Option<Uuid>,
    kind: &str,
    state: &str,
    phase: Option<&str>,
    progress: Option<f32>,
    message: &str,
    data: serde_json::Value,
) -> Result<i64, AppError> {
    let id: i64 = sqlx::query_scalar(
        r#"
        INSERT INTO job_events (job_id, state, phase, progress, message, data)
        VALUES ($1, $2, $3, $4, $5, $6)
        RETURNING id
        "#,
    )
    .bind(job_id)
    .bind(state)
    .bind(phase)
    .bind(progress)
    .bind(message)
    .bind(&data)
    .fetch_one(db)
    .await?;

    let payload = serde_json::json!({
        "id": id,
        "job_id": job_id,
        "user_id": user_id,
        "kind": kind,
        "state": state,
        "phase": phase,
        "progress": progress,
        "message": message,
        "track_id": data.get("track_id").cloned().unwrap_or(serde_json::Value::Null),
        "playlist_id": data.get("playlist_id").cloned().unwrap_or(serde_json::Value::Null),
        "data": data,
        "created_at": Utc::now(),
    });
    sqlx::query("SELECT pg_notify($1, $2)")
        .bind(CHANNEL)
        .bind(payload.to_string())
        .execute(db)
        .await?;
    Ok(id)
}

/// Replay events for one job after a given id (used by SSE `Last-Event-ID`).
pub async fn replay_job_events(
    db: &PgPool,
    job_id: Uuid,
    after_id: i64,
    limit: i64,
) -> Result<Vec<JobEvent>, AppError> {
    let rows = sqlx::query_as::<_, JobEventRow>(
        r#"
        SELECT e.id, e.job_id, j.user_id, j.kind, e.state, e.phase, e.progress,
               e.message, e.data, e.created_at
        FROM job_events e
        JOIN jobs j ON j.id = e.job_id
        WHERE e.job_id = $1 AND e.id > $2
        ORDER BY e.id
        LIMIT $3
        "#,
    )
    .bind(job_id)
    .bind(after_id)
    .bind(limit)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// Replay user-scoped events after a given id.
pub async fn replay_user_events(
    db: &PgPool,
    user_id: Uuid,
    after_id: i64,
    limit: i64,
) -> Result<Vec<JobEvent>, AppError> {
    let rows = sqlx::query_as::<_, JobEventRow>(
        r#"
        SELECT e.id, e.job_id, j.user_id, j.kind, e.state, e.phase, e.progress,
               e.message, e.data, e.created_at
        FROM job_events e
        JOIN jobs j ON j.id = e.job_id
        WHERE j.user_id = $1 AND e.id > $2
        ORDER BY e.id
        LIMIT $3
        "#,
    )
    .bind(user_id)
    .bind(after_id)
    .bind(limit)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

#[derive(sqlx::FromRow)]
struct JobEventRow {
    id: i64,
    job_id: Uuid,
    user_id: Option<Uuid>,
    kind: String,
    state: String,
    phase: Option<String>,
    progress: Option<f32>,
    message: String,
    data: serde_json::Value,
    created_at: DateTime<Utc>,
}

impl From<JobEventRow> for JobEvent {
    fn from(r: JobEventRow) -> Self {
        let track_id = r
            .data
            .get("track_id")
            .and_then(|v| v.as_str())
            .and_then(|s| Uuid::parse_str(s).ok());
        let playlist_id = r
            .data
            .get("playlist_id")
            .and_then(|v| v.as_str())
            .and_then(|s| Uuid::parse_str(s).ok());
        JobEvent {
            id: r.id,
            job_id: r.job_id,
            user_id: r.user_id,
            kind: r.kind,
            state: r.state,
            phase: r.phase,
            progress: r.progress,
            message: r.message,
            track_id,
            playlist_id,
            data: r.data,
            created_at: r.created_at,
        }
    }
}

/// Background task: listen for `sonzzer_events` notifications.
pub async fn run_listener(db: PgPool, bus: EventBus) {
    loop {
        let mut listener = match sqlx::postgres::PgListener::connect_with(&db).await {
            Ok(l) => l,
            Err(e) => {
                tracing::warn!(error = %e, "cannot open LISTEN connection; retrying");
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                continue;
            }
        };
        if let Err(e) = listener.listen(CHANNEL).await {
            tracing::warn!(error = %e, "LISTEN failed; retrying");
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            continue;
        }
        loop {
            match listener.recv().await {
                Ok(notification) => {
                    if let Ok(event) = serde_json::from_str::<JobEvent>(notification.payload()) {
                        bus.publish(Arc::new(event));
                    }
                }
                Err(e) => {
                    tracing::warn!(error = %e, "LISTEN connection lost; reconnecting");
                    break;
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}

/// Replay events for one playlist after a given id.
pub async fn replay_playlist_events(
    db: &PgPool,
    playlist_id: Uuid,
    after_id: i64,
    limit: i64,
) -> Result<Vec<JobEvent>, AppError> {
    let rows = sqlx::query_as::<_, JobEventRow>(
        r#"
        SELECT e.id, e.job_id, j.user_id, j.kind, e.state, e.phase, e.progress,
               e.message, e.data, e.created_at
        FROM job_events e
        JOIN jobs j ON j.id = e.job_id
        WHERE e.id > $1
          AND e.data->>'playlist_id' = $2
        ORDER BY e.id
        LIMIT $3
        "#,
    )
    .bind(after_id)
    .bind(playlist_id.to_string())
    .bind(limit)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}
