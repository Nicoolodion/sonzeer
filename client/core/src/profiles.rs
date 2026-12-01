//! Profiles and secret storage.
//!
//! A profile describes one server the user has connected to. The secrets that
//! belong to a profile (refresh token, optional instance password) are kept in
//! a [`SecretStore`] under namespaced keys, never in `profiles.json`.
//!
//! There is deliberately no plaintext fallback: when no OS secure backend is
//! available the caller supplies [`MemorySecretStore`], and the user has to log
//! in again on the next launch.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use url::Url;

pub const SECRET_REFRESH_TOKEN: &str = "refresh_token";
pub const SECRET_INSTANCE_PASSWORD: &str = "instance_password";

/// Identity of the signed-in user on a profile, cached so the UI can render
/// before the first network round trip.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ProfileUser {
    pub id: String,
    pub username: String,
    pub display_name: String,
    #[serde(default)]
    pub email: Option<String>,
    pub role: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Profile {
    pub id: String,
    pub base_url: String,
    pub server_name: String,
    #[serde(default)]
    pub server_version: Option<String>,
    #[serde(default)]
    pub user: Option<ProfileUser>,
    #[serde(default = "default_role")]
    pub role: String,
    #[serde(default)]
    pub last_used_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub remember_instance_password: bool,
}

fn default_role() -> String {
    "user".to_string()
}

impl Profile {
    pub fn new(id: String, base_url: String, server_name: String) -> Self {
        Self {
            id,
            base_url,
            server_name,
            server_version: None,
            user: None,
            role: default_role(),
            last_used_at: None,
            remember_instance_password: false,
        }
    }

    pub fn is_admin(&self) -> bool {
        self.role == "admin"
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct StoreError {
    pub message: String,
}

impl StoreError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

/// Storage for per-profile secrets. Implementations: OS keyring on desktop,
/// EncryptedSharedPreferences on Android, in-memory in tests.
#[async_trait]
pub trait SecretStore: Send + Sync {
    async fn get(&self, key: &str) -> Result<Option<String>, StoreError>;
    async fn set(&self, key: &str, value: &str) -> Result<(), StoreError>;
    async fn delete(&self, key: &str) -> Result<(), StoreError>;
}

/// Key used in the secret store for `profile_id`.
pub fn secret_key(profile_id: &str, name: &str) -> String {
    format!("profile:{profile_id}:{name}")
}

/// Ephemeral store used when no secure backend exists.
#[derive(Default)]
pub struct MemorySecretStore {
    values: Mutex<BTreeMap<String, String>>,
}

impl MemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl SecretStore for MemorySecretStore {
    async fn get(&self, key: &str) -> Result<Option<String>, StoreError> {
        Ok(self.values.lock().unwrap().get(key).cloned())
    }

    async fn set(&self, key: &str, value: &str) -> Result<(), StoreError> {
        self.values
            .lock()
            .unwrap()
            .insert(key.to_string(), value.to_string());
        Ok(())
    }

    async fn delete(&self, key: &str) -> Result<(), StoreError> {
        self.values.lock().unwrap().remove(key);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// URL validation
// ---------------------------------------------------------------------------

/// Normalize a user-entered server URL.
///
/// HTTPS is required; plain HTTP is accepted only for loopback and private
/// development addresses (the plan's rule, and what the server expects behind
/// TLS in production). Credentials, query strings and fragments are rejected
/// because they would silently change which server the profile points at.
pub fn normalize_base_url(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Enter a server URL".to_string());
    }
    let candidate = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let url = Url::parse(&candidate).map_err(|_| "That is not a valid URL".to_string())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Use http:// or https://".to_string());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("The URL must not contain credentials".to_string());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("The URL must not contain a query or fragment".to_string());
    }
    let host = url
        .host_str()
        .ok_or_else(|| "The URL is missing a host".to_string())?;
    if url.scheme() == "http" && !is_private_host(host) {
        return Err("HTTPS is required for public servers".to_string());
    }
    let mut normalized = url.to_string();
    while normalized.ends_with('/') {
        normalized.pop();
    }
    Ok(normalized)
}

fn is_private_host(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host.eq_ignore_ascii_case("localhost") || host.ends_with(".localhost") {
        return true;
    }
    if host.eq_ignore_ascii_case("::1") {
        return true;
    }
    if host.ends_with(".local") || host.ends_with(".internal") {
        return true;
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
            std::net::IpAddr::V6(v6) => v6.is_loopback(),
        };
    }
    false
}

// ---------------------------------------------------------------------------
// profiles.json
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ProfilesFile {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    active_id: Option<String>,
    #[serde(default)]
    profiles: Vec<Profile>,
}

fn default_version() -> u32 {
    1
}

/// JSON-backed profile list with atomic writes.
pub struct ProfileStore {
    path: PathBuf,
    data: ProfilesFile,
}

impl ProfileStore {
    pub fn path_in(dir: &Path) -> PathBuf {
        dir.join("profiles.json")
    }

    /// Load from `dir/profiles.json`, creating an empty list when absent.
    pub fn load(dir: &Path) -> Result<Self, StoreError> {
        let path = Self::path_in(dir);
        let data = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<ProfilesFile>(&bytes)
                .map_err(|e| StoreError::new(format!("profiles.json is corrupt: {e}")))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => ProfilesFile {
                version: default_version(),
                ..Default::default()
            },
            Err(e) => return Err(StoreError::new(format!("cannot read profiles.json: {e}"))),
        };
        Ok(Self { path, data })
    }

