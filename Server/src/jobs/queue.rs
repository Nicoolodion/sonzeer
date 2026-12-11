//! PostgreSQL-backed job queue: SKIP LOCKED claims, leases and retries.

use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use super::kinds::{backoff_secs, JobKind};
use crate::error::AppError;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct JobRow {
    pub id: Uuid,
    pub kind: String,
    pub status: String,
    pub priority: i16,
    pub payload: Value,
    pub result: Option<Value>,
    pub attempts: i32,
    pub max_attempts: i32,
    pub run_after: DateTime<Utc>,
    pub locked_by: Option<String>,
    pub locked_at: Option<DateTime<Utc>>,
    pub lease_until: Option<DateTime<Utc>>,
    pub cancel_requested: bool,
    pub last_error: Option<String>,
    pub user_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

const JOB_COLUMNS: &str = r#"
    id, kind, status, priority, payload, result, attempts, max_attempts,
    run_after, locked_by, locked_at, lease_until, cancel_requested, last_error,
    user_id, created_at, updated_at, finished_at
"#;

pub async fn enqueue(
    db: &PgPool,
    kind: JobKind,
    user_id: Option<Uuid>,
    payload: Value,
    priority: Option<i16>,
) -> Result<JobRow, AppError> {
    let id = Uuid::now_v7();
    let sql = format!(
        "INSERT INTO jobs (id, kind, priority, payload, max_attempts, user_id)
         VALUES ($1, $2, $3, $4, $5, $6)
         RETURNING {JOB_COLUMNS}"
    );
    let row = sqlx::query_as::<_, JobRow>(&sql)
        .bind(id)
        .bind(kind.as_str())
        .bind(priority.unwrap_or_else(|| kind.default_priority()))
        .bind(payload)
        .bind(kind.default_max_attempts())
        .bind(user_id)
        .fetch_one(db)
        .await?;
    Ok(row)
}

/// Enqueue inside an existing transaction, so a playlist add and its fetch
/// job become visible together.
pub async fn enqueue_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    kind: JobKind,
    user_id: Option<Uuid>,
    payload: Value,
    priority: Option<i16>,
) -> Result<Uuid, AppError> {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO jobs (id, kind, priority, payload, max_attempts, user_id)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(kind.as_str())
    .bind(priority.unwrap_or_else(|| kind.default_priority()))
    .bind(payload)
    .bind(kind.default_max_attempts())
    .bind(user_id)
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

pub async fn claim(
    db: &PgPool,
    worker_id: &str,
    lease_secs: i64,
) -> Result<Option<JobRow>, AppError> {
    let sql = r#"
        WITH next AS (
            SELECT id FROM jobs
            WHERE status = 'queued' AND run_after <= now() AND cancel_requested = false
            ORDER BY priority ASC, run_after ASC, created_at ASC
            FOR UPDATE SKIP LOCKED
            LIMIT 1
        )
        UPDATE jobs j
        SET status = 'running',
            locked_by = $1,
            locked_at = now(),
            lease_until = now() + make_interval(secs => $2),
            attempts = j.attempts + 1,
            updated_at = now()
        FROM next
        WHERE j.id = next.id
        RETURNING j.id, j.kind, j.status, j.priority, j.payload, j.result, j.attempts,
                  j.max_attempts, j.run_after, j.locked_by, j.locked_at, j.lease_until,
                  j.cancel_requested, j.last_error, j.user_id, j.created_at, j.updated_at,
                  j.finished_at
        "#;
    let row = sqlx::query_as::<_, JobRow>(sql)
        .bind(worker_id)
        .bind(lease_secs as f64)
        .fetch_optional(db)
        .await?;
    Ok(row)
}

pub async fn heartbeat(
    db: &PgPool,
    job_id: Uuid,
    worker_id: &str,
    lease_secs: i64,
) -> Result<bool, AppError> {
    let res = sqlx::query(
        "UPDATE jobs SET lease_until = now() + make_interval(secs => $2), updated_at = now()
         WHERE id = $1 AND status = 'running' AND locked_by = $3",
    )
    .bind(job_id)
    .bind(lease_secs as f64)
    .bind(worker_id)
    .execute(db)
    .await?;
    Ok(res.rows_affected() == 1)
}

pub async fn is_cancelled(db: &PgPool, job_id: Uuid) -> Result<bool, AppError> {
    let flag: Option<bool> = sqlx::query_scalar("SELECT cancel_requested FROM jobs WHERE id = $1")
        .bind(job_id)
        .fetch_optional(db)
        .await?;
    Ok(flag.unwrap_or(false))
}

pub async fn complete(
    db: &PgPool,
    job_id: Uuid,
    worker_id: &str,
    result: Value,
) -> Result<Option<String>, AppError> {
    let status: Option<String> = sqlx::query_scalar(
        "UPDATE jobs
         SET status = CASE WHEN cancel_requested THEN 'cancelled' ELSE 'succeeded' END,
             result = $3,
             finished_at = now(),
             locked_by = NULL,
             lease_until = NULL,
             updated_at = now(),
             last_error = CASE WHEN cancel_requested THEN last_error ELSE NULL END
         WHERE id = $1 AND status = 'running' AND locked_by = $2
         RETURNING status",
    )
    .bind(job_id)
    .bind(worker_id)
    .bind(result)
    .fetch_optional(db)
    .await?;
    Ok(status)
}

pub async fn fail(
    db: &PgPool,
    job_id: Uuid,
    worker_id: &str,
    error: &str,
    retry: bool,
) -> Result<&'static str, AppError> {
    let row: Option<(i32, i32)> = sqlx::query_as(
        "SELECT attempts, max_attempts FROM jobs
         WHERE id = $1 AND status = 'running' AND locked_by = $2",
    )
    .bind(job_id)
    .bind(worker_id)
    .fetch_optional(db)
    .await?;
    let Some((attempts, max_attempts)) = row else {
        // Another worker owns the job now (our lease expired); do not touch it.
        return Ok("lost");
    };
    if retry && attempts < max_attempts {
        let res = sqlx::query(
            "UPDATE jobs SET status = 'queued', run_after = now() + make_interval(secs => $2),
                              locked_by = NULL, lease_until = NULL, last_error = $3,
                              updated_at = now()
             WHERE id = $1 AND status = 'running' AND locked_by = $4",
        )
        .bind(job_id)
        .bind(backoff_secs(attempts) as f64)
        .bind(error)
        .bind(worker_id)
        .execute(db)
        .await?;
        Ok(if res.rows_affected() == 0 {
            "lost"
        } else {
            "queued"
        })
    } else {
        let res = sqlx::query(
            "UPDATE jobs SET status = 'failed', last_error = $2, finished_at = now(),
                              locked_by = NULL, lease_until = NULL, updated_at = now()
             WHERE id = $1 AND status = 'running' AND locked_by = $3",
        )
        .bind(job_id)
        .bind(error)
        .bind(worker_id)
        .execute(db)
        .await?;
        Ok(if res.rows_affected() == 0 {
            "lost"
        } else {
            "failed"
        })
    }
}

