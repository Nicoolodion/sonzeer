//! Shared provider interface.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderResult {
    pub path: PathBuf,
    pub lossless: bool,
    pub source: String,
    pub match_score: f64,
    pub detail: serde_json::Value,
}

impl ProviderResult {
    pub fn new(path: PathBuf, lossless: bool, source: impl Into<String>, score: f64) -> Self {
        Self {
            path,
            lossless,
            source: source.into(),
            match_score: score,
            detail: serde_json::json!({}),
        }
    }

    pub fn with_detail(mut self, detail: serde_json::Value) -> Self {
        self.detail = detail;
        self
    }
}

pub mod free_sources;
pub mod soulseek;
pub mod soulseek_pool;
pub mod ytdlp;
