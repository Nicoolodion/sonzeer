//! OS secure storage for refresh tokens and the optional instance password.
//!
//! Desktop uses the platform keyring (Secret Service on Linux, Credential
//! Manager on Windows). Android falls back to an in-memory store until the
//! EncryptedSharedPreferences plugin lands, which means the user signs in again
//! on the next launch; no plaintext secret is ever written to disk.

use std::sync::Arc;

use async_trait::async_trait;
use sonzeer_core::profiles::{MemorySecretStore, SecretStore, StoreError};

pub const SERVICE: &str = "app.sonzeer.client";

pub fn build() -> Arc<dyn SecretStore> {
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        match KeyringStore::new(SERVICE) {
            Ok(store) => {
                tracing::info!("using OS keyring for profile secrets");
                return Arc::new(store);
            }
            Err(error) => {
                tracing::warn!(%error, "OS keyring unavailable; secrets stay in memory");
            }
        }
    }
    Arc::new(MemorySecretStore::new())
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