pub async fn cancel(db: &PgPool, job_id: Uuid) -> Result<(), AppError> {
    sqlx::query(
        "UPDATE jobs SET cancel_requested = true,
                          status = CASE WHEN status = 'queued' THEN 'cancelled' ELSE status END,
                          finished_at = CASE WHEN status = 'queued' THEN now() ELSE finished_at END,
                          updated_at = now()
         WHERE id = $1 AND status IN ('queued', 'running')",
    )
    .bind(job_id)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn mark_cancelled(db: &PgPool, job_id: Uuid, worker_id: &str) -> Result<bool, AppError> {
    let res = sqlx::query(
        "UPDATE jobs SET status = 'cancelled', finished_at = now(), locked_by = NULL,
                          lease_until = NULL, updated_at = now()
         WHERE id = $1 AND status = 'running' AND locked_by = $2",
    )
    .bind(job_id)
    .bind(worker_id)
    .execute(db)
    .await?;
    Ok(res.rows_affected() == 1)
}

/// Reset jobs whose worker died (lease expired). Returns
/// (requeued, failed, cancelled).
pub async fn reap_expired(db: &PgPool) -> Result<(i64, i64, i64), AppError> {
    // A cancelled running job must become terminal, never queued: `claim`
    // only picks `cancel_requested = false` rows, so requeueing it would
    // strand it forever.
    let cancelled = sqlx::query(
        "UPDATE jobs SET status = 'cancelled', finished_at = now(),
                          locked_by = NULL, lease_until = NULL, updated_at = now()
         WHERE status = 'running' AND lease_until < now() AND cancel_requested",
    )
    .execute(db)
    .await?
    .rows_affected() as i64;

    let failed = sqlx::query(
        "UPDATE jobs SET status = 'failed', last_error = 'lease expired', finished_at = now(),
                          locked_by = NULL, lease_until = NULL, updated_at = now()
         WHERE status = 'running' AND lease_until < now() AND attempts >= max_attempts
           AND cancel_requested = false",
    )
    .execute(db)
    .await?
    .rows_affected() as i64;

    let requeued = sqlx::query(
        "UPDATE jobs SET status = 'queued', run_after = now() + make_interval(secs => 5),
                          locked_by = NULL, lease_until = NULL, last_error = 'lease expired',
                          updated_at = now()
         WHERE status = 'running' AND lease_until < now() AND attempts < max_attempts
           AND cancel_requested = false",
    )
    .execute(db)
    .await?
    .rows_affected() as i64;
    Ok((requeued, failed, cancelled))
}

pub async fn get(db: &PgPool, job_id: Uuid) -> Result<Option<JobRow>, AppError> {
    let sql = format!("SELECT {JOB_COLUMNS} FROM jobs WHERE id = $1");
    Ok(sqlx::query_as::<_, JobRow>(&sql)
        .bind(job_id)
        .fetch_optional(db)
        .await?)
}

pub async fn list_for_user(
    db: &PgPool,
    user_id: Uuid,
    status: Option<&str>,
    kind: Option<&str>,
    limit: i64,
) -> Result<Vec<JobRow>, AppError> {
    let sql = format!(
        "SELECT {JOB_COLUMNS} FROM jobs
         WHERE user_id = $1
           AND ($2::text IS NULL OR status = $2)
           AND ($3::text IS NULL OR kind = $3)
         ORDER BY created_at DESC LIMIT $4"
    );
    Ok(sqlx::query_as::<_, JobRow>(&sql)
        .bind(user_id)
        .bind(status)
        .bind(kind)
        .bind(limit.clamp(1, 200))
        .fetch_all(db)
        .await?)
}

pub async fn list_all(
    db: &PgPool,
    status: Option<&str>,
    kind: Option<&str>,
    limit: i64,
) -> Result<Vec<JobRow>, AppError> {
    let sql = format!(
        "SELECT {JOB_COLUMNS} FROM jobs
         WHERE ($1::text IS NULL OR status = $1)
           AND ($2::text IS NULL OR kind = $2)
         ORDER BY created_at DESC LIMIT $3"
    );
    Ok(sqlx::query_as::<_, JobRow>(&sql)
        .bind(status)
        .bind(kind)
        .bind(limit.clamp(1, 500))
        .fetch_all(db)
        .await?)
}

/// Queue depth per status, for admin stats.
pub async fn queue_depth(db: &PgPool) -> Result<Vec<(String, i64)>, AppError> {
    let rows: Vec<(String, i64)> =
        sqlx::query_as("SELECT status, count(*)::bigint FROM jobs GROUP BY status")
            .fetch_all(db)
            .await?;
    Ok(rows)
}

/// Ensure a fetch job is not duplicated for the same track.
pub async fn enqueue_fetch_audio_once(
    db: &PgPool,
    user_id: Option<Uuid>,
    track_id: Uuid,
) -> Result<Option<Uuid>, AppError> {
    let mut tx = db.begin().await?;
    // Serialize the check-then-insert across workers and processes so two
    // requests for the same track cannot enqueue two downloads.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(track_id.to_string())
        .execute(&mut *tx)
        .await?;
    let existing: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM jobs
         WHERE kind = 'fetch_audio' AND status IN ('queued', 'running')
           AND payload->>'track_id' = $1
         LIMIT 1",
    )
    .bind(track_id.to_string())
    .fetch_optional(&mut *tx)
    .await?;
    if existing.is_some() {
        tx.rollback().await?;
        return Ok(None);
    }
    let id = enqueue_tx(
        &mut tx,
        JobKind::FetchAudio,
        user_id,
        serde_json::json!({ "track_id": track_id }),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(Some(id))
}

/// Cleanup: delete old terminal jobs and their events.
pub async fn cleanup_old(db: &PgPool, days: i64) -> Result<i64, AppError> {
    let deleted = sqlx::query(
        "DELETE FROM jobs WHERE status IN ('succeeded', 'failed', 'cancelled')
           AND finished_at < now() - make_interval(days => $1)",
    )
    .bind(days as f64)
    .execute(db)
    .await?
    .rows_affected() as i64;
    Ok(deleted)
}

pub fn lease_seconds(kind: JobKind) -> i64 {
    match kind {
        JobKind::FetchAudio | JobKind::FetchPreview | JobKind::RecheckLossless => 900,
        JobKind::FetchLyrics => 300,
        JobKind::ImportSpotifyPlaylist
        | JobKind::SyncSpotifyPlaylist
        | JobKind::PushSpotifyPlaylist => 600,
        JobKind::Noop | JobKind::CleanupPreviews | JobKind::CleanupJobEvents => 60,
        _ => 300,
    }
}

/// Small helper used by the reaper interval.
pub fn next_reap_at() -> DateTime<Utc> {
    Utc::now() + Duration::seconds(30)
}
