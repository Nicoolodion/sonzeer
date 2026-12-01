//! One SSE connection per active profile, re-emitted to the UI as
//! `api:event`. The UI cannot use `EventSource` because it cannot set an
//! Authorization header.

use std::sync::Arc;

use sonzeer_core::sse::{SseParser, SseRunner};
use tauri::{AppHandle, Emitter};
use tokio::sync::watch;

use crate::state::{AppState, Session};

/// Replace any running stream with one for `session`.
pub async fn start(app: AppHandle, state: &AppState, session: Arc<Session>) {
    {
        let mut guard = state.sse_stop.lock().await;
        if let Some(stop) = guard.take() {
            let _ = stop.send(true);
        }
    }

    let (stop_tx, stop_rx) = watch::channel(false);
    {
        let mut guard = state.sse_stop.lock().await;
        *guard = Some(stop_tx);
    }

    let cursor_path = state.dirs.sse_cursor_path(&session.profile.id);
    let initial_cursor = std::fs::read_to_string(&cursor_path)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());

    let runner = SseRunner::new(
        session.client.http().clone(),
        session.profile.base_url.clone(),
        session.auth.clone(),
    );
    let profile_id = session.profile.id.clone();

    tauri::async_runtime::spawn(async move {
        let mut parser = SseParser::new();
        parser.set_last_event_id(initial_cursor);

        let frame_app = app.clone();
        let frame_profile = profile_id.clone();
        let frame_cursor = cursor_path.clone();
        let connection_app = app.clone();
        let connection_profile = profile_id.clone();

        let stop_check = stop_rx.clone();
        runner
            .run(
                &mut parser,
                stop_rx,
                move |frame| {
                    if let Some(id) = frame.id.as_deref() {
                        let _ = std::fs::write(&frame_cursor, id);
                    }
                    if frame.event == "job" {
                        match frame.job_event() {
                            Ok(event) => {
                                let _ = frame_app.emit(
                                    "api:event",
                                    serde_json::json!({
                                        "profile_id": frame_profile,
                                        "event": event,
                                    }),
                                );
                            }
                            Err(error) => {
                                tracing::debug!(%error, "malformed job event");
                            }
                        }
                    }
                },
                move |online| {
                    let _ = connection_app.emit(
                        "connection:changed",
                        serde_json::json!({
                            "profile_id": connection_profile,
                            "online": online,
                        }),
                    );
                },
            )
            .await;

        if !*stop_check.borrow() {
            let _ = app.emit(
                "auth:expired",
                serde_json::json!({ "profile_id": profile_id }),
            );
        }
    });
}

/// Stop the stream for the current profile (logout, switch, shutdown).
pub async fn stop(state: &AppState) {
    let mut guard = state.sse_stop.lock().await;
    if let Some(stop) = guard.take() {
        let _ = stop.send(true);
    }
}
