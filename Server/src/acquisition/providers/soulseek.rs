//! slskd client. Every operational trap from the PoC is encoded here:
//! composite terminal states, millisecond timeouts, live `responseCount`,
//! `/responses` only after completion, exact sizes and deduped re-enqueues.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use anyhow::Result;
use reqwest::Client;
use serde_json::{json, Value};
use tokio::sync::Semaphore;

use crate::acquisition::scoring::{Candidate, SearchFile, SearchResponse};

const TERMINAL_PREFIX: &str = "Completed";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchProgress {
    pub state: String,
    pub peers: u64,
    pub files: u64,
}

#[derive(Debug, Clone, Default)]
pub struct DownloadProgress {
    pub state: String,
    pub percent: f64,
    pub bytes: i64,
    pub speed: i64,
}

#[derive(Debug, Clone)]
pub struct DownloadResult {
    pub ok: bool,
    pub state: String,
    pub bytes: i64,
    pub path: Option<String>,
}

pub fn clean_state(raw: &str) -> String {
    let s = raw.trim().to_lowercase();
    if s.is_empty() {
        return String::new();
    }
    if let Some(rest) = s.strip_prefix("completed") {
        let rest = rest.trim_start_matches([',', ' ']).trim();
        let nested = clean_state(rest);
        return if nested.is_empty() {
            "completed".to_string()
        } else {
            nested
        };
    }
    for part in ["cancelled", "timedout", "errored", "failed"] {
        if s.contains(part) {
            return part.to_string();
        }
    }
    s.replace(", ", "_")
}

pub fn is_terminal(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.starts_with(TERMINAL_PREFIX)
        || matches!(
            clean_state(raw).as_str(),
            "cancelled" | "errored" | "failed"
        )
}

#[derive(Clone)]
pub struct SoulseekClient {
    base: String,
    auth: Option<(String, String)>,
    timeout_ms: u64,
    max_peers: usize,
    http: Client,
    search_lock: Arc<Semaphore>,
}

