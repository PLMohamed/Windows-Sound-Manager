//! Dedicated platform worker thread.
//!
//! All COM and WASAPI endpoint work happens here. The GPUI thread sends typed
//! commands and polls owned [`PlatformEvent`] values; it never touches COM
//! objects and never blocks on a device or session operation.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use wsm_core::{ApplicationId, AudioDevice, DeviceId, SessionId, Volume};

use crate::PlatformError;
use crate::com::ComApartment;
use crate::devices::{PlatformBackend, sort_devices};
use crate::notifications::PlatformEvent;
use crate::sessions::{SessionSnapshot, SessionsBackend};

/// How long bursts of COM notifications are coalesced before re-enumerating.
const NOTIFICATION_DEBOUNCE: Duration = Duration::from_millis(150);

/// How often sessions are re-enumerated while the applications view is open.
///
/// This is the phase-2 fallback until `IAudioSessionNotification` replaces
/// polling; the refresh runs on the worker thread, never on the UI thread.
const SESSION_REFRESH_INTERVAL: Duration = Duration::from_millis(1000);

/// User intent translated into an operation for the platform worker.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlatformCommand {
    RefreshDevices,
    RefreshSessions,
    /// Enables or disables the periodic session refresh.
    SetSessionTracking {
        enabled: bool,
    },
    SetEndpointVolume {
        device: DeviceId,
        volume: Volume,
    },
    SetEndpointMuted {
        device: DeviceId,
        muted: bool,
    },
    SetApplicationVolume {
        application: ApplicationId,
        volume: Volume,
    },
    SetApplicationMuted {
        application: ApplicationId,
        muted: bool,
    },
    /// Mutes every live, non-system session of `application` and reports the
    /// original mute states so the controller can restore them later.
    MuteApplicationForHandoff {
        application: ApplicationId,
    },
    SetSessionMuted {
        session: SessionId,
        muted: bool,
    },
    SetDefaultDevice {
        device: DeviceId,
    },
    OpenSoundSettings,
    Shutdown,
}

/// Messages that wake the worker: application commands and COM notifications.
#[derive(Debug)]
pub(crate) enum WorkerMessage {
    Command(PlatformCommand),
    /// An endpoint notification changed the device list.
    Notify,
    /// A session notification changed the session list.
    NotifySessions,
}

/// Handle to the platform worker thread.
///
/// Dropping the handle requests shutdown, unregisters notifications, and joins
/// the worker. It is intentionally not `Clone`: there is exactly one platform
/// service per application.
#[must_use = "dropping the worker stops device discovery and notifications"]
pub struct PlatformWorker {
    commands: Sender<WorkerMessage>,
    events: Receiver<PlatformEvent>,
    join: Option<JoinHandle<()>>,
}

impl PlatformWorker {
    /// Starts the platform worker thread.
    pub fn spawn() -> Result<Self, PlatformError> {
        let (command_sender, command_receiver) = mpsc::channel();
        let (event_sender, event_receiver) = mpsc::channel();
        let notification_sender = command_sender.clone();

        let join = thread::Builder::new()
            .name("wsm-platform".to_owned())
            .spawn(move || run_worker(command_receiver, notification_sender, event_sender))
            .map_err(|error| PlatformError::WorkerStart(error.to_string()))?;

        Ok(Self {
            commands: command_sender,
            events: event_receiver,
            join: Some(join),
        })
    }

    /// Requests a fresh endpoint snapshot.
    pub fn refresh(&self) -> Result<(), PlatformError> {
        self.send(PlatformCommand::RefreshDevices)
    }

    /// Requests a fresh session snapshot.
    pub fn refresh_sessions(&self) -> Result<(), PlatformError> {
        self.send(PlatformCommand::RefreshSessions)
    }

    /// Starts or stops the periodic session refresh.
    pub fn set_session_tracking(&self, enabled: bool) -> Result<(), PlatformError> {
        self.send(PlatformCommand::SetSessionTracking { enabled })
    }

    /// Sets an endpoint's scalar volume (`0.0..=1.0`).
    pub fn set_endpoint_volume(
        &self,
        device: DeviceId,
        volume: Volume,
    ) -> Result<(), PlatformError> {
        self.send(PlatformCommand::SetEndpointVolume { device, volume })
    }

