//! Native audio engine: range source → Symphonia decode → (resample) → cpal.
//!
//! The engine runs on a dedicated thread. Commands arrive through a channel and
//! events leave through another, so the Tauri layer never blocks on audio. A
//! `PlaybackBackend` trait keeps the Android Media3 fallback a swap rather than
//! a rewrite.

pub mod decoder;
pub mod media;
pub mod output;
pub mod preload;
pub mod resample;
pub mod source;

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, Sender, TryRecvError};

use crate::auth::AuthManager;
use decoder::AudioDecoder;
pub use media::{MediaCommand, MediaControls, MediaMetadata, NullMediaControls, PlaybackStatus};
use output::AudioOutput;
use preload::{PreloadCache, Preloaded};
use resample::ChannelResampler;
use source::HttpRangeSource;

/// 64 KiB chunks keep seeks and format probes cheap. Sequential read-ahead is
/// coalesced into 256 KiB range requests by the source, so playback pays a
/// round trip per quarter megabyte rather than per chunk.
const STREAM_CHUNK_SIZE: u64 = 64 * 1024;
/// 128 chunks = 8 MiB of sliding read-ahead.
const STREAM_WINDOW_CHUNKS: usize = 128;
/// Prefix fetched for the next queue item while the current one plays. Kept
/// modest: preloading must never starve the stream that is actually playing.
pub const PRELOAD_BYTES: u64 = 512 * 1024;
/// Start the audio callback only once this much audio is queued. Starting
/// earlier just emits silence and underruns on a cold stream.
const START_BUFFER_MS: u64 = 300;
/// Keep this much decoded audio queued while playing. Two seconds was too
/// little to ride out normal network jitter.
const TARGET_BUFFER_MS: u64 = 5000;
/// At most this many preload workers may run at once.
const MAX_PRELOADS_IN_FLIGHT: usize = 2;
/// Total stream-probe attempts before reporting playback failure.
const MAX_LOAD_ATTEMPTS: u32 = 4;
/// If a load started very recently, wait this long for further skips before
/// opening the next stream. Rapid skipping then issues one request for the
/// final track instead of one per click (which used to queue behind each other
/// on the server and make the last load appear to hang).
const LOAD_DEBOUNCE: Duration = Duration::from_millis(250);
const LOAD_BURST_WINDOW: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct LoadRequest {
    /// Absolute stream URL: `/tracks/{id}/stream` or `/previews/{id}/stream`.
    pub url: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: Option<u64>,
    pub start_ms: u64,
    pub preview: bool,
    pub cover: Option<Vec<u8>>,
    /// `file://` URL for OS media controls (MPRIS/SMTC artwork).
    pub cover_url: Option<String>,
    /// Monotonic load id. The engine drops a request whose id is older than
    /// the current cancel epoch, so a burst of skips does not block on stale
    /// probes.
    pub generation: u64,
}

#[derive(Debug, Clone)]
pub enum EngineCommand {
    Load(LoadRequest),
    /// Fetch the first megabytes of a stream in the background so a later
    /// `Load` can start decoding from memory.
    Preload(String),
    Play,
    Pause,
    Toggle,
    Seek(u64),
    Stop,
    SetVolume(f32),
    /// Fade-out/fade-in duration at track boundaries, in milliseconds.
    SetFade(u64),
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum EngineEvent {
    Loaded {
        sample_rate: u32,
        channels: usize,
        duration_ms: Option<u64>,
    },
    Position {
        position_ms: u64,
        duration_ms: Option<u64>,
        buffered_ms: u64,
        /// Cumulative device underruns for the current output stream.
        underruns: u64,
    },
    Playback {
        playing: bool,
    },
    Buffering {
        buffering: bool,
    },
    Ended,
    Volume {
        volume: f32,
    },
    Error {
        message: String,
    },
}

/// The transport surface the rest of the app (and a future Android backend)
/// talks to.
pub trait PlaybackBackend: Send + Sync {
    fn send(&self, command: EngineCommand) -> Result<(), String>;
    fn events(&self) -> Receiver<EngineEvent>;
    fn shutdown(&self);
}

pub struct EngineController {
    commands: Sender<EngineCommand>,
    events: Receiver<EngineEvent>,
    thread: Option<std::thread::JoinHandle<()>>,
    load_epoch: Arc<AtomicU64>,
}

impl EngineController {
    pub fn spawn(
        client: reqwest::Client,
        auth: Arc<AuthManager>,
        media: Arc<dyn MediaControls>,
    ) -> Self {
        let (command_tx, command_rx) = unbounded();
        let (event_tx, event_rx) = unbounded();
        let load_epoch = Arc::new(AtomicU64::new(0));
        let engine_epoch = load_epoch.clone();
        let thread = std::thread::Builder::new()
            .name("sonzeer-audio-engine".to_string())
            .spawn(move || {
                let mut engine = Engine::new(client, auth, media, event_tx, engine_epoch);
                engine.run(command_rx);
            })
            .ok();
        Self {
            commands: command_tx,
            events: event_rx,
            thread,
            load_epoch,
        }
    }

