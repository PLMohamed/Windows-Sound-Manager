//! WASAPI audio session discovery, application identity, and icons.
//!
//! COM and shell work happens on the platform worker thread that owns the COM
//! apartment. The domain only sees owned [`wsm_core`] values; icons are passed
//! as raw BGRA pixels and turned into GPU images by the UI crate.
//!
//! The pure helpers in this module are compiled and tested on every platform.

use std::collections::HashSet;
use std::path::Path;

use wsm_core::{
    AppIdentity, ApplicationId, AudioApplication, AudioSession, SessionId, SessionState, fnv1a64,
};

/// A decoded application icon, in BGRA order and top-down rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppIcon {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// An icon keyed by the application's stable icon path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplicationIcon {
    pub key: String,
    pub icon: AppIcon,
}

/// Everything the applications view needs from one enumeration.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionSnapshot {
    pub sessions: Vec<AudioSession>,
    pub applications: Vec<AudioApplication>,
}

/// One enumeration result, including icons extracted for the first time.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SessionEnumeration {
    pub snapshot: SessionSnapshot,
    pub icons: Vec<ApplicationIcon>,
}

/// Original mute state of one session muted for routing handoff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionMuteRecord {
    pub session: SessionId,
    pub muted: bool,
}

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

/// The stable key an application identity is hashed from.
///
/// Paths are lowercased because Windows compares executable paths
/// case-insensitively; an AUMID is already a stable package identifier.
#[must_use]
pub fn identity_key(identity: &AppIdentity) -> Option<String> {
    match identity {
        AppIdentity::Executable { path, .. } => {
            Some(format!("path:{}", path.to_string_lossy().to_lowercase()))
        }
        AppIdentity::Packaged { aumid, .. } => Some(format!("aumid:{}", aumid.to_lowercase())),
        AppIdentity::System { .. } => Some("system:sounds".to_owned()),
        AppIdentity::Unknown => None,
    }
}

/// Stable application ID for an identity, or `None` for unknown processes.
#[must_use]
pub fn stable_application_id(identity: &AppIdentity) -> Option<ApplicationId> {
    identity_key(identity).map(|key| ApplicationId::new(fnv1a64(&key)))
}

