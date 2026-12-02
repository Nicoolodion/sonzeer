//! Symphonia `MediaSource` over the server's range endpoints.
//!
//! Symphonia's `Read + Seek` is synchronous, while HTTP is async. A dedicated
//! fetcher thread runs a small async runtime and fills a bounded chunk window;
//! `read` blocks on a condvar until the bytes it needs exist. The decoder
//! thread is the only thread blocked, never an async worker or the audio
//! callback.

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use symphonia::core::io::MediaSource;

use crate::audio::preload::Preloaded;
use crate::auth::AuthManager;
use crate::error::ApiError;
use crate::range::{ChunkWindow, ContentRange};

const READ_CHUNK: usize = 64 * 1024;
const SEQUENTIAL_AHEAD: u64 = 64;

struct SourceState {
    window: ChunkWindow,
    fatal: Option<String>,
    stopped: bool,
}

struct Shared {
    state: Mutex<SourceState>,
    cv: Condvar,
    wanted: AtomicU64,
    wanted_len: AtomicU64,
    prefetch_ahead: AtomicU64,
    seek_epoch: AtomicU64,
    stop: AtomicBool,
    total_hint: AtomicU64,
}

pub struct HttpRangeSource {
    shared: Arc<Shared>,
    position: u64,
    next_position: u64,
    /// Kept so the thread is joined when the source is dropped; the thread
    /// exits on `stop`.
    thread: Option<std::thread::JoinHandle<()>>,
}

impl HttpRangeSource {
    pub fn new(
        client: reqwest::Client,
        auth: Arc<AuthManager>,
        url: String,
        chunk_size: u64,
        window_chunks: usize,
        preloaded: Option<Preloaded>,
    ) -> Self {
        let chunk_size = chunk_size.max(1);
        let mut window = ChunkWindow::new(chunk_size, window_chunks);
        let mut total_hint = u64::MAX;
        if let Some(prefix) = preloaded {
            if let Some(total) = prefix.total {
                window.set_total_len(Some(total));
                total_hint = total;
            }
            let len = prefix.bytes.len() as u64;
            let complete = prefix.total.is_some_and(|total| len >= total);
            let full_chunks = if complete {
                len.div_ceil(chunk_size)
            } else {
                len / chunk_size
            };
            for index in 0..full_chunks {
                let start = (index * chunk_size) as usize;
                let end = ((index + 1) * chunk_size).min(len) as usize;
                if start < end {
                    window.insert(index, prefix.bytes[start..end].to_vec());
                }
            }
        }
        let shared = Arc::new(Shared {
            state: Mutex::new(SourceState {
                window,
                fatal: None,
                stopped: false,
            }),
            cv: Condvar::new(),
            wanted: AtomicU64::new(0),
            wanted_len: AtomicU64::new(READ_CHUNK as u64),
            prefetch_ahead: AtomicU64::new(SEQUENTIAL_AHEAD),
            seek_epoch: AtomicU64::new(0),
            stop: AtomicBool::new(false),
            total_hint: AtomicU64::new(total_hint),
        });
        let thread = {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("sonzeer-range-fetch".to_string())
                .spawn(move || {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build();
                    let Ok(runtime) = runtime else {
                        if let Ok(mut state) = shared.state.lock() {
                            state.fatal = Some("cannot start fetcher runtime".to_string());
                        }
                        shared.cv.notify_all();
                        return;
                    };
                    runtime.block_on(fetch_loop(shared, client, auth, url));
                })
                .ok()
        };
        Self {
            shared,
            position: 0,
            next_position: 0,
            thread,
        }
    }

    pub fn total_len(&self) -> Option<u64> {
        let hint = self.shared.total_hint.load(Ordering::Relaxed);
        if hint == u64::MAX {
            None
        } else {
            Some(hint)
        }
    }