    /// Supersede every load currently probing/fetching and return the id for
    /// the next `LoadRequest`. Call this *before* sending a new load so a
    /// request stuck in a socket read aborts immediately.
    pub fn begin_load(&self) -> u64 {
        self.load_epoch.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Cancel the active load without starting a new one (stop/detach).
    pub fn cancel_pending(&self) {
        self.load_epoch.fetch_add(1, Ordering::SeqCst);
    }
}

impl PlaybackBackend for EngineController {
    fn send(&self, command: EngineCommand) -> Result<(), String> {
        self.commands
            .send(command)
            .map_err(|_| "audio engine is not running".to_string())
    }

    fn events(&self) -> Receiver<EngineEvent> {
        self.events.clone()
    }

    fn shutdown(&self) {
        self.cancel_pending();
        let _ = self.commands.send(EngineCommand::Shutdown);
    }
}

impl Drop for EngineController {
    fn drop(&mut self) {
        self.cancel_pending();
        let _ = self.commands.send(EngineCommand::Shutdown);
        let Some(thread) = self.thread.take() else {
            return;
        };
        // A load cancelled above aborts within ~50 ms; do not hang application
        // shutdown on a dead network connection.
        let deadline = Instant::now() + Duration::from_secs(2);
        while !thread.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        if thread.is_finished() {
            let _ = thread.join();
        }
    }
}

struct Engine {
    client: reqwest::Client,
    auth: Arc<AuthManager>,
    media: Arc<dyn MediaControls>,
    events: Sender<EngineEvent>,
    output: Option<AudioOutput>,
    decoder: Option<AudioDecoder>,
    resampler: Option<ChannelResampler>,
    playing: bool,
    buffering: bool,
    volume: f32,
    fade_ms: u64,
    position_ms: u64,
    decoded_ms: u64,
    duration_ms: Option<u64>,
    last_emit: Instant,
    last_media_position: Instant,
    preloads: PreloadCache,
    cancel_epoch: Arc<AtomicU64>,
    load_generation: u64,
    output_started: bool,
    preloads_in_flight: Arc<AtomicUsize>,
    pending_load: Option<LoadRequest>,
    pending_load_at: Instant,
    pending_paused: bool,
    last_load_started: Option<Instant>,
    current_request: Option<LoadRequest>,
    recovering: bool,
}

/// What `play()` should do with the output that already exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlayAction {
    /// Nothing is loaded; playing only flips the transport flag.
    Nothing,
    /// The stream was paused after reaching the prefill gate: resume the
    /// callback directly so buffered audio starts moving again.
    Resume,
    /// A fresh load or seek cleared the gate: wait for the ring to refill.
    WaitForPrefill,
}

/// Decide whether `play()` must call `AudioOutput::play()`.
///
/// Regression guard: pausing used to leave `output_started = true`, so `play()`
/// skipped `AudioOutput::play()` and the callback stayed muted even though the
/// engine reported `playing = true`.
fn play_action(output_present: bool, output_started: bool) -> PlayAction {
    if !output_present {
        PlayAction::Nothing
    } else if output_started {
        PlayAction::Resume
    } else {
        PlayAction::WaitForPrefill
    }
}

impl Engine {
    fn new(
        client: reqwest::Client,
        auth: Arc<AuthManager>,
        media: Arc<dyn MediaControls>,
        events: Sender<EngineEvent>,
        cancel_epoch: Arc<AtomicU64>,
    ) -> Self {
        Self {
            client,
            auth,
            media,
            events,
            output: None,
            decoder: None,
            resampler: None,
            playing: false,
            buffering: false,
            volume: 0.9,
            fade_ms: 0,
            position_ms: 0,
            decoded_ms: 0,
            duration_ms: None,
            last_emit: Instant::now(),
            last_media_position: Instant::now() - Duration::from_secs(2),
            preloads: PreloadCache::new(),
            cancel_epoch,
            load_generation: 0,
            output_started: false,
            preloads_in_flight: Arc::new(AtomicUsize::new(0)),
            pending_load: None,
            pending_load_at: Instant::now(),
            pending_paused: false,
            last_load_started: None,
            current_request: None,
            recovering: false,
        }
    }

