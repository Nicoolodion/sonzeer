//! Storage abstraction. Local disk today, object storage later.

use std::path::{Path, PathBuf};

use anyhow::Result;

pub mod local;
pub mod paths;
pub mod stream;

pub use local::LocalStorage;

#[async_trait::async_trait]
pub trait Storage: Send + Sync + 'static {
    /// Absolute path for a storage key.
    fn absolute(&self, key: &str) -> PathBuf;

    /// Idempotently create the parent directory of `key`.
    async fn ensure_parent(&self, key: &str) -> Result<()>;

    /// Atomically move a file from staging into its final key.
    async fn promote(&self, staging_path: &Path, key: &str) -> Result<u64>;

    async fn delete(&self, key: &str) -> Result<()>;

    async fn exists(&self, key: &str) -> bool;

    /// Free space in gibibytes at the data root.
    async fn free_space_gb(&self) -> Result<f64>;

    fn root(&self) -> &std::path::Path;
}
