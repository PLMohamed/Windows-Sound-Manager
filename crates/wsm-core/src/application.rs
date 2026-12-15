//! Applications and their audio sessions.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{ApplicationId, DeviceId, MuteState, SessionId, Volume};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ProcessId(u32);

impl ProcessId {
    #[must_use]
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl From<u32> for ProcessId {
    fn from(value: u32) -> Self {
        Self::new(value)
    }
}

/// How an audio-producing process is identified to the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppIdentity {
    Executable { name: String, path: PathBuf },
    Packaged { display_name: String, aumid: String },
    System { name: String },
    Unknown,
}

impl AppIdentity {
    #[must_use]
    pub fn display_name(&self) -> &str {
        match self {
            Self::Executable { name, .. }
            | Self::Packaged {
                display_name: name, ..
            }
            | Self::System { name } => name,
            Self::Unknown => "Unknown application",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioApplication {
    pub id: ApplicationId,
    pub process_id: ProcessId,
    pub identity: AppIdentity,
    pub is_system: bool,
    pub icon_key: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionState {
    Active,
    Inactive,
    Expired,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioSession {
    pub id: SessionId,
    pub application_id: ApplicationId,
    pub device_id: DeviceId,
    pub state: SessionState,
    pub volume: Volume,
    pub mute: MuteState,
    /// Process that owns the session; `0` for the system-sounds session.
    pub process_id: ProcessId,
    /// WASAPI session identifier, shared by sessions of the same stream.
    pub session_identifier: String,
    /// WASAPI session instance identifier; the stable key for updates.
    pub instance_id: String,
    /// True for the Windows system-sounds session.
    pub is_system: bool,
}

impl AudioSession {
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.state == SessionState::Active
    }
}
