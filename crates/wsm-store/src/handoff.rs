//! Crash-safe record of session mute states changed by routing handoff.
//!
//! While an application is routed, its original Windows session is muted so
//! the user hears the software-routed output once. If the application crashes
//! before it can restore the original mute state, the next start reconciles
//! the recorded sessions from this file and restores what was there before.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use wsm_core::{ApplicationId, SessionId};

use crate::StoreError;
use crate::atomic::write_atomic;

/// Schema version written by this build.
pub const HANDOFF_SCHEMA_VERSION: u32 = 1;

/// Original mute state of one session muted for routing handoff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedSessionMute {
    pub application: ApplicationId,
    pub session: SessionId,
    pub muted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HandoffFile {
    schema_version: u32,
    #[serde(default)]
    sessions: Vec<RecordedSessionMute>,
}

/// Recorded session mutes plus an optional warning when the file could not be
/// read or used an unsupported schema.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadedHandoffs {
    pub sessions: Vec<RecordedSessionMute>,
    pub warning: Option<String>,
}

/// Reads and writes `handoffs.toml`.
#[derive(Debug, Clone)]
pub struct HandoffStore {
    path: PathBuf,
}

impl HandoffStore {
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// `%APPDATA%\WindowsSoundManager\handoffs.toml`, with an XDG fallback
    /// for development on other platforms.
    #[must_use]
    pub fn default_location() -> Self {
        Self::new(default_dir().join("handoffs.toml"))
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<Vec<RecordedSessionMute>, StoreError> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }

        let text = std::fs::read_to_string(&self.path).map_err(|source| StoreError::Read {
            path: self.path.clone(),
            source,
        })?;
        let file: HandoffFile = toml::from_str(&text).map_err(|source| StoreError::Parse {
            path: self.path.clone(),
            source,
        })?;
        if file.schema_version != HANDOFF_SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchema {
                path: self.path.clone(),
                found: file.schema_version,
                supported: HANDOFF_SCHEMA_VERSION,
            });
        }
        Ok(file.sessions)
    }

    /// Returns recorded mutes, or no records plus a warning when the file is
    /// corrupt or from a future version. Never blocks application startup.
    #[must_use]
    pub fn load_or_default(&self) -> LoadedHandoffs {
        match self.load() {
            Ok(sessions) => LoadedHandoffs {
                sessions,
                warning: None,
            },
            Err(error) => LoadedHandoffs {
                sessions: Vec::new(),
                warning: Some(format!(
                    "Recorded routing session state could not be read: {error}"
                )),
            },
        }
    }

    /// Persists the currently muted session records atomically.
    pub fn save(&self, sessions: &[RecordedSessionMute]) -> Result<(), StoreError> {
        let file = HandoffFile {
            schema_version: HANDOFF_SCHEMA_VERSION,
            sessions: sessions.to_vec(),
        };
        let text = toml::to_string_pretty(&file)?;
        write_atomic(&self.path, text.as_bytes())
    }
}

fn default_dir() -> PathBuf {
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
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::{HandoffStore, RecordedSessionMute};
    use wsm_core::{ApplicationId, SessionId};

    fn temporary_store() -> HandoffStore {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
        let directory = format!("wsm-handoff-{}-{unique}-{sequence}", std::process::id());
        HandoffStore::new(std::env::temp_dir().join(directory).join("handoffs.toml"))
    }

    #[test]
    fn missing_file_returns_no_records() {
        let store = temporary_store();
        let loaded = store.load_or_default();
        assert!(loaded.sessions.is_empty());
        assert!(loaded.warning.is_none());
    }

    #[test]
    fn round_trips_recorded_session_mutes() {
        let store = temporary_store();
        let records = vec![
            RecordedSessionMute {
                application: ApplicationId::new(7),
                session: SessionId::new(10),
                muted: true,
            },
            RecordedSessionMute {
                application: ApplicationId::new(7),
                session: SessionId::new(11),
                muted: false,
            },
        ];
        store.save(&records).unwrap();
        assert_eq!(store.load().unwrap(), records);

        store.save(&[]).unwrap();
        assert!(store.load().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(store.path().parent().unwrap());
    }

    #[test]
    fn corrupt_file_yields_warning_not_failure() {
        let store = temporary_store();
        std::fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        std::fs::write(store.path(), "sessions = [broken").unwrap();

        let loaded = store.load_or_default();
        assert!(loaded.sessions.is_empty());
        assert!(loaded.warning.is_some());
        let _ = std::fs::remove_dir_all(store.path().parent().unwrap());
    }
}
