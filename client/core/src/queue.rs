//! Play queue semantics: shuffle, repeat, manual next/prev and reordering.
//!
//! Pure data structure. Persistence and playback belong to the caller, which
//! makes the tricky rules (shuffle keeps the current item, unshuffle restores
//! the original order) testable without audio.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TrackSource {
    #[default]
    Track,
    Preview,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueueItem {
    pub track_id: String,
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub cover_ref: Option<String>,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub source: TrackSource,
    #[serde(default)]
    pub audio_file_id: Option<String>,
    #[serde(default)]
    pub preview_id: Option<String>,
    /// Quality label of the best variant for this track (e.g. "flac-24/96").
    #[serde(default)]
    pub quality: Option<String>,
    /// Whether the user has favorited this track. Kept on the queue item so
    /// every player surface can render the heart correctly without refetching.
    #[serde(default)]
    pub is_favorite: bool,
}

impl QueueItem {
    pub fn track(track_id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            track_id: track_id.into(),
            title: title.into(),
            artist: String::new(),
            album: String::new(),
            cover_ref: None,
            duration_ms: 0,
            source: TrackSource::Track,
            audio_file_id: None,
            preview_id: None,
            quality: None,
            is_favorite: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Queue {
    items: Vec<QueueItem>,
    /// Indices into `items`, in play order.
    order: Vec<usize>,
    /// Identity order, restored when shuffle is turned off.
    original: Vec<usize>,
    /// Index into `order` of the current item.
    position: usize,
    shuffle: bool,
    repeat: RepeatMode,
}

impl Default for Queue {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            order: Vec::new(),
            original: Vec::new(),
            position: 0,
            shuffle: false,
            repeat: RepeatMode::Off,
        }
    }
}

impl Queue {
    pub fn items(&self) -> &[QueueItem] {
        &self.items
    }

