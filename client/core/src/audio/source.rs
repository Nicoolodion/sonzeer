//! Symphonia `MediaSource` over the server's range endpoints.
//!
//! Symphonia's `Read + Seek` is synchronous, while HTTP is async. A dedicated
//! fetcher thread runs a small async runtime and fills a bounded chunk window;
//! `read` blocks on a condvar until the bytes it needs exist. The decoder
//! thread is the only thread blocked, never an async worker or the audio
//! callback.
//!
//! Two properties matter for smooth playback:
//!  * chunk requests are issued concurrently so a high-latency link does not
//!    turn read-ahead into a request-per-RTT crawl;
//!  * dropping the source (track change) never waits for in-flight network
//!    I/O, and an external epoch can abort a load that is still probing.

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
/// Read this many chunks past the decoder position while it is reading
/// sequentially. With 64 KiB chunks this is a 4 MiB read-ahead.
const SEQUENTIAL_AHEAD: u64 = 64;
/// Number of range requests in flight at once. Two or three pipelines cover
/// request latency without flooding a slow uplink.
const FETCH_CONCURRENCY: usize = 3;
/// Coalesce adjacent missing chunks into ranges of at most 256 KiB. Chunks stay
/// small so seeks/probes stay cheap, while sequential playback pays one RTT
/// per 256 KiB instead of one per 64 KiB. Keeping ranges short also means a
/// pending read-ahead fetch delays an urgent read by at most a fraction of a
/// second.
const MAX_REQUEST_CHUNKS: u64 = 4;
/// How long a single `read` may wait for bytes before failing. The engine then
/// reports the stream error instead of blocking commands for a minute.
const READ_TIMEOUT: Duration = Duration::from_secs(6);
const IDLE_WAIT: Duration = Duration::from_millis(5);
/// Hard ceiling for one batch of range requests. reqwest's per-request timeout
/// normally handles this, but a cancelled/half-open connection can occasionally
/// leave a request future pending; the group timeout guarantees the fetcher
/// re-plans and retries instead of stalling a load forever.
const FETCH_GROUP_TIMEOUT: Duration = Duration::from_secs(8);

struct SourceState {
    window: ChunkWindow,
    fatal: Option<String>,
    stopped: bool,
}

/// Observable outcome of a range source. The engine uses this to distinguish
/// a permanent 403/404 from a transient socket stall that is worth retrying.
#[derive(Debug, Default)]
pub struct SourceStatus {
    pub fatal: AtomicBool,
    pub cancelled: AtomicBool,
    pub timed_out: AtomicBool,
}

impl SourceStatus {
    pub fn is_fatal(&self) -> bool {
        self.fatal.load(Ordering::Relaxed)
    }
}

struct Shared {
    state: Mutex<SourceState>,
    cv: Condvar,
    /// Wakes the fetcher immediately when the reader asks for a new range.
    work: tokio::sync::Notify,
    /// Wakes an in-flight request when the source is dropped.
    stop_notify: tokio::sync::Notify,
    wanted: AtomicU64,
    wanted_len: AtomicU64,
    prefetch_ahead: AtomicU64,
    seek_epoch: AtomicU64,
    stop: AtomicBool,
    total_hint: AtomicU64,
    /// Optional load generation. A newer generation means this source belongs
    /// to a superseded track and must abort promptly.
    cancel_epoch: Option<Arc<AtomicU64>>,
    generation: u64,
}

impl Shared {
    fn cancelled(&self) -> bool {
        self.cancel_epoch
            .as_ref()
            .is_some_and(|epoch| epoch.load(Ordering::SeqCst) != self.generation)
    }
}

