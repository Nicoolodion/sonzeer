//! Maintenance operations: disk reconciliation and cleanup helpers.

use std::collections::HashSet;

use anyhow::Result;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::state::AppState;

/// Reconcile the music directory with `audio_files`.
///
/// - rows whose file vanished are marked `deleted`
/// - files on disk with no row are counted as orphans (never deleted
///   automatically: an operator may still be able to recover the metadata)
pub async fn scan_library(state: &AppState) -> Result<Value> {
    let rows: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, storage_path FROM audio_files WHERE status = 'ready'")
            .fetch_all(&state.db)
            .await?;

    let mut known = HashSet::new();
    let mut missing = 0u64;
    for (id, path) in rows {
        known.insert(path.clone());
        if !state.storage.exists(&path).await {
            sqlx::query(
                "UPDATE audio_files SET status = 'deleted', updated_at = now() WHERE id = $1",
            )
            .bind(id)
            .execute(&state.db)
            .await?;
            missing += 1;
        }
    }

    let mut orphans = 0u64;
    let mut stack = vec![state.cfg.music_dir.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(mut entries) = tokio::fs::read_dir(&dir).await else {
            continue;
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            let path = entry.path();
            let Ok(file_type) = entry.file_type().await else {
                continue;
            };
            if file_type.is_dir() {
                stack.push(path);
            } else if file_type.is_file() {
                let relative = path
                    .strip_prefix(&state.cfg.data_dir)
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                if !known.contains(&relative) {
                    orphans += 1;
                }
            }
        }
    }

    Ok(json!({
        "status": "ok",
        "missing_files_marked_deleted": missing,
        "orphan_files": orphans,
        "known_files": known.len(),
    }))
}
