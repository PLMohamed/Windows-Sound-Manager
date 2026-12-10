//! Dedicated platform worker thread.
//!
//! All COM and WASAPI endpoint work happens here. The GPUI thread sends typed
//! commands and polls owned [`PlatformEvent`] values; it never touches COM
//! objects and never blocks on a device operation.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use wsm_core::{AudioDevice, DeviceId, Volume};

use crate::PlatformError;
use crate::com::ComApartment;
use crate::devices::{PlatformBackend, sort_devices};
use crate::notifications::PlatformEvent;

/// How long bursts of COM notifications are coalesced before re-enumerating.
const NOTIFICATION_DEBOUNCE: Duration = Duration::from_millis(150);

/// User intent translated into an operation for the platform worker.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlatformCommand {
    RefreshDevices,
    SetEndpointVolume { device: DeviceId, volume: Volume },
    SetEndpointMuted { device: DeviceId, muted: bool },
    SetDefaultDevice { device: DeviceId },
    OpenSoundSettings,
    Shutdown,
}

/// Messages that wake the worker: application commands and COM notifications.
#[derive(Debug)]
pub(crate) enum WorkerMessage {
    Command(PlatformCommand),
    Notify,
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

    let mut backend = match PlatformBackend::new() {
        Ok(backend) => backend,
        Err(error) => {
            emit_error(&events, "device backend initialization", &error);
            return;
        }
    };

    // Notifications are best-effort: a failure leaves manual refresh working.
    let _notifications = match backend.register_notifications(notification_sender) {
        Ok(guard) => Some(guard),
        Err(error) => {
            emit_error(&events, "endpoint notification registration", &error);
            None
        }
    };

    let mut last_snapshot: Vec<AudioDevice> = Vec::new();
    publish_snapshot(&mut backend, &events, &mut last_snapshot, true);

    while let Ok(message) = commands.recv() {
        match message {
            WorkerMessage::Command(PlatformCommand::Shutdown) => break,
            WorkerMessage::Command(command) => {
                if !handle_command(command, &mut backend, &events, &mut last_snapshot) {
                    break;
                }
            }
            WorkerMessage::Notify => {
                if !coalesce_notifications(&commands, &mut backend, &events, &mut last_snapshot) {
                    break;
                }
                publish_snapshot(&mut backend, &events, &mut last_snapshot, false);
            }
        }
    }
}

/// Drains a burst of notifications until the channel is quiet for
/// [`NOTIFICATION_DEBOUNCE`]. Commands that arrive during the burst are handled
/// immediately so user actions are not delayed.
fn coalesce_notifications(
    commands: &Receiver<WorkerMessage>,
    backend: &mut PlatformBackend,
    events: &Sender<PlatformEvent>,
    last_snapshot: &mut Vec<AudioDevice>,
) -> bool {
    loop {
        match commands.recv_timeout(NOTIFICATION_DEBOUNCE) {
            Ok(WorkerMessage::Notify) => {}
            Ok(WorkerMessage::Command(PlatformCommand::Shutdown)) => return false,
            Ok(WorkerMessage::Command(command)) => {
                if !handle_command(command, backend, events, last_snapshot) {
                    return false;
                }
            }
            Err(RecvTimeoutError::Timeout) => return true,
            Err(RecvTimeoutError::Disconnected) => return false,
        }
    }
}

/// Returns `false` when the worker should stop.
fn handle_command(
    command: PlatformCommand,
    backend: &mut PlatformBackend,
    events: &Sender<PlatformEvent>,
    last_snapshot: &mut Vec<AudioDevice>,
) -> bool {
    match command {
        PlatformCommand::Shutdown => false,
        PlatformCommand::RefreshDevices => {
            publish_snapshot(backend, events, last_snapshot, true);
            true
        }
        PlatformCommand::SetEndpointVolume { device, volume } => {
            match backend.set_volume(device, volume) {
                Ok(level) => apply_level(device, level, events, last_snapshot),
                Err(error) => emit_error(events, "setting endpoint volume", &error),
            }
            true
        }
        PlatformCommand::SetEndpointMuted { device, muted } => {
            match backend.set_muted(device, muted) {
                Ok(level) => apply_level(device, level, events, last_snapshot),
                Err(error) => emit_error(events, "setting endpoint mute", &error),
            }
            true
        }
        PlatformCommand::SetDefaultDevice { device } => {
            match backend.set_default(device) {
                Ok(()) => publish_snapshot(backend, events, last_snapshot, false),
                Err(error) => {
                    // Keep the documented Settings path working when the
                    // undocumented policy interface is unavailable.
                    emit_error(events, "setting default device", &error);
                    if let Err(fallback) = backend.open_sound_settings() {
                        emit_error(events, "opening sound settings", &fallback);
                    }
                }
            }
            true
        }
        PlatformCommand::OpenSoundSettings => {
            if let Err(error) = backend.open_sound_settings() {
                emit_error(events, "opening sound settings", &error);
            }
            true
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

fn publish_snapshot(
    backend: &mut PlatformBackend,
    events: &Sender<PlatformEvent>,
    last_snapshot: &mut Vec<AudioDevice>,
    force: bool,
) {
    match backend.enumerate() {
        Ok(mut devices) => {
            sort_devices(&mut devices);
            if !force && devices == *last_snapshot {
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
            *last_snapshot = devices.clone();
            let _ = events.send(PlatformEvent::DevicesSnapshot(devices));
        }
        Err(error) => emit_error(events, "enumerating audio endpoints", &error),
    }
}

fn emit_error(events: &Sender<PlatformEvent>, operation: &'static str, error: &PlatformError) {
    tracing::warn!(%error, operation, "platform operation failed");
    let _ = events.send(PlatformEvent::PlatformError {
        operation,
        message: error.to_string(),
    });
}