    fn superseded(&self) -> bool {
        self.cancel_epoch.load(Ordering::SeqCst) != self.load_generation
    }

    fn pending_load_ready(&self) -> bool {
        self.pending_load.is_some() && self.pending_load_at.elapsed() >= LOAD_DEBOUNCE
    }

    fn flush_pending_load(&mut self) {
        if self.pending_load_ready() {
            if let Some(request) = self.pending_load.take() {
                self.start_load(request);
            }
        }
    }

    fn run(&mut self, commands: Receiver<EngineCommand>) {
        loop {
            match commands.recv_timeout(Duration::from_millis(5)) {
                Ok(EngineCommand::Shutdown) => break,
                Ok(command) => self.handle(command),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            }
            self.flush_pending_load();
            if !self.tick(&commands) {
                break;
            }
            self.flush_pending_load();
        }
        if let Some(output) = self.output.as_mut() {
            output.pause();
        }
        self.media.set_playback(PlaybackStatus::Stopped);
    }

    fn handle(&mut self, command: EngineCommand) {
        match command {
            EngineCommand::Load(request) => self.queue_load(request),
            EngineCommand::Preload(url) => self.preload(url),
            EngineCommand::Play => {
                self.pending_paused = false;
                self.play();
            }
            EngineCommand::Pause => {
                if self.pending_load.is_some() {
                    self.pending_paused = true;
                }
                self.pause();
            }
            EngineCommand::Toggle => {
                if self.playing {
                    self.pause();
                } else {
                    self.play();
                }
            }
            EngineCommand::Seek(position) => self.seek(position),
            EngineCommand::Stop => {
                self.pending_load = None;
                self.pending_paused = false;
                self.stop();
            }
            EngineCommand::SetVolume(volume) => {
                self.volume = volume.clamp(0.0, 1.0);
                if let Some(output) = self.output.as_mut() {
                    output.set_volume(self.volume);
                }
                let _ = self.events.send(EngineEvent::Volume {
                    volume: self.volume,
                });
            }
            EngineCommand::SetFade(fade_ms) => {
                self.fade_ms = fade_ms.min(6000);
            }
            EngineCommand::Shutdown => {}
        }
    }

    fn queue_load(&mut self, request: LoadRequest) {
        let recently_started = self
            .last_load_started
            .is_some_and(|started| started.elapsed() < LOAD_BURST_WINDOW);
        if recently_started {
            self.pending_load = Some(request);
            self.pending_load_at = Instant::now();
        } else {
            self.pending_load = None;
            self.pending_paused = false;
            self.start_load(request);
        }
    }