    pub fn shutdown(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        {
            let mut state = self.shared.state.lock().unwrap();
            state.stopped = true;
            self.shared.cv.notify_all();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for HttpRangeSource {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.cv.notify_all();
        if let Some(handle) = self.thread.take() {
            // Do not block playback teardown for long; the thread observes the
            // flag within one sleep interval.
            let _ = handle.join();
        }
    }
}

impl Read for HttpRangeSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let deadline = Instant::now() + Duration::from_secs(60);
        let sequential = self.position == self.next_position;
        let ahead = if sequential { SEQUENTIAL_AHEAD } else { 0 };
        if !sequential {
            self.shared.seek_epoch.fetch_add(1, Ordering::Relaxed);
        }
        loop {
            {
                let mut state = self.shared.state.lock().unwrap();
                if let Some(fatal) = state.fatal.clone() {
                    return Err(io::Error::other(fatal));
                }
                let total = state.window.total_len();
                if let Some(total) = total {
                    if self.position >= total {
                        return Ok(0);
                    }
                }
                let want = total
                    .map(|total| (total - self.position).min(buf.len() as u64) as usize)
                    .unwrap_or(buf.len());
                if let Some(bytes) = state.window.read(self.position, want) {
                    let taken = bytes.len();
                    buf[..taken].copy_from_slice(&bytes);
                    self.position += taken as u64;
                    self.next_position = self.position;
                    // Keep the fetcher ahead of the decoder, not only after a
                    // miss; otherwise a full preloaded window would idle.
                    self.shared.wanted.store(self.position, Ordering::Relaxed);
                    self.shared.wanted_len.store(
                        if ahead > 0 { READ_CHUNK as u64 } else { 0 },
                        Ordering::Relaxed,
                    );
                    self.shared.prefetch_ahead.store(ahead, Ordering::Relaxed);
                    return Ok(taken);
                }
                self.shared.wanted.store(self.position, Ordering::Relaxed);
                self.shared.wanted_len.store(want as u64, Ordering::Relaxed);
                self.shared.prefetch_ahead.store(ahead, Ordering::Relaxed);
                let (state, _) = self
                    .shared
                    .cv
                    .wait_timeout(state, Duration::from_millis(50))
                    .unwrap();
                drop(state);
            }
            if self.shared.stop.load(Ordering::Relaxed) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "range source stopped",
                ));
            }
            if Instant::now() > deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "timed out waiting for audio data",
                ));
            }
        }
    }
}

impl Seek for HttpRangeSource {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let total = self.total_len().unwrap_or(u64::MAX);
        let target = match pos {
            SeekFrom::Start(n) => n as i128,
            SeekFrom::End(n) => total as i128 + n as i128,
            SeekFrom::Current(n) => self.position as i128 + n as i128,
        };
        if target < 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "negative seek"));
        }
        self.position = target as u64;
        self.next_position = u64::MAX;
        self.shared.wanted.store(self.position, Ordering::Relaxed);
        self.shared.wanted_len.store(0, Ordering::Relaxed);
        self.shared.prefetch_ahead.store(0, Ordering::Relaxed);
        self.shared.seek_epoch.fetch_add(1, Ordering::Relaxed);
        Ok(self.position)
    }
}

impl MediaSource for HttpRangeSource {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        self.total_len()
    }
}

