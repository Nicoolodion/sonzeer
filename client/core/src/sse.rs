//! Server-Sent Events: a byte-accurate parser plus a reconnecting runner.
//!
//! The webview cannot use `EventSource` (it cannot set an Authorization
//! header), so the Rust core owns the connection and re-emits events to the UI.
//! Parsing is kept separate from I/O so it can be tested exhaustively.

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::watch;
use uuid::Uuid;

use crate::auth::AuthManager;

/// One dispatched SSE frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SseFrame {
    pub event: String,
    pub id: Option<String>,
    pub data: String,
    pub retry: Option<u64>,
}

/// Incremental parser. Feed bytes as they arrive; complete frames come back.
#[derive(Default)]
pub struct SseParser {
    buffer: Vec<u8>,
    event: String,
    id: Option<String>,
    data: String,
    has_data: bool,
    retry: Option<u64>,
    last_event_id: Option<String>,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn last_event_id(&self) -> Option<&str> {
        self.last_event_id.as_deref()
    }

    pub fn set_last_event_id(&mut self, id: Option<String>) {
        self.last_event_id = id;
    }

    pub fn feed_str(&mut self, chunk: &str) -> Vec<SseFrame> {
        self.feed_bytes(chunk.as_bytes())
    }

    pub fn feed_bytes(&mut self, chunk: &[u8]) -> Vec<SseFrame> {
        self.buffer.extend_from_slice(chunk);
        let mut frames = Vec::new();
        while let Some(pos) = self.buffer.iter().position(|b| *b == b'\n') {
            let mut line: Vec<u8> = self.buffer.drain(..=pos).collect();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            let text = String::from_utf8_lossy(&line).into_owned();
            if let Some(frame) = self.process_line(&text) {
                frames.push(frame);
            }
        }
        frames
    }

    fn process_line(&mut self, line: &str) -> Option<SseFrame> {
        if line.is_empty() {
            return self.dispatch();
        }
        if line.starts_with(':') {
            // Comment / heartbeat.
            return None;
        }
        let (field, value) = match line.find(':') {
            Some(idx) => {
                let value = &line[idx + 1..];
                (&line[..idx], value.strip_prefix(' ').unwrap_or(value))
            }
            None => (line, ""),
        };
        match field {
            "event" => self.event = value.to_string(),
            "id" => {
                if !value.contains('\0') {
                    self.id = Some(value.to_string());
                    self.last_event_id = Some(value.to_string());
                }
            }
            "retry" => {
                if let Ok(ms) = value.trim().parse::<u64>() {
                    self.retry = Some(ms);
                }
            }
            "data" => {
                self.data.push_str(value);
                self.data.push('\n');
                self.has_data = true;
            }
            _ => {}
        }
        None
    }

    fn dispatch(&mut self) -> Option<SseFrame> {
        if !self.has_data && self.event.is_empty() && self.id.is_none() {
            return None;
        }
        let mut data = std::mem::take(&mut self.data);
        if data.ends_with('\n') {
            data.pop();
        }
        let frame = SseFrame {
            event: if self.event.is_empty() {
                "message".to_string()
            } else {
                std::mem::take(&mut self.event)
            },
            id: self.id.clone(),
            data,
            retry: self.retry,
        };
        self.has_data = false;
        self.retry = None;
        self.event.clear();
        Some(frame)
    }
}

/// `JobEvent` as serialized by `Server/src/jobs/events.rs`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct JobEvent {
    pub id: i64,
    pub job_id: Uuid,
    pub user_id: Uuid,
    pub kind: String,
    pub state: String,
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub progress: Option<f32>,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub track_id: Option<Uuid>,
    #[serde(default)]
    pub playlist_id: Option<Uuid>,
    #[serde(default)]
    pub data: Value,
    #[serde(default)]
    pub created_at: Option<DateTime<Utc>>,
}

impl JobEvent {
    /// Playlist SSE filters on `data->>'playlist_id'`; the id can appear in the
    /// typed field or inside `data`, so callers must check both.
    pub fn playlist(&self) -> Option<Uuid> {
        self.playlist_id.or_else(|| {
            self.data
                .get("playlist_id")
                .and_then(|v| v.as_str())
                .and_then(|v| v.parse().ok())
        })
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self.state.as_str(), "succeeded" | "failed" | "cancelled")
    }
}

impl SseFrame {
    pub fn job_event(&self) -> Result<JobEvent, serde_json::Error> {
        serde_json::from_str(&self.data)
    }
}

/// Exponential backoff with a hard floor and ceiling, plus caller-provided
/// jitter so a fleet of clients does not reconnect in lockstep.
#[derive(Debug, Clone, Copy)]
pub struct Backoff {
    base: Duration,
    max: Duration,
    attempt: u32,
}

impl Default for Backoff {
    fn default() -> Self {
        Self {
            base: Duration::from_secs(1),
            max: Duration::from_secs(30),
            attempt: 0,
        }
    }
}

impl Backoff {
    pub fn next(&mut self, jitter_fraction: f64) -> Duration {
        let exponent = self.attempt.min(5);
        let factor = 1u32 << exponent;
        self.attempt = self.attempt.saturating_add(1);
        let raw = self.base.saturating_mul(factor).min(self.max);
        let jitter = raw.mul_f64(jitter_fraction.clamp(0.0, 0.5));
        raw + jitter
    }

    pub fn reset(&mut self) {
        self.attempt = 0;
    }
}

/// Reconnecting SSE consumer for `GET /api/v1/events`.
pub struct SseRunner {
    client: reqwest::Client,
    base_url: String,
    auth: Arc<AuthManager>,
}

impl SseRunner {
    pub fn new(
        client: reqwest::Client,
        base_url: impl Into<String>,
        auth: Arc<AuthManager>,
    ) -> Self {
        Self {
            client,
            base_url: base_url.into(),
            auth,
        }
    }