pub struct HttpRangeSource {
    shared: Arc<Shared>,
    status: Arc<SourceStatus>,
    position: u64,
    next_position: u64,
    /// Kept only for `shutdown()`; dropping the source detaches the thread so
    /// a track change never blocks on a network request.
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
        Self::build(
            client,
            auth,
            url,
            chunk_size,
            window_chunks,
            preloaded,
            None,
            0,
        )
    }

    /// Construct a source bound to a load generation. When `cancel_epoch`
    /// advances past `generation` every blocking read and fetch aborts.
    pub fn new_cancellable(
        client: reqwest::Client,
        auth: Arc<AuthManager>,
        url: String,
        chunk_size: u64,
        window_chunks: usize,
        preloaded: Option<Preloaded>,
        cancel_epoch: Arc<AtomicU64>,
        generation: u64,
    ) -> Self {
        Self::build(
            client,
            auth,
            url,
            chunk_size,
            window_chunks,
            preloaded,
            Some(cancel_epoch),
            generation,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        client: reqwest::Client,
        auth: Arc<AuthManager>,
        url: String,
        chunk_size: u64,
        window_chunks: usize,
        preloaded: Option<Preloaded>,
        cancel_epoch: Option<Arc<AtomicU64>>,
        generation: u64,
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
        let status = Arc::new(SourceStatus::default());
        let shared = Arc::new(Shared {
            state: Mutex::new(SourceState {
                window,
                fatal: None,
                stopped: false,
            }),
            cv: Condvar::new(),
            work: tokio::sync::Notify::new(),
            stop_notify: tokio::sync::Notify::new(),
            wanted: AtomicU64::new(0),
            wanted_len: AtomicU64::new(READ_CHUNK as u64),
            prefetch_ahead: AtomicU64::new(SEQUENTIAL_AHEAD),
            seek_epoch: AtomicU64::new(0),
            stop: AtomicBool::new(false),
            total_hint: AtomicU64::new(total_hint),
            cancel_epoch,
            generation,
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
            status,
            position: 0,
            next_position: 0,
            thread,
        }
    }

    pub fn status(&self) -> Arc<SourceStatus> {
        self.status.clone()
    }

    pub fn total_len(&self) -> Option<u64> {
        let hint = self.shared.total_hint.load(Ordering::Relaxed);
        if hint == u64::MAX {
            None
        } else {
            Some(hint)
        }
    }

    fn abort(&self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        {
            let mut state = self.shared.state.lock().unwrap();
            state.stopped = true;
            self.shared.cv.notify_all();
        }
        self.shared.work.notify_waiters();
        self.shared.stop_notify.notify_waiters();
    }

    /// Stop the fetcher and wait for it. Used by tests; `Drop` never joins.
    pub fn shutdown(&mut self) {
        self.abort();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }

    /// Fetch the first byte just to learn the total size when a seek from the
    /// end needs it (Symphonia does this for some formats).
    fn ensure_total(&self, timeout: Duration) -> io::Result<Option<u64>> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(total) = self.total_len() {
                return Ok(Some(total));
            }
            if self.shared.stop.load(Ordering::Relaxed) {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "range source stopped",
                ));
            }
            if self.shared.cancelled() {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "range source cancelled",
                ));
            }
            if Instant::now() > deadline {
                return Ok(None);
            }
            self.shared.wanted.store(0, Ordering::Relaxed);
            self.shared.wanted_len.store(1, Ordering::Relaxed);
            self.shared.prefetch_ahead.store(0, Ordering::Relaxed);
            self.shared.work.notify_one();
            let state = self.shared.state.lock().unwrap();
            let (state, _) = self
                .shared
                .cv
                .wait_timeout(state, Duration::from_millis(50))
                .unwrap();
            drop(state);
        }
    }
}

impl Drop for HttpRangeSource {
    fn drop(&mut self) {
        // Detach: dropping a JoinHandle does not wait, and the fetcher exits on
        // its own once the stop flag/notify is observed. This is what keeps a
        // quick skip from stalling behind an in-flight HTTP request.
        self.status.cancelled.store(true, Ordering::Relaxed);
        self.abort();
        self.thread.take();
    }
}

impl Read for HttpRangeSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let deadline = Instant::now() + READ_TIMEOUT;
        let sequential = self.position == self.next_position;
        let ahead = if sequential { SEQUENTIAL_AHEAD } else { 0 };
        if !sequential {
            self.shared.seek_epoch.fetch_add(1, Ordering::Relaxed);
        }
        loop {
            if self.shared.stop.load(Ordering::Relaxed) {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "range source stopped",
                ));
            }
            if self.shared.cancelled() {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "range source cancelled",
                ));
            }
            {
                let mut state = self.shared.state.lock().unwrap();
                if let Some(fatal) = state.fatal.clone() {
                    self.status.fatal.store(true, Ordering::Relaxed);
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
                    self.shared.work.notify_one();
                    return Ok(taken);
                }
                self.shared.wanted.store(self.position, Ordering::Relaxed);
                self.shared.wanted_len.store(want as u64, Ordering::Relaxed);
                self.shared.prefetch_ahead.store(ahead, Ordering::Relaxed);
                self.shared.work.notify_one();
                let (state, _) = self
                    .shared
                    .cv
                    .wait_timeout(state, Duration::from_millis(25))
                    .unwrap();
                drop(state);
            }
            if Instant::now() > deadline {
                self.status.timed_out.store(true, Ordering::Relaxed);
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
        let total = match (pos, self.total_len()) {
            (SeekFrom::End(_), None) => {
                // Without the real length `u64::MAX + n` would overflow into a
                // bogus multi-exabyte position and every read would look like
                // EOF. Probe the stream first.
                self.ensure_total(Duration::from_secs(5))?
            }
            (_, total) => total,
        };
        let target = match pos {
            SeekFrom::Start(n) => n as i128,
            SeekFrom::End(n) => total
                .map(|total| total as i128 + n as i128)
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "unknown stream length")
                })?,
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
        self.shared.work.notify_one();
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

