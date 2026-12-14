//! WASAPI audio session discovery and per-application controls.
//!
//! COM work happens on the platform worker thread that owns the COM apartment.
//! The domain only sees owned [`wsm_core::AudioSession`] values. The pure
//! mapping helpers in this module are compiled and tested on every platform.

use std::collections::HashSet;

use wsm_core::{ApplicationId, AudioSession, SessionId, SessionState, fnv1a64};

/// Derives the stable session ID from the WASAPI instance identifier.
///
/// The instance identifier changes whenever a stream is recreated, which is
/// exactly when it should be treated as a new session.
#[must_use]
pub fn stable_session_id(instance_id: &str) -> SessionId {
    SessionId::new(fnv1a64(instance_id))
}

/// Maps a raw `AudioSessionState` value to the domain state.
#[must_use]
pub fn session_state_from_raw(raw: i32) -> SessionState {
    match raw {
        0 => SessionState::Inactive,
        1 => SessionState::Active,
        2 => SessionState::Expired,
        _ => SessionState::Unknown,
    }
}

/// Provisional application ID until identity resolution exists (task 02-02).
fn application_id_for_process(process_id: u32, is_system: bool) -> ApplicationId {
    if is_system {
        return ApplicationId::new(fnv1a64("system:sounds"));
    }
    ApplicationId::new(fnv1a64(&format!("process:{process_id}")))
}

/// Drops duplicate sessions that surface on more than one endpoint and returns
/// a deterministic order so unchanged refreshes compare equal.
fn normalize_sessions(sessions: Vec<AudioSession>) -> Vec<AudioSession> {
    let mut seen = HashSet::new();
    let mut unique: Vec<AudioSession> = sessions
        .into_iter()
        .filter(|session| seen.insert(session.id))
        .collect();

    unique.sort_by(|left, right| {
        left.application_id
            .cmp(&right.application_id)
            .then_with(|| left.device_id.cmp(&right.device_id))
            .then_with(|| left.id.cmp(&right.id))
    });
    unique
}

#[cfg(windows)]
pub(crate) use windows_sessions::WindowsSessions as SessionsBackend;

#[cfg(not(windows))]
pub(crate) use unsupported_sessions::UnsupportedSessions as SessionsBackend;

#[cfg(windows)]
mod windows_sessions {
    use std::ffi::c_void;

    use windows::Win32::Media::Audio::{
        DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionEnumerator, IAudioSessionManager2,
        IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, eRender,
    };
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
    use windows::core::{IUnknown, Interface, PWSTR};
    use wsm_core::{AudioSession, DeviceId, MuteState, ProcessId, SessionState, Volume};

    use super::{
        application_id_for_process, normalize_sessions, session_state_from_raw, stable_session_id,
    };
    use crate::PlatformError;
    use crate::devices::stable_device_id;

    /// Owns the COM objects needed to enumerate sessions on render endpoints.
    ///
    /// The backend keeps its own device enumerator so session discovery does
    /// not depend on the device snapshot's cache; both live on the platform
    /// worker thread.
    pub(crate) struct WindowsSessions {
        enumerator: IMMDeviceEnumerator,
    }

    impl WindowsSessions {
        pub(crate) fn new() -> Result<Self, PlatformError> {
            // SAFETY: COM is initialized on the platform worker thread before
            // this call, and the enumerator stays on this thread.
            let enumerator: IMMDeviceEnumerator =
                unsafe { CoCreateInstance(&MMDeviceEnumerator, None::<&IUnknown>, CLSCTX_ALL) }
                    .map_err(|error| {
                        PlatformError::from_windows("CoCreateInstance(MMDeviceEnumerator)", error)
                    })?;

            Ok(Self { enumerator })
        }

        pub(crate) fn enumerate(&mut self) -> Result<Vec<AudioSession>, PlatformError> {
            // Only active render endpoints can own a playing session. Inactive
            // endpoints have nothing to report and activating them can wake
            // stale drivers.
            let collection = unsafe {
                self.enumerator
                    .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            }
            .map_err(|error| {
                PlatformError::from_windows("IMMDeviceEnumerator::EnumAudioEndpoints", error)
            })?;

            let count = unsafe { collection.GetCount() }.map_err(|error| {
                PlatformError::from_windows("IMMDeviceCollection::GetCount", error)
            })?;

            let mut sessions = Vec::new();
            for index in 0..count {
                let device: IMMDevice = match unsafe { collection.Item(index) } {
                    Ok(device) => device,
                    Err(error) => {
                        tracing::warn!(%error, index, "skipping audio endpoint for sessions");
                        continue;
                    }
                };

                let endpoint_id = match endpoint_id(&device) {
                    Ok(id) => id,
                    Err(error) => {
                        tracing::warn!(%error, index, "skipping endpoint without an id");
                        continue;
                    }
                };
                let device_id = stable_device_id(&endpoint_id);

                match endpoint_sessions(&device, device_id) {
                    Ok(mut found) => sessions.append(&mut found),
                    Err(error) => {
                        tracing::warn!(%error, %device_id, "skipping endpoint sessions");
                    }
                }
            }

            Ok(normalize_sessions(sessions))
        }
    }

