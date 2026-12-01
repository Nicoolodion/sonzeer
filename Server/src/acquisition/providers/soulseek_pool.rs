//! Round-robin pool over multiple slskd nodes. A single URL behaves exactly
//! like one client, so this is an optional scaling knob (`SONZEER_SLSKD_URLS`).

use std::sync::atomic::{AtomicUsize, Ordering};

use serde::Serialize;

use crate::acquisition::providers::soulseek::{SearchProgress, SoulseekClient};
use crate::acquisition::scoring::SearchResponse;
use crate::config::Config;

#[derive(Debug, Clone, Serialize)]
pub struct NodeHealth {
    pub url: String,
    pub logged_in: bool,
    pub state: String,
}

#[derive(Clone)]
pub struct SoulseekPool {
    nodes: Vec<SoulseekClient>,
    cursor: std::sync::Arc<AtomicUsize>,
}

impl SoulseekPool {
    pub fn from_config(cfg: &Config) -> anyhow::Result<Self> {
        let mut nodes = Vec::new();
        for url in &cfg.slskd_urls {
            nodes.push(SoulseekClient::new(
                url.clone(),
                cfg.slskd_user.clone(),
                cfg.slskd_password.clone(),
                cfg.search_timeout_ms,
                cfg.max_peers,
                cfg.search_concurrency,
            )?);
        }
        Ok(Self {
            nodes,
            cursor: std::sync::Arc::new(AtomicUsize::new(0)),
        })
    }

    pub fn nodes(&self) -> &[SoulseekClient] {
        &self.nodes
    }

    pub async fn alive(&self) -> bool {
        for node in &self.nodes {
            if node.alive().await {
                return true;
            }
        }
        false
    }

    pub async fn downloads_dir(&self) -> Option<String> {
        for node in &self.nodes {
            if let Some(dir) = node.downloads_dir().await {
                return Some(dir);
            }
        }
        None
    }

    pub async fn health(&self) -> Vec<NodeHealth> {
        let mut out = Vec::new();
        for node in &self.nodes {
            let info = node.server_info().await;
            out.push(NodeHealth {
                url: node.base().to_string(),
                logged_in: info
                    .get("isLoggedIn")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                state: info
                    .get("state")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unreachable")
                    .to_string(),
            });
        }
        out
    }

    /// Search on a live node, rotating the starting point. Returns the node
    /// index alongside the responses so a download can use the same node.
    pub async fn search(
        &self,
        text: &str,
        timeout_ms: Option<u64>,
        progress: Option<&(dyn Fn(SearchProgress) + Send + Sync)>,
    ) -> (Option<usize>, Vec<SearchResponse>) {
        if self.nodes.is_empty() {
            return (None, Vec::new());
        }
        let start = self.cursor.fetch_add(1, Ordering::Relaxed) % self.nodes.len();
        for offset in 0..self.nodes.len() {
            let idx = (start + offset) % self.nodes.len();
            let node = &self.nodes[idx];
            if !node.alive().await {
                continue;
            }
            let responses = node.search(text, timeout_ms, progress).await;
            return (Some(idx), responses);
        }
        // Nothing is alive; try the first node anyway so the error is visible.
        let responses = self.nodes[0].search(text, timeout_ms, progress).await;
        (Some(0), responses)
    }
}
