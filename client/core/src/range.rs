//! Range-aware source bookkeeping for the audio engine.
//!
//! Symphonia needs a synchronous `Read + Seek`. The engine fetches 1 MiB
//! chunks with `Range` requests into a bounded sliding window and blocks the
//! decoder until the requested bytes are present. This module owns the pure
//! part: which chunks exist, what to fetch next, and which to evict.

use std::collections::BTreeMap;
use std::sync::Arc;

pub const DEFAULT_CHUNK_SIZE: u64 = 1024 * 1024;
pub const DEFAULT_WINDOW_CHUNKS: usize = 16;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum RangeError {
    #[error("byte range is not satisfiable")]
    Unsatisfiable,
    #[error("malformed Content-Range header")]
    BadContentRange,
}

/// Parsed `Content-Range: bytes START-END/TOTAL`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentRange {
    pub start: u64,
    pub end: u64,
    pub total: Option<u64>,
}

impl ContentRange {
    pub fn parse(value: &str) -> Result<Self, RangeError> {
        let value = value.trim();
        let rest = value
            .strip_prefix("bytes ")
            .ok_or(RangeError::BadContentRange)?;
        let (range, total) = rest.split_once('/').ok_or(RangeError::BadContentRange)?;
        let (start, end) = range.split_once('-').ok_or(RangeError::BadContentRange)?;
        let start = start
            .trim()
            .parse::<u64>()
            .map_err(|_| RangeError::BadContentRange)?;
        let end = end
            .trim()
            .parse::<u64>()
            .map_err(|_| RangeError::BadContentRange)?;
        if end < start {
            return Err(RangeError::BadContentRange);
        }
        let total = match total.trim() {
            "*" => None,
            other => Some(
                other
                    .parse::<u64>()
                    .map_err(|_| RangeError::BadContentRange)?,
            ),
        };
        Ok(Self { start, end, total })
    }
}

#[derive(Debug, Clone)]
pub struct Chunk {
    pub index: u64,
    pub bytes: Arc<Vec<u8>>,
}

/// A bounded LRU-ish window of byte chunks. Eviction is by distance from the
/// current read position, which is what a seek-heavy player wants.
#[derive(Debug)]
pub struct ChunkWindow {
    chunk_size: u64,
    max_chunks: usize,
    total_len: Option<u64>,
    chunks: BTreeMap<u64, Arc<Vec<u8>>>,
    last_touched: u64,
    touches: BTreeMap<u64, u64>,
}

impl Default for ChunkWindow {
    fn default() -> Self {
        Self::new(DEFAULT_CHUNK_SIZE, DEFAULT_WINDOW_CHUNKS)
    }
}

impl ChunkWindow {
    pub fn new(chunk_size: u64, max_chunks: usize) -> Self {
        Self {
            chunk_size: chunk_size.max(1),
            max_chunks: max_chunks.max(1),
            total_len: None,
            chunks: BTreeMap::new(),
            last_touched: 0,
            touches: BTreeMap::new(),
        }
    }

    pub fn chunk_size(&self) -> u64 {
        self.chunk_size
    }

    pub fn total_len(&self) -> Option<u64> {
        self.total_len
    }

    pub fn set_total_len(&mut self, total: Option<u64>) {
        self.total_len = total;
    }

    pub fn chunk_index(&self, position: u64) -> u64 {
        position / self.chunk_size
    }

    pub fn chunk_start(&self, index: u64) -> u64 {
        index * self.chunk_size
    }

    /// Inclusive byte range for a chunk, clamped by the known total length.
    pub fn chunk_range(&self, index: u64) -> Option<(u64, u64)> {
        let start = self.chunk_start(index);
        if let Some(total) = self.total_len {
            if start >= total {
                return None;
            }
            let end = (start + self.chunk_size - 1).min(total - 1);
            Some((start, end))
        } else {
            Some((start, start + self.chunk_size - 1))
        }
    }

    pub fn contains(&self, index: u64) -> bool {
        self.chunks.contains_key(&index)
    }

    /// Number of bytes a chunk must contain to serve its full range.
    pub fn expected_len(&self, index: u64) -> usize {
        match self.chunk_range(index) {
            Some((start, end)) => (end - start + 1) as usize,
            None => 0,
        }
    }

    /// A chunk only counts as buffered once it holds every byte it promises.
    /// Truncated responses are thereby retried instead of being treated as a
    /// complete chunk (which would either corrupt audio or dead-lock a reader).
    pub fn is_complete(&self, index: u64) -> bool {
        self.chunks
            .get(&index)
            .is_some_and(|bytes| bytes.len() >= self.expected_len(index))
    }

    pub fn insert(&mut self, index: u64, bytes: Vec<u8>) {
        if bytes.len() < self.expected_len(index) {
            return;
        }
        self.last_touched += 1;
        self.touches.insert(index, self.last_touched);
        self.chunks.insert(index, Arc::new(bytes));
        self.evict();
    }

    /// Chunks needed to serve `[start, start+len)` that are not buffered.
    /// Returned in ascending order, capped to the window size.
    pub fn missing(&self, start: u64, len: u64) -> Vec<u64> {
        if len == 0 {
            return Vec::new();
        }
        let first = self.chunk_index(start);
        let last = self.chunk_index(start + len - 1);
        let mut out = Vec::new();
        for index in first..=last {
            if !self.is_complete(index) {
                out.push(index);
                if out.len() >= self.max_chunks {
                    break;
                }
            }
        }
        out
    }