/// Fallback display name taken from the executable file stem.
#[must_use]
pub fn executable_stem(path: &Path) -> Option<String> {
    let file = path.file_name()?.to_string_lossy();
    let stem = file
        .rsplit_once('.')
        .map_or(file.as_ref(), |(stem, _)| stem);

    (!stem.is_empty()).then(|| stem.to_owned())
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
    use super::SessionMuteRecord;
    use std::collections::{HashMap, HashSet};
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::path::PathBuf;
    use std::ptr;
    use std::sync::mpsc::Sender;

    use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE};
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, HDC, HGDIOBJ, RGBQUAD, SelectObject,
    };
    use windows::Win32::Media::Audio::{
        AudioSessionDisconnectReason, AudioSessionState, DEVICE_STATE_ACTIVE, IAudioSessionControl,
        IAudioSessionControl2, IAudioSessionEnumerator, IAudioSessionEvents,
        IAudioSessionEvents_Impl, IAudioSessionManager2, IAudioSessionNotification,
        IAudioSessionNotification_Impl, IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume,
        MMDeviceEnumerator, eRender,
    };
    use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::Shell::{
        SHFILEINFOW, SHGFI_DISPLAYNAME, SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{DI_NORMAL, DestroyIcon, DrawIconEx, HICON};
    use windows::core::{GUID, IUnknown, Interface, PCWSTR, PWSTR, Ref};
    use wsm_core::{
        AppIdentity, ApplicationId, AudioApplication, AudioSession, DeviceId, MuteState, ProcessId,
        SessionId, SessionState, Volume, fnv1a64,
    };

    use super::{
        AppIcon, ApplicationIcon, SessionEnumeration, SessionSnapshot, executable_stem,
        normalize_sessions, session_state_from_raw, stable_application_id, stable_session_id,
    };
    use crate::PlatformError;
    use crate::devices::stable_device_id;
    use crate::worker::WorkerMessage;

    /// Size of a decoded icon in pixels. 32px covers a 24px display slot at up
    /// to 133% scaling, and downscaling stays sharp at 200%.
    const ICON_SIZE: i32 = 32;

    /// A resolved process identity and the icon source it was derived from.
    struct ProcessIdentity {
        application_id: ApplicationId,
        identity: AppIdentity,
        executable: Option<String>,
    }

    /// Owns the COM objects and caches needed to enumerate sessions.
    ///
    /// The backend keeps its own device enumerator so session discovery does
    /// not depend on the device snapshot's cache; both live on the platform
    /// worker thread.
    pub(crate) struct WindowsSessions {
        enumerator: IMMDeviceEnumerator,
        /// Identity cache keyed by process ID; pruned when a process stops
        /// appearing in the session list.
        processes: HashMap<u32, ProcessIdentity>,
        /// Icon cache keyed by executable path. A failed extraction is cached
        /// as `None` so protected processes are not probed every second.
        icons: HashMap<String, Option<AppIcon>>,
        /// Session managers that hold a notification registration.
        managers: HashMap<DeviceId, IAudioSessionManager2>,
        /// Per-session event handlers, kept alive so Windows can call them.
        registered: HashMap<SessionId, SessionRegistration>,
        /// Which application owns each registered session.
        session_owners: HashMap<SessionId, ApplicationId>,
        notification: IAudioSessionNotification,
        sender: Sender<WorkerMessage>,
    }

    /// The session control used for writes, plus the event handler when
    /// registration succeeded. Keeping the control lets volume and mute writes
    /// work even if Windows refuses event registration for that session.
    struct SessionRegistration {
        control: IAudioSessionControl2,
        events: Option<IAudioSessionEvents>,
    }

    impl WindowsSessions {
        pub(crate) fn new(sender: Sender<WorkerMessage>) -> Result<Self, PlatformError> {
            // SAFETY: COM is initialized on the platform worker thread before
            // this call, and the enumerator stays on this thread.
            let enumerator: IMMDeviceEnumerator =
                unsafe { CoCreateInstance(&MMDeviceEnumerator, None::<&IUnknown>, CLSCTX_ALL) }
                    .map_err(|error| {
                        PlatformError::from_windows("CoCreateInstance(MMDeviceEnumerator)", error)
                    })?;

            let notification: IAudioSessionNotification = NewSessionNotification {
                sender: sender.clone(),
            }
            .into();

            Ok(Self {
                enumerator,
                processes: HashMap::new(),
                icons: HashMap::new(),
                managers: HashMap::new(),
                registered: HashMap::new(),
                session_owners: HashMap::new(),
                notification,
                sender,
            })
        }

        pub(crate) fn enumerate(&mut self) -> Result<SessionEnumeration, PlatformError> {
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

            let mut raw_entries = Vec::new();
            let mut active_managers = HashMap::new();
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
                    Ok((manager, mut found)) => {
                        active_managers.insert(device_id, manager);
                        raw_entries.append(&mut found);
                    }
                    Err(error) => {
                        tracing::warn!(%error, %device_id, "skipping endpoint sessions");
                    }
                }
            }

            self.sync_managers(active_managers);
            let raw_sessions = self.sync_session_events(raw_entries);

            let visible: HashSet<u32> = raw_sessions
                .iter()
                .map(|session| session.process_id)
                .collect();
            self.processes
                .retain(|process_id, _| visible.contains(process_id));
            for process_id in &visible {
                self.processes
                    .entry(*process_id)
                    .or_insert_with(|| resolve_process(*process_id));
            }

            let mut sessions = Vec::with_capacity(raw_sessions.len());
            for raw in raw_sessions {
                let resolved = &self.processes[&raw.process_id];
                let application_id = if raw.is_system {
                    ApplicationId::new(fnv1a64("system:sounds"))
                } else {
                    resolved.application_id
                };

                sessions.push(AudioSession {
                    id: raw.id,
                    application_id,
                    device_id: raw.device_id,
                    state: raw.state,
                    volume: raw.volume,
                    mute: raw.mute,
                    process_id: ProcessId::new(raw.process_id),
                    session_identifier: raw.session_identifier,
                    instance_id: raw.instance_id,
                    is_system: raw.is_system,
                });
            }
            let sessions = normalize_sessions(sessions);
            self.session_owners = sessions
                .iter()
                .map(|session| (session.id, session.application_id))
                .collect();

            let mut applications = Vec::new();
            let mut seen_applications = HashSet::new();
            let mut icons = Vec::new();
            for session in &sessions {
                if !seen_applications.insert(session.application_id) {
                    continue;
                }

                let resolved = self
                    .processes
                    .get(&session.process_id.get())
                    .filter(|_| !session.is_system);

                let (identity, executable) = match resolved {
                    Some(resolved) => (resolved.identity.clone(), resolved.executable.clone()),
                    None => (system_identity(), None),
                };
                let icon_key = executable.as_deref().map(str::to_lowercase);
                if let Some(path) = &executable {
                    self.extract_icon(path, &mut icons);
                }

                applications.push(AudioApplication {
                    id: session.application_id,
                    process_id: session.process_id,
                    identity,
                    is_system: session.is_system,
                    icon_key,
                });
            }

            applications.sort_by(|left, right| {
                left.identity
                    .display_name()
                    .to_lowercase()
                    .cmp(&right.identity.display_name().to_lowercase())
                    .then_with(|| left.id.cmp(&right.id))
            });

            Ok(SessionEnumeration {
                snapshot: SessionSnapshot {
                    sessions,
                    applications,
                },
                icons,
            })
        }

        /// Extracts and caches the icon for `path`, emitting it only the first
        /// time it is decoded.
        fn extract_icon(&mut self, path: &str, icons: &mut Vec<ApplicationIcon>) {
            let key = path.to_lowercase();
            if self.icons.contains_key(&key) {
                return;
            }

            let icon = icon_from_path(path);
            if let Some(icon) = &icon {
                icons.push(ApplicationIcon {
                    key: key.clone(),
                    icon: icon.clone(),
                });
            }
            self.icons.insert(key, icon);
        }

        /// Keeps `IAudioSessionNotification` registered on every active
        /// endpoint's session manager and drops registrations for endpoints
        /// that disappeared.
        fn sync_managers(&mut self, active: HashMap<DeviceId, IAudioSessionManager2>) {
            let stale: Vec<DeviceId> = self
                .managers
                .keys()
                .filter(|device_id| !active.contains_key(device_id))
                .copied()
                .collect();
            for device_id in stale {
                if let Some(manager) = self.managers.remove(&device_id) {
                    // SAFETY: the matching registration was made below on this
                    // same worker thread.
                    unsafe {
                        let _ = manager.UnregisterSessionNotification(&self.notification);
                    }
                }
            }

            for (device_id, manager) in active {
                if self.managers.contains_key(&device_id) {
                    continue;
                }

                // SAFETY: the manager is live on this thread. A failed
                // registration only costs push updates; the timer still polls.
                match unsafe { manager.RegisterSessionNotification(&self.notification) } {
                    Ok(()) => {
                        self.managers.insert(device_id, manager);
                    }
                    Err(error) => {
                        tracing::warn!(
                            %error,
                            %device_id,
                            "session notification registration failed"
                        );
                    }
                }
            }
        }

        /// Registers `IAudioSessionEvents` on new sessions, unregisters ended
        /// ones, and returns the raw sessions for snapshot building.
        fn sync_session_events(
            &mut self,
            entries: Vec<(RawSession, IAudioSessionControl2)>,
        ) -> Vec<RawSession> {
            let present: HashSet<SessionId> =
                entries.iter().map(|(session, _)| session.id).collect();
            let stale: Vec<SessionId> = self
                .registered
                .keys()
                .filter(|session_id| !present.contains(session_id))
                .copied()
                .collect();
            for session_id in stale {
                if let Some(registration) = self.registered.remove(&session_id)
                    && let Some(events) = &registration.events
                {
                    // SAFETY: this is the matching unregister for the
                    // registration made below, on the same worker thread.
                    unsafe {
                        let _ = registration
                            .control
                            .UnregisterAudioSessionNotification(events);
                    }
                }
            }

            let mut raws = Vec::with_capacity(entries.len());
            for (raw, control) in entries {
                if !self.registered.contains_key(&raw.id) {
                    let events: IAudioSessionEvents = SessionEvents {
                        sender: self.sender.clone(),
                    }
                    .into();

                    // SAFETY: the session control is live on this thread and
                    // the registration is kept alive in `self.registered`
                    // until it is unregistered above.
                    let events = match unsafe { control.RegisterAudioSessionNotification(&events) }
                    {
                        Ok(()) => Some(events),
                        Err(error) => {
                            tracing::warn!(%error, "session event registration failed");
                            None
                        }
                    };
                    self.registered
                        .insert(raw.id, SessionRegistration { control, events });
                }
                raws.push(raw);
            }
            raws
        }

        /// Sets the scalar volume of every live session owned by `application`.
        pub(crate) fn set_application_volume(
            &mut self,
            application: ApplicationId,
            volume: Volume,
        ) -> Result<(), PlatformError> {
            self.apply_to_application(
                application,
                "ISimpleAudioVolume::SetMasterVolume",
                |simple| {
                    // SAFETY: a null event context is valid for this call; the
                    // interface came from a session control on this thread.
                    unsafe { simple.SetMasterVolume(volume.value(), ptr::null()) }
                },
            )
        }

        /// Sets the mute state of every live session owned by `application`.
        pub(crate) fn set_application_muted(
            &mut self,
            application: ApplicationId,
            muted: bool,
        ) -> Result<(), PlatformError> {
            self.apply_to_application(application, "ISimpleAudioVolume::SetMute", |simple| {
                // SAFETY: a null event context is valid for this call; the
                // interface came from a session control on this thread.
                unsafe { simple.SetMute(muted, ptr::null()) }
            })
        }

        /// Mutes every live, non-system session of `application` and returns
        /// the mute state each session had before the write, so the controller
        /// can restore it exactly.
        ///
        /// If a write fails, sessions already changed during this call are
        /// restored before the error is returned.
        pub(crate) fn mute_application_for_handoff(
            &mut self,
            application: ApplicationId,
        ) -> Result<Vec<SessionMuteRecord>, PlatformError> {
            let targets: Vec<SessionId> = self
                .session_owners
                .iter()
                .filter(|(_, owner)| **owner == application)
                .map(|(session_id, _)| *session_id)
                .collect();
            if targets.is_empty() {
                return Err(PlatformError::ApplicationNotFound(application));
            }

            let mut records = Vec::new();
            let mut changed = Vec::new();
            let mut any_owned = false;

            for session_id in targets {
                let Some(registration) = self.registered.get(&session_id) else {
                    continue;
                };
                // SAFETY: the control object is live on the worker thread.
                if unsafe { registration.control.IsSystemSoundsSession() }.0 == 0 {
                    // System sounds are never muted by routing.
                    continue;
                }
                any_owned = true;
                let Ok(simple) = registration.control.cast::<ISimpleAudioVolume>() else {
                    continue;
                };
                // SAFETY: the interface came from a session control on this
                // thread and the event context may be null.
                let original = match unsafe { simple.GetMute() } {
                    Ok(value) => value.as_bool(),
                    Err(error) => {
                        restore_sessions(self, &changed);
                        return Err(PlatformError::from_windows(
                            "ISimpleAudioVolume::GetMute",
                            error,
                        ));
                    }
                };

                if original {
                    records.push(SessionMuteRecord {
                        session: session_id,
                        muted: true,
                    });
                    continue;
                }

                // SAFETY: as above; a null event context is valid.
                match unsafe { simple.SetMute(true, ptr::null()) } {
                    Ok(()) => {
                        records.push(SessionMuteRecord {
                            session: session_id,
                            muted: false,
                        });
                        changed.push(session_id);
                    }
                    Err(error) => {
                        restore_sessions(self, &changed);
                        return Err(PlatformError::from_windows(
                            "ISimpleAudioVolume::SetMute",
                            error,
                        ));
                    }
                }
            }

            if !any_owned {
                return Err(PlatformError::ApplicationNotFound(application));
            }
            Ok(records)
        }

        /// Sets the mute state of one session, used to restore a handoff.
        pub(crate) fn set_session_muted(
            &mut self,
            session: SessionId,
            muted: bool,
        ) -> Result<(), PlatformError> {
            let Some(registration) = self.registered.get(&session) else {
                return Err(PlatformError::SessionNotFound(session));
            };
            let simple = registration
                .control
                .cast::<ISimpleAudioVolume>()
                .map_err(|error| {
                    PlatformError::from_windows(
                        "IAudioSessionControl2::cast(ISimpleAudioVolume)",
                        error,
                    )
                })?;
            // SAFETY: the interface came from a session control on this
            // thread and the event context may be null.
            unsafe { simple.SetMute(muted, ptr::null()) }
                .map_err(|error| PlatformError::from_windows("ISimpleAudioVolume::SetMute", error))
        }

        /// Runs `write` on each live session of one application. Sessions that
        /// expired since the last snapshot are skipped; the caller refreshes
        /// right after so the UI sees the real state.
        fn apply_to_application(
            &mut self,
            application: ApplicationId,
            operation: &'static str,
            mut write: impl FnMut(&ISimpleAudioVolume) -> windows::core::Result<()>,
        ) -> Result<(), PlatformError> {
            let targets: Vec<SessionId> = self
                .session_owners
                .iter()
                .filter(|(_, owner)| **owner == application)
                .map(|(session_id, _)| *session_id)
                .collect();
            if targets.is_empty() {
                return Err(PlatformError::ApplicationNotFound(application));
            }

            let mut applied = 0usize;
            let mut last_error = None;
            for session_id in targets {
                let Some(registration) = self.registered.get(&session_id) else {
                    continue;
                };
                let Ok(simple) = registration.control.cast::<ISimpleAudioVolume>() else {
                    continue;
                };
                match write(&simple) {
                    Ok(()) => applied += 1,
                    Err(error) => {
                        last_error = Some(PlatformError::from_windows(operation, error));
                    }
                }
            }

            if applied == 0 {
                Err(last_error.unwrap_or(PlatformError::ApplicationNotFound(application)))
            } else {
                Ok(())
            }
        }
    }

    fn restore_sessions(sessions: &mut WindowsSessions, changed: &[SessionId]) {
        for session_id in changed {
            if let Some(registration) = sessions.registered.get(session_id)
                && let Ok(simple) = registration.control.cast::<ISimpleAudioVolume>()
            {
                // SAFETY: restoring the state read before this handoff write;
                // the interface and worker thread are the same as above.
                let _ = unsafe { simple.SetMute(false, ptr::null()) };
            }
        }
    }

    impl Drop for WindowsSessions {
        fn drop(&mut self) {
            for registration in self.registered.values() {
                if let Some(events) = &registration.events {
                    // SAFETY: unregisters on the worker thread that registered
                    // it.
                    unsafe {
                        let _ = registration
                            .control
                            .UnregisterAudioSessionNotification(events);
                    }
                }
            }
            for manager in self.managers.values() {
                // SAFETY: unregisters on the worker thread that registered it.
                unsafe {
                    let _ = manager.UnregisterSessionNotification(&self.notification);
                }
            }
        }
    }

    /// Callback object registered on every session manager. It only wakes the
    /// worker; enumeration happens on the worker thread after the debounce.
    #[windows::core::implement(IAudioSessionNotification)]
    struct NewSessionNotification {
        sender: Sender<WorkerMessage>,
    }

    impl NewSessionNotification {
        fn wake_worker(&self) {
            let _ = self.sender.send(WorkerMessage::NotifySessions);
        }
    }

    impl IAudioSessionNotification_Impl for NewSessionNotification_Impl {
        fn OnSessionCreated(
            &self,
            _newsession: Ref<IAudioSessionControl>,
        ) -> windows::core::Result<()> {
            self.wake_worker();
            Ok(())
        }
    }

    /// Callback object registered per session. Every callback only wakes the
    /// worker; a stale callback from a session that just ended is harmless
    /// because the refresh reads the current state from scratch.
    #[windows::core::implement(IAudioSessionEvents)]
    struct SessionEvents {
        sender: Sender<WorkerMessage>,
    }

    impl SessionEvents {
        fn wake_worker(&self) {
            let _ = self.sender.send(WorkerMessage::NotifySessions);
        }
    }

    impl IAudioSessionEvents_Impl for SessionEvents_Impl {
        fn OnDisplayNameChanged(
            &self,
            _newdisplayname: &PCWSTR,
            _eventcontext: *const GUID,
        ) -> windows::core::Result<()> {
            self.wake_worker();
            Ok(())
        }

        fn OnIconPathChanged(
            &self,
            _newiconpath: &PCWSTR,
            _eventcontext: *const GUID,
        ) -> windows::core::Result<()> {
            self.wake_worker();
            Ok(())
        }

        fn OnSimpleVolumeChanged(
            &self,
            _newvolume: f32,
            _newmute: windows::core::BOOL,
            _eventcontext: *const GUID,
        ) -> windows::core::Result<()> {
            self.wake_worker();
            Ok(())
        }

        fn OnChannelVolumeChanged(
            &self,
            _channelcount: u32,
            _newchannelvolumearray: *const f32,
            _changedchannel: u32,
            _eventcontext: *const GUID,
        ) -> windows::core::Result<()> {
            self.wake_worker();
            Ok(())
        }

        fn OnGroupingParamChanged(
            &self,
            _newgroupingparam: *const GUID,
            _eventcontext: *const GUID,
        ) -> windows::core::Result<()> {
            self.wake_worker();
            Ok(())
        }

        fn OnStateChanged(&self, _newstate: AudioSessionState) -> windows::core::Result<()> {
            self.wake_worker();
            Ok(())
        }

        fn OnSessionDisconnected(
            &self,
            _disconnectreason: AudioSessionDisconnectReason,
        ) -> windows::core::Result<()> {
            self.wake_worker();
            Ok(())
        }
    }

    /// A session as read from COM, before identity resolution.
    struct RawSession {
        id: wsm_core::SessionId,
        device_id: DeviceId,
        state: SessionState,
        volume: Volume,
        mute: MuteState,
        process_id: u32,
        session_identifier: String,
        instance_id: String,
        is_system: bool,
    }

    fn endpoint_sessions(
        device: &IMMDevice,
        device_id: DeviceId,
    ) -> Result<
        (
            IAudioSessionManager2,
            Vec<(RawSession, IAudioSessionControl2)>,
        ),
        PlatformError,
    > {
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

        Ok((manager, sessions))
    }

    /// Returns `Ok(None)` for expired sessions, which Windows keeps in the
    /// enumerator until every reference is released.
    fn read_session(
        enumerator: &IAudioSessionEnumerator,
        index: i32,
        device_id: DeviceId,
    ) -> Result<Option<(RawSession, IAudioSessionControl2)>, PlatformError> {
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

        Ok(Some((
            RawSession {
                id: stable_session_id(&instance_id),
                device_id,
                state,
                volume,
                mute,
                process_id: if is_system { 0 } else { process_id },
                session_identifier,
                instance_id,
                is_system,
            },
            control2,
        )))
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

    fn resolve_process(process_id: u32) -> ProcessIdentity {
        let Some(handle) = open_process(process_id) else {
            return unknown_identity(process_id);
        };

        let Some(executable) = image_path(handle.0) else {
            return unknown_identity(process_id);
        };

        let aumid = application_user_model_id(handle.0);
        let display_name = display_name(&executable)
            .or_else(|| executable_stem(&PathBuf::from(&executable)))
            .unwrap_or_else(|| "Unknown application".to_owned());

        let identity = match aumid {
            Some(aumid) => AppIdentity::Packaged {
                display_name,
                aumid,
            },
            None => AppIdentity::Executable {
                name: display_name,
                path: PathBuf::from(&executable),
            },
        };

        let application_id = stable_application_id(&identity)
            .unwrap_or_else(|| ApplicationId::new(fnv1a64(&format!("unknown:{process_id}"))));

        ProcessIdentity {
            application_id,
            identity,
            executable: Some(executable),
        }
    }

    fn system_identity() -> AppIdentity {
        AppIdentity::System {
            name: "System sounds".to_owned(),
        }
    }

    fn unknown_identity(process_id: u32) -> ProcessIdentity {
        ProcessIdentity {
            application_id: ApplicationId::new(fnv1a64(&format!("unknown:{process_id}"))),
            identity: AppIdentity::Unknown,
            executable: None,
        }
    }

    /// Owning wrapper that closes the process handle on drop.
    struct ProcessHandle(HANDLE);

    impl Drop for ProcessHandle {
        fn drop(&mut self) {
            // SAFETY: the handle was opened by `OpenProcess` and is closed once.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    fn open_process(process_id: u32) -> Option<ProcessHandle> {
        // SAFETY: the requested access is the least privilege needed to read
        // the image path and the AUMID.
        unsafe {
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id)
                .ok()
                .map(ProcessHandle)
        }
    }

    fn image_path(handle: HANDLE) -> Option<String> {
        let mut buffer = vec![0u16; 1024];
        let mut length = u32::try_from(buffer.len()).ok()?;

        // SAFETY: the buffer is writable for `length` UTF-16 code units and the
        // handle is valid for the duration of the call.
        unsafe {
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR::from_raw(buffer.as_mut_ptr()),
                &mut length,
            )
        }
        .ok()?;

        Some(String::from_utf16_lossy(
            &buffer[..usize::try_from(length).ok()?],
        ))
    }

    fn application_user_model_id(handle: HANDLE) -> Option<String> {
        let mut length = 0u32;
        // SAFETY: a null buffer is the documented way to ask for the required
        // length; the handle is valid for the duration of both calls.
        let first = unsafe { GetApplicationUserModelId(handle, &mut length, None) };
        if first != windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER || length == 0 {
            return None;
        }

        let mut buffer = vec![0u16; usize::try_from(length).ok()?];
        // SAFETY: the buffer holds `length` UTF-16 code units as reported by
        // the first call, and the handle is still valid.
        let second = unsafe {
            GetApplicationUserModelId(
                handle,
                &mut length,
                Some(PWSTR::from_raw(buffer.as_mut_ptr())),
            )
        };
        if second != ERROR_SUCCESS {
            return None;
        }

        let text = String::from_utf16_lossy(&buffer[..usize::try_from(length).ok()?]);
        let trimmed = text.trim_end_matches('\0').trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    }

    fn display_name(executable: &str) -> Option<String> {
        let wide = wide_null(executable);
        let mut info = SHFILEINFOW::default();

        // SAFETY: `wide` is NUL-terminated, `info` is a writable SHFILEINFOW of
        // the reported size, and no icon is requested here.
        let result = unsafe {
            SHGetFileInfoW(
                PCWSTR::from_raw(wide.as_ptr()),
                windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&mut info),
                u32::try_from(size_of::<SHFILEINFOW>()).ok()?,
                SHGFI_DISPLAYNAME,
            )
        };
        if result == 0 {
            return None;
        }

        let name = from_wide(&info.szDisplayName);
        (!name.trim().is_empty()).then_some(name)
    }

    fn icon_from_path(executable: &str) -> Option<AppIcon> {
        let wide = wide_null(executable);
        let mut info = SHFILEINFOW::default();

        // SAFETY: `wide` is NUL-terminated and `info` is a writable SHFILEINFOW
        // of the reported size.
        let result = unsafe {
            SHGetFileInfoW(
                PCWSTR::from_raw(wide.as_ptr()),
                windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&mut info),
                u32::try_from(size_of::<SHFILEINFOW>()).ok()?,
                // Large icons are 32×32, matching the DIB below, so the UI can
                // downscale to 24px on both 100% and 200% displays.
                SHGFI_ICON | SHGFI_LARGEICON,
            )
        };
        if result == 0 || info.hIcon.0.is_null() {
            return None;
        }

        let icon = render_icon(info.hIcon);
        // SAFETY: `SHGetFileInfoW` returned an icon the caller must destroy.
        unsafe {
            let _ = DestroyIcon(info.hIcon);
        }
        icon
    }

    /// Draws a shell icon into a 32-bit DIB so the alpha channel is preserved.
    fn render_icon(hicon: HICON) -> Option<AppIcon> {
        let header = BITMAPINFOHEADER {
            biSize: u32::try_from(size_of::<BITMAPINFOHEADER>()).ok()?,
            biWidth: ICON_SIZE,
            // Negative height requests top-down rows.
            biHeight: -ICON_SIZE,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..BITMAPINFOHEADER::default()
        };
        let info = BITMAPINFO {
            bmiHeader: header,
            bmiColors: [RGBQUAD::default()],
        };

        let mut bits: *mut c_void = ptr::null_mut();
        // SAFETY: `info` is a valid BITMAPINFO and `bits` receives the pixel
        // pointer for the returned bitmap.
        let bitmap =
            unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) }.ok()?;
        if bits.is_null() {
            // SAFETY: the bitmap was created above and is not used further.
            unsafe {
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
            }
            return None;
        }

        // SAFETY: the device context is created for this draw and released
        // below.
        let dc: HDC = unsafe { CreateCompatibleDC(None) };
        if dc.0.is_null() {
            // SAFETY: the bitmap was created above and is not used further.
            unsafe {
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
            }
            return None;
        }

        // SAFETY: both handles are valid and belong to this thread.
        let previous = unsafe { SelectObject(dc, HGDIOBJ(bitmap.0)) };
        // SAFETY: the DIB is zeroed, the icon is valid, and DI_NORMAL applies
        // the icon's own mask and alpha.
        let drawn =
            unsafe { DrawIconEx(dc, 0, 0, hicon, ICON_SIZE, ICON_SIZE, 0, None, DI_NORMAL) };

        let mut data = vec![0u8; usize::try_from(ICON_SIZE * ICON_SIZE * 4).ok()?];
        if drawn.is_ok() {
            // SAFETY: `bits` points at `data.len()` bytes owned by the DIB
            // section selected into the device context.
            unsafe {
                ptr::copy_nonoverlapping(bits.cast::<u8>(), data.as_mut_ptr(), data.len());
            }
        }

        // SAFETY: these are the matching releases for the calls above, made in
        // reverse order on the same thread.
        unsafe {
            SelectObject(dc, previous);
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            let _ = DeleteDC(dc);
        }
        drawn.ok()?;

        // Icons without an alpha channel come back fully transparent; treat
        // them as opaque so they stay visible on every theme.
        if data.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 0) {
            for pixel in data.as_chunks_mut::<4>().0 {
                pixel[3] = 255;
            }
        }

        Some(AppIcon {
            width: u32::try_from(ICON_SIZE).ok()?,
            height: u32::try_from(ICON_SIZE).ok()?,
            bgra: data,
        })
    }

    fn wide_null(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn from_wide(buffer: &[u16]) -> String {
        let length = buffer
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..length])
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
    use std::sync::mpsc::Sender;

    use super::{SessionEnumeration, SessionMuteRecord};
    use wsm_core::{ApplicationId, SessionId, Volume};

    use crate::PlatformError;
    use crate::worker::WorkerMessage;

    pub(crate) struct UnsupportedSessions;

    impl UnsupportedSessions {
        pub(crate) fn new(_sender: Sender<WorkerMessage>) -> Result<Self, PlatformError> {
            Ok(Self)
        }

        pub(crate) fn enumerate(&mut self) -> Result<SessionEnumeration, PlatformError> {
            Err(PlatformError::Unsupported(
                "WASAPI session discovery is only available on Windows",
            ))
        }

        pub(crate) fn set_application_volume(
            &mut self,
            _application: ApplicationId,
            _volume: Volume,
        ) -> Result<(), PlatformError> {
            Err(PlatformError::Unsupported(
                "WASAPI session control is only available on Windows",
            ))
        }

        pub(crate) fn set_application_muted(
            &mut self,
            _application: ApplicationId,
            _muted: bool,
        ) -> Result<(), PlatformError> {
            Err(PlatformError::Unsupported(
                "WASAPI session control is only available on Windows",
            ))
        }

        pub(crate) fn mute_application_for_handoff(
            &mut self,
            _application: ApplicationId,
        ) -> Result<Vec<SessionMuteRecord>, PlatformError> {
            Err(PlatformError::Unsupported(
                "WASAPI session handoff is only available on Windows",
            ))
        }

        pub(crate) fn set_session_muted(
            &mut self,
            _session: SessionId,
            _muted: bool,
        ) -> Result<(), PlatformError> {
            Err(PlatformError::Unsupported(
                "WASAPI session control is only available on Windows",
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        executable_stem, identity_key, normalize_sessions, session_state_from_raw,
        stable_application_id, stable_session_id,
    };
    use std::path::{Path, PathBuf};
    use wsm_core::{
        AppIdentity, ApplicationId, AudioSession, DeviceId, MuteState, ProcessId, SessionState,
        Volume,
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

    #[test]
    fn executable_paths_are_case_insensitive_identity_keys() {
        let identity = AppIdentity::Executable {
            name: "Player".to_owned(),
            path: PathBuf::from(r"C:\Program Files\Player\player.exe"),
        };
        assert_eq!(
            identity_key(&identity).as_deref(),
            Some(r"path:c:\program files\player\player.exe")
        );
        assert_eq!(
            stable_application_id(&identity),
            stable_application_id(&AppIdentity::Executable {
                name: "Renamed".to_owned(),
                path: PathBuf::from(r"c:\program files\player\PLAYER.EXE"),
            })
        );
    }

    #[test]
    fn packaged_and_system_apps_have_stable_keys() {
        let packaged = AppIdentity::Packaged {
            display_name: "Music".to_owned(),
            aumid: "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify".to_owned(),
        };
        assert!(identity_key(&packaged).is_some());

        let system = AppIdentity::System {
            name: "System sounds".to_owned(),
        };
        assert_eq!(identity_key(&system).as_deref(), Some("system:sounds"));
        assert_eq!(
            stable_application_id(&system),
            Some(ApplicationId::new(wsm_core::fnv1a64("system:sounds")))
        );
        assert_eq!(stable_application_id(&AppIdentity::Unknown), None);
    }

    #[test]
    fn executable_stem_strips_the_extension() {
        assert_eq!(
            executable_stem(Path::new("tools/obs64.exe")).as_deref(),
            Some("obs64")
        );
        assert_eq!(
            executable_stem(Path::new("tools/v1.2")),
            Some("v1".to_owned())
        );
        assert_eq!(executable_stem(Path::new("")), None);
    }
}
