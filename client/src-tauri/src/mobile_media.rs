//! Android lock-screen media session bridge.
//!
//! Player state is mirrored into the vendored `tauri-plugin-media-session`
//! from the existing `player:state` event, so the notification keeps updating
//! even when the webview is backgrounded. Media button actions are handled in
//! `src/lib/app.ts`: the plugin only exposes them to JavaScript.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::Deserialize;
use sonzeer_core::queue::QueueItem;
use tauri::{AppHandle, Emitter, Listener, Manager};
use tauri_plugin_media_session::{MediaSessionExt, MediaState, TimelineUpdate};

use crate::state::AppState;

/// Emitted after the native session is cleared so the webview can ignore the
/// synthetic `pause` action the plugin sends while tearing down.
const CLEARED_EVENT: &str = "mobile:media-cleared";

#[derive(Debug, Deserialize)]
struct Snapshot {
    queue: Vec<QueueItem>,
    current: Option<usize>,
    playing: bool,
    position_ms: u64,
    duration_ms: Option<u64>,
    #[serde(default)]
    order: Vec<usize>,
}

enum Message {
    Update(MediaState),
    Timeline(TimelineUpdate),
    Clear,
}

#[derive(Debug, Deserialize)]
struct PositionSnapshot {
    position_ms: u64,
    duration_ms: Option<u64>,
}

#[derive(Default)]
struct Progress {
    active: bool,
    track_id: Option<String>,
}

pub fn install(app: &AppHandle) {
    let (tx, rx) = channel::<Message>();
    let handle = app.clone();
    if let Err(error) = std::thread::Builder::new()
        .name("sonzeer-media-session".to_string())
        .spawn(move || run(handle, rx))
    {
        tracing::warn!(%error, "cannot start media session bridge");
        return;
    }

    let progress = Arc::new(Mutex::new(Progress::default()));

    let state_handle = app.clone();
    let state_tx = tx.clone();
    let state_progress = progress.clone();
    let _ = app.listen("player:state", move |event| {
        let Ok(snapshot) = serde_json::from_str::<Snapshot>(event.payload()) else {
            return;
        };
        update(&state_handle, &state_tx, &state_progress, snapshot);
    });

    let position_tx = tx.clone();
    let _ = app.listen("player:position", move |event| {
        let Ok(position) = serde_json::from_str::<PositionSnapshot>(event.payload()) else {
            return;
        };
        let _ = position_tx.send(Message::Timeline(TimelineUpdate {
            position: Some(ms_to_seconds(position.position_ms)),
            duration: position.duration_ms.map(ms_to_seconds),
            playback_speed: Some(1.0),
        }));
    });

    for event in ["auth:expired", "auth:logged_out", "profile:changed"] {
        let handle = app.clone();
        let tx = tx.clone();
        let progress = progress.clone();
        let _ = app.listen(event, move |_| {
            clear_if_active(&handle, &tx, &progress);
        });
    }
}

fn run(app: AppHandle, rx: Receiver<Message>) {
    while let Ok(message) = rx.recv() {
        match message {
            Message::Update(state) => {
                if let Err(error) = app.media_session().update_state(state) {
                    tracing::debug!(%error, "media session update failed");
                }
            }
            Message::Timeline(timeline) => {
                if let Err(error) = app.media_session().update_timeline(timeline) {
                    tracing::debug!(%error, "media session timeline update failed");
                }
            }
            Message::Clear => {
                if let Err(error) = app.media_session().clear() {
                    tracing::debug!(%error, "media session clear failed");
                }
            }
        }
    }
}

