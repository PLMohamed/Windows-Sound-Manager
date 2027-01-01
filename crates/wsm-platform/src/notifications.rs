//! Device and session change notifications.
//!
//! COM callbacks never call UI code. They translate into owned values or a
//! lightweight wake-up message and leave the platform worker to re-enumerate
//! and publish a consistent snapshot.

use wsm_core::{ApplicationId, AudioDevice, DeviceId, MuteState, Volume};

use crate::sessions::{ApplicationIcon, SessionMuteRecord, SessionSnapshot};

/// Events emitted by the platform adapters after COM callbacks are translated
/// into owned domain values.
#[derive(Debug, Clone, PartialEq)]
pub enum PlatformEvent {
    /// The complete endpoint list after discovery or a hotplug notification.
    DevicesSnapshot(Vec<AudioDevice>),
    /// The complete session and application list while the applications view
    /// is tracking it.
    SessionsSnapshot(SessionSnapshot),
    /// Icons decoded for the first time, keyed by `AudioApplication::icon_key`.
    ApplicationIcons(Vec<ApplicationIcon>),
    /// The endpoint's new scalar volume and mute state after a write.
    EndpointVolumeChanged {
        device: DeviceId,
        volume: Volume,
        muted: MuteState,
    },
    /// The original sessions of `application` were muted for routing handoff;
    /// `records` carries the mute state each session had before the write.
    HandoffMuted {
        application: ApplicationId,
        records: Vec<SessionMuteRecord>,
    },
    /// The original sessions could not be muted. The route can still run, but
    /// the user may hear the application twice until they enable the
    /// "keep original output" fallback.
    HandoffMuteFailed {
        application: ApplicationId,
        message: String,
    },
    /// A platform operation failed. The UI shows this without tearing down the
    /// rest of the device list.
    PlatformError {
        operation: &'static str,
        message: String,
    },
}

/// Receiver side of the platform event stream.
pub trait PlatformEventSink: Send + Sync {
    fn publish(&self, event: PlatformEvent);
}

#[cfg(not(windows))]
pub(crate) struct NotificationGuard;

#[cfg(windows)]
pub(crate) use windows_notifications::NotificationGuard;

#[cfg(windows)]
mod windows_notifications {
    use std::sync::mpsc::Sender;

    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::{
        DEVICE_STATE, IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl,
    };
    use windows::core::PCWSTR;

    use crate::PlatformError;
    use crate::worker::WorkerMessage;

    /// Registered once per application on the platform worker thread.
    pub(crate) struct NotificationGuard {
        enumerator: IMMDeviceEnumerator,
        client: IMMNotificationClient,
    }

    impl NotificationGuard {
        pub(crate) fn register(
            enumerator: &IMMDeviceEnumerator,
            sender: Sender<WorkerMessage>,
        ) -> Result<Self, PlatformError> {
            let client: IMMNotificationClient = DeviceNotificationClient { sender }.into();

            // SAFETY: the enumerator and client are valid on this thread; the
            // guard keeps both alive and unregisters before dropping them.
            unsafe { enumerator.RegisterEndpointNotificationCallback(&client) }.map_err(
                |error| {
                    PlatformError::from_windows(
                        "IMMDeviceEnumerator::RegisterEndpointNotificationCallback",
                        error,
                    )
                },
            )?;

            Ok(Self {
                enumerator: enumerator.clone(),
                client,
            })
        }
    }

    impl Drop for NotificationGuard {
        fn drop(&mut self) {
            // SAFETY: this is the matching unregister for the registration made
            // in `register`, on the same worker thread. A failure here cannot
            // be reported meaningfully during shutdown.
            unsafe {
                let _ = self
                    .enumerator
                    .UnregisterEndpointNotificationCallback(&self.client);
            }
        }
    }

    #[windows::core::implement(IMMNotificationClient)]
    struct DeviceNotificationClient {
        sender: Sender<WorkerMessage>,
    }

    impl DeviceNotificationClient {
        fn wake_worker(&self) {
            // A full channel means the worker is gone; there is nothing useful
            // a COM callback can do about it.
            let _ = self.sender.send(WorkerMessage::Notify);
        }
    }

    impl IMMNotificationClient_Impl for DeviceNotificationClient_Impl {
        fn OnDeviceStateChanged(
            &self,
            _device_id: &PCWSTR,
            _new_state: DEVICE_STATE,
        ) -> windows::core::Result<()> {
            self.wake_worker();
            Ok(())
        }

        fn OnDeviceAdded(&self, _device_id: &PCWSTR) -> windows::core::Result<()> {
            self.wake_worker();
            Ok(())
        }

        fn OnDeviceRemoved(&self, _device_id: &PCWSTR) -> windows::core::Result<()> {
            self.wake_worker();
            Ok(())
        }

        fn OnDefaultDeviceChanged(
            &self,
            _flow: windows::Win32::Media::Audio::EDataFlow,
            _role: windows::Win32::Media::Audio::ERole,
            _default_device_id: &PCWSTR,
        ) -> windows::core::Result<()> {
            self.wake_worker();
            Ok(())
        }

        fn OnPropertyValueChanged(
            &self,
            _device_id: &PCWSTR,
            _key: &PROPERTYKEY,
        ) -> windows::core::Result<()> {
            // Property churn (friendly names, form factors, driver metadata)
            // does not need a snapshot and can arrive in bursts. Ignoring it
            // keeps the device list from re-enumerating continuously.
            Ok(())
        }
    }
}