    pub fn order(&self) -> &[usize] {
        &self.order
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn position(&self) -> usize {
        self.position
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    pub fn repeat(&self) -> RepeatMode {
        self.repeat
    }

    pub fn set_repeat(&mut self, repeat: RepeatMode) {
        self.repeat = repeat;
    }

    pub fn current(&self) -> Option<&QueueItem> {
        self.order.get(self.position).map(|i| &self.items[*i])
    }

    pub fn current_item_index(&self) -> Option<usize> {
        self.order.get(self.position).copied()
    }

    /// Replace the queue. `start` is an index into `items`; when out of range
    /// the first item starts. An existing shuffle mode is preserved by
    /// shuffling everything after the start item.
    pub fn set_items(
        &mut self,
        items: Vec<QueueItem>,
        start: usize,
        rng: impl FnMut(usize) -> usize,
    ) {
        self.items = items;
        self.original = (0..self.items.len()).collect();
        self.order = self.original.clone();
        self.position = if self.items.is_empty() {
            0
        } else {
            start.min(self.items.len() - 1)
        };
        if self.shuffle {
            self.shuffle_tail(rng);
        }
    }

    pub fn toggle_shuffle(&mut self, rng: impl FnMut(usize) -> usize) {
        if self.shuffle {
            self.shuffle = false;
            if let Some(current_item) = self.current_item_index() {
                self.order = self.original.clone();
                self.position = self
                    .order
                    .iter()
                    .position(|i| *i == current_item)
                    .unwrap_or(0);
            }
        } else {
            self.shuffle = true;
            self.shuffle_tail(rng);
        }
    }

    fn shuffle_tail(&mut self, mut rng: impl FnMut(usize) -> usize) {
        let start = (self.position + 1).min(self.order.len());
        let mut tail: Vec<usize> = self.order[start..].to_vec();
        // Fisher-Yates over the tail only: history and the current item stay.
        for i in (1..tail.len()).rev() {
            let j = rng(i + 1) % (i + 1);
            tail.swap(i, j);
        }
        self.order.truncate(start);
        self.order.extend(tail);
    }

    /// The next item for automatic advance (respecting repeat One), or for a
    /// manual "next" when `auto` is false.
    pub fn peek_next(&self, auto: bool) -> Option<&QueueItem> {
        self.next_position(auto)
            .and_then(|p| self.order.get(p))
            .map(|i| &self.items[*i])
    }

    fn next_position(&self, auto: bool) -> Option<usize> {
        if self.order.is_empty() {
            return None;
        }
        if auto && self.repeat == RepeatMode::One {
            return Some(self.position);
        }
        if self.position + 1 < self.order.len() {
            return Some(self.position + 1);
        }
        match self.repeat {
            RepeatMode::All => Some(0),
            _ => None,
        }
    }

    /// Advance and return the new current item.
    pub fn advance(&mut self, auto: bool) -> Option<&QueueItem> {
        let next = self.next_position(auto)?;
        self.position = next;
        self.current()
    }

    pub fn previous(&mut self) -> Option<&QueueItem> {
        if self.order.is_empty() {
            return None;
        }
        if self.position > 0 {
            self.position -= 1;
        } else if self.repeat == RepeatMode::All {
            self.position = self.order.len() - 1;
        } else {
            self.position = 0;
        }
        self.current()
    }

    pub fn jump_to(&mut self, order_index: usize) -> Option<&QueueItem> {
        if order_index >= self.order.len() {
            return None;
        }
        self.position = order_index;
        self.current()
    }

    /// Append to the end of the queue.
    pub fn enqueue(&mut self, item: QueueItem) {
        let index = self.items.len();
        self.items.push(item);
        self.original.push(index);
        self.order.push(index);
        if self.order.len() == 1 {
            self.position = 0;
        }
    }

    /// Insert right after the current item ("play next").
    pub fn play_next(&mut self, item: QueueItem) {
        let index = self.items.len();
        self.items.push(item);
        self.original.push(index);
        let at = (self.position + 1).min(self.order.len());
        self.order.insert(at, index);
    }

    /// Remove by item index. Returns whether the current item was removed.
    pub fn remove_item(&mut self, item_index: usize) -> bool {
        if item_index >= self.items.len() {
            return false;
        }
        let current_item = self.current_item_index();
        self.items.remove(item_index);

        // Re-map every stored index.
        let fix = |i: usize| -> Option<usize> {
            if i == item_index {
                None
            } else if i > item_index {
                Some(i - 1)
            } else {
                Some(i)
            }
        };
        self.order = self.order.iter().filter_map(|i| fix(*i)).collect();
        self.original = self.original.iter().filter_map(|i| fix(*i)).collect();

        let removed_current = current_item == Some(item_index);
        if self.order.is_empty() {
            self.position = 0;
        } else if removed_current {
            // Stay at the same play-order slot, which now holds the next item.
            self.position = self.position.min(self.order.len() - 1);
        } else if let Some(current_item) = current_item {
            self.position = self
                .order
                .iter()
                .position(|i| Some(*i) == fix(current_item))
                .unwrap_or(self.position);
        }
        removed_current
    }

    /// Move an item within the play order (drag and drop). `from`/`to` are
    /// positions in `order`. The current item stays current.
    pub fn move_in_order(&mut self, from: usize, to: usize) -> bool {
        if from >= self.order.len() || to >= self.order.len() || from == to {
            return false;
        }
        let current_item = self.current_item_index();
        let moved = self.order.remove(from);
        self.order.insert(to, moved);
        if let Some(current_item) = current_item {
            self.position = self
                .order
                .iter()
                .position(|i| *i == current_item)
                .unwrap_or(self.position);
        }
        true
    }

    pub fn clear(&mut self) {
        *self = Self {
            repeat: self.repeat,
            shuffle: self.shuffle,
            ..Default::default()
        };
    }

    /// Replace an item's metadata in place, e.g. after a preview is promoted
    /// to a library track. The queue position is preserved.
    pub fn replace_item(&mut self, item_index: usize, item: QueueItem) -> bool {
        if item_index >= self.items.len() {
            return false;
        }
        self.items[item_index] = item;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(n: usize) -> Vec<QueueItem> {
        (0..n)
            .map(|i| QueueItem::track(format!("t{i}"), format!("Track {i}")))
            .collect()
    }

    fn ids(queue: &Queue) -> Vec<String> {
        queue
            .order()
            .iter()
            .map(|i| queue.items()[*i].track_id.clone())
            .collect()
    }

    fn reverse_rng(bound: usize) -> usize {
        bound.saturating_sub(1)
    }

    #[test]
    fn starts_at_requested_item() {
        let mut q = Queue::default();
        q.set_items(items(4), 2, |_| 0);
        assert_eq!(q.current().unwrap().track_id, "t2");
        assert_eq!(q.position(), 2);
    }

    #[test]
    fn next_prev_respect_repeat_off() {
        let mut q = Queue::default();
        q.set_items(items(3), 2, |_| 0);
        assert!(q.advance(false).is_none());
        assert_eq!(q.current().unwrap().track_id, "t2");
        q.set_items(items(3), 0, |_| 0);
        assert_eq!(q.advance(false).unwrap().track_id, "t1");
        assert_eq!(q.previous().unwrap().track_id, "t0");
        assert_eq!(q.previous().unwrap().track_id, "t0");
    }

    #[test]
    fn repeat_all_wraps_and_repeat_one_auto_stays() {
        let mut q = Queue::default();
        q.set_items(items(3), 2, |_| 0);
        q.set_repeat(RepeatMode::All);
        assert_eq!(q.advance(true).unwrap().track_id, "t0");
        q.set_repeat(RepeatMode::One);
        assert_eq!(q.advance(true).unwrap().track_id, "t0");
        // Manual next ignores repeat-one.
        assert_eq!(q.advance(false).unwrap().track_id, "t1");
    }

    #[test]
    fn shuffle_keeps_current_and_unshuffle_restores_order() {
        let mut q = Queue::default();
        q.set_items(items(6), 2, reverse_rng);
        let before = ids(&q);
        q.toggle_shuffle(reverse_rng);
        assert!(q.shuffle());
        assert_eq!(q.current().unwrap().track_id, "t2");
        // History is preserved, tail is a permutation of the remaining items.
        assert_eq!(&ids(&q)[..3], &before[..3]);
        let mut tail = ids(&q)[3..].to_vec();
        tail.sort();
        assert_eq!(tail, vec!["t3", "t4", "t5"]);

        q.toggle_shuffle(reverse_rng);
        assert!(!q.shuffle());
        assert_eq!(ids(&q), before);
        assert_eq!(q.current().unwrap().track_id, "t2");
    }

    #[test]
    fn enqueue_and_play_next() {
        let mut q = Queue::default();
        q.set_items(items(2), 0, |_| 0);
        q.enqueue(QueueItem::track("a", "A"));
        assert_eq!(ids(&q), vec!["t0", "t1", "a"]);
        q.play_next(QueueItem::track("b", "B"));
        assert_eq!(ids(&q), vec!["t0", "b", "t1", "a"]);
    }

    #[test]
    fn removing_current_keeps_play_order_slot() {
        let mut q = Queue::default();
        q.set_items(items(4), 1, |_| 0);
        let removed = q.remove_item(1);
        assert!(removed);
        assert_eq!(ids(&q), vec!["t0", "t2", "t3"]);
        assert_eq!(q.current().unwrap().track_id, "t2");
    }

    #[test]
    fn removing_earlier_item_keeps_current_song() {
        let mut q = Queue::default();
        q.set_items(items(4), 2, |_| 0);
        q.remove_item(0);
        assert_eq!(q.current().unwrap().track_id, "t2");
        assert_eq!(ids(&q), vec!["t1", "t2", "t3"]);
    }

    #[test]
    fn reorder_keeps_current_song() {
        let mut q = Queue::default();
        q.set_items(items(4), 1, |_| 0);
        assert!(q.move_in_order(3, 0));
        assert_eq!(q.current().unwrap().track_id, "t1");
        assert_eq!(ids(&q), vec!["t3", "t0", "t1", "t2"]);
    }

    #[test]
    fn replace_item_keeps_position() {
        let mut q = Queue::default();
        q.set_items(items(3), 1, |_| 0);
        let mut promoted = QueueItem::track("t1", "Track 1");
        promoted.source = TrackSource::Track;
        assert!(q.replace_item(1, promoted));
        assert_eq!(q.position(), 1);
        assert_eq!(q.current().unwrap().source, TrackSource::Track);
    }
}