    fn endpoint_sessions(
        device: &IMMDevice,
        device_id: DeviceId,
    ) -> Result<Vec<AudioSession>, PlatformError> {
        // SAFETY: the device is valid on the platform worker thread.
        let manager: IAudioSessionManager2 =
            unsafe { device.Activate(CLSCTX_ALL, None) }.map_err(|error| {
                PlatformError::from_windows("IMMDevice::Activate(IAudioSessionManager2)", error)
            })?;

        // SAFETY: the manager is live on this thread; the enumerator is
        // released when it goes out of scope.
        let enumerator: IAudioSessionEnumerator = unsafe { manager.GetSessionEnumerator() }
            .map_err(|error| {
                PlatformError::from_windows("IAudioSessionManager2::GetSessionEnumerator", error)
            })?;

        // SAFETY: the enumerator is live on this thread.
        let count = unsafe { enumerator.GetCount() }.map_err(|error| {
            PlatformError::from_windows("IAudioSessionEnumerator::GetCount", error)
        })?;

        let mut sessions = Vec::new();
        for index in 0..count {
            match read_session(&enumerator, index, device_id) {
                Ok(Some(session)) => sessions.push(session),
                Ok(None) => {
                    tracing::trace!(index, "skipping expired audio session");
                }
                Err(error) => {
                    tracing::warn!(%error, index, "skipping audio session");
                }
            }
        }

        Ok(sessions)
    }

    /// Returns `Ok(None)` for expired sessions, which Windows keeps in the
    /// enumerator until every reference is released.
    fn read_session(
        enumerator: &IAudioSessionEnumerator,
        index: i32,
        device_id: DeviceId,
    ) -> Result<Option<AudioSession>, PlatformError> {
        // SAFETY: `index` is within the reported count and the enumerator is
        // live on this thread.
        let control = unsafe { enumerator.GetSession(index) }.map_err(|error| {
            PlatformError::from_windows("IAudioSessionEnumerator::GetSession", error)
        })?;

        // SAFETY: the control object is live on this thread.
        let state = unsafe { control.GetState() }
            .map(|state| session_state_from_raw(state.0))
            .map_err(|error| {
                PlatformError::from_windows("IAudioSessionControl::GetState", error)
            })?;

        if state == SessionState::Expired {
            return Ok(None);
        }

        let control2: IAudioSessionControl2 = control.cast().map_err(|error| {
            PlatformError::from_windows("IAudioSessionControl::cast(IAudioSessionControl2)", error)
        })?;

        // SAFETY: the control object is live on this thread.
        let process_id = unsafe { control2.GetProcessId() }.map_err(|error| {
            PlatformError::from_windows("IAudioSessionControl2::GetProcessId", error)
        })?;

        // `S_OK` means system sounds; `S_FALSE` means a regular application.
        // SAFETY: the control object is live on this thread.
        let is_system = unsafe { control2.IsSystemSoundsSession() }.0 == 0;

        // SAFETY: both getters return a CoTaskMem-allocated NUL-terminated
        // string owned by the caller; `take_wide` copies and frees it once.
        let session_identifier = take_wide(
            unsafe { control2.GetSessionIdentifier() }.map_err(|error| {
                PlatformError::from_windows("IAudioSessionControl2::GetSessionIdentifier", error)
            })?,
            "decode session identifier",
        )?;
        let instance_id = take_wide(
            unsafe { control2.GetSessionInstanceIdentifier() }.map_err(|error| {
                PlatformError::from_windows(
                    "IAudioSessionControl2::GetSessionInstanceIdentifier",
                    error,
                )
            })?,
            "decode session instance identifier",
        )?;

        let (volume, mute) = read_session_level(&control);
        let id = stable_session_id(&instance_id);

        Ok(Some(AudioSession {
            id,
            application_id: application_id_for_process(process_id, is_system),
            device_id,
            state,
            volume,
            mute,
            process_id: ProcessId::new(process_id),
            session_identifier,
            instance_id,
            is_system,
        }))
    }

