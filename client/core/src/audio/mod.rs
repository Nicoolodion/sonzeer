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

/// Smaller chunks make seeks cheap: Symphonia's FLAC seek binary-searches byte
/// offsets, so each probe should fetch only a little. The window is still large
/// enough to keep sequential playback ahead.
const STREAM_CHUNK_SIZE: u64 = 64 * 1024;
const STREAM_WINDOW_CHUNKS: usize = 64;
/// Prefix fetched for the next queue item while the current one plays.
pub const PRELOAD_BYTES: u64 = 1024 * 1024;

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
}

impl EngineController {
    pub fn spawn(
        client: reqwest::Client,
        auth: Arc<AuthManager>,
        media: Arc<dyn MediaControls>,
    ) -> Self {
        let (command_tx, command_rx) = unbounded();
        let (event_tx, event_rx) = unbounded();
        let thread = std::thread::Builder::new()
            .name("sonzeer-audio-engine".to_string())
            .spawn(move || {
                let mut engine = Engine::new(client, auth, media, event_tx);
                engine.run(command_rx);
            })
            .ok();
        Self {
            commands: command_tx,
            events: event_rx,
            thread,
        }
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
        let _ = self.commands.send(EngineCommand::Shutdown);
    }
}

impl Drop for EngineController {
    fn drop(&mut self) {
        let _ = self.commands.send(EngineCommand::Shutdown);
        if let Some(thread) = self.thread.take() {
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
    position_ms: u64,
    decoded_ms: u64,
    duration_ms: Option<u64>,
    last_emit: Instant,
    preloads: PreloadCache,
}

impl Engine {
    fn new(
        client: reqwest::Client,
        auth: Arc<AuthManager>,
        media: Arc<dyn MediaControls>,
        events: Sender<EngineEvent>,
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
            position_ms: 0,
            decoded_ms: 0,
            duration_ms: None,
            last_emit: Instant::now(),
            preloads: PreloadCache::new(),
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
            if !self.tick(&commands) {
                break;
            }
        }
        if let Some(output) = self.output.as_mut() {
            output.pause();
        }
        self.media.set_playback(PlaybackStatus::Stopped);
    }

    fn handle(&mut self, command: EngineCommand) {
        match command {
            EngineCommand::Load(request) => self.load(request),
            EngineCommand::Preload(url) => self.preload(url),
            EngineCommand::Play => self.play(),
            EngineCommand::Pause => self.pause(),
            EngineCommand::Toggle => {
                if self.playing {
                    self.pause();
                } else {
                    self.play();
                }
            }
            EngineCommand::Seek(position) => self.seek(position),
            EngineCommand::Stop => self.stop(),
            EngineCommand::SetVolume(volume) => {
                self.volume = volume.clamp(0.0, 1.0);
                if let Some(output) = self.output.as_mut() {
                    output.set_volume(self.volume);
                }
                let _ = self.events.send(EngineEvent::Volume {
                    volume: self.volume,
                });
            }
            EngineCommand::Shutdown => {}
        }
    }

    fn load(&mut self, request: LoadRequest) {
        self.output = None;
        self.decoder = None;
        self.resampler = None;
        self.playing = false;
        self.buffering = false;
        self.duration_ms = request.duration_ms;

        let preloaded = self.preloads.take(&request.url);
        let source = HttpRangeSource::new(
            self.client.clone(),
            self.auth.clone(),
            request.url,
            STREAM_CHUNK_SIZE,
            STREAM_WINDOW_CHUNKS,
            preloaded,
        );
        let mut decoder = match AudioDecoder::open(Box::new(source)) {
            Ok(decoder) => decoder,
            Err(error) => {
                let _ = self.events.send(EngineEvent::Error {
                    message: error.to_string(),
                });
                return;
            }
        };
        let info = decoder.info();
        if request.start_ms > 0 && decoder.seek(request.start_ms).is_err() {
            // Non-seekable stream: start from the beginning instead of failing.
            let _ = self.events.send(EngineEvent::Error {
                message: "seeking is not available for this stream".to_string(),
            });
        }
        let output = match AudioOutput::open(Some((info.sample_rate, info.channels)), 64, 8192) {
            Ok(mut output) => {
                output.set_volume(self.volume);
                output.play();
                output
            }
            Err(error) => {
                let _ = self.events.send(EngineEvent::Error {
                    message: error.to_string(),
                });
                return;
            }
        };
        let out_rate = output.sample_rate();
        let out_channels = output.channels();
        if out_rate != info.sample_rate {
            match ChannelResampler::new(info.sample_rate, out_rate, out_channels, 1024) {
                Ok(resampler) => self.resampler = resampler,
                Err(error) => {
                    let _ = self.events.send(EngineEvent::Error {
                        message: error.to_string(),
                    });
                    return;
                }
            }
        }

        self.position_ms = request.start_ms;
        self.decoded_ms = request.start_ms;
        self.duration_ms = request.duration_ms;
        self.output = Some(output);
        self.decoder = Some(decoder);
        self.playing = true;

        self.media.set_metadata(&MediaMetadata {
            title: request.title,
            artist: request.artist,
            album: request.album,
            duration_ms: request.duration_ms,
            cover: request.cover,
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
        });
    }

    /// Fetch a stream prefix on a worker thread. Failures are silent: the next
    /// `Load` simply fetches from the network as before.
    fn preload(&self, url: String) {
        if self.preloads.contains(&url) {
            return;
        }
        let cache = self.preloads.clone();
        let client = self.client.clone();
        let auth = self.auth.clone();
        let result = std::thread::Builder::new()
            .name("sonzeer-preload".to_string())
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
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
            });
        if let Err(error) = result {
            tracing::debug!(%error, "cannot start stream preload worker");
        }
    }

    fn play(&mut self) {
        if let Some(output) = self.output.as_mut() {
            output.play();
            self.playing = true;
            self.media.set_playback(PlaybackStatus::Playing);
            let _ = self.events.send(EngineEvent::Playback { playing: true });
        }
    }

    fn pause(&mut self) {
        if let Some(output) = self.output.as_mut() {
            output.pause();
            self.playing = false;
            self.media.set_playback(PlaybackStatus::Paused);
            let _ = self.events.send(EngineEvent::Playback { playing: false });
            self.emit_position();
        }
    }

    fn seek(&mut self, position_ms: u64) {
        if let Some(decoder) = self.decoder.as_mut() {
            if decoder.seek(position_ms).is_err() {
                return;
            }
        }
        if let Some(output) = self.output.as_mut() {
            output.flush();
        }
        self.position_ms = position_ms;
        self.decoded_ms = position_ms;
        self.emit_position();
    }

    fn stop(&mut self) {
        self.output = None;
        self.decoder = None;
        self.resampler = None;
        self.playing = false;
        self.position_ms = 0;
        self.decoded_ms = 0;
        self.media.set_playback(PlaybackStatus::Stopped);
        let _ = self.events.send(EngineEvent::Playback { playing: false });
        let _ = self.events.send(EngineEvent::Position {
            position_ms: 0,
            duration_ms: self.duration_ms,
            buffered_ms: 0,
        });
    }

    /// Pump the decoder into the ring buffer and emit throttled position
    /// updates. Returns false when the engine should stop.
    fn tick(&mut self, commands: &Receiver<EngineCommand>) -> bool {
        // Let a command that arrived while decoding run before the next packet
        // batch, so pause/seek feel immediate.
        match commands.try_recv() {
            Ok(EngineCommand::Shutdown) | Err(TryRecvError::Disconnected) => return false,
            Ok(command) => self.handle(command),
            Err(TryRecvError::Empty) => {}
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
        let target_samples = (out_rate as usize * out_channels * 2).max(4096);
        let mut ended = false;
        let mut fatal: Option<String> = None;

        while output.queued_samples() < target_samples {
            let Some(decoder) = self.decoder.as_mut() else {
                ended = true;
                break;
            };
            let info = decoder.info();
            match decoder.decode_next() {
                Ok(Some(samples)) => {
                    let frames = samples.len() / info.channels;
                    let mapped = map_channels(samples, info.channels, out_channels);
                    let owned = if let Some(resampler) = self.resampler.as_mut() {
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
            self.playing = false;
            output.pause();
            let _ = self.events.send(EngineEvent::Error { message });
            let _ = self.events.send(EngineEvent::Playback { playing: false });
            self.output = Some(output);
            return true;
        }

        if ended {
            self.playing = false;
            output.pause();
            let _ = self.events.send(EngineEvent::Playback { playing: false });
            let _ = self.events.send(EngineEvent::Ended);
            self.output = Some(output);
            return true;
        }

        let buffered_ms = (output.queued_samples() as u64 / out_channels.max(1) as u64 * 1000)
            / out_rate.max(1) as u64;
        let buffering = buffered_ms < 120;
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
        self.media.set_position(self.position_ms);
        let buffered_ms = self
            .output
            .as_ref()
            .map(|output| {
                (output.queued_samples() as u64 / output.channels().max(1) as u64 * 1000)
                    / output.sample_rate().max(1) as u64
            })
            .unwrap_or(0);
        let _ = self.events.send(EngineEvent::Position {
            position_ms: self.position_ms,
            duration_ms: self.duration_ms,
            buffered_ms,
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
    fn position_is_decoded_minus_buffered() {
        assert_eq!(estimate_position_ms(10_000, 44100, 44_100), 9_000);
        assert_eq!(estimate_position_ms(500, 44_100, 44_100), 0);
        assert_eq!(estimate_position_ms(1_000, 0, 0), 1_000);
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
        };
        let copy = request.clone();
        assert_eq!(copy.title, "Schwarz");
        assert_eq!(copy.start_ms, 1000);
    }
}