impl SoulseekClient {
    pub fn new(
        base: impl Into<String>,
        user: impl Into<String>,
        password: impl Into<String>,
        timeout_ms: u64,
        max_peers: usize,
        search_concurrency: usize,
    ) -> Result<Self> {
        let user = user.into();
        let password = password.into();
        let base = base.into().trim_end_matches('/').to_string();
        let http = Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(5))
            .build()?;
        Ok(Self {
            base,
            auth: if user.is_empty() {
                None
            } else {
                Some((user, password))
            },
            timeout_ms,
            max_peers,
            http,
            search_lock: Arc::new(Semaphore::new(search_concurrency.max(1))),
        })
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        let mut req = self.http.request(method, format!("{}{path}", self.base));
        if let Some((user, password)) = &self.auth {
            req = req.basic_auth(user, Some(password));
        }
        req
    }

    pub async fn alive(&self) -> bool {
        match self.request(reqwest::Method::GET, "/server").send().await {
            Ok(r) if r.status().is_success() => r
                .json::<Value>()
                .await
                .map(|v| {
                    v.get("isLoggedIn")
                        .and_then(|b| b.as_bool())
                        .unwrap_or(false)
                })
                .unwrap_or(false),
            _ => false,
        }
    }

    pub async fn server_info(&self) -> Value {
        match self.request(reqwest::Method::GET, "/server").send().await {
            Ok(r) => r.json().await.unwrap_or(Value::Null),
            Err(_) => Value::Null,
        }
    }

    /// slskd's real downloads directory, used to reconcile with our config.
    pub async fn downloads_dir(&self) -> Option<String> {
        let r = self
            .request(reqwest::Method::GET, "/options")
            .send()
            .await
            .ok()?;
        if !r.status().is_success() {
            return None;
        }
        let v: Value = r.json().await.ok()?;
        v.get("directories")
            .and_then(|d| d.get("downloads"))
            .and_then(|d| d.as_str())
            .map(str::to_string)
    }

    pub async fn search(
        &self,
        text: &str,
        timeout_ms: Option<u64>,
        progress: Option<&(dyn Fn(SearchProgress) + Send + Sync)>,
    ) -> Vec<SearchResponse> {
        let tmo = timeout_ms.unwrap_or(self.timeout_ms);
        let _permit = self.search_lock.acquire().await;
        let body = json!({
            "searchText": text,
            "searchTimeout": tmo,          // MILLISECONDS
            "responseLimit": self.max_peers,
            "fileLimit": 20000,
            "filterResponses": false,
        });

        let mut response = None;
        for attempt in 0..3u64 {
            match self
                .request(reqwest::Method::POST, "/searches")
                .json(&body)
                .send()
                .await
            {
                Ok(r) if r.status().as_u16() == 429 => {
                    // Exactly one search at a time; back off instead of
                    // silently losing a query variant.
                    tokio::time::sleep(Duration::from_secs(2 * (attempt + 1))).await;
                    continue;
                }
                Ok(r) => {
                    response = Some(r);
                    break;
                }
                Err(e) => {
                    tracing::warn!(error = %e, "slskd search POST failed");
                    return Vec::new();
                }
            }
        }
        let Some(response) = response else {
            return Vec::new();
        };
        if !response.status().is_success() {
            tracing::warn!(status = %response.status(), "slskd search rejected");
            return Vec::new();
        }
        let value: Value = response.json().await.unwrap_or(Value::Null);
        let Some(sid) = value.get("id").cloned() else {
            return Vec::new();
        };
        let sid = sid.to_string().trim_matches('"').to_string();

        let deadline = Instant::now() + Duration::from_millis(tmo) + Duration::from_secs(45);
        let mut terminal = false;
        let mut raw_responses = Value::Array(Vec::new());
        while Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(700)).await;
            let state = match self
                .request(reqwest::Method::GET, &format!("/searches/{sid}"))
                .send()
                .await
            {
                Ok(r) => r.json::<Value>().await.unwrap_or(Value::Null),
                Err(_) => continue,
            };
            let state_text = state
                .get("state")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if let Some(cb) = progress {
                cb(SearchProgress {
                    state: clean_state(&state_text),
                    peers: state
                        .get("responseCount")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0),
                    files: state.get("fileCount").and_then(|v| v.as_u64()).unwrap_or(0),
                });
            }
            if is_terminal(&state_text) {
                terminal = true;
                break;
            }
        }
        let _ = terminal;

        if let Ok(r) = self
            .request(reqwest::Method::GET, &format!("/searches/{sid}/responses"))
            .send()
            .await
        {
            raw_responses = r
                .json::<Value>()
                .await
                .unwrap_or_else(|_| Value::Array(Vec::new()));
        }
        let _ = self
            .request(reqwest::Method::DELETE, &format!("/searches/{sid}"))
            .send()
            .await;

        let items = raw_responses.as_array().cloned().unwrap_or_default();
        items
            .into_iter()
            .map(|item| SearchResponse {
                username: item
                    .get("username")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                files: item
                    .get("files")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|f| serde_json::from_value::<SearchFile>(f).ok())
                    .collect(),
                slots_free: item
                    .get("hasFreeUploadSlot")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true),
                speed: item
                    .get("uploadSpeed")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0),
                queue: item
                    .get("queueLength")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0),
            })
            .collect()
    }

    async fn transfers(&self, username: &str) -> Vec<Value> {
        let encoded = urlencoding::encode(username);
        let Ok(r) = self
            .request(
                reqwest::Method::GET,
                &format!("/transfers/downloads/{encoded}"),
            )
            .send()
            .await
        else {
            return Vec::new();
        };
        let value: Value = r.json().await.unwrap_or(Value::Null);
        let mut files = Vec::new();
        if let Some(dirs) = value.get("directories").and_then(|v| v.as_array()) {
            for dir in dirs {
                if let Some(list) = dir.get("files").and_then(|v| v.as_array()) {
                    files.extend(list.iter().cloned());
                }
            }
        }
        if let Some(list) = value.get("files").and_then(|v| v.as_array()) {
            files.extend(list.iter().cloned());
        }
        files
    }

    async fn find_transfer(&self, username: &str, filename: &str) -> Option<Value> {
        self.transfers(username)
            .await
            .into_iter()
            .find(|f| f.get("filename").and_then(|v| v.as_str()) == Some(filename))
    }

    async fn cancel_transfer(&self, username: &str, id: &str) {
        let encoded = urlencoding::encode(username);
        let _ = self
            .request(
                reqwest::Method::DELETE,
                &format!("/transfers/downloads/{encoded}/{id}"),
            )
            .send()
            .await;
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download(
        &self,
        cand: &Candidate,
        timeout: u64,
        stall_after: u64,
        queued_after: u64,
        min_speed: u64,
        progress: Option<&(dyn Fn(DownloadProgress) + Send + Sync)>,
        cancel: Option<&tokio_util::sync::CancellationToken>,
    ) -> DownloadResult {
        let encoded = urlencoding::encode(&cand.username);
        let response = match self
            .request(
                reqwest::Method::POST,
                &format!("/transfers/downloads/{encoded}"),
            )
            .json(&json!([{ "filename": cand.filename, "size": cand.size }]))
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                return DownloadResult {
                    ok: false,
                    state: format!("request-failed: {e}"),
                    bytes: 0,
                    path: None,
                }
            }
        };
        if !response.status().is_success() {
            return DownloadResult {
                ok: false,
                state: format!("http{}", response.status().as_u16()),
                bytes: 0,
                path: None,
            };
        }
        let value: Value = response.json().await.unwrap_or(Value::Null);
        let enqueued = value
            .get("enqueued")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        if enqueued.is_empty() {
            // slskd dedupes re-enqueues: a previous Succeeded transfer is a win.
            if let Some(existing) = self.find_transfer(&cand.username, &cand.filename).await {
                let state = existing
                    .get("state")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if state.contains("Succeeded") {
                    return DownloadResult {
                        ok: true,
                        state,
                        bytes: existing
                            .get("bytesTransferred")
                            .and_then(|v| v.as_i64())
                            .unwrap_or(0),
                        path: existing
                            .get("filename")
                            .and_then(|v| v.as_str())
                            .map(str::to_string),
                    };
                }
                return DownloadResult {
                    ok: false,
                    state,
                    bytes: 0,
                    path: None,
                };
            }
            return DownloadResult {
                ok: false,
                state: "duplicate".into(),
                bytes: 0,
                path: None,
            };
        }
        let tid = enqueued
            .first()
            .and_then(|v| v.get("id"))
            .and_then(|v| {
                v.as_i64()
                    .map(|n| n.to_string())
                    .or_else(|| v.as_str().map(str::to_string))
            })
            .unwrap_or_default();

        let start = Instant::now();
        let mut last_change = start;
        let mut last_bytes = -1i64;
        let mut last_state = String::new();

        while start.elapsed() < Duration::from_secs(timeout) {
            if cancel.is_some_and(|c| c.is_cancelled()) {
                self.cancel_transfer(&cand.username, &tid).await;
                return DownloadResult {
                    ok: false,
                    state: "cancelled".into(),
                    bytes: last_bytes.max(0),
                    path: None,
                };
            }
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let Some(last) = self.transfers(&cand.username).await.into_iter().find(|f| {
                f.get("id")
                    .and_then(|v| {
                        v.as_i64()
                            .map(|n| n.to_string())
                            .or_else(|| v.as_str().map(str::to_string))
                    })
                    .as_deref()
                    == Some(tid.as_str())
            }) else {
                continue;
            };
            let raw = last
                .get("state")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            last_state = raw.clone();
            let bytes = last
                .get("bytesTransferred")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            let speed = last
                .get("averageSpeed")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            if bytes > last_bytes {
                last_bytes = bytes;
                last_change = Instant::now();
            }
            if let Some(cb) = progress {
                cb(DownloadProgress {
                    state: clean_state(&raw),
                    percent: last
                        .get("percentComplete")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0),
                    bytes,
                    speed,
                });
            }
            if raw.contains("Succeeded") {
                return DownloadResult {
                    ok: true,
                    state: raw,
                    bytes,
                    path: last
                        .get("filename")
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                };
            }
            if ["Aborted", "Error", "Cancelled", "Rejected"]
                .iter()
                .any(|x| raw.contains(x))
            {
                return DownloadResult {
                    ok: false,
                    state: raw,
                    bytes,
                    path: None,
                };
            }
            let idle = last_change.elapsed().as_secs();
            let queued = raw.trim().to_lowercase().starts_with("queued")
                || raw.trim().to_lowercase().starts_with("requested");
            if queued && queued_after > 0 && idle >= queued_after {
                self.cancel_transfer(&cand.username, &tid).await;
                return DownloadResult {
                    ok: false,
                    state: format!("queued {idle}s ({raw})"),
                    bytes,
                    path: None,
                };
            }
            if stall_after > 0 && idle >= stall_after {
                self.cancel_transfer(&cand.username, &tid).await;
                return DownloadResult {
                    ok: false,
                    state: format!("stalled {idle}s ({raw})"),
                    bytes,
                    path: None,
                };
            }
            if min_speed > 0
                && bytes > 0
                && speed > 0
                && (speed as u64) < min_speed
                && start.elapsed() > Duration::from_secs(30)
            {
                self.cancel_transfer(&cand.username, &tid).await;
                return DownloadResult {
                    ok: false,
                    state: format!("too slow ({speed} B/s)"),
                    bytes,
                    path: None,
                };
            }
        }
        self.cancel_transfer(&cand.username, &tid).await;
        DownloadResult {
            ok: false,
            state: if last_state.is_empty() {
                "timeout".into()
            } else {
                last_state
            },
            bytes: last_bytes.max(0),
            path: None,
        }
    }
}

