//! Worker loop: claim, execute, heartbeat, retry and reap.

use std::panic::AssertUnwindSafe;
use std::time::Duration;

use anyhow::{anyhow, Result};
use futures_util::FutureExt;
use serde_json::{json, Value};
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::jobs::events;
use crate::jobs::kinds::JobKind;
use crate::jobs::queue::{self, JobRow};
use crate::state::AppState;

pub fn spawn_workers(state: AppState) {
    let concurrency = state.cfg.worker_concurrency.max(1);
    for index in 0..concurrency {
        let state = state.clone();
        let worker_id = format!("worker-{index}-{}", Uuid::now_v7());
        tokio::spawn(async move { worker_loop(state, worker_id).await });
    }
    // Fill lyrics for existing libraries once at startup. Fire and forget:
    // a missing migration or provider outage must not stop the workers.
    let lyrics_state = state.clone();
    tokio::spawn(async move {
        match crate::lyrics::backfill(&lyrics_state, 200).await {
            Ok(queued) if queued > 0 => {
                tracing::info!(queued, "queued startup lyrics backfill");
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(error = %error, "startup lyrics backfill failed"),
        }
    });

    let reaper_state = state.clone();
    tokio::spawn(async move {
        loop {
            match queue::reap_expired(&reaper_state.db).await {
                Ok((requeued, failed, cancelled))
                    if requeued > 0 || failed > 0 || cancelled > 0 =>
                {
                    tracing::warn!(requeued, failed, cancelled, "reaped expired job leases");
                }
                Ok(_) => {}
                Err(e) => tracing::warn!(error = %e, "job reaper failed"),
            }
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });
}

async fn worker_loop(state: AppState, worker_id: String) {
    let mut error_backoff = 1u64;
    loop {
        let claimed = queue::claim(&state.db, &worker_id, 900).await;
        let job = match claimed {
            Ok(Some(job)) => {
                error_backoff = 1;
                job
            }
            Ok(None) => {
                tokio::time::sleep(Duration::from_millis(800)).await;
                continue;
            }
            Err(e) => {
                tracing::error!(
                    error = %e,
                    retry_in_secs = error_backoff,
                    "cannot claim a job"
                );
                tokio::time::sleep(Duration::from_secs(error_backoff)).await;
                error_backoff = (error_backoff * 2).min(30);
                continue;
            }
        };
        let kind = JobKind::parse(&job.kind).unwrap_or(JobKind::Noop);
        // A panic in one job must never kill the worker loop: catch it, turn
        // it into a retryable failure, and keep claiming work.
        if AssertUnwindSafe(process(&state, &job, kind, &worker_id))
            .catch_unwind()
            .await
            .is_err()
        {
            tracing::error!(job_id = %job.id, kind = job.kind, "job panicked; worker continues");
        }
    }
}

/// Aborts the heartbeat task when dropped, including during panic unwinding.
struct HeartbeatGuard(JoinHandle<()>);

impl Drop for HeartbeatGuard {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

async fn process(state: &AppState, job: &JobRow, kind: JobKind, worker_id: &str) {
    let heartbeat = {
        let db = state.db.clone();
        let id = job.id;
        let worker_id = worker_id.to_string();
        let lease = queue::lease_seconds(kind);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                match queue::heartbeat(&db, id, &worker_id, lease).await {
                    Ok(true) => {}
                    Ok(false) => return,
                    Err(error) => {
                        // Transient DB errors must not stop lease renewal: a
                        // dead heartbeat lets another worker duplicate the job.
                        tracing::warn!(error = %error, job_id = %id, "heartbeat failed; retrying");
                    }
                }
            }
        })
    };
    let _heartbeat = HeartbeatGuard(heartbeat);

    let result = match AssertUnwindSafe(dispatch(state, job, kind))
        .catch_unwind()
        .await
    {
        Ok(inner) => inner,
        Err(panic) => Err(anyhow!("job panicked: {}", panic_text(panic.as_ref()))),
    };

    match result {
        Ok(value) => match queue::complete(&state.db, job.id, worker_id, value.clone()).await {
            Ok(Some(status)) if status == "cancelled" => {
                let _ = events::emit(
                    &state.db,
                    job.id,
                    job.user_id,
                    &job.kind,
                    "cancelled",
                    Some("cancelled"),
                    None,
                    "cancelled",
                    json!({}),
                )
                .await;
            }
            Ok(Some(_)) => {
                let summary = value
                    .get("status")
                    .and_then(|v| v.as_str())
                    .unwrap_or("succeeded")
                    .to_string();
                let event_data = json!({
                    "status": summary,
                    "track_id": value.get("track_id").cloned().unwrap_or(Value::Null),
                    "playlist_id": value.get("playlist_id").cloned().unwrap_or(Value::Null),
                    "audio_id": value.get("audio_id").cloned().unwrap_or(Value::Null),
                });
                let _ = events::emit(
                    &state.db,
                    job.id,
                    job.user_id,
                    &job.kind,
                    "succeeded",
                    Some("done"),
                    Some(100.0),
                    &summary,
                    event_data,
                )
                .await;
            }
            Ok(None) => {
                tracing::warn!(
                    job_id = %job.id,
                    "job lease was lost before completion; leaving it to the current owner"
                );
            }
            Err(e) => {
                tracing::error!(error = %e, job_id = %job.id, "cannot complete job");
            }
        },
        Err(e) => {
            let cancelled = queue::is_cancelled(&state.db, job.id)
                .await
                .unwrap_or(false);
            if cancelled {
                let _ = queue::mark_cancelled(&state.db, job.id, worker_id).await;
                let _ = events::emit(
                    &state.db,
                    job.id,
                    job.user_id,
                    &job.kind,
                    "cancelled",
                    Some("cancelled"),
                    None,
                    "cancelled",
                    json!({}),
                )
                .await;
                return;
            }
            let message = format!("{e:#}");
            let retry = kind.retryable_for_error(&message);
            let status = queue::fail(&state.db, job.id, worker_id, &message, retry)
                .await
                .unwrap_or("failed");
            if status == "lost" {
                tracing::warn!(job_id = %job.id, "job lease was lost before failure; not touching it");
                return;
            }
            let _ = events::emit(
                &state.db,
                job.id,
                job.user_id,
                &job.kind,
                if status == "queued" {
                    "queued"
                } else {
                    "failed"
                },
                Some("failed"),
                None,
                &message.chars().take(500).collect::<String>(),
                json!({"retry": status == "queued"}),
            )
            .await;
            tracing::warn!(job_id = %job.id, kind = job.kind, error = %message, "job failed");
        }
    }
}

