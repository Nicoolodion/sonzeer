//! Player runtime owned by the Rust core.
//!
//! The queue itself lives in `sonzeer_core::queue`; this module wires it to the
//! audio engine, persists it per profile, forwards OS media commands and
//! mirrors state to the UI through Tauri events.

pub mod media;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use serde::Serialize;
use sonzeer_core::api::ApiClient;
use sonzeer_core::audio::{
    EngineCommand, EngineController, EngineEvent, LoadRequest, MediaCommand, MediaControls,
    MediaMetadata, PlaybackBackend,
};
use sonzeer_core::error::ApiError;
use sonzeer_core::prefs::Preferences;
use sonzeer_core::queue::{Queue, QueueItem, RepeatMode, TrackSource};
use tauri::{AppHandle, Emitter, Manager};

use crate::store::player_state::PersistedPlayer;

#[derive(Debug, Clone, Serialize)]
pub struct PlayerSnapshot {
    pub queue: Vec<QueueItem>,
    pub order: Vec<usize>,
    pub current: Option<usize>,
    pub playing: bool,
    pub buffering: bool,
    pub position_ms: u64,
    pub duration_ms: Option<u64>,
    pub volume: f32,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub quality: String,
}

struct Runtime {
    controller: Option<Arc<EngineController>>,
    queue: Queue,
    quality: String,
    base_url: Option<String>,
    state_path: Option<PathBuf>,
    playing: bool,
    buffering: bool,
    position_ms: u64,
    duration_ms: Option<u64>,
    volume: f32,
    generation: u64,
}

pub struct PlayerManager {
    inner: Mutex<Runtime>,
    media: Arc<dyn MediaControls>,
}

impl PlayerManager {
    pub fn new(app: &AppHandle) -> Self {
        Self {
            inner: Mutex::new(Runtime {
                controller: None,
                queue: Queue::default(),
                quality: "best".to_string(),
                base_url: None,
                state_path: None,
                playing: false,
                buffering: false,
                position_ms: 0,
                duration_ms: None,
                volume: 0.9,
                generation: 0,
            }),
            media: media::create(app),
        }
    }

    /// Bind the player to the active profile. Playback is stopped first: audio
    /// never continues across servers.
    pub fn attach_session(
        self: &Arc<Self>,
        app: &AppHandle,
        client: &ApiClient,
        streaming: &reqwest::Client,
        prefs: &Preferences,
    ) -> Result<(), ApiError> {
        self.detach();
        let profile_id = client.auth().profile_id().to_string();
        let generation = {
            let mut runtime = self.inner.lock();
            runtime.generation = runtime.generation.wrapping_add(1);
            runtime.generation
        };
        let state_path = Some(
            app.path()
                .app_config_dir()
                .map_err(crate::error::internal)?
                .join(format!("player-{profile_id}.json")),
        );
        let persisted = state_path
            .as_ref()
            .map(|path| PersistedPlayer::load(path))
            .unwrap_or_default();

        {
            let mut runtime = self.inner.lock();
            runtime.base_url = Some(client.base_url().to_string());
            runtime.quality = prefs.quality.as_query().to_string();
            runtime.state_path = state_path;
            runtime.volume = persisted.volume.unwrap_or(runtime.volume);
            let mut rng = seeded_rng();
            runtime
                .queue
                .set_items(persisted.items, persisted.current, &mut rng);
            runtime.queue.set_repeat(persisted.repeat);
            if persisted.shuffle {
                runtime.queue.toggle_shuffle(&mut rng);
            }
            runtime.position_ms = persisted.position_ms;
            runtime.duration_ms = runtime
                .queue
                .current()
                .and_then(|item| (item.duration_ms > 0).then_some(item.duration_ms));
            let controller = EngineController::spawn(
                streaming.clone(),
                client.auth().clone(),
                self.media.clone(),
            );
            // The engine starts at its own default; apply the persisted volume
            // immediately so the UI and actual output agree after startup.
            let _ = controller.send(EngineCommand::SetVolume(runtime.volume));
            let _ = controller.send(EngineCommand::SetFade(prefs.crossfade_ms as u64));
            runtime.controller = Some(Arc::new(controller));
        }

        let events = self
            .inner
            .lock()
            .controller
            .as_ref()
            .map(|controller| controller.events());
        if let Some(events) = events {
            let manager = self.clone();
            let app = app.clone();
            tauri::async_runtime::spawn_blocking(move || loop {
                // OS media commands are polled, not pushed. Draining only on
                // the idle timeout starved them: while playing, position
                // events arrive four times a second and keep resetting that
                // timeout, so MPRIS/SMTC pause/next commands were never read.
                manager.drain_media(&app);
                match events.recv_timeout(Duration::from_millis(750)) {
                    Ok(event) => manager.on_engine_event(&app, generation, event),
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => manager.persist(),
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                }
            });
        }

        // Restore paused: loading starts playback in the engine, so pause
        // immediately afterwards and keep the saved position.
        if !self.inner.lock().queue.is_empty() {
            let start = self.inner.lock().position_ms;
            self.load_current(app, start, true)?;
        } else {
            self.emit_state(app);
        }
        Ok(())
    }