fn update(
    app: &AppHandle,
    tx: &Sender<Message>,
    progress: &Arc<Mutex<Progress>>,
    snapshot: Snapshot,
) {
    let item = snapshot
        .current
        .and_then(|index| snapshot.queue.get(index))
        .cloned();
    let Some(item) = item else {
        clear_if_active(app, tx, progress);
        return;
    };

    // Stopping (or reaching the end of the queue) leaves the position at zero
    // and playing false; dismiss the session instead of showing paused at 0.
    if !snapshot.playing && snapshot.position_ms == 0 {
        clear_if_active(app, tx, progress);
        return;
    }

    let mut guard = progress.lock();
    if !guard.active && !snapshot.playing {
        // A queue restored in the paused state should not show a notification
        // before the user starts playback.
        return;
    }

    let activating = !guard.active;
    let track_changed = guard.track_id.as_deref() != Some(item.track_id.as_str());
    if track_changed {
        guard.track_id = Some(item.track_id.clone());
    }
    guard.active = true;

    let cover = cover_url(app, &item.track_id);
    let full = activating || track_changed;
    // Only resend artwork when the track changes or the session is recreated.
    // The retry thread fills in art that was not cached yet.
    let artwork_url = full.then(|| cover.clone().unwrap_or_default());
    let duration_ms = snapshot
        .duration_ms
        .filter(|ms| *ms > 0)
        .unwrap_or(item.duration_ms);

    let state = MediaState {
        title: Some(item.title.clone()),
        artist: Some(item.artist.clone()),
        album: Some(item.album.clone()),
        artwork_url,
        duration: Some(ms_to_seconds(duration_ms)),
        position: Some(ms_to_seconds(snapshot.position_ms)),
        playback_speed: Some(1.0),
        is_playing: Some(snapshot.playing),
        can_prev: Some(snapshot.order.len() > 1),
        can_next: Some(snapshot.order.len() > 1),
        can_seek: Some(true),
    };
    let retry_artwork = full && cover.is_none();
    drop(guard);

    let _ = tx.send(Message::Update(state));
    if retry_artwork {
        spawn_artwork_retry(app.clone(), tx.clone(), Arc::clone(progress), item.track_id);
    }
}

fn clear_if_active(app: &AppHandle, tx: &Sender<Message>, progress: &Arc<Mutex<Progress>>) {
    let mut guard = progress.lock();
    if !guard.active {
        return;
    }
    guard.active = false;
    guard.track_id = None;
    drop(guard);
    clear(app, tx);
}

fn clear(app: &AppHandle, tx: &Sender<Message>) {
    let _ = tx.send(Message::Clear);
    let _ = app.emit(CLEARED_EVENT, ());
}

fn cover_url(app: &AppHandle, track_id: &str) -> Option<String> {
    let state = app.try_state::<AppState>()?;
    let ttl = Duration::from_secs(30 * 24 * 3600);
    // The player bar warms 128px and the now-playing sheet 1024px. Accept any
    // cached size so the lock screen gets artwork without another fetch.
    for size in [512u32, 1024, 128] {
        let key = format!("track:{track_id}:{size}");
        if let Some(info) = state.covers.lookup(&key, ttl) {
            return url::Url::from_file_path(&info.path)
                .ok()
                .map(|url| url.to_string());
        }
    }
    None
}

fn spawn_artwork_retry(
    app: AppHandle,
    tx: Sender<Message>,
    progress: Arc<Mutex<Progress>>,
    track_id: String,
) {
    fetch_cover(app.clone(), track_id.clone());
    let _ = std::thread::Builder::new()
        .name("sonzeer-media-artwork".to_string())
        .spawn(move || {
            for _ in 0..20 {
                std::thread::sleep(Duration::from_millis(500));
                let active = progress.lock().active;
                if !active || !is_current_track(&app, &track_id) {
                    return;
                }
                if let Some(url) = cover_url(&app, &track_id) {
                    let active = progress.lock().active;
                    if !active || !is_current_track(&app, &track_id) {
                        return;
                    }
                    let _ = tx.send(Message::Update(MediaState {
                        artwork_url: Some(url),
                        ..Default::default()
                    }));
                    return;
                }
            }
        });
}

/// Warm the cover cache even when the webview is backgrounded and cannot
/// fetch it. The retry loop above picks the file up as soon as it lands.
fn fetch_cover(app: AppHandle, track_id: String) {
    let _ = tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let _ = crate::commands::covers::cover_cache(
            state,
            app.clone(),
            "track".to_string(),
            Some(track_id),
            None,
            Some(512),
        )
        .await;
    });
}

fn is_current_track(app: &AppHandle, track_id: &str) -> bool {
    let Some(state) = app.try_state::<AppState>() else {
        return false;
    };
    let snapshot = state.player.snapshot();
    snapshot
        .current
        .and_then(|index| snapshot.queue.get(index))
        .map(|item| item.track_id.as_str() == track_id)
        .unwrap_or(false)
}

fn ms_to_seconds(ms: u64) -> f64 {
    ms as f64 / 1000.0
}
