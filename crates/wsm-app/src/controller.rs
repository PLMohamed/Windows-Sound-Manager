//! Device and application state and the only bridge between the GPUI views
//! and the platform worker.
//!
//! Views read owned snapshot data from this controller and send user intent
//! through it. No COM object or blocking platform call ever reaches the UI
//! thread.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Context, RenderImage};
use wsm_core::{
    ApplicationId, AudioApplication, AudioDevice, AudioSession, DeviceDirection, DeviceId, Volume,
};
use wsm_platform::{AppIcon, PlatformEvent, PlatformWorker};

use crate::applications::{ApplicationLevels, ApplicationRow, summarize};

/// How often the controller drains platform events on the UI thread.
const EVENT_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Coalesces rapid slider changes into one COM write per application. The
/// event pump flushes it on the next tick.
const VOLUME_WRITE_DEBOUNCE: Duration = Duration::from_millis(50);

/// How long a sent application-volume write may stay unconfirmed before the
/// UI falls back to the state Windows reports.
const VOLUME_CONFIRM_TIMEOUT: Duration = Duration::from_millis(1000);

/// Session volumes within this distance are considered equal when matching a
/// sent write to the published snapshot.
const VOLUME_CONFIRM_EPSILON: f32 = 0.005;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlatformStatus {
    Starting,
    Connected,
    Error(String),
}

/// In-progress numeric entry for one endpoint's volume.
#[derive(Debug, Clone)]
struct VolumeEdit {
    device: DeviceId,
    text: String,
    /// The next typed digit replaces the current value instead of appending.
    replace_on_digit: bool,
}

/// A debounced application volume write waiting for the pump to send it, or
/// sent and waiting for the published snapshot to confirm it.
#[derive(Debug, Clone, Copy)]
struct PendingVolumeWrite {
    application: ApplicationId,
    volume: Volume,
    requested_at: Instant,
    sent: bool,
}

/// Owns the platform worker and the endpoint and session snapshots shown by
/// the views.
pub struct DeviceController {
    worker: Option<PlatformWorker>,
    devices: Vec<AudioDevice>,
    sessions: Vec<AudioSession>,
    applications: Vec<AudioApplication>,
    icons: HashMap<String, Arc<RenderImage>>,
    search: String,
    status: PlatformStatus,
    loading: bool,
    sessions_loading: bool,
    track_sessions: bool,
    pending_volumes: HashMap<ApplicationId, PendingVolumeWrite>,
    last_error: Option<String>,
    volume_edit: Option<VolumeEdit>,
    /// True when the controller serves deterministic screenshot fixtures
    /// instead of the platform worker.
    preview: bool,
}

impl DeviceController {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut controller = Self {
            worker: None,
            devices: Vec::new(),
            sessions: Vec::new(),
            applications: Vec::new(),
            icons: HashMap::new(),
            search: String::new(),
            status: PlatformStatus::Starting,
            loading: true,
            sessions_loading: false,
            track_sessions: false,
            pending_volumes: HashMap::new(),
            last_error: None,
            volume_edit: None,
            preview: false,
        };