async fn fetch_loop(
    shared: Arc<Shared>,
    client: reqwest::Client,
    auth: Arc<AuthManager>,
    url: String,
) {
    while !shared.stop.load(Ordering::SeqCst) {
        let wanted = shared.wanted.load(Ordering::Relaxed);
        let wanted_len = shared.wanted_len.load(Ordering::Relaxed);
        if wanted_len == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            continue;
        }
        let ahead = shared.prefetch_ahead.load(Ordering::Relaxed);
        let epoch = shared.seek_epoch.load(Ordering::Relaxed);
        let plan = {
            let state = shared.state.lock().unwrap();
            if state.stopped {
                return;
            }
            state.window.prefetch(wanted, wanted_len, ahead)
        };
        if plan.is_empty() {
            tokio::time::sleep(Duration::from_millis(25)).await;
            continue;
        }
        for index in plan {
            if shared.stop.load(Ordering::SeqCst) {
                return;
            }
            if shared.seek_epoch.load(Ordering::Relaxed) != epoch {
                break;
            }
            if shared.wanted_len.load(Ordering::Relaxed) == 0
                && shared.wanted.load(Ordering::Relaxed) != wanted
            {
                break;
            }
            let (start, end) = {
                let state = shared.state.lock().unwrap();
                match state.window.chunk_range(index) {
                    Some(range) => range,
                    None => continue,
                }
            };
            match fetch_range(&client, &auth, &url, start, end).await {
                Ok(Fetched { bytes, total }) => {
                    let mut state = shared.state.lock().unwrap();
                    if let Some(total) = total {
                        state.window.set_total_len(Some(total));
                        shared.total_hint.store(total, Ordering::Relaxed);
                    }
                    if !bytes.is_empty() {
                        state.window.insert(index, bytes);
                    }
                    drop(state);
                    shared.cv.notify_all();
                }
                Err(error) => {
                    let fatal = matches!(error.status, 403 | 404 | 410)
                        || (error.is_unauthorized() && !error.code.is_empty());
                    if fatal {
                        let mut state = shared.state.lock().unwrap();
                        state.fatal = Some(error.to_string());
                        drop(state);
                        shared.cv.notify_all();
                        return;
                    }
                    if error.is_rate_limited() {
                        let wait = error.retry_after_secs.unwrap_or(5).min(60);
                        tokio::time::sleep(Duration::from_secs(wait)).await;
                    } else {
                        tracing::debug!(%error, "range fetch retrying");
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                }
            }
        }
    }
}

struct Fetched {
    bytes: Vec<u8>,
    total: Option<u64>,
}

/// Fetch at most `max` bytes from the start of a stream. Used for preloading
/// the next queue item; any error is reported as `None`.
pub(crate) async fn fetch_prefix(
    client: &reqwest::Client,
    auth: &AuthManager,
    url: &str,
    max: u64,
) -> Option<(Vec<u8>, Option<u64>)> {
    if max == 0 {
        return None;
    }
    match fetch_range(client, auth, url, 0, max - 1).await {
        Ok(Fetched { bytes, total }) if !bytes.is_empty() => Some((bytes, total)),
        Ok(_) => None,
        Err(error) => {
            tracing::debug!(%error, "stream preload failed");
            None
        }
    }
}

async fn fetch_range(
    client: &reqwest::Client,
    auth: &AuthManager,
    url: &str,
    start: u64,
    end: u64,
) -> Result<Fetched, ApiError> {
    let access = auth.access_token().await?;
    match fetch_range_once(client, &access, url, start, end).await {
        Err(error) if error.is_unauthorized() => {
            let refreshed = auth.refresh_after_unauthorized(&access).await?;
            fetch_range_once(client, &refreshed, url, start, end).await
        }
        other => other,
    }
}

