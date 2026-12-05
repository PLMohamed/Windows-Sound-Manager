//! Audio endpoint discovery and control.

use wsm_core::{AudioDevice, DeviceId};

use crate::PlatformError;

/// Provider boundary used by the application and tests.
pub trait DeviceProvider: Send + Sync {
    fn devices(&self) -> Result<Vec<AudioDevice>, PlatformError>;
    fn default_device(&self) -> Result<Option<AudioDevice>, PlatformError>;
}

/// Windows implementation placeholder for the first device-management phase.
#[derive(Debug, Default)]
pub struct WindowsDeviceProvider;

impl DeviceProvider for WindowsDeviceProvider {
    fn devices(&self) -> Result<Vec<AudioDevice>, PlatformError> {
        Err(PlatformError::NotImplemented(
            "WASAPI endpoint enumeration (phase 1)",
        ))
    }

    fn default_device(&self) -> Result<Option<AudioDevice>, PlatformError> {
        Err(PlatformError::NotImplemented(
            "WASAPI default endpoint lookup (phase 1)",
        ))
    }
}

/// Device endpoint operations performed by the platform adapter.
pub trait DeviceControl: Send + Sync {
    fn set_volume(&self, device: DeviceId, value: f32) -> Result<(), PlatformError>;
    fn set_muted(&self, device: DeviceId, muted: bool) -> Result<(), PlatformError>;
}
