//! OS secure storage for refresh tokens and the optional instance password.
//!
//! Desktop uses the platform keyring (Secret Service on Linux, Credential
//! Manager on Windows). When no keyring daemon is available (common inside
//! Flatpak/headless sessions) a per-installation file with mode 0600 keeps the
//! refresh token so the user does not have to sign in on every launch. Android
//! falls back to an in-memory store until EncryptedSharedPreferences lands.

#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::collections::BTreeMap;
use std::path::Path;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::path::PathBuf;
use std::sync::Arc;

#[cfg(any(target_os = "linux", target_os = "windows"))]
use async_trait::async_trait;
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
use sonzeer_core::profiles::MemorySecretStore;
use sonzeer_core::profiles::SecretStore;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use sonzeer_core::profiles::StoreError;

#[cfg(any(target_os = "linux", target_os = "windows"))]
pub const SERVICE: &str = "app.sonzeer.client";

pub fn build(config_dir: &Path) -> Arc<dyn SecretStore> {
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        match KeyringStore::new(SERVICE) {
            Ok(store) => {
                tracing::info!("using OS keyring for profile secrets");
                Arc::new(store)
            }
            Err(error) => {
                tracing::warn!(%error, "OS keyring unavailable; using 0600 secret file");
                Arc::new(FileSecretStore::new(config_dir.join("secrets.json")))
            }
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = config_dir;
        Arc::new(MemorySecretStore::new())
    }
}

/// Minimal JSON secret store used only when the OS keyring is unavailable.
/// The file is written atomically with mode 0600 on Unix.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub struct FileSecretStore {
    path: PathBuf,
    lock: std::sync::Mutex<()>,
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl FileSecretStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            lock: std::sync::Mutex::new(()),
        }
    }

    fn read(&self) -> BTreeMap<String, String> {
        std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn write(&self, map: &BTreeMap<String, String>) -> Result<(), StoreError> {
        let bytes = serde_json::to_vec_pretty(map).map_err(|e| StoreError::new(e.to_string()))?;
        let tmp = self.path.with_extension("tmp");
        std::fs::write(&tmp, bytes).map_err(|e| StoreError::new(e.to_string()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        std::fs::rename(&tmp, &self.path).map_err(|e| StoreError::new(e.to_string()))
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[async_trait]
impl SecretStore for FileSecretStore {
    async fn get(&self, key: &str) -> Result<Option<String>, StoreError> {
        let _guard = self.lock.lock().unwrap();
        Ok(self.read().remove(key))
    }

    async fn set(&self, key: &str, value: &str) -> Result<(), StoreError> {
        let _guard = self.lock.lock().unwrap();
        let mut map = self.read();
        map.insert(key.to_string(), value.to_string());
        self.write(&map)
    }

    async fn delete(&self, key: &str) -> Result<(), StoreError> {
        let _guard = self.lock.lock().unwrap();
        let mut map = self.read();
        map.remove(key);
        self.write(&map)
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
pub struct KeyringStore {
    service: String,
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl KeyringStore {
    pub fn new(service: impl Into<String>) -> Result<Self, StoreError> {
        let service = service.into();
        // Probe once so a missing Secret Service does not surface as a login
        // failure later.
        let entry = keyring::Entry::new(&service, "__probe__")
            .map_err(|e| StoreError::new(format!("keyring unavailable: {e}")))?;
        match entry.get_password() {
            Ok(_) | Err(keyring::Error::NoEntry) => {}
            Err(error) => return Err(StoreError::new(format!("keyring unavailable: {error}"))),
        }
        Ok(Self { service })
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[async_trait]
impl SecretStore for KeyringStore {
    async fn get(&self, key: &str) -> Result<Option<String>, StoreError> {
        let service = self.service.clone();
        let key = key.to_string();
        tokio::task::spawn_blocking(move || {
            let entry =
                keyring::Entry::new(&service, &key).map_err(|e| StoreError::new(e.to_string()))?;
            match entry.get_password() {
                Ok(value) => Ok(Some(value)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(error) => Err(StoreError::new(error.to_string())),
            }
        })
        .await
        .map_err(|e| StoreError::new(e.to_string()))?
    }

    async fn set(&self, key: &str, value: &str) -> Result<(), StoreError> {
        let service = self.service.clone();
        let key = key.to_string();
        let value = value.to_string();
        tokio::task::spawn_blocking(move || {
            let entry =
                keyring::Entry::new(&service, &key).map_err(|e| StoreError::new(e.to_string()))?;
            entry
                .set_password(&value)
                .map_err(|e| StoreError::new(e.to_string()))
        })
        .await
        .map_err(|e| StoreError::new(e.to_string()))?
    }

    async fn delete(&self, key: &str) -> Result<(), StoreError> {
        let service = self.service.clone();
        let key = key.to_string();
        tokio::task::spawn_blocking(move || {
            let entry =
                keyring::Entry::new(&service, &key).map_err(|e| StoreError::new(e.to_string()))?;
            match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(error) => Err(StoreError::new(error.to_string())),
            }
        })
        .await
        .map_err(|e| StoreError::new(e.to_string()))?
    }
}
