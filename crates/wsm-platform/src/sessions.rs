//! Audio session discovery and per-application controls.

use wsm_core::{AudioApplication, AudioSession, ApplicationId, SessionId};

use crate::PlatformError;

/// Read access to the sessions currently producing audio on an endpoint.
pub trait SessionProvider: Send + Sync {
    fn applications(&self) -> Result<Vec<AudioApplication>, PlatformError>;
    fn sessions(&self) -> Result<Vec<AudioSession>, PlatformError>;
}

/// Controls a single WASAPI audio session.
pub trait SessionControl: Send + Sync {
    fn set_volume(&self, session: SessionId, value: f32) -> Result<(), PlatformError>;
    fn set_muted(&self, session: SessionId, muted: bool) -> Result<(), PlatformError>;
}

/// Placeholder until phase 2 wires `IAudioSessionManager2`.
#[derive(Debug, Default)]
pub struct WindowsSessionProvider;

impl SessionProvider for WindowsSessionProvider {
    fn applications(&self) -> Result<Vec<AudioApplication>, PlatformError> {
        Err(PlatformError::NotImplemented(
            "WASAPI session-to-application mapping (phase 2)",
        ))
    }

    fn sessions(&self) -> Result<Vec<AudioSession>, PlatformError> {
        Err(PlatformError::NotImplemented(
            "WASAPI audio session enumeration (phase 2)",
        ))
    }
}

/// Placeholder for the application-level aggregate volume used by the UI.
pub trait ApplicationControl: Send + Sync {
    fn set_application_volume(
        &self,
        application: ApplicationId,
        value: f32,
    ) -> Result<(), PlatformError>;
    fn set_application_muted(
        &self,
        application: ApplicationId,
        muted: bool,
    ) -> Result<(), PlatformError>;
}
