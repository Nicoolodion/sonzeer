use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use tokio::fs;

use super::Storage;

#[derive(Clone)]
pub struct LocalStorage {
    root: PathBuf,
}

impl LocalStorage {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

#[async_trait::async_trait]
impl Storage for LocalStorage {
    fn absolute(&self, key: &str) -> PathBuf {
        // Keys are generated server-side, but reject anything suspicious
        // defensively so a future bug cannot escape the data root.
        let cleaned = key.trim_start_matches('/');
        debug_assert!(!cleaned.contains(".."), "storage key must not contain ..");
        self.root.join(cleaned)
    }

    async fn ensure_parent(&self, key: &str) -> Result<()> {
        let path = self.absolute(key);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .await
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        Ok(())
    }

    async fn promote(&self, staging_path: &Path, key: &str) -> Result<u64> {
        self.ensure_parent(key).await?;
        let dest = self.absolute(key);
        let size = fs::metadata(staging_path)
            .await
            .with_context(|| format!("staging file missing: {}", staging_path.display()))?
            .len();
        // Same filesystem: rename is atomic. Cross-device falls back to copy.
        if fs::rename(staging_path, &dest).await.is_err() {
            fs::copy(staging_path, &dest)
                .await
                .with_context(|| format!("cannot move into {}", dest.display()))?;
            let _ = fs::remove_file(staging_path).await;
        }
        Ok(size)
    }

    async fn delete(&self, key: &str) -> Result<()> {
        match fs::remove_file(self.absolute(key)).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    async fn exists(&self, key: &str) -> bool {
        self.absolute(key).is_file()
    }

    async fn free_space_gb(&self) -> Result<f64> {
        let root = self.root.clone();
        let bytes = tokio::task::spawn_blocking(move || fs2::available_space(root))
            .await
            .map_err(|e| anyhow::anyhow!("free-space task failed: {e}"))??;
        Ok(bytes as f64 / 1_073_741_824.0)
    }

    fn root(&self) -> &Path {
        &self.root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::paths;
    use uuid::Uuid;

    #[tokio::test]
    async fn promote_moves_the_file_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let storage = LocalStorage::new(dir.path());
        let staging = dir.path().join("staging.part");
        tokio::fs::write(&staging, b"audio-bytes").await.unwrap();
        let key = paths::audio_key(Uuid::now_v7());
        let size = storage.promote(&staging, &key).await.unwrap();
        assert_eq!(size, 11);
        assert!(storage.exists(&key).await);
        assert!(!staging.exists());
        storage.delete(&key).await.unwrap();
        assert!(!storage.exists(&key).await);
    }

    #[test]
    fn generated_keys_are_stable_and_relative() {
        let id = Uuid::parse_str("018f0000-0000-7000-8000-000000000001").unwrap();
        assert_eq!(
            paths::audio_key(id),
            "music/01/8f/018f0000-0000-7000-8000-000000000001.flac"
        );
        assert_eq!(
            paths::cover_key("abcdef123456"),
            "covers/ab/cd/abcdef123456.jpg"
        );
    }
}