// ---------------------------------------------------------------------------
// Download-directory reconciliation
// ---------------------------------------------------------------------------

/// Snapshot every finished file, skipping slskd's `.incomplete` directory.
pub fn snapshot(root: &Path) -> HashSet<PathBuf> {
    let mut seen = HashSet::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_dir() {
                if entry.file_name() != ".incomplete" {
                    stack.push(path);
                }
            } else if ft.is_file() {
                seen.insert(path);
            }
        }
    }
    seen
}

fn audio_suffix_ok(path: &Path) -> bool {
    let Some(ext) = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
    else {
        return false;
    };
    crate::acquisition::scoring::LOSSLESS_EXT.contains(&format!(".{ext}").as_str())
        || crate::acquisition::scoring::LOSSY_EXT.contains(&format!(".{ext}").as_str())
}

/// Find the file slskd just wrote: appeared after the snapshot, size matches
/// exactly-ish, and the name stem matches the candidate.
pub fn find_downloaded(
    cand: &Candidate,
    root: &Path,
    before: &HashSet<PathBuf>,
) -> Option<PathBuf> {
    let base = cand.basename();
    let stem = Path::new(&base)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&base)
        .to_lowercase();
    let mut matches: Vec<(u8, SystemTime, i64, PathBuf)> = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_dir() {
                if entry.file_name() != ".incomplete" {
                    stack.push(path);
                }
                continue;
            }
            if before.contains(&path) || !audio_suffix_ok(&path) {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if cand.size > 0 {
                let tolerance = (4096i64).max((cand.size as f64 * 0.005) as i64);
                if (meta.len() as i64 - cand.size).abs() > tolerance {
                    continue;
                }
            }
            let file_stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_lowercase();
            let name_score = if file_stem == stem {
                3
            } else if stem.contains(&file_stem) || file_stem.contains(&stem) {
                2
            } else {
                1
            };
            matches.push((
                name_score,
                meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                meta.len() as i64,
                path,
            ));
        }
    }
    matches.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
    });
    matches.into_iter().next().map(|(_, _, _, p)| p)
}

/// Locate an earlier-completed copy of exactly this file (re-run case).
pub fn locate_existing(cand: &Candidate, root: &Path) -> Option<PathBuf> {
    find_downloaded(cand, root, &HashSet::new())
}

pub fn sync_downloads_dir(reported: Option<String>) -> Option<PathBuf> {
    let path = PathBuf::from(reported?);
    path.is_dir().then_some(path)
}

/// A single error string for logs, used by the doctor command.
pub fn describe_state(raw: &str) -> String {
    clean_state(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composite_states_are_terminal() {
        for state in [
            "Completed, TimedOut",
            "Completed, Errored",
            "Completed",
            "Completed, Cancelled",
            "Failed",
            "Cancelled, TimedOut",
        ] {
            assert!(is_terminal(state), "{state}");
        }
        for state in ["InProgress", "Queued", "Requested", ""] {
            assert!(!is_terminal(state), "{state}");
        }
        assert_eq!(clean_state("Completed, TimedOut"), "timedout");
        assert_eq!(clean_state("Completed"), "completed");
        assert_eq!(clean_state("InProgress"), "inprogress");
    }
}
