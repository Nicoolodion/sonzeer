//! Per-profile queue persistence: queue, current index, position, volume,
//! shuffle and repeat. Restored paused on launch so the app never starts
//! playing audio by surprise.

use std::path::Path;

use serde::{Deserialize, Serialize};
use sonzeer_core::profiles::StoreError;
use sonzeer_core::queue::{QueueItem, RepeatMode};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PersistedPlayer {
    pub items: Vec<QueueItem>,
    pub current: usize,
    pub position_ms: u64,
    pub volume: Option<f32>,
    pub shuffle: bool,
    pub repeat: RepeatMode,
}

impl PersistedPlayer {
    pub fn load(path: &Path) -> Self {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| StoreError::new(format!("create config dir: {e}")))?;
        }
        let json = serde_json::to_vec_pretty(self)
            .map_err(|e| StoreError::new(format!("serialize player state: {e}")))?;
        std::fs::write(path, json).map_err(|e| StoreError::new(format!("write player state: {e}")))
    }
}