    pub fn save(&self) -> Result<(), StoreError> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| StoreError::new(format!("cannot create config dir: {e}")))?;
        }
        let json = serde_json::to_vec_pretty(&self.data)
            .map_err(|e| StoreError::new(format!("cannot serialize profiles: {e}")))?;
        atomic_write(&self.path, &json)
    }

    pub fn profiles(&self) -> &[Profile] {
        &self.data.profiles
    }

    pub fn active_id(&self) -> Option<&str> {
        self.data.active_id.as_deref()
    }

    pub fn active(&self) -> Option<&Profile> {
        let id = self.data.active_id.as_deref()?;
        self.data.profiles.iter().find(|p| p.id == id)
    }

    pub fn find(&self, id: &str) -> Option<&Profile> {
        self.data.profiles.iter().find(|p| p.id == id)
    }

    pub fn upsert(&mut self, profile: Profile) -> Result<(), StoreError> {
        match self.data.profiles.iter_mut().find(|p| p.id == profile.id) {
            Some(existing) => *existing = profile,
            None => self.data.profiles.push(profile),
        }
        self.save()
    }

    pub fn remove(&mut self, id: &str) -> Result<(), StoreError> {
        self.data.profiles.retain(|p| p.id != id);
        if self.data.active_id.as_deref() == Some(id) {
            self.data.active_id = self.data.profiles.first().map(|p| p.id.clone());
        }
        self.save()
    }

    pub fn set_active(&mut self, id: &str) -> Result<(), StoreError> {
        if self.find(id).is_none() {
            return Err(StoreError::new("unknown profile"));
        }
        self.data.active_id = Some(id.to_string());
        if let Some(profile) = self.data.profiles.iter_mut().find(|p| p.id == id) {
            profile.last_used_at = Some(Utc::now());
        }
        self.save()
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let tmp = path.with_extension("json.tmp");
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| StoreError::new(format!("cannot write {}: {e}", tmp.display())))?;
        file.write_all(bytes)
            .map_err(|e| StoreError::new(format!("cannot write {}: {e}", tmp.display())))?;
        file.sync_all().ok();
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&tmp, bytes)
            .map_err(|e| StoreError::new(format!("cannot write {}: {e}", tmp.display())))?;
    }
    std::fs::rename(&tmp, path)
        .map_err(|e| StoreError::new(format!("cannot replace {}: {e}", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_rejects_urls() {
        assert_eq!(
            normalize_base_url("https://music.example.com/").unwrap(),
            "https://music.example.com"
        );
        assert_eq!(
            normalize_base_url("music.example.com").unwrap(),
            "https://music.example.com"
        );
        assert_eq!(
            normalize_base_url("http://localhost:8080").unwrap(),
            "http://localhost:8080"
        );
        assert_eq!(
            normalize_base_url("http://192.168.1.10:8080").unwrap(),
            "http://192.168.1.10:8080"
        );
        assert!(normalize_base_url("http://music.example.com").is_err());
        assert!(normalize_base_url("ftp://music.example.com").is_err());
        assert!(normalize_base_url("https://user:pass@host").is_err());
        assert!(normalize_base_url("https://host/?x=1").is_err());
        assert!(normalize_base_url("   ").is_err());
    }

    #[test]
    fn profile_store_roundtrip_and_tokens_never_in_json() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ProfileStore::load(dir.path()).unwrap();
        let mut profile = Profile::new(
            "p1".to_string(),
            "https://music.example.com".to_string(),
            "Sonzeer".to_string(),
        );
        profile.user = Some(ProfileUser {
            id: "u1".to_string(),
            username: "ada".to_string(),
            display_name: "Ada".to_string(),
            email: None,
            role: "user".to_string(),
        });
        store.upsert(profile).unwrap();
        store.set_active("p1").unwrap();

        let reloaded = ProfileStore::load(dir.path()).unwrap();
        assert_eq!(reloaded.profiles().len(), 1);
        assert_eq!(reloaded.active_id(), Some("p1"));
        assert_eq!(
            reloaded.active().unwrap().user.as_ref().unwrap().username,
            "ada"
        );
        let raw = std::fs::read_to_string(ProfileStore::path_in(dir.path())).unwrap();
        assert!(!raw.contains("refresh_token"));
        assert!(!raw.contains("\"instance_password\""));
    }

    #[test]
    fn removing_active_profile_selects_another() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ProfileStore::load(dir.path()).unwrap();
        for id in ["a", "b"] {
            store
                .upsert(Profile::new(id.into(), "https://x".into(), "X".into()))
                .unwrap();
        }
        store.set_active("b").unwrap();
        store.remove("b").unwrap();
        assert_eq!(store.active_id(), Some("a"));
    }

    #[tokio::test]
    async fn memory_secret_store_namespaces() {
        let store = MemorySecretStore::new();
        let key = secret_key("p1", SECRET_REFRESH_TOKEN);
        assert!(store.get(&key).await.unwrap().is_none());
        store.set(&key, "secret").await.unwrap();
        assert_eq!(store.get(&key).await.unwrap().as_deref(), Some("secret"));
        assert!(store
            .get(&secret_key("p2", SECRET_REFRESH_TOKEN))
            .await
            .unwrap()
            .is_none());
        store.delete(&key).await.unwrap();
        assert!(store.get(&key).await.unwrap().is_none());
    }
}