    pub fn detach(&self) {
        let mut runtime = self.inner.lock();
        runtime.generation = runtime.generation.wrapping_add(1);
        if let Some(controller) = runtime.controller.take() {
            controller.cancel_pending();
            let _ = controller.send(EngineCommand::Stop);
            let _ = controller.send(EngineCommand::Shutdown);
        }
        runtime.playing = false;
        runtime.buffering = false;
        runtime.position_ms = 0;
    }

    pub fn snapshot(&self) -> PlayerSnapshot {
        let runtime = self.inner.lock();
        PlayerSnapshot {
            queue: runtime.queue.items().to_vec(),
            order: runtime.queue.order().to_vec(),
            current: runtime.queue.current_item_index(),
            playing: runtime.playing,
            buffering: runtime.buffering,
            position_ms: runtime.position_ms,
            duration_ms: runtime.duration_ms,
            volume: runtime.volume,
            shuffle: runtime.queue.shuffle(),
            repeat: runtime.queue.repeat(),
            quality: runtime.quality.clone(),
        }
    }

    pub fn set_queue(
        &self,
        app: &AppHandle,
        items: Vec<QueueItem>,
        start: usize,
        autoplay: bool,
    ) -> Result<(), ApiError> {
        {
            let mut runtime = self.inner.lock();
            let mut rng = seeded_rng();
            runtime.queue.set_items(items, start, &mut rng);
            runtime.position_ms = 0;
            runtime.duration_ms = runtime
                .queue
                .current()
                .and_then(|item| (item.duration_ms > 0).then_some(item.duration_ms));
        }
        self.persist();
        if autoplay {
            self.load_current(app, 0, false)?;
        } else {
            self.emit_state(app);
            self.emit_queue(app);
        }
        Ok(())
    }

    pub fn enqueue(&self, app: &AppHandle, item: QueueItem) {
        self.inner.lock().queue.enqueue(item);
        self.persist();
        self.emit_queue(app);
    }

    pub fn play_next(&self, app: &AppHandle, item: QueueItem) {
        self.inner.lock().queue.play_next(item);
        self.persist();
        self.emit_queue(app);
    }

    pub fn next(&self, app: &AppHandle) -> Result<(), ApiError> {
        let advanced = {
            let mut runtime = self.inner.lock();
            runtime.queue.advance(false).cloned()
        };
        if advanced.is_some() {
            self.load_current(app, 0, false)
        } else {
            self.stop(app);
            Ok(())
        }
    }

    pub fn previous(&self, app: &AppHandle) -> Result<(), ApiError> {
        self.inner.lock().queue.previous();
        self.load_current(app, 0, false)
    }

    pub fn jump(&self, app: &AppHandle, order_index: usize) -> Result<(), ApiError> {
        if self.inner.lock().queue.jump_to(order_index).is_none() {
            return Ok(());
        }
        self.load_current(app, 0, false)
    }

    pub fn toggle_shuffle(&self, app: &AppHandle) {
        {
            let mut runtime = self.inner.lock();
            let mut rng = seeded_rng();
            runtime.queue.toggle_shuffle(&mut rng);
        }
        self.persist();
        self.emit_queue(app);
        self.emit_state(app);
    }