    fn start_load(&mut self, request: LoadRequest) {
        // A burst of skips queues multiple Loads. Only the newest generation
        // is worth probing; everything older aborts at the first read.
        self.load_generation = request.generation;
        if self.superseded() {
            return;
        }
        self.last_load_started = Some(Instant::now());

        self.output = None;
        self.decoder = None;
        self.resampler = None;
        self.output_started = false;
        self.playing = false;
        self.buffering = true;
        self.duration_ms = request.duration_ms;
        let _ = self.events.send(EngineEvent::Buffering { buffering: true });

        let preloaded = self.preloads.take(&request.url);
        // Probe with a few backed-off retries. A stuck socket or TLS handshake
        // occasionally survives the request timeout; retrying with a fresh
        // source, client and fetcher thread recovers without surfacing an error.
        let mut attempt = 0u32;
        let (mut decoder, info) = loop {
            attempt += 1;
            // Give every track its own connection pool. A range request that
            // was cancelled mid-flight can otherwise leave a half-closed
            // keep-alive socket in the shared pool, and the next track's first
            // request waits on it until the request timeout. Dropping the
            // source drops the pool.
            let stream_client =
                crate::api::build_streaming_http_client().unwrap_or_else(|_| self.client.clone());
            let source = HttpRangeSource::new_cancellable(
                stream_client,
                self.auth.clone(),
                request.url.clone(),
                STREAM_CHUNK_SIZE,
                STREAM_WINDOW_CHUNKS,
                // If the first probe failed, do not trust the cached prefix on
                // later attempts; fetch everything from the server.
                if attempt == 1 {
                    preloaded.clone()
                } else {
                    None
                },
                self.cancel_epoch.clone(),
                request.generation,
            );
            let status = source.status();
            match AudioDecoder::open(Box::new(source)) {
                Ok(decoder) => {
                    let info = decoder.info();
                    break (decoder, info);
                }
                Err(error) => {
                    if self.superseded() {
                        return;
                    }
                    if !status.is_fatal() && attempt < MAX_LOAD_ATTEMPTS {
                        tracing::debug!(%error, attempt, "retrying stream probe");
                        let backoff = match attempt {
                            1 => 300,
                            2 => 1000,
                            3 => 2000,
                            _ => 4000,
                        };
                        // Stay responsive to a new skip while backing off.
                        let until = Instant::now() + Duration::from_millis(backoff);
                        while Instant::now() < until {
                            if self.superseded() {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(25));
                        }
                        continue;
                    }
                    self.buffering = false;
                    let _ = self
                        .events
                        .send(EngineEvent::Buffering { buffering: false });
                    let _ = self.events.send(EngineEvent::Error {
                        message: error.to_string(),
                    });
                    return;
                }
            }
        };
        if self.superseded() {
            return;
        }
        let mut start_seek_failed = false;
        if request.start_ms > 0 && decoder.seek(request.start_ms).is_err() {
            start_seek_failed = true;
            if !self.superseded() {
                // Non-seekable stream: start from the beginning instead of
                // failing, but keep the reported position truthful.
                let _ = self.events.send(EngineEvent::Error {
                    message: "seeking is not available for this stream".to_string(),
                });
            }
        }
        let start_ms = if start_seek_failed {
            0
        } else {
            request.start_ms
        };
        let output = match AudioOutput::open(Some((info.sample_rate, info.channels)), 64, 8192) {
            Ok(mut output) => {
                output.set_volume(self.volume);
                // Playback starts from `tick` once a small buffer exists.
                output
            }
            Err(error) => {
                if !self.superseded() {
                    self.buffering = false;
                    let _ = self
                        .events
                        .send(EngineEvent::Buffering { buffering: false });
                    let _ = self.events.send(EngineEvent::Error {
                        message: error.to_string(),
                    });
                }
                return;
            }
        };
        let out_rate = output.sample_rate();
        let out_channels = output.channels();
        if out_rate != info.sample_rate {
            match ChannelResampler::new(info.sample_rate, out_rate, out_channels, 1024) {
                Ok(resampler) => self.resampler = resampler,
                Err(error) => {
                    if !self.superseded() {
                        self.buffering = false;
                        let _ = self
                            .events
                            .send(EngineEvent::Buffering { buffering: false });
                        let _ = self.events.send(EngineEvent::Error {
                            message: error.to_string(),
                        });
                    }
                    return;
                }
            }
        }

        self.position_ms = start_ms;
        self.decoded_ms = start_ms;
        self.duration_ms = request.duration_ms;
        self.output = Some(output);
        self.decoder = Some(decoder);
        self.current_request = Some(request.clone());
        self.recovering = false;
        self.playing = true;

        self.media.set_metadata(&MediaMetadata {
            title: request.title,
            artist: request.artist,
            album: request.album,
            duration_ms: request.duration_ms,
            cover: request.cover,
            cover_url: request.cover_url,
        });
        self.media.set_playback(PlaybackStatus::Playing);
        let _ = self.events.send(EngineEvent::Loaded {
            sample_rate: info.sample_rate,
            channels: info.channels,
            duration_ms: request.duration_ms,
        });
        let _ = self.events.send(EngineEvent::Playback { playing: true });
        let _ = self.events.send(EngineEvent::Position {
            position_ms: self.position_ms,
            duration_ms: self.duration_ms,
            buffered_ms: 0,
            underruns: 0,
        });
        if self.pending_paused {
            self.pending_paused = false;
            self.pause();
        }
    }

