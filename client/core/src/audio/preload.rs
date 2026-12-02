//! Small in-memory cache of already-fetched stream prefixes.
//!
//! When a track starts the engine immediately fetches its first chunk. The
//! queue then preloads the next track in the background; when the user skips,
//! `HttpRangeSource` seeds its chunk window from this cache and the decoder can
//! start before the network round trip completes.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

/// Bytes fetched ahead of time for one stream URL.
#[derive(Debug, Clone)]
pub struct Preloaded {
    pub bytes: Arc<Vec<u8>>,
    pub total: Option<u64>,
}

#[derive(Debug, Default)]
struct Inner {
    entries: BTreeMap<String, Preloaded>,
    order: VecDeque<String>,
}

/// Bounded prefix cache shared by the engine thread and preload workers.
#[derive(Debug, Clone, Default)]
pub struct PreloadCache {
    inner: Arc<Mutex<Inner>>,
}

const MAX_ENTRIES: usize = 4;

impl PreloadCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn contains(&self, url: &str) -> bool {
        self.inner
            .lock()
            .map(|inner| inner.entries.contains_key(url))
            .unwrap_or(false)
    }

    pub fn insert(&self, url: String, value: Preloaded) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        if inner.entries.insert(url.clone(), value).is_none() {
            inner.order.push_back(url);
        }
        while inner.order.len() > MAX_ENTRIES {
            if let Some(oldest) = inner.order.pop_front() {
                inner.entries.remove(&oldest);
            }
        }
    }

    /// Remove and return a prefix. Taking avoids serving stale data after the
    /// window has moved on.
    pub fn take(&self, url: &str) -> Option<Preloaded> {
        let Ok(mut inner) = self.inner.lock() else {
            return None;
        };
        let value = inner.entries.remove(url);
        if value.is_some() {
            inner.order.retain(|key| key != url);
        }
        value
    }
}
