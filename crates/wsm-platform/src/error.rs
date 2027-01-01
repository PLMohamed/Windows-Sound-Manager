//! Platform adapter errors.

use wsm_core::{ApplicationId, DeviceId, SessionId};

#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    #[error("COM initialization failed with HRESULT 0x{0:08X}")]
    ComInitialization(i32),

    #[error("{operation} failed with HRESULT 0x{code:08X}")]
    WindowsApi { operation: &'static str, code: i32 },

    #[error("device not found: {0}")]
    DeviceNotFound(DeviceId),

    #[error("application not found: {0}")]
    ApplicationNotFound(ApplicationId),

    #[error("audio session not found: {0}")]
    SessionNotFound(SessionId),

    #[error("the platform worker is not running")]
    WorkerUnavailable,

    #[error("failed to start the platform worker: {0}")]
    WorkerStart(String),

    #[error("the requested operation is not implemented yet: {0}")]
    NotImplemented(&'static str),

    #[error("platform unsupported on {0}")]
    Unsupported(&'static str),
}

impl PlatformError {
    /// Maps a `windows` crate error to a typed platform error while keeping the
    /// HRESULT code and the operation that produced it.
    #[cfg(windows)]
    pub(crate) fn from_windows(operation: &'static str, error: windows::core::Error) -> Self {
        Self::WindowsApi {
            operation,
            code: error.code().0,
        }
    }
}