    /// Run until `shutdown` flips to true. `on_frame` runs for every complete
    /// frame; `on_connection` reports online/offline transitions.
    pub async fn run<F, C>(
        &self,
        parser: &mut SseParser,
        mut shutdown: watch::Receiver<bool>,
        mut on_frame: F,
        mut on_connection: C,
    ) where
        F: FnMut(SseFrame) + Send,
        C: FnMut(bool) + Send,
    {
        let mut backoff = Backoff::default();
        loop {
            if *shutdown.borrow() {
                on_connection(false);
                return;
            }
            let access = match self.auth.access_token().await {
                Ok(token) => token,
                Err(_) => {
                    on_connection(false);
                    return;
                }
            };
            let url = format!("{}/api/v1/events", self.base_url.trim_end_matches('/'));
            let mut request = self.client.get(url).bearer_auth(&access);
            if let Some(id) = parser.last_event_id() {
                request = request.header("Last-Event-ID", id);
            }

            let response = match request.send().await {
                Ok(response) => response,
                Err(_) => {
                    on_connection(false);
                    if sleep_or_stop(&mut shutdown, backoff.next(0.2)).await {
                        return;
                    }
                    continue;
                }
            };

            let status = response.status();
            if status == reqwest::StatusCode::UNAUTHORIZED {
                if self.auth.refresh_after_unauthorized(&access).await.is_err() {
                    on_connection(false);
                    return;
                }
                continue;
            }
            if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                let wait = response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(10);
                if sleep_or_stop(&mut shutdown, Duration::from_secs(wait)).await {
                    return;
                }
                continue;
            }
            if !status.is_success() {
                on_connection(false);
                if sleep_or_stop(&mut shutdown, backoff.next(0.2)).await {
                    return;
                }
                continue;
            }

            backoff.reset();
            on_connection(true);
            let mut stream = response.bytes_stream();
            while let Some(item) = stream.next().await {
                if *shutdown.borrow() {
                    on_connection(false);
                    return;
                }
                match item {
                    Ok(bytes) => {
                        for frame in parser.feed_bytes(&bytes) {
                            on_frame(frame);
                        }
                    }
                    Err(_) => break,
                }
            }
            on_connection(false);
            if sleep_or_stop(&mut shutdown, backoff.next(0.2)).await {
                return;
            }
        }
    }
}

async fn sleep_or_stop(shutdown: &mut watch::Receiver<bool>, delay: Duration) -> bool {
    tokio::select! {
        _ = tokio::time::sleep(delay) => false,
        changed = shutdown.changed() => changed.is_err() || *shutdown.borrow(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_simple_event() {
        let mut parser = SseParser::new();
        let frames = parser.feed_str("event: job\nid: 7\ndata: {\"a\":1}\n\n");
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].event, "job");
        assert_eq!(frames[0].id.as_deref(), Some("7"));
        assert_eq!(frames[0].data, "{\"a\":1}");
        assert_eq!(parser.last_event_id(), Some("7"));
    }

    #[test]
    fn joins_multiline_data_and_ignores_comments() {
        let mut parser = SseParser::new();
        let frames = parser.feed_str(": keep-alive\nevent: job\ndata: line1\ndata: line2\n\n");
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].data, "line1\nline2");
    }

    #[test]
    fn handles_crlf_and_split_chunks() {
        let mut parser = SseParser::new();
        assert!(parser.feed_str("event: jo").is_empty());
        let frames = parser.feed_str("b\r\nid: 1\r\ndata: x\r\n");
        assert!(frames.is_empty());
        let frames = parser.feed_str("\r\n");
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].event, "job");
        assert_eq!(frames[0].data, "x");
    }

    #[test]
    fn parses_utf8_split_across_chunks() {
        let mut parser = SseParser::new();
        let text = "data: héllo\n\n";
        let bytes = text.as_bytes();
        let split = text.find('é').unwrap() + 1; // mid-codepoint
        assert!(parser.feed_bytes(&bytes[..split]).is_empty());
        let frames = parser.feed_bytes(&bytes[split..]);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].data, "héllo");
    }

    #[test]
    fn retry_field_is_reported() {
        let mut parser = SseParser::new();
        let frames = parser.feed_str("retry: 5000\ndata: x\n\n");
        assert_eq!(frames[0].retry, Some(5000));
    }

    #[test]
    fn backoff_grows_and_is_capped() {
        let mut backoff = Backoff::default();
        assert_eq!(backoff.next(0.0), Duration::from_secs(1));
        assert_eq!(backoff.next(0.0), Duration::from_secs(2));
        assert_eq!(backoff.next(0.0), Duration::from_secs(4));
        for _ in 0..10 {
            backoff.next(0.0);
        }
        assert_eq!(
            backoff.next(0.0),
            Duration::from_secs(32).min(Duration::from_secs(30))
        );
        backoff.reset();
        assert_eq!(backoff.next(0.0), Duration::from_secs(1));
    }

    #[test]
    fn job_event_reads_playlist_from_data() {
        let frame = SseFrame {
            event: "job".into(),
            id: Some("3".into()),
            data: r#"{"id":3,"job_id":"018f0000-0000-7000-8000-000000000001",
                "user_id":"018f0000-0000-7000-8000-000000000002","kind":"fetch_audio",
                "state":"running","phase":"downloading","message":"x",
                "data":{"playlist_id":"018f0000-0000-7000-8000-000000000003"}}"#
                .into(),
            retry: None,
        };
        let event = frame.job_event().unwrap();
        assert_eq!(
            event.playlist().unwrap().to_string(),
            "018f0000-0000-7000-8000-000000000003"
        );
        assert!(!event.is_terminal());
    }
}
