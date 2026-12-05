//! Application settings stored as TOML.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::StoreError;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    pub schema_version: u32,
    pub theme: ThemePreference,
    pub start_minimized: bool,
    pub restore_last_profile: bool,
    /// Requested output buffer size in milliseconds.
    pub buffer_ms: u32,
    /// Start the audio engine automatically when a route exists.
    pub auto_start_engine: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            schema_version: 1,
            theme: ThemePreference::System,
            start_minimized: false,
            restore_last_profile: true,
            buffer_ms: 20,
            auto_start_engine: true,
        }
    }
}

/// Reads and writes the settings file. The store never guesses values: a
/// missing file yields defaults, while malformed TOML is reported.
#[derive(Debug, Clone)]
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// `%APPDATA%\WindowsSoundManager\settings.toml` on Windows, with an XDG
    /// fallback for development on other platforms.
    #[must_use]
    pub fn default_location() -> Self {
        Self::new(settings_dir().join("settings.toml"))
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<AppSettings, StoreError> {
        if !self.path.exists() {
            return Ok(AppSettings::default());
        }

        let text = std::fs::read_to_string(&self.path).map_err(|source| StoreError::Read {
            path: self.path.clone(),
            source,
        })?;

        toml::from_str(&text).map_err(|source| StoreError::Parse {
            path: self.path.clone(),
            source,
        })
    }

    pub fn save(&self, settings: &AppSettings) -> Result<(), StoreError> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| StoreError::Write {
                path: parent.to_path_buf(),
                source,
            })?;
        }

        let text = toml::to_string_pretty(settings)?;
        std::fs::write(&self.path, text).map_err(|source| StoreError::Write {
            path: self.path.clone(),
            source,
        })
    }
}

fn settings_dir() -> PathBuf {
    if let Some(app_data) = std::env::var_os("APPDATA") {
        return PathBuf::from(app_data).join("WindowsSoundManager");
    }
    if let Some(config_home) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(config_home).join("windows-sound-manager");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".config/windows-sound-manager");
    }
    PathBuf::from(".")
}

#[cfg(test)]
mod tests {
    use super::{AppSettings, SettingsStore, ThemePreference};

    fn temporary_store() -> SettingsStore {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        SettingsStore::new(
            std::env::temp_dir().join(format!("wsm-settings-{unique}/settings.toml")),
        )
    }

    #[test]
    fn missing_file_returns_defaults() {
        let store = temporary_store();
        assert_eq!(store.load().unwrap(), AppSettings::default());
    }

    #[test]
    fn round_trips_settings() {
        let store = temporary_store();
        let settings = AppSettings {
            theme: ThemePreference::Dark,
            buffer_ms: 32,
            start_minimized: true,
            ..AppSettings::default()
        };

        store.save(&settings).unwrap();
        assert_eq!(store.load().unwrap(), settings);

        let _ = std::fs::remove_dir_all(store.path().parent().unwrap());
    }

    #[test]
    fn reports_malformed_toml() {
        let store = temporary_store();
        std::fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        std::fs::write(store.path(), "not = [valid").unwrap();

        assert!(store.load().is_err());
        let _ = std::fs::remove_dir_all(store.path().parent().unwrap());
    }
}