    /// Sets an endpoint's mute state.
    pub fn set_endpoint_muted(&self, device: DeviceId, muted: bool) -> Result<(), PlatformError> {
        self.send(PlatformCommand::SetEndpointMuted { device, muted })
    }

    /// Sets the volume of every live session owned by an application.
    pub fn set_application_volume(
        &self,
        application: ApplicationId,
        volume: Volume,
    ) -> Result<(), PlatformError> {
        self.send(PlatformCommand::SetApplicationVolume {
            application,
            volume,
        })
    }

    /// Sets the mute state of every live session owned by an application.
    pub fn set_application_muted(
        &self,
        application: ApplicationId,
        muted: bool,
    ) -> Result<(), PlatformError> {
        self.send(PlatformCommand::SetApplicationMuted { application, muted })
    }

    /// Mutes every live session of an application for routing handoff.
    ///
    /// The original per-session mute states arrive as
    /// [`PlatformEvent::HandoffMuted`] or [`PlatformEvent::HandoffMuteFailed`].
    pub fn mute_application_for_handoff(
        &self,
        application: ApplicationId,
    ) -> Result<(), PlatformError> {
        self.send(PlatformCommand::MuteApplicationForHandoff { application })
    }

    /// Restores one recorded session's mute state.
    pub fn set_session_muted(&self, session: SessionId, muted: bool) -> Result<(), PlatformError> {
        self.send(PlatformCommand::SetSessionMuted { session, muted })
    }

    /// Switches the Windows default playback endpoint.
    ///
    /// Uses the undocumented `IPolicyConfig` interface; the worker falls back
    /// to opening Windows sound settings when it is unavailable.
    pub fn set_default_device(&self, device: DeviceId) -> Result<(), PlatformError> {
        self.send(PlatformCommand::SetDefaultDevice { device })
    }

    /// Opens the Windows sound settings page.
    ///
    /// This is the supported fallback for default-device switching; the app
    /// does not call the undocumented `IPolicyConfig` interface.
    pub fn open_sound_settings(&self) -> Result<(), PlatformError> {
        self.send(PlatformCommand::OpenSoundSettings)
    }

    /// Drains all pending platform events without blocking.
    #[must_use]
    pub fn drain_events(&self) -> Vec<PlatformEvent> {
        let mut events = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            events.push(event);
        }
        events
    }

    fn send(&self, command: PlatformCommand) -> Result<(), PlatformError> {
        self.commands
            .send(WorkerMessage::Command(command))
            .map_err(|_| PlatformError::WorkerUnavailable)
    }
}

impl Drop for PlatformWorker {
    fn drop(&mut self) {
        let _ = self
            .commands
            .send(WorkerMessage::Command(PlatformCommand::Shutdown));

        if let Some(join) = self.join.take() {
            // The worker only performs bounded COM work and never waits on the
            // UI thread, so joining here cannot deadlock.
            let _ = join.join();
        }
    }
}

/// State owned by the worker thread.
struct Worker {
    devices: PlatformBackend,
    sessions: SessionsBackend,
    events: Sender<PlatformEvent>,
    last_devices: Vec<AudioDevice>,
    last_sessions: SessionSnapshot,
    track_sessions: bool,
}

impl Worker {
    fn publish_devices(&mut self, force: bool) {
        match self.devices.enumerate() {
            Ok(mut devices) => {
                sort_devices(&mut devices);
                if !force && devices == self.last_devices {
                    tracing::trace!(
                        endpoints = devices.len(),
                        "endpoint snapshot unchanged; skipping publish"
                    );
                    return;
                }
                tracing::debug!(
                    endpoints = devices.len(),
                    forced = force,
                    "publishing endpoint snapshot"
                );
                self.last_devices = devices.clone();
                let _ = self.events.send(PlatformEvent::DevicesSnapshot(devices));
            }
            Err(error) => emit_error(&self.events, "enumerating audio endpoints", &error),
        }
    }