    /// Fetch a stream prefix on a worker thread. Failures are silent: the next
    /// `Load` simply fetches from the network as before.
    fn preload(&self, url: String) {
        if self.preloads.contains(&url) {
            return;
        }
        // Rapid skipping used to spawn an unbounded number of 1 MiB downloads
        // that competed with the stream being played. Cap them.
        let mut in_flight_now = self.preloads_in_flight.load(Ordering::Acquire);
        loop {
            if in_flight_now >= MAX_PRELOADS_IN_FLIGHT {
                return;
            }
            match self.preloads_in_flight.compare_exchange_weak(
                in_flight_now,
                in_flight_now + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(actual) => in_flight_now = actual,
            }
        }
        let cache = self.preloads.clone();
        let client = self.client.clone();
        let auth = self.auth.clone();
        let in_flight = self.preloads_in_flight.clone();
        let result = std::thread::Builder::new()
            .name("sonzeer-preload".to_string())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                if let Ok(runtime) = runtime {
                    runtime.block_on(async move {
                        if let Some((bytes, total)) =
                            source::fetch_prefix(&client, &auth, &url, PRELOAD_BYTES).await
                        {
                            cache.insert(
                                url,
                                Preloaded {
                                    bytes: Arc::new(bytes),
                                    total,
                                },
                            );
                        }
                    });
                }
                in_flight.fetch_sub(1, Ordering::AcqRel);
            });
        if let Err(error) = result {
            self.preloads_in_flight.fetch_sub(1, Ordering::AcqRel);
            tracing::debug!(%error, "cannot start stream preload worker");
        }
    }

    fn start_output_if_ready(&mut self) {
        if self.output_started {
            return;
        }
        let Some(output) = self.output.as_mut() else {
            return;
        };
        let prefill =
            (output.sample_rate() as usize * output.channels() * START_BUFFER_MS as usize) / 1000;
        if output.queued_samples() < prefill.max(2048) {
            return;
        }
        output.play();
        self.output_started = true;
        if self.buffering {
            self.buffering = false;
            let _ = self
                .events
                .send(EngineEvent::Buffering { buffering: false });
        }
    }

    fn play(&mut self) {
        self.playing = true;
        match play_action(self.output.is_some(), self.output_started) {
            PlayAction::Resume => {
                // `output_started` only records that the prefill gate was
                // crossed once. The callback's own `playing` flag is cleared
                // by pause, so merely skipping the prefill gate would leave the
                // stream silent forever.
                if let Some(output) = self.output.as_mut() {
                    output.play();
                }
            }
            PlayAction::WaitForPrefill => self.start_output_if_ready(),
            PlayAction::Nothing => {}
        }
        self.media.set_playback(PlaybackStatus::Playing);
        self.media.set_position(self.position_ms);
        let _ = self.events.send(EngineEvent::Playback { playing: true });
    }

    fn pause(&mut self) {
        if let Some(output) = self.output.as_mut() {
            output.pause();
        }
        self.playing = false;
        if self.buffering {
            self.buffering = false;
            let _ = self
                .events
                .send(EngineEvent::Buffering { buffering: false });
        }
        // With no loaded stream there is nothing to pause; report Stopped so
        // the OS widget does not claim a paused track that does not exist.
        let status = if self.output.is_some() || self.decoder.is_some() {
            PlaybackStatus::Paused
        } else {
            PlaybackStatus::Stopped
        };
        self.media.set_playback(status);
        self.media.set_position(self.position_ms);
        let _ = self.events.send(EngineEvent::Playback { playing: false });
        self.emit_position();
    }

    fn seek(&mut self, position_ms: u64) {
        if let Some(output) = self.output.as_mut() {
            output.flush();
        }
        let mut seeked = false;
        for attempt in 0..2 {
            match self
                .decoder
                .as_mut()
                .map(|decoder| decoder.seek(position_ms))
            {
                Some(Ok(())) => {
                    seeked = true;
                    break;
                }
                Some(Err(_)) if attempt == 0 => {
                    if self.superseded() {
                        return;
                    }
                    let until = Instant::now() + Duration::from_millis(100);
                    while Instant::now() < until {
                        if self.superseded() {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(25));
                    }
                }
                _ => break,
            }
        }
        if seeked {
            if let Some(output) = self.output.as_mut() {
                output.flush();
                output.pause();
            }
            // Rebuild the start buffer before resuming: playing zeros while
            // the decoder re-fetches is the audible 500 ms hole after a seek.
            // While paused there is nothing to refill yet, so do not leave a
            // buffering spinner stuck on the paused player.
            self.output_started = false;
            let buffering = self.playing && self.output.is_some();
            self.buffering = buffering;
            self.position_ms = position_ms;
            self.decoded_ms = position_ms;
            let _ = self.events.send(EngineEvent::Buffering { buffering });
            self.media.set_position(self.position_ms);
            self.emit_position();
            return;
        }
        // The range source may have stalled while Symphonia binary-searched
        // for the seek point. Reloading at the requested position is slower
        // than a seek but recovers instead of silently staying at the old spot.
        if let Some(mut request) = self.current_request.clone() {
            request.start_ms = position_ms;
            self.start_load(request);
        } else if !self.superseded() {
            self.buffering = false;
            let _ = self
                .events
                .send(EngineEvent::Buffering { buffering: false });
            let _ = self.events.send(EngineEvent::Error {
                message: "seeking is not available for this stream".to_string(),
            });
        }
    }

    fn stop(&mut self) {
        self.output = None;
        self.decoder = None;
        self.resampler = None;
        self.playing = false;
        self.buffering = false;
        self.output_started = false;
        self.current_request = None;
        self.recovering = false;
        self.position_ms = 0;
        self.decoded_ms = 0;
        self.media.set_playback(PlaybackStatus::Stopped);
        let _ = self
            .events
            .send(EngineEvent::Buffering { buffering: false });
        let _ = self.events.send(EngineEvent::Playback { playing: false });
        let _ = self.events.send(EngineEvent::Position {
            position_ms: 0,
            duration_ms: self.duration_ms,
            buffered_ms: 0,
            underruns: 0,
        });
    }

    /// Pump the decoder into the ring buffer and emit throttled position
    /// updates. Returns false when the engine should stop.
    fn tick(&mut self, commands: &Receiver<EngineCommand>) -> bool {
        // Let a command that arrived before this tick run first.
        match commands.try_recv() {
            Ok(EngineCommand::Shutdown) | Err(TryRecvError::Disconnected) => return false,
            Ok(command) => self.handle(command),
            Err(TryRecvError::Empty) => {}
        }
        self.flush_pending_load();
        if self.superseded() {
            // A newer load is waiting in the channel; stop feeding the old one.
            return true;
        }

        let Some(mut output) = self.output.take() else {
            return true;
        };
        if !self.playing {
            self.output = Some(output);
            return true;
        }
        let out_rate = output.sample_rate();
        let out_channels = output.channels();
        let target_samples =
            (out_rate as usize * out_channels * TARGET_BUFFER_MS as usize / 1000).max(4096);
        let prefill =
            (out_rate as usize * out_channels * START_BUFFER_MS as usize / 1000).max(2048);
        let mut ended = false;
        let mut fatal: Option<String> = None;

        while output.queued_samples() < target_samples {
            // Pause/seek/skip must not wait for a whole buffer to decode. Put
            // the output back before dispatching so the command can replace it.
            match commands.try_recv() {
                Ok(EngineCommand::Shutdown) | Err(TryRecvError::Disconnected) => {
                    self.output = Some(output);
                    return false;
                }
                Ok(command) => {
                    self.output = Some(output);
                    self.handle(command);
                    return true;
                }
                Err(TryRecvError::Empty) => {}
            }
            if !self.playing || self.superseded() || self.pending_load_ready() {
                self.output = Some(output);
                return true;
            }
            let Some(decoder) = self.decoder.as_mut() else {
                ended = true;
                break;
            };
            let info = decoder.info();
            match decoder.decode_next() {
                Ok(Some(samples)) => {
                    let frames = samples.len() / info.channels;
                    let mapped = map_channels(samples, info.channels, out_channels);
                    let mut owned = if let Some(resampler) = self.resampler.as_mut() {
                        match resampler.process_interleaved(&mapped) {
                            Ok(resampled) => resampled,
                            Err(error) => {
                                fatal = Some(error.to_string());
                                break;
                            }
                        }
                    } else {
                        mapped
                    };
                    if self.fade_ms > 0 {
                        apply_fade(
                            &mut owned,
                            out_channels,
                            self.decoded_ms,
                            out_rate,
                            self.duration_ms,
                            self.fade_ms,
                        );
                    }
                    let written = output.push(&owned);
                    if written < owned.len() {
                        // The ring is sized for seconds of audio; a short write
                        // means the device stalled. Keep what fits and let the
                        // next tick retry rather than blocking the engine.
                        let mut retry = owned[written..].to_vec();
                        while !retry.is_empty() && output.queued_samples() < target_samples {
                            let n = output.push(&retry);
                            if n == 0 {
                                break;
                            }
                            retry.drain(..n);
                        }
                    }
                    self.decoded_ms = self
                        .decoded_ms
                        .saturating_add((frames as u64 * 1000) / info.sample_rate.max(1) as u64);
                    if !self.output_started && output.queued_samples() >= prefill {
                        output.play();
                        self.output_started = true;
                    }
                }
                Ok(None) => {
                    ended = true;
                    break;
                }
                Err(error) => {
                    fatal = Some(error.to_string());
                    break;
                }
            }
        }

        if let Some(message) = fatal {
            // A transient network stall should not end playback. Re-open the
            // same track slightly before the last known position once; the
            // load path has its own retry/backoff. A second failure is reported.
            if !self.superseded() && !self.recovering {
                if let Some(mut request) = self.current_request.clone() {
                    self.recovering = true;
                    request.start_ms = self.position_ms.saturating_sub(500);
                    self.output = Some(output);
                    self.start_load(request);
                    return true;
                }
            }
            self.output_started = false;
            self.playing = false;
            self.buffering = false;
            output.pause();
            self.output = Some(output);
            if !self.superseded() {
                self.media.set_playback(PlaybackStatus::Paused);
                self.media.set_position(self.position_ms);
                let _ = self
                    .events
                    .send(EngineEvent::Buffering { buffering: false });
                let _ = self.events.send(EngineEvent::Error { message });
                let _ = self.events.send(EngineEvent::Playback { playing: false });
            }
            return true;
        }

        if ended && output.queued_samples() == 0 {
            self.output_started = false;
            self.playing = false;
            self.buffering = false;
            self.position_ms = self.decoded_ms;
            output.pause();
            self.output = Some(output);
            if !self.superseded() {
                self.media.set_playback(PlaybackStatus::Paused);
                self.media.set_position(self.position_ms);
                let _ = self
                    .events
                    .send(EngineEvent::Buffering { buffering: false });
                let _ = self.events.send(EngineEvent::Playback { playing: false });
                let _ = self.events.send(EngineEvent::Ended);
            }
            return true;
        }

        if !self.output_started && output.queued_samples() >= prefill {
            output.play();
            self.output_started = true;
        }
        let buffered_ms = (output.queued_samples() as u64 / out_channels.max(1) as u64 * 1000)
            / out_rate.max(1) as u64;
        let buffering = self.output_started && buffered_ms < 150;
        if buffering != self.buffering {
            self.buffering = buffering;
            let _ = self.events.send(EngineEvent::Buffering { buffering });
        }
        self.position_ms = estimate_position_ms(
            self.decoded_ms,
            output.queued_samples() as u64 / out_channels.max(1) as u64,
            out_rate,
        );
        if self.last_emit.elapsed() >= Duration::from_millis(250) {
            self.emit_position();
        }
        self.output = Some(output);
        true
    }

    fn emit_position(&mut self) {
        self.last_emit = Instant::now();
        // MPRIS/SMTC clients interpolate between updates; 4 updates per second
        // are wasted D-Bus traffic. Seek/pause call set_position directly.
        if self.last_media_position.elapsed() >= Duration::from_secs(1) {
            self.last_media_position = Instant::now();
            self.media.set_position(self.position_ms);
        }
        let buffered_ms = self
            .output
            .as_ref()
            .map(|output| {
                (output.queued_samples() as u64 / output.channels().max(1) as u64 * 1000)
                    / output.sample_rate().max(1) as u64
            })
            .unwrap_or(0);
        let underruns = self
            .output
            .as_ref()
            .map(AudioOutput::underruns)
            .unwrap_or(0);
        let _ = self.events.send(EngineEvent::Position {
            position_ms: self.position_ms,
            duration_ms: self.duration_ms,
            buffered_ms,
            underruns,
        });
    }
}