    pub fn set_repeat(&self, app: &AppHandle, repeat: RepeatMode) {
        self.inner.lock().queue.set_repeat(repeat);
        self.persist();
        self.emit_state(app);
    }

    pub fn remove(&self, app: &AppHandle, item_index: usize) {
        let removed_current = self.inner.lock().queue.remove_item(item_index);
        self.persist();
        self.emit_queue(app);
        if removed_current {
            let _ = self.load_current(app, 0, false);
        }
    }

    pub fn move_item(&self, app: &AppHandle, from: usize, to: usize) {
        if self.inner.lock().queue.move_in_order(from, to) {
            self.persist();
            self.emit_queue(app);
        }
    }

    pub fn clear(&self, app: &AppHandle) {
        self.inner.lock().queue.clear();
        self.stop(app);
    }

    pub fn play(&self, app: &AppHandle) {
        if let Some(controller) = self.controller() {
            let _ = controller.send(EngineCommand::Play);
            self.inner.lock().playing = true;
            self.emit_state(app);
        }
    }

    pub fn pause(&self, app: &AppHandle) {
        if let Some(controller) = self.controller() {
            let _ = controller.send(EngineCommand::Pause);
            self.inner.lock().playing = false;
            self.persist();
            self.emit_state(app);
        }
    }

    pub fn toggle(&self, app: &AppHandle) {
        let playing = self.inner.lock().playing;
        if playing {
            self.pause(app);
        } else {
            self.play(app);
        }
    }

    pub fn seek(&self, app: &AppHandle, position_ms: u64) {
        if let Some(controller) = self.controller() {
            let _ = controller.send(EngineCommand::Seek(position_ms));
            {
                let mut runtime = self.inner.lock();
                runtime.position_ms = position_ms;
                runtime.buffering = true;
            }
            self.emit_state(app);
            self.emit_position(app);
        }
    }

    pub fn set_volume(&self, app: &AppHandle, volume: f32) {
        let volume = volume.clamp(0.0, 1.0);
        if let Some(controller) = self.controller() {
            let _ = controller.send(EngineCommand::SetVolume(volume));
        }
        self.inner.lock().volume = volume;
        self.persist();
        self.emit_state(app);
    }

    pub fn set_fade(&self, fade_ms: u32) {
        let fade_ms = fade_ms.min(6000);
        if let Some(controller) = self.controller() {
            let _ = controller.send(EngineCommand::SetFade(fade_ms as u64));
        }
    }

    pub fn stop(&self, app: &AppHandle) {
        if let Some(controller) = self.controller() {
            controller.cancel_pending();
            let _ = controller.send(EngineCommand::Stop);
        }
        {
            let mut runtime = self.inner.lock();
            runtime.playing = false;
            runtime.buffering = false;
            runtime.position_ms = 0;
        }
        self.persist();
        self.emit_state(app);
        self.emit_position(app);
    }

    /// Re-send metadata with artwork once the UI has warmed the cover cache.
    /// Called after a cover is stored; harmless when the track changed.
    pub fn refresh_media_metadata(&self, app: &AppHandle) {
        let item = {
            let runtime = self.inner.lock();
            runtime.queue.current().cloned()
        };
        let Some(item) = item else {
            return;
        };
        let cover_url = media_cover_url(app, &item.track_id);
        self.media.set_metadata(&MediaMetadata {
            title: item.title,
            artist: item.artist,
            album: item.album,
            duration_ms: (item.duration_ms > 0).then_some(item.duration_ms),
            cover: None,
            cover_url,
        });
    }

    fn controller(&self) -> Option<Arc<EngineController>> {
        self.inner.lock().controller.clone()
    }

