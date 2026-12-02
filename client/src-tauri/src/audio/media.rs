//! Desktop media controls via `souvlaki`: MPRIS on Linux, SMTC on Windows.
//!
//! `souvlaki::MediaControls` is not `Send + Sync`, so it lives on its own
//! thread. The rest of the app talks to it through a channel; OS commands come
//! back through another channel and are drained by the player bridge.

use std::sync::Arc;

use sonzeer_core::audio::MediaControls;

#[cfg(any(target_os = "linux", target_os = "windows"))]
use sonzeer_core::audio::{MediaCommand, MediaMetadata, PlaybackStatus};
#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::sync::mpsc::{channel, Receiver, Sender};
#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::sync::Mutex;

pub fn create() -> Arc<dyn MediaControls> {
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        return Arc::new(SouvlakiControls::new());
    }
    #[allow(unreachable_code)]
    Arc::new(sonzeer_core::audio::NullMediaControls)
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
enum Message {
    Metadata(MediaMetadata),
    Playback(PlaybackStatus, u64),
    Shutdown,
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
pub struct SouvlakiControls {
    tx: Sender<Message>,
    incoming: Mutex<Receiver<MediaCommand>>,
    playing: Arc<AtomicBool>,
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl SouvlakiControls {
    pub fn new() -> Self {
        let (tx, rx) = channel::<Message>();
        let (command_tx, command_rx) = channel::<MediaCommand>();
        let playing = Arc::new(AtomicBool::new(false));
        let thread_playing = playing.clone();
        std::thread::Builder::new()
            .name("sonzeer-media-controls".to_string())
            .spawn(move || run_souvlaki(rx, command_tx, thread_playing))
            .ok();
        Self {
            tx,
            incoming: Mutex::new(command_rx),
            playing,
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl MediaControls for SouvlakiControls {
    fn set_metadata(&self, metadata: &MediaMetadata) {
        let _ = self.tx.send(Message::Metadata(metadata.clone()));
    }

    fn set_playback(&self, status: PlaybackStatus) {
        let playing = status == PlaybackStatus::Playing;
        self.playing.store(playing, Ordering::Relaxed);
        let _ = self.tx.send(Message::Playback(status, 0));
    }

    fn set_position(&self, position_ms: u64) {
        let status = if self.playing.load(Ordering::Relaxed) {
            PlaybackStatus::Playing
        } else {
            PlaybackStatus::Paused
        };
        let _ = self.tx.send(Message::Playback(status, position_ms));
    }

    fn drain_commands(&self) -> Vec<MediaCommand> {
        let receiver = self.incoming.lock().unwrap();
        let mut commands = Vec::new();
        while let Ok(command) = receiver.try_recv() {
            commands.push(command);
        }
        commands
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl Drop for SouvlakiControls {
    fn drop(&mut self) {
        let _ = self.tx.send(Message::Shutdown);
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn run_souvlaki(rx: Receiver<Message>, commands: Sender<MediaCommand>, playing: Arc<AtomicBool>) {
    use souvlaki::{MediaControlEvent, PlatformConfig};

    let config = PlatformConfig {
        dbus_name: "sonzeer",
        display_name: "Sonzeer",
        hwnd: None,
    };
    let mut controls = match souvlaki::MediaControls::new(config) {
        Ok(controls) => controls,
        Err(error) => {
            tracing::warn!(%error, "media controls unavailable");
            while let Ok(message) = rx.recv() {
                if matches!(message, Message::Shutdown) {
                    break;
                }
            }
            return;
        }
    };

    let command_sender = commands.clone();
    let toggle_state = playing.clone();
    if let Err(error) = controls.attach(move |event: MediaControlEvent| {
        let command = match event {
            MediaControlEvent::Play => Some(MediaCommand::Play),
            MediaControlEvent::Pause => Some(MediaCommand::Pause),
            MediaControlEvent::Toggle => Some(if toggle_state.load(Ordering::Relaxed) {
                MediaCommand::Pause
            } else {
                MediaCommand::Play
            }),
            MediaControlEvent::Next => Some(MediaCommand::Next),
            MediaControlEvent::Previous => Some(MediaCommand::Previous),
            MediaControlEvent::Stop => Some(MediaCommand::Stop),
            MediaControlEvent::SetPosition(position) => {
                Some(MediaCommand::Seek(position.0.as_millis() as u64))
            }
            MediaControlEvent::SetVolume(volume) => Some(MediaCommand::SetVolume(volume as f32)),
            _ => None,
        };
        if let Some(command) = command {
            let _ = command_sender.send(command);
        }
    }) {
        tracing::warn!(%error, "cannot attach media controls");
    }

    while let Ok(message) = rx.recv() {
        match message {
            Message::Shutdown => break,
            Message::Metadata(metadata) => {
                let payload = souvlaki::MediaMetadata {
                    title: Some(&metadata.title),
                    artist: Some(&metadata.artist),
                    album: Some(&metadata.album),
                    duration: metadata.duration_ms.map(std::time::Duration::from_millis),
                    cover_url: None,
                };
                if let Err(error) = controls.set_metadata(payload) {
                    tracing::debug!(%error, "set_metadata failed");
                }
            }
            Message::Playback(status, position_ms) => {
                playing.store(status == PlaybackStatus::Playing, Ordering::Relaxed);
                let playback = match status {
                    PlaybackStatus::Stopped => souvlaki::MediaPlayback::Stopped,
                    PlaybackStatus::Paused => souvlaki::MediaPlayback::Paused {
                        progress: Some(souvlaki::MediaPosition(std::time::Duration::from_millis(
                            position_ms,
                        ))),
                    },
                    PlaybackStatus::Playing => souvlaki::MediaPlayback::Playing {
                        progress: Some(souvlaki::MediaPosition(std::time::Duration::from_millis(
                            position_ms,
                        ))),
                    },
                };
                if let Err(error) = controls.set_playback(playback) {
                    tracing::debug!(%error, "set_playback failed");
                }
            }
        }
    }
}