    fn publish_sessions(&mut self, force: bool) {
        match self.sessions.enumerate() {
            Ok(enumeration) => {
                let snapshot = enumeration.snapshot;
                if !force && snapshot == self.last_sessions {
                    tracing::trace!(
                        sessions = snapshot.sessions.len(),
                        "session snapshot unchanged; skipping publish"
                    );
                    return;
                }
                tracing::debug!(
                    sessions = snapshot.sessions.len(),
                    applications = snapshot.applications.len(),
                    icons = enumeration.icons.len(),
                    forced = force,
                    "publishing session snapshot"
                );

                // Icons arrive once per executable; the UI caches them by key.
                if !enumeration.icons.is_empty() {
                    let _ = self
                        .events
                        .send(PlatformEvent::ApplicationIcons(enumeration.icons));
                }

                self.last_sessions = snapshot.clone();
                let _ = self.events.send(PlatformEvent::SessionsSnapshot(snapshot));
            }
            Err(error) => emit_error(&self.events, "enumerating audio sessions", &error),
        }
    }

    /// Drains a burst of notifications until the channel is quiet for
    /// [`NOTIFICATION_DEBOUNCE`]. Commands that arrive during the burst are
    /// handled immediately so user actions are not delayed.
    fn coalesce_notifications(&mut self, commands: &Receiver<WorkerMessage>) -> bool {
        loop {
            match commands.recv_timeout(NOTIFICATION_DEBOUNCE) {
                Ok(WorkerMessage::Notify | WorkerMessage::NotifySessions) => {}
                Ok(WorkerMessage::Command(PlatformCommand::Shutdown)) => return false,
                Ok(WorkerMessage::Command(command)) => {
                    if !self.handle_command(command) {
                        return false;
                    }
                }
                Err(RecvTimeoutError::Timeout) => return true,
                Err(RecvTimeoutError::Disconnected) => return false,
            }
        }
    }

    /// Returns `false` when the worker should stop.
    fn handle_command(&mut self, command: PlatformCommand) -> bool {
        match command {
            PlatformCommand::Shutdown => return false,
            PlatformCommand::RefreshDevices => self.publish_devices(true),
            PlatformCommand::RefreshSessions => self.publish_sessions(true),
            PlatformCommand::SetSessionTracking { enabled } => {
                self.track_sessions = enabled;
                if enabled {
                    // Publish even an empty list so the view can leave its
                    // loading state.
                    self.publish_sessions(true);
                }
            }
            PlatformCommand::SetEndpointVolume { device, volume } => {
                match self.devices.set_volume(device, volume) {
                    Ok(level) => apply_level(device, level, &self.events, &mut self.last_devices),
                    Err(error) => emit_error(&self.events, "setting endpoint volume", &error),
                }
            }
            PlatformCommand::SetEndpointMuted { device, muted } => {
                match self.devices.set_muted(device, muted) {
                    Ok(level) => apply_level(device, level, &self.events, &mut self.last_devices),
                    Err(error) => emit_error(&self.events, "setting endpoint mute", &error),
                }
            }
            PlatformCommand::SetApplicationVolume {
                application,
                volume,
            } => match self.sessions.set_application_volume(application, volume) {
                // Publish what Windows actually applied instead of assuming
                // the write succeeded.
                Ok(()) => self.publish_sessions(true),
                // The session ended between snapshot and write. Refresh so the
                // vanished application disappears; this is not an error to
                // show the user.
                Err(PlatformError::ApplicationNotFound(_)) => self.publish_sessions(true),
                Err(error) => emit_error(&self.events, "setting application volume", &error),
            },
            PlatformCommand::SetApplicationMuted { application, muted } => {
                match self.sessions.set_application_muted(application, muted) {
                    Ok(()) => self.publish_sessions(true),
                    Err(PlatformError::ApplicationNotFound(_)) => self.publish_sessions(true),
                    Err(error) => emit_error(&self.events, "setting application mute", &error),
                }
            }
            PlatformCommand::MuteApplicationForHandoff { application } => {
                match self.sessions.mute_application_for_handoff(application) {
                    Ok(records) => {
                        let _ = self.events.send(PlatformEvent::HandoffMuted {
                            application,
                            records,
                        });
                        self.publish_sessions(true);
                    }
                    Err(error) => {
                        let _ = self.events.send(PlatformEvent::HandoffMuteFailed {
                            application,
                            message: error.to_string(),
                        });
                        self.publish_sessions(true);
                    }
                }
            }
            PlatformCommand::SetSessionMuted { session, muted } => {
                match self.sessions.set_session_muted(session, muted) {
                    Ok(()) => self.publish_sessions(true),
                    // The session ended while recorded; restoring it is moot.
                    Err(PlatformError::SessionNotFound(_)) => self.publish_sessions(true),
                    Err(error) => emit_error(&self.events, "restoring session mute", &error),
                }
            }
            PlatformCommand::SetDefaultDevice { device } => {
                match self.devices.set_default(device) {
                    Ok(()) => self.publish_devices(false),
                    Err(error) => {
                        // Keep the documented Settings path working when the
                        // undocumented policy interface is unavailable.
                        emit_error(&self.events, "setting default device", &error);
                        if let Err(fallback) = self.devices.open_sound_settings() {
                            emit_error(&self.events, "opening sound settings", &fallback);
                        }
                    }
                }
            }
            PlatformCommand::OpenSoundSettings => {
                if let Err(error) = self.devices.open_sound_settings() {
                    emit_error(&self.events, "opening sound settings", &error);
                }
            }
        }
        true
    }
}