    fn load_current(&self, app: &AppHandle, start_ms: u64, paused: bool) -> Result<(), ApiError> {
        let (controller, item, quality, base_url, index) = {
            let runtime = self.inner.lock();
            let Some(controller) = runtime.controller.clone() else {
                return Ok(());
            };
            let Some(item) = runtime.queue.current().cloned() else {
                return Ok(());
            };
            (
                controller,
                item,
                runtime.quality.clone(),
                runtime.base_url.clone(),
                runtime.queue.current_item_index(),
            )
        };
        let Some(base_url) = base_url else {
            return Err(ApiError::not_authenticated("No active profile"));
        };
        let url = item_stream_url(&item, &quality, &base_url)?;
        let cover_url = media_cover_url(app, &item.track_id);
        // Supersede any load that is still probing/fetching before queueing the
        // next one. Without this a slow track blocks every later skip.
        let generation = controller.begin_load();
        controller
            .send(EngineCommand::Load(LoadRequest {
                url: url.clone(),
                title: item.title.clone(),
                artist: item.artist.clone(),
                album: item.album.clone(),
                duration_ms: (item.duration_ms > 0).then_some(item.duration_ms),
                start_ms,
                preview: matches!(item.source, TrackSource::Preview),
                cover: None,
                cover_url,
                generation,
            }))
            .map_err(crate::error::internal)?;
        if paused {
            let _ = controller.send(EngineCommand::Pause);
        }
        {
            let mut runtime = self.inner.lock();
            runtime.playing = !paused;
            runtime.buffering = !paused;
            runtime.position_ms = start_ms;
            runtime.duration_ms = (item.duration_ms > 0).then_some(item.duration_ms);
        }
        let _ = app.emit(
            "player:track",
            serde_json::json!({ "item": item, "index": index }),
        );
        self.emit_queue(app);
        self.emit_state(app);
        self.preload_upcoming(&url, 2);
        Ok(())
    }

    /// Warm the next tracks in play order so skipping starts from memory.
    fn preload_upcoming(&self, current_url: &str, count: usize) {
        let (controller, urls) = {
            let runtime = self.inner.lock();
            let Some(controller) = runtime.controller.clone() else {
                return;
            };
            let Some(base_url) = runtime.base_url.clone() else {
                return;
            };
            let mut urls: Vec<String> = Vec::new();
            let order = runtime.queue.order();
            let start = runtime.queue.position().saturating_add(1);
            for index in order.iter().skip(start) {
                let Some(item) = runtime.queue.items().get(*index) else {
                    continue;
                };
                let Ok(url) = item_stream_url(item, &runtime.quality, &base_url) else {
                    continue;
                };
                if url != current_url && !urls.contains(&url) {
                    urls.push(url);
                    if urls.len() >= count {
                        break;
                    }
                }
            }
            (controller, urls)
        };
        for url in urls {
            let _ = controller.send(EngineCommand::Preload(url));
        }
    }

    fn on_engine_event(&self, app: &AppHandle, generation: u64, event: EngineEvent) {
        if self.inner.lock().generation != generation {
            return;
        }
        match event {
            EngineEvent::Loaded { duration_ms, .. } => {
                self.inner.lock().duration_ms = duration_ms;
                self.emit_state(app);
            }
            EngineEvent::Position {
                position_ms,
                duration_ms,
                buffered_ms,
                underruns,
            } => {
                {
                    let mut runtime = self.inner.lock();
                    runtime.position_ms = position_ms;
                    runtime.duration_ms = duration_ms;
                }
                let _ = app.emit(
                    "player:position",
                    serde_json::json!({
                        "position_ms": position_ms,
                        "duration_ms": duration_ms,
                        "buffered_ms": buffered_ms,
                        "underruns": underruns,
                    }),
                );
            }
            EngineEvent::Playback { playing } => {
                {
                    let mut runtime = self.inner.lock();
                    runtime.playing = playing;
                    if !playing {
                        runtime.buffering = false;
                    }
                }
                self.persist();
                self.emit_state(app);
            }
            EngineEvent::Buffering { buffering } => {
                {
                    let mut runtime = self.inner.lock();
                    runtime.buffering = buffering && runtime.playing;
                }
                self.emit_state(app);
            }
            EngineEvent::Volume { volume } => {
                self.inner.lock().volume = volume;
                self.emit_state(app);
            }
            EngineEvent::Ended => self.handle_ended(app),
            EngineEvent::Error { message } => {
                {
                    let mut runtime = self.inner.lock();
                    runtime.playing = false;
                    runtime.buffering = false;
                }
                let _ = app.emit(
                    "player:error",
                    serde_json::json!({ "code": "playback_error", "message": message }),
                );
                self.emit_state(app);
            }
        }
    }

