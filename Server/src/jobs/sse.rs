//! Server-Sent Events with `Last-Event-ID` replay.

use std::convert::Infallible;
use std::sync::Arc;

use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use futures_util::{stream, StreamExt};
use tokio_stream::wrappers::BroadcastStream;
use uuid::Uuid;

use crate::error::AppError;
use crate::jobs::events::{self, JobEvent};
use crate::state::AppState;

fn to_event(event: &JobEvent) -> Event {
    Event::default()
        .event("job")
        .id(event.id.to_string())
        .json_data(event)
        .unwrap_or_else(|_| Event::default().comment("serialization failed"))
}

fn build_response(
    replay: Vec<JobEvent>,
    rx: tokio::sync::broadcast::Receiver<Arc<JobEvent>>,
    min_live_id: i64,
    predicate: Arc<dyn Fn(&JobEvent) -> bool + Send + Sync>,
) -> Response {
    let replay_stream = stream::iter(
        replay
            .into_iter()
            .map(|e| Ok::<Event, Infallible>(to_event(&e))),
    );
    let live = BroadcastStream::new(rx).filter_map(move |item| {
        let predicate = predicate.clone();
        async move {
            match item {
                Ok(event) if event.id > min_live_id && predicate(&event) => {
                    Some(Ok::<Event, Infallible>(to_event(&event)))
                }
                _ => None,
            }
        }
    });
    Sse::new(replay_stream.chain(live))
        .keep_alive(
            KeepAlive::new()
                .interval(std::time::Duration::from_secs(15))
                .text("keep-alive"),
        )
        .into_response()
}

pub async fn job_stream(state: AppState, job_id: Uuid, last_id: i64) -> Result<Response, AppError> {
    let rx = state.events.subscribe();
    let replay = events::replay_job_events(&state.db, job_id, last_id, 500).await?;
    let min = replay.last().map(|e| e.id).unwrap_or(last_id);
    let predicate: Arc<dyn Fn(&JobEvent) -> bool + Send + Sync> =
        Arc::new(move |e: &JobEvent| e.job_id == job_id);
    Ok(build_response(replay, rx, min, predicate))
}

pub async fn user_stream(
    state: AppState,
    user_id: Uuid,
    last_id: i64,
) -> Result<Response, AppError> {
    let rx = state.events.subscribe();
    let replay = events::replay_user_events(&state.db, user_id, last_id, 500).await?;
    let min = replay.last().map(|e| e.id).unwrap_or(last_id);
    let predicate: Arc<dyn Fn(&JobEvent) -> bool + Send + Sync> =
        Arc::new(move |e: &JobEvent| e.user_id == Some(user_id));
    Ok(build_response(replay, rx, min, predicate))
}

pub async fn playlist_stream(
    state: AppState,
    playlist_id: Uuid,
    last_id: i64,
) -> Result<Response, AppError> {
    let rx = state.events.subscribe();
    let replay = events::replay_playlist_events(&state.db, playlist_id, last_id, 500).await?;
    let min = replay.last().map(|e| e.id).unwrap_or(last_id);
    let predicate: Arc<dyn Fn(&JobEvent) -> bool + Send + Sync> = Arc::new(move |e: &JobEvent| {
        e.playlist_id == Some(playlist_id)
            || e.data
                .get("playlist_id")
                .and_then(|v| v.as_str())
                .and_then(|s| Uuid::parse_str(s).ok())
                == Some(playlist_id)
    });
    Ok(build_response(replay, rx, min, predicate))
}