/// Convert an interleaved buffer to the output channel count.
///
/// Mono is duplicated across every output channel; a single-channel device
/// gets a downmix of the average; otherwise channels are copied and the rest
/// silenced. This keeps mono FLACs and uncommon multichannel files playable on
/// ordinary stereo devices instead of failing the load.
pub fn map_channels(input: &[f32], in_channels: usize, out_channels: usize) -> Vec<f32> {
    if in_channels == 0 || out_channels == 0 {
        return Vec::new();
    }
    if in_channels == out_channels {
        return input.to_vec();
    }
    let frames = input.len() / in_channels;
    let mut out = Vec::with_capacity(frames * out_channels);
    if in_channels == 1 {
        for sample in input.iter().take(frames) {
            out.extend(std::iter::repeat(*sample).take(out_channels));
        }
    } else if out_channels == 1 {
        for frame in 0..frames {
            let base = frame * in_channels;
            let sum: f32 = input[base..base + in_channels].iter().sum();
            out.push(sum / in_channels as f32);
        }
    } else {
        let copy = in_channels.min(out_channels);
        for frame in 0..frames {
            let base = frame * in_channels;
            out.extend_from_slice(&input[base..base + copy]);
            out.extend(std::iter::repeat(0.0).take(out_channels - copy));
        }
    }
    out
}