    fn handle_ended(&self, app: &AppHandle) {
        let next = {
            let mut runtime = self.inner.lock();
            runtime.queue.advance(true).cloned()
        };
        if next.is_some() {
            let _ = self.load_current(app, 0, false);
        } else {
            self.stop(app);
        }
    }

    fn drain_media(&self, app: &AppHandle) {
        let commands = self.media.drain_commands();
        for command in commands {
            match command {
                MediaCommand::Play => self.play(app),
                MediaCommand::Pause => self.pause(app),
                MediaCommand::Next => {
                    let _ = self.next(app);
                }
                MediaCommand::Previous => {
                    let _ = self.previous(app);
                }
                MediaCommand::Stop => self.stop(app),
                MediaCommand::Seek(position) => self.seek(app, position),
                MediaCommand::SetVolume(volume) => self.set_volume(app, volume),
            }
        }
    }

    fn persist(&self) {
        let (path, state) = {
            let runtime = self.inner.lock();
            let Some(path) = runtime.state_path.clone() else {
                return;
            };
            let state = PersistedPlayer {
                items: runtime.queue.items().to_vec(),
                current: runtime.queue.current_item_index().unwrap_or(0),
                position_ms: runtime.position_ms,
                volume: Some(runtime.volume),
                shuffle: runtime.queue.shuffle(),
                repeat: runtime.queue.repeat(),
            };
            (path, state)
        };
        if let Err(error) = state.save(&path) {
            tracing::warn!(%error, "cannot persist player state");
        }
    }

    fn emit_state(&self, app: &AppHandle) {
        let _ = app.emit("player:state", self.snapshot());
    }

    fn emit_queue(&self, app: &AppHandle) {
        let snapshot = self.snapshot();
        let _ = app.emit(
            "player:queue",
            serde_json::json!({
                "items": snapshot.queue,
                "order": snapshot.order,
                "current": snapshot.current,
                "shuffle": snapshot.shuffle,
                "repeat": snapshot.repeat,
            }),
        );
    }

    fn emit_position(&self, app: &AppHandle) {
        let runtime = self.inner.lock();
        let _ = app.emit(
            "player:position",
            serde_json::json!({
                "position_ms": runtime.position_ms,
                "duration_ms": runtime.duration_ms,
                "buffered_ms": 0,
            }),
        );
    }
}

fn item_stream_url(item: &QueueItem, quality: &str, base_url: &str) -> Result<String, ApiError> {
    match item.source {
        TrackSource::Preview => {
            let preview_id = item.preview_id.clone().ok_or_else(|| {
                ApiError::new(400, "preview_missing", "Preview missing", "No preview id")
            })?;
            Ok(format!("{base_url}/api/v1/previews/{preview_id}/stream"))
        }
        TrackSource::Track => Ok(format!(
            "{base_url}/api/v1/tracks/{}/stream?quality={quality}",
            item.track_id
        )),
    }
}

/// Local cover file already cached for the UI. MPRIS and SMTC can only read
/// local `file://` artwork, never the authenticated API URL.
fn media_cover_url(app: &AppHandle, track_id: &str) -> Option<String> {
    let state = app.try_state::<crate::state::AppState>()?;
    let ttl = Duration::from_secs(30 * 24 * 3600);
    // The player bar usually warms 128px, the full sheet 1024px. Accept either
    // so the OS widget has artwork even if only one surface was mounted.
    for size in [512u32, 128, 1024] {
        let key = format!("track:{track_id}:{size}");
        if let Some(info) = state.covers.lookup(&key, ttl) {
            return url::Url::from_file_path(&info.path)
                .ok()
                .map(|url| url.to_string());
        }
    }
    None
}

fn seeded_rng() -> impl FnMut(usize) -> usize {
    let mut state = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9e37_79b9_7f4a_7c15)
        | 1;
    move |bound: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state as usize) % bound.max(1)
    }
}
