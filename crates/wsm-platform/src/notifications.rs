//! Device and session change notifications.

use wsm_core::{AudioDevice, DeviceId, SessionId};

/// Events emitted by the platform adapters after COM callbacks are translated
/// into owned domain values.
#[derive(Debug, Clone, PartialEq)]
pub enum PlatformEvent {
    DeviceAdded(AudioDevice),
    DeviceRemoved(DeviceId),
    DeviceStateChanged(AudioDevice),
    DefaultDeviceChanged {
        direction: wsm_core::DeviceDirection,
        device: Option<DeviceId>,
    },
    SessionAdded(SessionId),
    SessionRemoved(SessionId),
    SessionStateChanged(SessionId),
}

/// Receiver side of the platform event stream.
pub trait PlatformEventSink: Send + Sync {
    fn publish(&self, event: PlatformEvent);
}