async fn dispatch(state: &AppState, job: &JobRow, kind: JobKind) -> Result<Value> {
    match kind {
        JobKind::FetchAudio => {
            let _global = state.fetch_sem.clone().acquire_owned().await?;
            let _user = match job.user_id {
                Some(user) => Some(state.user_fetch_sem(user).await.acquire_owned().await?),
                None => None,
            };
            crate::acquisition::pipeline::run_fetch(state, job).await
        }
        JobKind::FetchPreview => {
            let _preview = state
                .preview_sem
                .clone()
                .acquire_owned()
                .await
                .map_err(|e| anyhow!("semaphore: {e}"))?;
            crate::acquisition::pipeline::run_fetch(state, job).await
        }
        JobKind::FetchLyrics => crate::lyrics::run_fetch(state, job).await,
        JobKind::PromotePreview => crate::acquisition::pipeline::promote_preview(state, job).await,
        JobKind::CleanupPreviews => {
            crate::acquisition::pipeline::cleanup_previews(state, job).await
        }
        JobKind::RecheckLossless => crate::acquisition::pipeline::run_recheck(state, job).await,
        JobKind::ImportSpotifyPlaylist => crate::spotify::import::run_import(state, job).await,
        JobKind::SyncSpotifyPlaylist => crate::spotify::import::run_sync(state, job).await,
        JobKind::PushSpotifyPlaylist => crate::spotify::push::run_push(state, job).await,
        JobKind::SpotifyTokenRefresh => crate::spotify::client::refresh_expiring(state)
            .await
            .map_err(|e| anyhow!("{e}")),
        JobKind::CleanupJobEvents => {
            let deleted =
                sqlx::query("DELETE FROM job_events WHERE created_at < now() - interval '7 days'")
                    .execute(&state.db)
                    .await?
                    .rows_affected();
            Ok(json!({"status": "ok", "deleted": deleted}))
        }
        JobKind::LibraryScan => crate::admin::maintenance::scan_library(state).await,
        JobKind::Noop => {
            for (pct, msg) in [(10.0, "starting"), (50.0, "halfway"), (90.0, "almost done")] {
                events::emit(
                    &state.db,
                    job.id,
                    job.user_id,
                    &job.kind,
                    "running",
                    Some("progress"),
                    Some(pct),
                    msg,
                    json!({}),
                )
                .await?;
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            Ok(json!({"status": "ok"}))
        }
    }
}