fn run_worker(
    commands: Receiver<WorkerMessage>,
    notification_sender: Sender<WorkerMessage>,
    events: Sender<PlatformEvent>,
) {
    let _apartment = match ComApartment::initialize_mta() {
        Ok(apartment) => apartment,
        Err(error) => {
            emit_error(&events, "COM initialization", &error);
            return;
        }
    };

    let devices = match PlatformBackend::new() {
        Ok(backend) => backend,
        Err(error) => {
            emit_error(&events, "device backend initialization", &error);
            return;
        }
    };

    let sessions = match SessionsBackend::new(notification_sender.clone()) {
        Ok(sessions) => sessions,
        Err(error) => {
            emit_error(&events, "session backend initialization", &error);
            return;
        }
    };

    // Notifications are best-effort: a failure leaves manual refresh working.
    let _notifications = match devices.register_notifications(notification_sender) {
        Ok(guard) => Some(guard),
        Err(error) => {
            emit_error(&events, "endpoint notification registration", &error);
            None
        }
    };

    let mut worker = Worker {
        devices,
        sessions,
        events,
        last_devices: Vec::new(),
        last_sessions: SessionSnapshot {
            sessions: Vec::new(),
            applications: Vec::new(),
        },
        track_sessions: false,
    };

    worker.publish_devices(true);

    loop {
        let message = if worker.track_sessions {
            match commands.recv_timeout(SESSION_REFRESH_INTERVAL) {
                Ok(message) => message,
                Err(RecvTimeoutError::Timeout) => {
                    worker.publish_sessions(false);
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match commands.recv() {
                Ok(message) => message,
                Err(_) => break,
            }
        };

        match message {
            WorkerMessage::Command(PlatformCommand::Shutdown) => break,
            WorkerMessage::Command(command) => {
                if !worker.handle_command(command) {
                    break;
                }
            }
            WorkerMessage::Notify => {
                if !worker.coalesce_notifications(&commands) {
                    break;
                }
                worker.publish_devices(false);
                if worker.track_sessions {
                    worker.publish_sessions(false);
                }
            }
            WorkerMessage::NotifySessions => {
                if !worker.coalesce_notifications(&commands) {
                    break;
                }
                if worker.track_sessions {
                    worker.publish_sessions(false);
                }
            }
        }
    }
}

fn apply_level(
    device: DeviceId,
    level: crate::devices::EndpointLevel,
    events: &Sender<PlatformEvent>,
    last_snapshot: &mut [AudioDevice],
) {
    if let Some(entry) = last_snapshot.iter_mut().find(|entry| entry.id == device) {
        entry.volume = level.volume;
        entry.muted = level.muted;
    }

    let _ = events.send(PlatformEvent::EndpointVolumeChanged {
        device,
        volume: level.volume,
        muted: level.muted,
    });
}

fn emit_error(events: &Sender<PlatformEvent>, operation: &'static str, error: &PlatformError) {
    tracing::warn!(%error, operation, "platform operation failed");
    let _ = events.send(PlatformEvent::PlatformError {
        operation,
        message: error.to_string(),
    });
}