/// Gain for a sample at `position_ms`. Fades in over the first `fade_ms` and
/// out over the last `fade_ms` of a known duration. Both edges can apply on a
/// very short track; the minimum wins.
fn fade_gain(position_ms: f64, duration_ms: Option<u64>, fade_ms: u64) -> f32 {
    if fade_ms == 0 {
        return 1.0;
    }
    let fade = fade_ms as f64;
    let mut gain = 1.0f64;
    if position_ms < fade {
        gain = gain.min((position_ms / fade).clamp(0.0, 1.0));
    }
    if let Some(duration) = duration_ms {
        let remaining = duration as f64 - position_ms;
        if remaining < fade {
            gain = gain.min((remaining.max(0.0) / fade).clamp(0.0, 1.0));
        }
    }
    gain as f32
}

/// Apply the boundary fade frame by frame so the ramp is smooth even when a
/// decoder hands us 20 ms blocks.
fn apply_fade(
    samples: &mut [f32],
    channels: usize,
    start_ms: u64,
    sample_rate: u32,
    duration_ms: Option<u64>,
    fade_ms: u64,
) {
    if fade_ms == 0 || channels == 0 || sample_rate == 0 {
        return;
    }
    let frames = samples.len() / channels;
    let ms_per_frame = 1000.0 / sample_rate as f64;
    for frame in 0..frames {
        let gain = fade_gain(
            start_ms as f64 + frame as f64 * ms_per_frame,
            duration_ms,
            fade_ms,
        );
        if gain >= 0.9999 {
            continue;
        }
        let base = frame * channels;
        for channel in 0..channels {
            samples[base + channel] *= gain;
        }
    }
}