    /// Prefetch plan: the requested chunks first, then `ahead` chunks after.
    pub fn prefetch(&self, start: u64, len: u64, ahead: u64) -> Vec<u64> {
        let mut plan = self.missing(start, len);
        let last = self.chunk_index(start.saturating_add(len.max(1) - 1));
        for index in (last + 1)..=(last + ahead) {
            if let Some(total) = self.total_len {
                if self.chunk_start(index) >= total {
                    break;
                }
            }
            if !self.is_complete(index) && !plan.contains(&index) {
                plan.push(index);
            }
            if plan.len() >= self.max_chunks {
                break;
            }
        }
        plan
    }

    /// Read up to `len` bytes at `position`, if every covering chunk is
    /// buffered. Returns `None` when the caller must fetch first.
    pub fn read(&mut self, position: u64, len: usize) -> Option<Vec<u8>> {
        if let Some(total) = self.total_len {
            if position >= total {
                return Some(Vec::new());
            }
        }
        if len == 0 {
            return Some(Vec::new());
        }
        let first = self.chunk_index(position);
        let last = self.chunk_index(position + len as u64 - 1);
        for index in first..=last {
            if !self.is_complete(index) {
                return None;
            }
        }
        self.last_touched += 1;
        for index in first..=last {
            self.touches.insert(index, self.last_touched);
        }
        let mut out = Vec::with_capacity(len);
        let mut cursor = position;
        let mut remaining = len;
        for index in first..=last {
            let bytes = self.chunks.get(&index)?;
            let offset = (cursor - self.chunk_start(index)) as usize;
            if offset >= bytes.len() {
                return None;
            }
            let take = remaining.min(bytes.len() - offset);
            out.extend_from_slice(&bytes[offset..offset + take]);
            remaining -= take;
            cursor += take as u64;
        }
        Some(out)
    }

    fn evict(&mut self) {
        while self.chunks.len() > self.max_chunks {
            let least_recent = self
                .touches
                .iter()
                .filter(|(index, _)| self.chunks.contains_key(index))
                .min_by_key(|(_, touch)| **touch)
                .map(|(index, _)| *index)
                .or_else(|| self.chunks.keys().next().copied());
            let Some(drop_index) = least_recent else {
                break;
            };
            self.chunks.remove(&drop_index);
            self.touches.remove(&drop_index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window() -> ChunkWindow {
        let mut w = ChunkWindow::new(4, 3);
        w.set_total_len(Some(10));
        w
    }

    #[test]
    fn parses_content_range() {
        let range = ContentRange::parse("bytes 0-1023/2048").unwrap();
        assert_eq!(
            range,
            ContentRange {
                start: 0,
                end: 1023,
                total: Some(2048)
            }
        );
        assert_eq!(ContentRange::parse("bytes 5-9/*").unwrap().total, None);
        assert_eq!(
            ContentRange::parse("nonsense"),
            Err(RangeError::BadContentRange)
        );
        assert_eq!(
            ContentRange::parse("bytes 9-5/10"),
            Err(RangeError::BadContentRange)
        );
    }

    #[test]
    fn final_chunk_is_clamped_by_total_length() {
        let w = window();
        assert_eq!(w.chunk_range(0), Some((0, 3)));
        assert_eq!(w.chunk_range(2), Some((8, 9)));
        assert_eq!(w.chunk_range(3), None);
    }

    #[test]
    fn reads_only_when_all_chunks_are_present() {
        let mut w = window();
        w.insert(0, vec![0, 1, 2, 3]);
        assert!(w.read(0, 4).is_some());
        assert!(w.read(2, 4).is_none());
        w.insert(1, vec![4, 5, 6, 7]);
        assert_eq!(w.read(2, 4).unwrap(), vec![2, 3, 4, 5]);
        assert!(w.read(8, 2).is_none());
    }

    #[test]
    fn read_past_end_returns_empty() {
        let mut w = window();
        assert_eq!(w.read(10, 4).unwrap(), Vec::<u8>::new());
    }

    #[test]
    fn prefetch_is_bounded_and_ordered() {
        let w = window();
        let plan = w.prefetch(8, 2, 5);
        assert_eq!(plan, vec![2]);
        let plan = w.prefetch(0, 2, 5);
        assert_eq!(plan, vec![0, 1, 2]);
    }

    #[test]
    fn truncated_chunks_are_treated_as_missing() {
        let mut w = window();
        w.insert(0, vec![0, 1]);
        assert!(!w.is_complete(0));
        assert_eq!(w.missing(0, 2), vec![0]);
        w.insert(0, vec![0, 1, 2, 3]);
        assert!(w.is_complete(0));
        assert_eq!(w.read(0, 4).unwrap(), vec![0, 1, 2, 3]);
    }

    #[test]
    fn eviction_keeps_the_window_bounded() {
        let mut w = ChunkWindow::new(4, 3);
        for index in 0..5 {
            w.insert(index, vec![index as u8; 4]);
        }
        assert_eq!(w.chunks.len(), 3);
    }
}
