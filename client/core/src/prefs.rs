//! User preferences that belong to the installation rather than a profile.
//! Player queue state lives in the Tauri layer per profile; this file holds
//! appearance, playback defaults and per-playlist local shuffle.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::profiles::StoreError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MotionMode {
    #[default]
    Full,
    Reduced,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    #[default]
    Comfortable,
    Compact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum QualityPreference {
    #[default]
    Best,
    Lossless,
    HiRes,
    Cd,
}

impl QualityPreference {
    pub fn as_query(&self) -> &'static str {
        match self {
            Self::Best => "best",
            Self::Lossless => "lossless",
            Self::HiRes => "hires",
            Self::Cd => "cd",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub theme: ThemeMode,
    pub motion: MotionMode,
    pub density: Density,
    pub quality: QualityPreference,
    pub gapless: bool,
    /// Fade-out/fade-in transition applied at track boundaries, in ms.
    pub crossfade_ms: u32,
    pub scrobble: bool,
    pub cover_cache_bytes: u64,
    /// Local-only per-playlist shuffle state keyed by server playlist id.
    pub playlist_shuffle: BTreeMap<String, bool>,
    pub active_profile: Option<String>,
    pub last_search: Vec<String>,
}

pub const DEFAULT_COVER_CACHE_BYTES: u64 = 512 * 1024 * 1024;

impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            motion: MotionMode::System,
            density: Density::Comfortable,
            quality: QualityPreference::Best,
            gapless: true,
            crossfade_ms: 0,
            scrobble: true,
            cover_cache_bytes: DEFAULT_COVER_CACHE_BYTES,
            playlist_shuffle: BTreeMap::new(),
            active_profile: None,
            last_search: Vec::new(),
        }
    }
}

impl Preferences {
    pub fn path_in(dir: &Path) -> PathBuf {
        dir.join("preferences.json")
    }

    pub fn load(dir: &Path) -> Result<Self, StoreError> {
        let path = Self::path_in(dir);
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| StoreError::new(format!("preferences.json is corrupt: {e}"))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(StoreError::new(format!(
                "cannot read preferences.json: {e}"
            ))),
        }
    }

    pub fn save(&self, dir: &Path) -> Result<(), StoreError> {
        std::fs::create_dir_all(dir)
            .map_err(|e| StoreError::new(format!("cannot create config dir: {e}")))?;
        let path = Self::path_in(dir);
        let json = serde_json::to_vec_pretty(self)
            .map_err(|e| StoreError::new(format!("cannot serialize preferences: {e}")))?;
        std::fs::write(&path, json)
            .map_err(|e| StoreError::new(format!("cannot write preferences: {e}")))
    }

    pub fn playlist_shuffle(&self, playlist_id: &str) -> bool {
        self.playlist_shuffle
            .get(playlist_id)
            .copied()
            .unwrap_or(false)
    }

    pub fn set_playlist_shuffle(&mut self, playlist_id: &str, on: bool) {
        self.playlist_shuffle.insert(playlist_id.to_string(), on);
    }

    /// Merge a patch coming from the UI. Unknown keys are ignored by serde.
    pub fn apply_patch(&mut self, patch: &serde_json::Value) {
        if let Ok(updated) = serde_json::from_value::<Preferences>(merge(
            serde_json::to_value(&*self).unwrap_or_default(),
            patch.clone(),
        )) {
            *self = updated;
        }
    }
}

fn merge(mut base: serde_json::Value, patch: serde_json::Value) -> serde_json::Value {
    if let (Some(base_map), Some(patch_map)) = (base.as_object_mut(), patch.as_object()) {
        for (key, value) in patch_map {
            base_map.insert(key.clone(), value.clone());
        }
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_plan() {
        let prefs = Preferences::default();
        assert_eq!(prefs.theme, ThemeMode::System);
        assert_eq!(prefs.quality, QualityPreference::Best);
        assert!(prefs.gapless);
        assert_eq!(prefs.cover_cache_bytes, 512 * 1024 * 1024);
    }

    #[test]
    fn roundtrips_and_keeps_unknowns_out() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Preferences {
            theme: ThemeMode::Dark,
            ..Default::default()
        };
        prefs.set_playlist_shuffle("pl1", true);
        prefs.save(dir.path()).unwrap();
        let loaded = Preferences::load(dir.path()).unwrap();
        assert_eq!(loaded.theme, ThemeMode::Dark);
        assert!(loaded.playlist_shuffle("pl1"));
        assert!(!loaded.playlist_shuffle("pl2"));
    }

    #[test]
    fn patch_merges_only_known_fields() {
        let mut prefs = Preferences::default();
        prefs.apply_patch(&serde_json::json!({
            "theme": "light",
            "gapless": false,
            "unknown": 1
        }));
        assert_eq!(prefs.theme, ThemeMode::Light);
        assert!(!prefs.gapless);
        assert_eq!(prefs.quality, QualityPreference::Best);
    }
}