    fn read_session_level(
        control: &windows::Win32::Media::Audio::IAudioSessionControl,
    ) -> (Volume, MuteState) {
        let Ok(simple) = control.cast::<ISimpleAudioVolume>() else {
            return (Volume::UNITY, MuteState::Unmuted);
        };

        // SAFETY: the session control is live on this thread.
        let volume = unsafe { simple.GetMasterVolume() }
            .map(Volume::clamped)
            .unwrap_or(Volume::UNITY);
        // SAFETY: the same live session control is used.
        let muted = unsafe { simple.GetMute() }
            .map(|value| value.as_bool())
            .unwrap_or(false);

        (
            volume,
            if muted {
                MuteState::Muted
            } else {
                MuteState::Unmuted
            },
        )
    }

    fn endpoint_id(device: &IMMDevice) -> Result<String, PlatformError> {
        // SAFETY: the device is valid; `GetId` returns a CoTaskMem-allocated
        // NUL-terminated UTF-16 string owned by the caller.
        let value = unsafe { device.GetId() }
            .map_err(|error| PlatformError::from_windows("IMMDevice::GetId", error))?;

        // SAFETY: the pointer was allocated by `GetId` and is NUL-terminated.
        let converted = unsafe { value.to_string() };
        unsafe { CoTaskMemFree(Some(value.as_ptr().cast::<c_void>().cast_const())) };

        converted.map_err(|_| PlatformError::WindowsApi {
            operation: "decode endpoint id",
            code: 0,
        })
    }

    fn take_wide(value: PWSTR, operation: &'static str) -> Result<String, PlatformError> {
        // SAFETY: `value` is a CoTaskMem-allocated NUL-terminated UTF-16
        // string owned by the caller; copy it and free it exactly once.
        let converted = unsafe { value.to_string() };
        unsafe { CoTaskMemFree(Some(value.as_ptr().cast::<c_void>().cast_const())) };
        converted.map_err(|_| PlatformError::WindowsApi { operation, code: 0 })
    }
}

#[cfg(not(windows))]
mod unsupported_sessions {
    use wsm_core::AudioSession;

    use crate::PlatformError;

    pub(crate) struct UnsupportedSessions;

    impl UnsupportedSessions {
        pub(crate) fn new() -> Result<Self, PlatformError> {
            Ok(Self)
        }

        pub(crate) fn enumerate(&mut self) -> Result<Vec<AudioSession>, PlatformError> {
            Err(PlatformError::Unsupported(
                "WASAPI session discovery is only available on Windows",
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{normalize_sessions, session_state_from_raw, stable_session_id};
    use wsm_core::{
        ApplicationId, AudioSession, DeviceId, MuteState, ProcessId, SessionState, Volume,
    };

    fn session(id: u64, app: u64) -> AudioSession {
        AudioSession {
            id: wsm_core::SessionId::new(id),
            application_id: ApplicationId::new(app),
            device_id: DeviceId::new(1),
            state: SessionState::Active,
            volume: Volume::UNITY,
            mute: MuteState::Unmuted,
            process_id: ProcessId::new(10),
            session_identifier: format!("session-{id}"),
            instance_id: format!("instance-{id}"),
            is_system: false,
        }
    }

    #[test]
    fn session_ids_are_stable_and_distinct() {
        assert_eq!(
            stable_session_id("instance-a"),
            stable_session_id("instance-a")
        );
        assert_ne!(
            stable_session_id("instance-a"),
            stable_session_id("instance-b")
        );
    }

    #[test]
    fn maps_session_states() {
        assert_eq!(session_state_from_raw(0), SessionState::Inactive);
        assert_eq!(session_state_from_raw(1), SessionState::Active);
        assert_eq!(session_state_from_raw(2), SessionState::Expired);
        assert_eq!(session_state_from_raw(99), SessionState::Unknown);
    }

    #[test]
    fn deduplicates_and_sorts_sessions() {
        let sessions = vec![session(2, 30), session(1, 20), session(2, 30)];
        let normalized = normalize_sessions(sessions);

        assert_eq!(normalized.len(), 2);
        assert_eq!(normalized[0].application_id, ApplicationId::new(20));
        assert_eq!(normalized[1].application_id, ApplicationId::new(30));
    }
}