async fn fetch_range_once(
    client: &reqwest::Client,
    access: &str,
    url: &str,
    start: u64,
    end: u64,
) -> Result<Fetched, ApiError> {
    let response = client
        .get(url)
        .bearer_auth(access)
        .header(reqwest::header::RANGE, format!("bytes={start}-{end}"))
        // A 64 KiB range normally completes in well under a second. Time out
        // promptly and let the fetch loop retry rather than freezing playback
        // on a dead pooled connection.
        .timeout(Duration::from_secs(12))
        .send()
        .await
        .map_err(|e| ApiError::network(format!("range request failed: {e}")))?;

    let status = response.status();
    if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
        let total = response
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| {
                v.rsplit_once('/')
                    .and_then(|(_, total)| total.trim().parse::<u64>().ok())
            });
        return Ok(Fetched {
            bytes: Vec::new(),
            total,
        });
    }
    if !status.is_success() {
        let retry = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok());
        let body = response.bytes().await.unwrap_or_default();
        return Err(ApiError::from_response(status.as_u16(), &body, retry));
    }

    let total = response
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| ContentRange::parse(v).ok())
        .and_then(|range| range.total)
        .or_else(|| {
            response
                .content_length()
                .filter(|_| status == reqwest::StatusCode::OK)
        });
    let bytes = response
        .bytes()
        .await
        .map_err(|e| ApiError::network(format!("range body failed: {e}")))?
        .to_vec();
    Ok(Fetched { bytes, total })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{AuthUser, TokenRefresher, TokenResponse};
    use crate::profiles::MemorySecretStore;
    use async_trait::async_trait;
    use std::io::{Read, Seek};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    struct StaticRefresher;

    #[async_trait]
    impl TokenRefresher for StaticRefresher {
        async fn refresh(&self, _: &str) -> Result<TokenResponse, ApiError> {
            Ok(TokenResponse {
                access_token: "test-token".into(),
                refresh_token: "test-refresh".into(),
                token_type: "Bearer".into(),
                expires_in: 3600,
                user: Some(AuthUser {
                    id: "u".into(),
                    username: "u".into(),
                    display_name: "u".into(),
                    email: None,
                    role: "user".into(),
                    is_active: true,
                    created_at: None,
                }),
            })
        }
    }

    async fn spawn_range_server(body: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let body = body.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let request = String::from_utf8_lossy(&buf[..n]).to_string();
                    let mut start = 0usize;
                    let mut end = body.len().saturating_sub(1);
                    for line in request.lines() {
                        if let Some(value) = line.to_ascii_lowercase().strip_prefix("range: bytes=")
                        {
                            let value = value.trim();
                            if let Some((a, b)) = value.split_once('-') {
                                start = a.parse().unwrap_or(0);
                                end = b
                                    .parse()
                                    .unwrap_or(body.len().saturating_sub(1))
                                    .min(body.len().saturating_sub(1));
                            }
                        }
                    }
                    if start >= body.len() {
                        let response = format!(
                            "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = socket.write_all(response.as_bytes()).await;
                        return;
                    }
                    let slice = &body[start..=end];
                    let header = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        start,
                        end,
                        body.len(),
                        slice.len()
                    );
                    let _ = socket.write_all(header.as_bytes()).await;
                    let _ = socket.write_all(slice).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        format!("http://{addr}/audio")
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reads_and_seeks_over_http_ranges() {
        let body: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let url = spawn_range_server(body.clone()).await;
        let store = Arc::new(MemorySecretStore::new());
        let auth = Arc::new(AuthManager::new(
            Arc::new(StaticRefresher),
            store.clone(),
            "p1",
        ));
        auth.set_session(TokenResponse {
            access_token: "test-token".into(),
            refresh_token: "r".into(),
            token_type: "Bearer".into(),
            expires_in: 3600,
            user: None,
        })
        .await
        .unwrap();

        let client = reqwest::Client::new();
        let mut source = HttpRangeSource::new(client, auth, url, 4096, 8, None);
        let mut buf = vec![0u8; 1000];
        let n = source.read(&mut buf).unwrap();
        assert_eq!(n, 1000);
        assert_eq!(&buf[..1000], &body[..1000]);

        source.seek(SeekFrom::Start(150_000)).unwrap();
        let mut tail = vec![0u8; 2000];
        let n = source.read(&mut tail).unwrap();
        assert_eq!(n, 2000);
        assert_eq!(&tail[..2000], &body[150_000..152_000]);

        source.seek(SeekFrom::End(-100)).unwrap();
        let mut end = vec![0u8; 500];
        let n = source.read(&mut end).unwrap();
        assert_eq!(n, 100);
        assert_eq!(&end[..100], &body[body.len() - 100..]);
        assert_eq!(source.byte_len(), Some(body.len() as u64));
        source.shutdown();
    }
}