        controller.restart_worker(cx);
        controller.spawn_event_pump(cx);
        controller
    }

    /// Builds a controller backed by fixed preview fixtures for UI screenshots.
    pub fn new_preview(_cx: &mut Context<Self>) -> Self {
        let fixtures = crate::preview::fixtures();
        Self {
            worker: None,
            devices: fixtures.devices,
            sessions: fixtures.sessions,
            applications: fixtures.applications,
            icons: HashMap::new(),
            search: String::new(),
            status: PlatformStatus::Connected,
            loading: false,
            sessions_loading: false,
            track_sessions: false,
            pending_volumes: HashMap::new(),
            last_error: None,
            volume_edit: None,
            preview: true,
        }
    }

    #[must_use]
    pub fn devices(&self) -> &[AudioDevice] {
        &self.devices
    }

    #[must_use]
    pub fn devices_for(&self, direction: DeviceDirection) -> Vec<&AudioDevice> {
        self.devices
            .iter()
            .filter(|device| device.direction == direction)
            .collect()
    }

    #[must_use]
    pub fn applications(&self) -> &[AudioApplication] {
        &self.applications
    }

    /// Cached icon for an application, if it has been decoded.
    #[must_use]
    pub fn icon(&self, key: Option<&str>) -> Option<Arc<RenderImage>> {
        key.and_then(|key| self.icons.get(&key.to_lowercase()).cloned())
    }

    #[must_use]
    pub fn search_query(&self) -> &str {
        &self.search
    }

    #[must_use]
    pub fn is_loading_sessions(&self) -> bool {
        self.sessions_loading
    }

    /// Applications filtered by the current search, with their aggregated
    /// session levels. A pending slider value is shown until Windows confirms
    /// it, so the control does not snap back mid-drag.
    #[must_use]
    pub fn application_rows(&self) -> Vec<ApplicationRow<'_>> {
        let overrides: Vec<(ApplicationId, Volume)> = self
            .pending_volumes
            .iter()
            .map(|(application, pending)| (*application, pending.volume))
            .collect();
        summarize(
            &self.applications,
            &self.sessions,
            &self.devices,
            &self.search,
            &overrides,
        )
    }

    #[must_use]
    pub fn levels_for(&self, application: ApplicationId) -> Option<ApplicationLevels> {
        ApplicationLevels::from_sessions(
            self.sessions
                .iter()
                .filter(|session| session.application_id == application),
        )
    }

    #[must_use]
    pub fn status(&self) -> &PlatformStatus {
        &self.status
    }

    #[must_use]
    pub fn is_loading(&self) -> bool {
        self.loading
    }

    #[must_use]
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.preview {
            return;
        }
        self.loading = true;
        if let Some(worker) = &self.worker
            && let Err(error) = worker.refresh()
        {
            self.report_error("refreshing devices", &error.to_string());
        }
        cx.notify();
    }

    pub fn restart(&mut self, cx: &mut Context<Self>) {
        if self.preview {
            return;
        }
        self.restart_worker(cx);
        cx.notify();
    }

    /// Sets a device volume from a continuous 0.0–1.0 value.
    pub fn set_volume(&mut self, device: DeviceId, volume: f32, cx: &mut Context<Self>) {
        let next = Volume::clamped(volume);
        self.send_level_change(device, LevelChange::Volume(next), cx);
    }

    /// Text currently being typed for `device`, if its value is being edited.
    #[must_use]
    pub fn volume_edit_text(&self, device: DeviceId) -> Option<&str> {
        self.volume_edit
            .as_ref()
            .filter(|edit| edit.device == device)
            .map(|edit| edit.text.as_str())
    }

    pub fn begin_volume_edit(&mut self, device: DeviceId, cx: &mut Context<Self>) {
        let Some(current) = self.device(device).map(|entry| entry.volume.value()) else {
            return;
        };

        self.volume_edit = Some(VolumeEdit {
            device,
            text: format!("{}", (current * 100.0).round() as i32),
            replace_on_digit: true,
        });
        cx.notify();
    }

    /// Starts editing by replacing the current value with the typed digit.
    pub fn start_volume_edit_with_digit(
        &mut self,
        device: DeviceId,
        digit: char,
        cx: &mut Context<Self>,
    ) {
        if !digit.is_ascii_digit() || self.device(device).is_none() {
            return;
        }

        self.volume_edit = Some(VolumeEdit {
            device,
            text: digit.to_string(),
            replace_on_digit: false,
        });
        cx.notify();
    }

    pub fn cancel_volume_edit(&mut self, cx: &mut Context<Self>) {
        if self.volume_edit.take().is_some() {
            cx.notify();
        }
    }

    /// Accepts a decimal digit while the numeric value is editable.
    pub fn push_volume_digit(&mut self, device: DeviceId, digit: char, cx: &mut Context<Self>) {
        let Some(edit) = self
            .volume_edit
            .as_mut()
            .filter(|edit| edit.device == device)
        else {
            return;
        };

        if !digit.is_ascii_digit() {
            return;
        }

        if edit.replace_on_digit {
            edit.text.clear();
            edit.replace_on_digit = false;
        }

        if edit.text.len() >= 3 {
            return;
        }

        if edit.text == "0" {
            edit.text.clear();
        }
        edit.text.push(digit);
        cx.notify();
    }

    pub fn backspace_volume(&mut self, device: DeviceId, cx: &mut Context<Self>) {
        let Some(edit) = self
            .volume_edit
            .as_mut()
            .filter(|edit| edit.device == device)
        else {
            return;
        };

        edit.text.pop();
        if edit.text.is_empty() {
            edit.text.push('0');
        }
        edit.replace_on_digit = false;
        cx.notify();
    }

    pub fn commit_volume_edit(&mut self, device: DeviceId, cx: &mut Context<Self>) {
        let Some(edit) = self.volume_edit.take().filter(|edit| edit.device == device) else {
            return;
        };

        if let Ok(percent) = edit.text.parse::<u16>() {
            self.send_level_change(
                device,
                LevelChange::Volume(Volume::clamped(f32::from(percent.min(100)) / 100.0)),
                cx,
            );
        }
        cx.notify();
    }

    pub fn set_muted(&mut self, device: DeviceId, muted: bool, cx: &mut Context<Self>) {
        self.send_level_change(device, LevelChange::Muted(muted), cx);
    }

    pub fn set_default(&mut self, device: DeviceId, cx: &mut Context<Self>) {
        if let Some(worker) = &self.worker
            && let Err(error) = worker.set_default_device(device)
        {
            self.report_error("setting default device", &error.to_string());
        }
        cx.notify();
    }

    pub fn toggle_mute(&mut self, device: DeviceId, cx: &mut Context<Self>) {
        let Some(current) = self.device(device).map(|entry| entry.muted) else {
            return;
        };
        self.set_muted(device, !current.is_muted(), cx);
    }

    pub fn open_sound_settings(&mut self, cx: &mut Context<Self>) {
        if let Some(worker) = &self.worker
            && let Err(error) = worker.open_sound_settings()
        {
            self.report_error("opening sound settings", &error.to_string());
        }
        cx.notify();
    }

    /// Enables or disables session tracking while the applications view is
    /// visible. The platform worker only polls or listens for sessions while
    /// tracking is on.
    pub fn set_session_tracking(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.track_sessions == enabled {
            return;
        }
        self.track_sessions = enabled;
        if enabled && !self.preview {
            self.sessions_loading = true;
        }
        self.send_session_tracking();
        cx.notify();
    }

    pub fn refresh_sessions(&mut self, cx: &mut Context<Self>) {
        if self.preview {
            return;
        }
        self.sessions_loading = true;
        if let Some(worker) = &self.worker
            && let Err(error) = worker.refresh_sessions()
        {
            self.report_error("refreshing sessions", &error.to_string());
        }
        cx.notify();
    }

    /// Records an application volume change; the pump flushes it after the
    /// debounce interval.
    pub fn set_application_volume(
        &mut self,
        application: ApplicationId,
        volume: f32,
        cx: &mut Context<Self>,
    ) {
        self.pending_volumes.insert(
            application,
            PendingVolumeWrite {
                application,
                volume: Volume::clamped(volume),
                requested_at: Instant::now(),
                sent: false,
            },
        );
        cx.notify();
    }

    pub fn set_application_muted(
        &mut self,
        application: ApplicationId,
        muted: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(worker) = &self.worker
            && let Err(error) = worker.set_application_muted(application, muted)
        {
            self.report_error("setting application mute", &error.to_string());
        }
        cx.notify();
    }

    pub fn toggle_application_mute(&mut self, application: ApplicationId, cx: &mut Context<Self>) {
        let Some(levels) = self.levels_for(application) else {
            return;
        };
        // A mixed state is treated as "not all muted", so the first click
        // mutes every session.
        self.set_application_muted(application, !levels.muted, cx);
    }

    pub fn push_search_char(&mut self, ch: char, cx: &mut Context<Self>) {
        if self.search.chars().count() >= 64 {
            return;
        }
        self.search.push(ch);
        cx.notify();
    }

    pub fn backspace_search(&mut self, cx: &mut Context<Self>) {
        if self.search.pop().is_some() {
            cx.notify();
        }
    }

    pub fn clear_search(&mut self, cx: &mut Context<Self>) {
        if !self.search.is_empty() {
            self.search.clear();
            cx.notify();
        }
    }

    fn send_session_tracking(&self) {
        if let Some(worker) = &self.worker
            && let Err(error) = worker.set_session_tracking(self.track_sessions)
        {
            tracing::warn!(%error, "failed to update session tracking");
        }
    }

    /// Sends debounced application volume writes and drops optimistic values
    /// that Windows did not confirm in time. Returns true when a displayed
    /// value fell back to the last snapshot and should be repainted.
    fn flush_pending_volumes(&mut self) -> bool {
        let now = Instant::now();
        let expired: Vec<ApplicationId> = self
            .pending_volumes
            .iter()
            .filter(|(_, pending)| {
                pending.sent && now.duration_since(pending.requested_at) >= VOLUME_CONFIRM_TIMEOUT
            })
            .map(|(application, _)| *application)
            .collect();
        let mut reverted = !expired.is_empty();
        for application in expired {
            self.pending_volumes.remove(&application);
        }

        let due: Vec<(ApplicationId, Volume)> = self
            .pending_volumes
            .values()
            .filter(|pending| {
                !pending.sent && now.duration_since(pending.requested_at) >= VOLUME_WRITE_DEBOUNCE
            })
            .map(|pending| (pending.application, pending.volume))
            .collect();

        for (application, volume) in due {
            let sent = match &self.worker {
                Some(worker) => worker.set_application_volume(application, volume),
                None => {
                    self.pending_volumes.clear();
                    return true;
                }
            };
            match sent {
                Ok(()) => {
                    if let Some(pending) = self.pending_volumes.get_mut(&application) {
                        pending.sent = true;
                        pending.requested_at = Instant::now();
                    }
                }
                Err(error) => {
                    self.pending_volumes.remove(&application);
                    self.report_error("setting application volume", &error.to_string());
                    reverted = true;
                }
            }
        }

        reverted
    }

    /// True when every live session of the pending write reports the requested
    /// volume, meaning Windows has applied it.
    fn pending_volume_confirmed(&self, pending: PendingVolumeWrite) -> bool {
        let mut found = false;
        for session in self
            .sessions
            .iter()
            .filter(|session| session.application_id == pending.application)
        {
            found = true;
            if (session.volume.value() - pending.volume.value()).abs() > VOLUME_CONFIRM_EPSILON {
                return false;
            }
        }
        found
    }

    fn restart_worker(&mut self, cx: &mut Context<Self>) {
        // Dropping the previous worker shuts it down and unregisters its
        // notifications before a new one is started.
        self.worker = None;
        self.devices.clear();
        self.sessions.clear();
        self.applications.clear();
        self.pending_volumes.clear();
        self.status = PlatformStatus::Starting;
        self.loading = true;
        self.last_error = None;

        match PlatformWorker::spawn() {
            Ok(worker) => {
                if let Err(error) = worker.refresh() {
                    self.status = PlatformStatus::Error(error.to_string());
                    self.last_error = Some(error.to_string());
                    self.loading = false;
                } else {
                    self.worker = Some(worker);
                    self.sessions_loading = self.track_sessions;
                    self.send_session_tracking();
                }
            }
            Err(error) => {
                self.status = PlatformStatus::Error(error.to_string());
                self.last_error = Some(error.to_string());
                self.loading = false;
                tracing::error!(%error, "failed to start the platform worker");
            }
        }

        cx.notify();
    }

    fn spawn_event_pump(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(EVENT_POLL_INTERVAL).await;

                let alive = this
                    .update(cx, |controller, cx| {
                        let reverted = controller.flush_pending_volumes();
                        if controller.drain_events() || reverted {
                            cx.notify();
                        }
                    })
                    .is_ok();

                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn drain_events(&mut self) -> bool {
        let Some(worker) = &self.worker else {
            return false;
        };

        let events = worker.drain_events();
        if events.is_empty() {
            return false;
        }

        let mut render_needed = false;

        for event in events {
            match event {
                PlatformEvent::DevicesSnapshot(devices) => {
                    // The worker already suppresses identical snapshots, but
                    // keep the UI from repainting if a forced refresh returns
                    // unchanged data.
                    let changed = devices != self.devices;
                    let was_loading = self.loading;
                    if changed {
                        self.devices = devices;
                    }
                    self.status = PlatformStatus::Connected;
                    self.loading = false;
                    self.last_error = None;
                    render_needed |= changed || was_loading;
                }
                PlatformEvent::EndpointVolumeChanged {
                    device,
                    volume,
                    muted,
                } => {
                    if let Some(entry) = self.devices.iter_mut().find(|entry| entry.id == device) {
                        entry.volume = volume;
                        entry.muted = muted;
                        render_needed = true;
                    }
                }
                PlatformEvent::SessionsSnapshot(snapshot) => {
                    let sessions_changed = snapshot.sessions != self.sessions;
                    let applications_changed = snapshot.applications != self.applications;
                    let was_loading = self.sessions_loading;
                    self.sessions = snapshot.sessions;
                    self.applications = snapshot.applications;
                    self.sessions_loading = false;

                    let confirmed: Vec<ApplicationId> = self
                        .pending_volumes
                        .iter()
                        .filter(|(_, pending)| {
                            pending.sent && self.pending_volume_confirmed(**pending)
                        })
                        .map(|(application, _)| *application)
                        .collect();
                    for application in confirmed {
                        self.pending_volumes.remove(&application);
                    }

                    render_needed |= sessions_changed || applications_changed || was_loading;
                }
                PlatformEvent::ApplicationIcons(icons) => {
                    for entry in icons {
                        if let Some(image) = render_image(&entry.icon) {
                            self.icons.insert(entry.key.to_lowercase(), image);
                            render_needed = true;
                        }
                    }
                }
                PlatformEvent::PlatformError { operation, message } => {
                    self.report_error(operation, &message);
                    render_needed = true;
                }
            }
        }

        render_needed
    }

    fn send_level_change(&mut self, device: DeviceId, change: LevelChange, cx: &mut Context<Self>) {
        let Some(worker) = &self.worker else {
            return;
        };

        let result = match change {
            LevelChange::Volume(volume) => worker.set_endpoint_volume(device, volume),
            LevelChange::Muted(muted) => worker.set_endpoint_muted(device, muted),
        };

        if let Err(error) = result {
            self.report_error("changing endpoint level", &error.to_string());
        }
        cx.notify();
    }

    fn device(&self, id: DeviceId) -> Option<&AudioDevice> {
        self.devices.iter().find(|device| device.id == id)
    }

    fn report_error(&mut self, operation: &str, message: &str) {
        let detail = format!("{operation}: {message}");
        tracing::warn!(%detail, "device controller error");
        if self.devices.is_empty() {
            self.status = PlatformStatus::Error(detail.clone());
        }
        self.last_error = Some(detail);
        self.loading = false;
    }
}

enum LevelChange {
    Volume(Volume),
    Muted(bool),
}

/// Wraps the platform's BGRA icon bytes in a GPUI render image.
///
/// GPUI's renderer consumes BGRA bytes (its own loader swaps RGBA to BGRA
/// before uploading), and the platform already delivers BGRA from the DIB, so
/// the buffer is passed through unchanged.
fn render_image(icon: &AppIcon) -> Option<Arc<RenderImage>> {
    let buffer = image::RgbaImage::from_raw(icon.width, icon.height, icon.bgra.clone())?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
}

#[cfg(test)]
mod tests {
    use super::PlatformStatus;

    #[test]
    fn status_compares_by_value() {
        assert_eq!(PlatformStatus::Starting, PlatformStatus::Starting);
        assert_ne!(
            PlatformStatus::Connected,
            PlatformStatus::Error("x".to_owned())
        );
    }
}