async fn wait_for_work(shared: &Shared) {
    tokio::select! {
        _ = shared.work.notified() => {}
        _ = tokio::time::sleep(IDLE_WAIT) => {}
    }
}

/// Completes as soon as the source is stopped or its load is superseded.
async fn cancellation_signal(shared: &Shared) {
    loop {
        if shared.stop.load(Ordering::Relaxed) || shared.cancelled() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Completes when the decoder seeks, so in-flight prefetches for the old
/// position can be dropped instead of delaying the seek.
async fn seek_changed(shared: &Shared, epoch: u64) {
    while shared.seek_epoch.load(Ordering::Relaxed) == epoch {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn fetch_loop(
    shared: Arc<Shared>,
    client: reqwest::Client,
    auth: Arc<AuthManager>,
    url: String,
) {
    'outer: while !shared.stop.load(Ordering::SeqCst) && !shared.cancelled() {
        let wanted = shared.wanted.load(Ordering::Relaxed);
        let wanted_len = shared.wanted_len.load(Ordering::Relaxed);
        if wanted_len == 0 {
            wait_for_work(&shared).await;
            continue;
        }
        let ahead = shared.prefetch_ahead.load(Ordering::Relaxed);
        let epoch = shared.seek_epoch.load(Ordering::Relaxed);
        let (required, ahead_plan) = {
            let state = shared.state.lock().unwrap();
            if state.stopped {
                return;
            }
            let last_required = state
                .window
                .chunk_index(wanted.saturating_add(wanted_len.max(1) - 1));
            let plan = state.window.prefetch(wanted, wanted_len, ahead);
            let mut required = Vec::new();
            let mut ahead_plan = Vec::new();
            for index in plan {
                if index <= last_required {
                    required.push(index);
                } else {
                    ahead_plan.push(index);
                }
            }
            (required, ahead_plan)
        };
        if required.is_empty() && ahead_plan.is_empty() {
            wait_for_work(&shared).await;
            continue;
        }

        // Fetch the bytes the decoder is waiting for first, as a small range,
        // so a probe/seek never waits for read-ahead. Then stream the larger
        // coalesced ranges in the background.
        for (plan, max_chunks) in [(required, 4u64), (ahead_plan, MAX_REQUEST_CHUNKS)] {
            if plan.is_empty() {
                continue;
            }
            let ranges = {
                let state = shared.state.lock().unwrap();
                coalesce_ranges(&state.window, &plan, max_chunks)
            };
            fetch_ranges(&shared, &client, &auth, &url, ranges, epoch).await;
            if shared.stop.load(Ordering::SeqCst) || shared.cancelled() {
                return;
            }
            if shared.seek_epoch.load(Ordering::Relaxed) != epoch {
                continue 'outer;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn fetch_ranges(
    shared: &Arc<Shared>,
    client: &reqwest::Client,
    auth: &Arc<AuthManager>,
    url: &str,
    ranges: Vec<(u64, u64, u64)>,
    epoch: u64,
) {
    use futures_util::future::join_all;
    for group in ranges.chunks(FETCH_CONCURRENCY) {
        if shared.stop.load(Ordering::SeqCst) || shared.cancelled() {
            return;
        }
        if shared.seek_epoch.load(Ordering::Relaxed) != epoch {
            return;
        }
        let mut requests = Vec::with_capacity(group.len());
        for &(first_index, start, end) in group {
            requests.push((
                first_index,
                end - start + 1,
                fetch_range(client, auth, url, start, end),
            ));
        }
        let results = tokio::select! {
            results = tokio::time::timeout(
                FETCH_GROUP_TIMEOUT,
                join_all(requests.into_iter().map(|(index, _, future)| async move {
                    (index, future.await)
                })),
            ) => match results {
                Ok(results) => results,
                Err(_) => {
                    tracing::debug!(generation = shared.generation, "range batch timed out");
                    return;
                }
            },
            _ = shared.stop_notify.notified() => return,
            _ = cancellation_signal(shared) => return,
            _ = seek_changed(shared, epoch) => return,
        };
        for (mut index, result) in results {
            if shared.stop.load(Ordering::SeqCst) || shared.cancelled() {
                return;
            }
            if shared.seek_epoch.load(Ordering::Relaxed) != epoch {
                return;
            }
            match result {
                Ok(Fetched { bytes, total }) => {
                    let mut state = shared.state.lock().unwrap();
                    if let Some(total) = total {
                        state.window.set_total_len(Some(total));
                        shared.total_hint.store(total, Ordering::Relaxed);
                    }
                    // Split the coalesced range back into chunks. Complete
                    // chunks are stored; a truncated tail is discarded so it
                    // is retried instead of leaving a reader blocked.
                    let mut offset = 0usize;
                    loop {
                        let Some(expected) = state
                            .window
                            .chunk_range(index)
                            .map(|(start, end)| (end - start + 1) as usize)
                        else {
                            break;
                        };
                        if expected == 0 || offset + expected > bytes.len() {
                            break;
                        }
                        let chunk = bytes[offset..offset + expected].to_vec();
                        state.window.insert(index, chunk);
                        offset += expected;
                        index += 1;
                    }
                    drop(state);
                    shared.cv.notify_all();
                    if offset < bytes.len() {
                        tracing::debug!(
                            received = bytes.len(),
                            used = offset,
                            "discarding truncated range tail"
                        );
                    }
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
                        tokio::select! {
                            _ = shared.stop_notify.notified() => return,
                            _ = cancellation_signal(shared) => return,
                            _ = tokio::time::sleep(Duration::from_secs(wait)) => {}
                        }
                    } else {
                        tracing::debug!(%error, "range fetch retrying");
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                }
            }
        }
    }
}

/// Turn a chunk plan into coalesced byte ranges of at most `max_chunks`.
fn coalesce_ranges(
    window: &ChunkWindow,
    plan: &[u64],
    max_chunks: u64,
) -> Vec<(u64, u64, u64)> {
    let mut ranges = Vec::new();
    let mut cursor = 0;
    while cursor < plan.len() {
        let first = plan[cursor];
        let mut last = first;
        let mut next = cursor + 1;
        while next < plan.len()
            && plan[next] == last + 1
            && (last - first + 1) < max_chunks
        {
            last = plan[next];
            next += 1;
        }
        if let (Some((start, _)), Some((_, end))) =
            (window.chunk_range(first), window.chunk_range(last))
        {
            ranges.push((first, start, end));
        }
        cursor = next;
    }
    ranges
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
        // Audio ranges must never be transparently content-decoded; a gzip
        // body would make byte offsets meaningless.
        .header(reqwest::header::ACCEPT_ENCODING, "identity")
        // A 256 KiB range normally completes in well under a second. Time out
        // promptly and let the fetch loop retry rather than freezing playback
        // on a dead pooled connection.
        .timeout(Duration::from_secs(6))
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

    let content_range = response
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| ContentRange::parse(v).ok());
    let total = content_range
        .as_ref()
        .and_then(|range| range.total)
        .or_else(|| {
            response
                .content_length()
                .filter(|_| status == reqwest::StatusCode::OK)
        });
    let mut bytes = response
        .bytes()
        .await
        .map_err(|e| ApiError::network(format!("range body failed: {e}")))?
        .to_vec();

    if status == reqwest::StatusCode::OK {
        // The server ignored `Range` and sent the whole object. Slice the
        // requested window instead of feeding wrong offsets to the decoder.
        let full_len = bytes.len() as u64;
        let first = start.min(full_len) as usize;
        let last = end.min(full_len.saturating_sub(1)) as usize;
        bytes = if first <= last {
            bytes[first..=last].to_vec()
        } else {
            Vec::new()
        };
        return Ok(Fetched {
            bytes,
            total: Some(full_len),
        });
    }

    // Some proxies return more than requested; keep only the promised range.
    let expected = (end - start + 1) as usize;
    if bytes.len() > expected {
        bytes.truncate(expected);
    }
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

    async fn source_for(url: String, chunk: u64, window: usize) -> HttpRangeSource {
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
        HttpRangeSource::new(reqwest::Client::new(), auth, url, chunk, window, None)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reads_and_seeks_over_http_ranges() {
        let body: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let url = spawn_range_server(body.clone()).await;
        let mut source = source_for(url, 4096, 8).await;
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

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn external_cancel_interrupts_a_blocked_read() {
        // A server that accepts the request but never answers the body.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut buf = [0u8; 1024];
                let _ = socket.read(&mut buf).await;
                tokio::time::sleep(Duration::from_secs(30)).await;
                drop(socket);
            }
        });
        let url = format!("http://{addr}/audio");
        let store = Arc::new(MemorySecretStore::new());
        let auth = Arc::new(AuthManager::new(
            Arc::new(StaticRefresher),
            store,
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
        let epoch = Arc::new(AtomicU64::new(3));
        let mut source = HttpRangeSource::new_cancellable(
            reqwest::Client::new(),
            auth,
            url,
            4096,
            8,
            None,
            epoch.clone(),
            3,
        );
        let reader = std::thread::spawn(move || {
            let mut buf = [0u8; 100];
            source.read(&mut buf).map_err(|error| error.kind())
        });
        // Give the read time to enter its wait loop, then supersede the load.
        std::thread::sleep(Duration::from_millis(150));
        epoch.fetch_add(1, Ordering::SeqCst);
        let result = reader.join().unwrap();
        assert_eq!(result, Err(io::ErrorKind::ConnectionAborted));
    }
}