/// Position estimate from decoded audio minus buffered audio. Exposed for the
/// engine tests and reused by the Android backend.
pub fn estimate_position_ms(decoded_ms: u64, buffered_frames: u64, rate: u32) -> u64 {
    let buffered_ms = buffered_frames.saturating_mul(1000) / rate.max(1) as u64;
    decoded_ms.saturating_sub(buffered_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_is_duplicated_to_stereo() {
        let mapped = map_channels(&[0.5, -0.5], 1, 2);
        assert_eq!(mapped, vec![0.5, 0.5, -0.5, -0.5]);
    }

    #[test]
    fn stereo_downmixes_to_mono() {
        let mapped = map_channels(&[1.0, 0.0, 0.0, 1.0], 2, 1);
        assert_eq!(mapped, vec![0.5, 0.5]);
    }

    #[test]
    fn extra_output_channels_are_silent() {
        let mapped = map_channels(&[1.0, 0.0], 2, 4);
        assert_eq!(mapped, vec![1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn fade_gain_ramps_in_and_out() {
        assert_eq!(fade_gain(0.0, Some(180_000), 0), 1.0);
        assert!(fade_gain(0.0, Some(180_000), 2_000) < 0.01);
        assert!((fade_gain(1_000.0, Some(180_000), 2_000) - 0.5).abs() < 0.01);
        assert!((fade_gain(60_000.0, Some(180_000), 2_000) - 1.0).abs() < 0.001);
        assert!((fade_gain(179_000.0, Some(180_000), 2_000) - 0.5).abs() < 0.01);
        assert!(fade_gain(180_000.0, Some(180_000), 2_000) < 0.01);
    }

    #[test]
    fn fade_gain_only_fades_in_without_duration() {
        assert!((fade_gain(1_000.0, None, 2_000) - 0.5).abs() < 0.01);
        assert!((fade_gain(10_000.0, None, 2_000) - 1.0).abs() < 0.001);
    }

    #[test]
    fn position_is_decoded_minus_buffered() {
        assert_eq!(estimate_position_ms(10_000, 44100, 44_100), 9_000);
        assert_eq!(estimate_position_ms(500, 44_100, 44_100), 0);
        assert_eq!(estimate_position_ms(1_000, 0, 0), 1_000);
    }

    #[test]
    fn paused_output_resumes_instead_of_reprefilling() {
        // Regression: pause used to leave `output_started` set while clearing
        // only the callback's playing flag. play() therefore skipped
        // `AudioOutput::play()` and the shared flag stayed false.
        assert_eq!(play_action(true, true), PlayAction::Resume);
    }

    #[test]
    fn fresh_or_seeked_output_waits_for_prefill() {
        assert_eq!(play_action(true, false), PlayAction::WaitForPrefill);
        assert_eq!(play_action(false, false), PlayAction::Nothing);
        assert_eq!(play_action(false, true), PlayAction::Nothing);
    }

    #[test]
    fn load_request_is_cloneable_for_retries() {
        let request = LoadRequest {
            url: "/api/v1/tracks/1/stream".into(),
            title: "Schwarz".into(),
            artist: "Stahlmann".into(),
            album: "Adamant".into(),
            duration_ms: Some(190_200),
            start_ms: 1000,
            preview: false,
            cover: None,
            cover_url: None,
            generation: 0,
        };
        let copy = request.clone();
        assert_eq!(copy.title, "Schwarz");
        assert_eq!(copy.start_ms, 1000);
    }
}
